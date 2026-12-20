//! CC 2.1.335 (1a5acea5, 3a1cb9bd): blank lines in a settings-only extra CA
//! bundle. `tests/unit/cc-parity-2.1.335-extra-ca-blank-lines.test.ts`
//! over `claudius_core::extra_ca_certs`: the bundle is split into one clean
//! PEM per certificate (`split_pem_certificates`), `TRUSTED CERTIFICATE`
//! and `X509 CERTIFICATE` blocks keep their label, and `resolve_with` hands
//! the dictation socket those certificates. The socket trusting them is in
//! `voice_extra_ca.rs`. (The TS's check that Node's own PEM parse refuses a
//! blank line has no Rust counterpart.)
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::OnceLock;

use claudius_core::extra_ca_certs::{certificate_der, resolve_with, split_pem_certificates};
use claudius_core::paths;

// Two throwaway self-signed P-256 certificates (CN=claudius-test-1/2, no
// keys kept), the TS test's.
const CERT_1: &str = "-----BEGIN CERTIFICATE-----
MIIBjDCCATGgAwIBAgIUIb7PKIh9Dcu9LpHZvfUwvOPnjAQwCgYIKoZIzj0EAwIw
GjEYMBYGA1UEAwwPY2xhdWRpdXMtdGVzdC0xMCAXDTI2MTIwMzAxMzMyMVoYDzIx
MjYxMTA5MDEzMzIxWjAaMRgwFgYDVQQDDA9jbGF1ZGl1cy10ZXN0LTEwWTATBgcq
hkjOPQIBBggqhkjOPQMBBwNCAATaavVw4L59kGepuX8idggdpfTyvpdFuXc5pRFq
N+WV5//N33ZofhVsCVcT9O78YAFS1mO8nVvJwqw5u0a2Gt1xo1MwUTAdBgNVHQ4E
FgQUuJG3F9iR8sKkIy+u00jhkKePo8IwHwYDVR0jBBgwFoAUuJG3F9iR8sKkIy+u
00jhkKePo8IwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEAmpcy
vRFbsysFcr+dGANCvcperfwqOAHAjcJYKOMwb8ICIQDqDJKogqNdTfyN3fSJaFw0
Vq6fxCgSzV+jBFOuyOp0qA==
-----END CERTIFICATE-----
";

const CERT_2: &str = "-----BEGIN CERTIFICATE-----
MIIBjDCCATGgAwIBAgIUSjAN5l3D7j/2Z+bSa/ybgcx0LRQwCgYIKoZIzj0EAwIw
GjEYMBYGA1UEAwwPY2xhdWRpdXMtdGVzdC0yMCAXDTI2MTIwMzAxMzMyMVoYDzIx
MjYxMTA5MDEzMzIxWjAaMRgwFgYDVQQDDA9jbGF1ZGl1cy10ZXN0LTIwWTATBgcq
hkjOPQIBBggqhkjOPQMBBwNCAASBZ8SgrFPA9xoOLeW2gA3+sK3q+BfO79cwxMUS
iktMadqSENI4MiUg7+3UWnAhTDfTlnzpWSMxcZd15zIOPeT8o1MwUTAdBgNVHQ4E
FgQU78vXUNvVVYerI4f5/EWG1P0IuO8wHwYDVR0jBBgwFoAU78vXUNvVVYerI4f5
/EWG1P0IuO8wDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEAleUx
z7Bqfb6Dq0G8rwH5M09TZ25XFSoKlTc8HzqV4Y0CIQC0zvSCy6QV8z5DeismnCLR
2zZU28wlMaVNTd21+dPoFQ==
-----END CERTIFICATE-----
";

/// `withBlankLines(pem)`: a blank and a whitespace-only line inside the
/// base64 body.
fn with_blank_lines(pem: &str) -> String {
    let mut lines: Vec<&str> = pem.split('\n').collect();
    lines.insert(4, "");
    lines.insert(7, "   \t");
    lines.join("\n")
}

/// `pem` with its label swapped (the TS's `.replace(/BEGIN CERTIFICATE/, …)`
/// pair).
fn relabel(pem: &str, label: &str) -> String {
    pem.replacen("BEGIN CERTIFICATE", &format!("BEGIN {label}"), 1)
        .replacen("END CERTIFICATE", &format!("END {label}"), 1)
}

#[test]
fn keeps_trusted_and_x509_certificate_blocks_with_their_own_label() {
    let trusted = relabel(CERT_1, "TRUSTED CERTIFICATE");
    let legacy = relabel(CERT_2, "X509 CERTIFICATE");
    let out = split_pem_certificates(&format!("{trusted}\n{legacy}"));
    assert_eq!(out, [trusted, legacy]);
}

#[test]
fn ignores_non_certificate_blocks_and_a_mismatched_end_label() {
    let key = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
    let mismatched = CERT_1.replacen("END CERTIFICATE", "END TRUSTED CERTIFICATE", 1);
    assert_eq!(
        split_pem_certificates(&format!("{key}{mismatched}")),
        Vec::<String>::new()
    );
}

#[test]
fn drops_blank_lines_inside_each_certificate_and_returns_one_clean_pem_per_cert() {
    let bundle = format!(
        "# corporate roots\n\n{}\n\n\n{}\n",
        with_blank_lines(CERT_1),
        with_blank_lines(CERT_2)
    );
    let certs = split_pem_certificates(&bundle);
    assert_eq!(certs, [CERT_1, CERT_2]);
    // Each cleaned block is a certificate rustls (webpki) parses.
    for (pem, cn) in certs.iter().zip(["claudius-test-1", "claudius-test-2"]) {
        let der = certificate_der(pem).unwrap();
        assert!(der.windows(cn.len()).any(|w| w == cn.as_bytes()), "{cn}");
        rustls::RootCertStore::empty().add(der).unwrap();
    }
}

#[test]
fn normalizes_crlf_line_endings_and_surrounding_whitespace() {
    let crlf = with_blank_lines(CERT_2)
        .split('\n')
        .map(|l| format!("  {l}  "))
        .collect::<Vec<_>>()
        .join("\r\n");
    assert_eq!(split_pem_certificates(&crlf), [CERT_2]);
    // A lone `\r` ends a line too.
    assert_eq!(
        split_pem_certificates(&CERT_1.replace('\n', "\r")),
        [CERT_1]
    );
}

#[test]
fn ignores_text_outside_blocks_unterminated_blocks_and_empty_blocks() {
    let none = Vec::<String>::new();
    assert_eq!(split_pem_certificates("hello"), none);
    assert_eq!(
        split_pem_certificates("-----BEGIN CERTIFICATE-----\nMIIB\n"),
        none
    );
    assert_eq!(
        split_pem_certificates("-----BEGIN CERTIFICATE-----\n\n-----END CERTIFICATE-----\n"),
        none
    );
    // A BEGIN with no END restarts at the next BEGIN.
    assert_eq!(
        split_pem_certificates(&format!("-----BEGIN CERTIFICATE-----\nAAAA\n{CERT_1}")),
        [CERT_1]
    );
}

/// The DER behind a `TRUSTED CERTIFICATE` is the certificate, then
/// OpenSSL's trust settings: only the certificate is kept. `X509
/// CERTIFICATE` is a plain certificate.
#[test]
fn every_certificate_label_reads_as_the_certificate() {
    let plain = certificate_der(CERT_1).unwrap();
    let legacy = certificate_der(&relabel(CERT_1, "X509 CERTIFICATE")).unwrap();
    assert_eq!(legacy, plain);
    // `X509_CERT_AUX { trust: [serverAuth] }`.
    let aux = [
        0x30, 0x0c, 0x30, 0x0a, 0x06, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01,
    ];
    let mut der = plain.as_ref().to_vec();
    der.extend_from_slice(&aux);
    let trusted = pem("TRUSTED CERTIFICATE", &der);
    assert_eq!(certificate_der(&trusted).unwrap(), plain);
    // Not base64: nothing.
    assert_eq!(
        certificate_der("-----BEGIN CERTIFICATE-----\n#!\n-----END CERTIFICATE-----\n"),
        None
    );
}

/// A clean PEM block of `der`, 64 columns.
fn pem(label: &str, der: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for chunk in der.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            b64.push(if i <= chunk.len() {
                ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    let lines: Vec<&str> = b64
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        lines.join("\n")
    )
}

/// A temp `$HOME` for the binary, where `resolve_with` reads the user
/// settings.
fn home() -> &'static PathBuf {
    static HOME: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &HOME
        .get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().canonicalize().unwrap().join("home");
            std::fs::create_dir_all(home.join(".claude")).unwrap();
            assert!(paths::set_home_override(home.clone()));
            (dir, home)
        })
        .1
}

#[test]
fn resolve_with_returns_each_cleaned_certificate() {
    let home = home();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"env":{"NODE_EXTRA_CA_CERTS":"corp.pem"}}"#,
    )
    .unwrap();
    let h = home.to_str().unwrap();
    let corp = home.join("corp.pem");
    std::fs::write(
        &corp,
        format!(
            "{}\r\n{}",
            with_blank_lines(CERT_1),
            with_blank_lines(CERT_2)
        ),
    )
    .unwrap();
    let mut warned = Vec::new();
    let got = resolve_with(None, h, &mut |w| warned.push(w));
    assert_eq!(got, Some(vec![CERT_1.to_owned(), CERT_2.to_owned()]));
    assert!(warned.is_empty(), "{warned:?}");

    // A BEGIN line alone holds no certificate: default trust, and why.
    std::fs::write(&corp, "-----BEGIN CERTIFICATE-----\nMIIB\n").unwrap();
    let got = resolve_with(None, h, &mut |w| warned.push(w));
    assert_eq!(got, None);
    assert_eq!(
        warned,
        [format!(
            "[extra-ca-certs] {} has no PEM certificates \u{2014} ignoring",
            corp.display()
        )]
    );
}
