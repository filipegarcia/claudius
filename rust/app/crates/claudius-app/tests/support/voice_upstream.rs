//! A fake speech-to-text upstream for the live dictation test (U07c3):
//! raw RFC 6455 on 127.0.0.1 (plain `ws://`), reached through
//! `VOICE_STREAM_BASE_URL`, as `claudius-server/tests/voice.rs`'s is. It
//! answers each audio frame with an interim transcript naming its size
//! (`"<n> bytes"`), and `CloseStream` with the final transcript, the
//! endpoint and a normal close; it logs what the server sent. Never a real
//! upstream. `#[path]`-included.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// The final transcript `CloseStream` gets.
pub const FINAL: &str = "final words";

/// What the upstream saw: `request <line>`, `binary <len>`, `text <json>`
/// (keep-alives left out), `close <code>`, `eof`.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    pub fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    pub fn has(&self, prefix: &str) -> bool {
        self.lines().iter().any(|l| l.starts_with(prefix))
    }

    fn push(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }
}

/// Starts the upstream on a free port: its `ws://` origin and its log.
pub fn start() -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Log::default();
    let shared = log.clone();
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { continue };
            let log = shared.clone();
            std::thread::spawn(move || serve(tcp, &log));
        }
    });
    (format!("ws://127.0.0.1:{port}"), log)
}

fn serve(mut io: TcpStream, log: &Log) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 65536];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        match io.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    buf.drain(..end + 4);
    let mut lines = head.split("\r\n");
    log.push(format!("request {}", lines.next().unwrap_or_default()));
    let key = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(n, _)| n.eq_ignore_ascii_case("sec-websocket-key"))
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default();
    let reply = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(&key)
    );
    if io.write_all(reply.as_bytes()).is_err() {
        return;
    }
    loop {
        while let Some((op, payload, used)) = parse_frame(&buf) {
            buf.drain(..used);
            match op {
                0x1 => {
                    let text = String::from_utf8_lossy(&payload).into_owned();
                    if text == r#"{"type":"KeepAlive"}"# {
                        continue;
                    }
                    log.push(format!("text {text}"));
                    if text == r#"{"type":"CloseStream"}"# {
                        let fin = format!(r#"{{"type":"TranscriptText","data":"{FINAL}"}}"#);
                        let out = [
                            frame(0x1, fin.as_bytes()),
                            frame(0x1, br#"{"type":"TranscriptEndpoint"}"#),
                            frame(0x8, &1000u16.to_be_bytes()),
                        ]
                        .concat();
                        let _ = io.write_all(&out);
                    }
                }
                0x2 => {
                    log.push(format!("binary {}", payload.len()));
                    let reply = format!(
                        r#"{{"type":"TranscriptInterim","data":"{} bytes"}}"#,
                        payload.len()
                    );
                    let _ = io.write_all(&frame(0x1, reply.as_bytes()));
                }
                0x8 => {
                    let code = match payload.get(..2) {
                        Some(&[hi, lo]) => u16::from_be_bytes([hi, lo]).to_string(),
                        _ => String::new(),
                    };
                    log.push(format!("close {code}"));
                    return;
                }
                _ => {}
            }
        }
        match io.read(&mut chunk) {
            Ok(0) | Err(_) => {
                log.push("eof".into());
                return;
            }
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

/// An unmasked server frame.
fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | opcode];
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else {
        out.push(126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

/// One client frame: opcode, unmasked payload, bytes used.
fn parse_frame(buf: &[u8]) -> Option<(u8, Vec<u8>, usize)> {
    if buf.len() < 2 {
        return None;
    }
    let op = buf[0] & 0x0f;
    let mut len = usize::from(buf[1] & 0x7f);
    let mut off = 2;
    if len == 126 {
        len = usize::from(u16::from_be_bytes([*buf.get(2)?, *buf.get(3)?]));
        off = 4;
    } else if len == 127 {
        len = u64::from_be_bytes(buf.get(2..10)?.try_into().ok()?) as usize;
        off = 10;
    }
    let masked = buf[1] & 0x80 != 0;
    let start = off + if masked { 4 } else { 0 };
    let total = start + len;
    if buf.len() < total {
        return None;
    }
    let mut payload = buf[start..total].to_vec();
    if masked {
        let mask = &buf[off..off + 4];
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
    }
    Some((op, payload, total))
}

/// `Sec-WebSocket-Accept` for `key` (RFC 6455 §4.2.2): base64 of the SHA-1
/// of the key and the protocol's GUID.
pub fn accept_key(key: &str) -> String {
    base64(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ))
}

/// SHA-1 (FIPS 180-4), for the handshake only.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (word, bytes) in w.iter_mut().zip(block.chunks(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        for t in 16..80 {
            w[t] = (w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (t, wt) in w.iter().enumerate() {
            let (f, k) = match t {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wt);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (hi, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *hi = hi.wrapping_add(v);
        }
    }
    let mut out = [0u8; 20];
    for (dst, v) in out.chunks_mut(4).zip(h) {
        dst.copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(c.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(c.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(T[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}
