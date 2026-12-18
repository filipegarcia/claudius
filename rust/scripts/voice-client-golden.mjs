#!/usr/bin/env node
//   node rust/scripts/voice-client-golden.mjs     (node@22)
// U07c3b: replayed by claudius-composer/src/voice/tests.rs. No mic,
// network or browser. Only the AudioWorklet host is simulated.
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { describeVoiceSelfStop, parseVoiceCloseFrame } from "../../lib/shared/voice-stop-notice.ts";

const frames = [
  null, "", "junk", "null", '{"code":1e400,"reason":"offline"}',
  '{"code":"1000","reason":false}',
  ...[
    { code: 1000 },
    { code: 1000, reason: "  time\r\nlimit\u007f " },
    { reason: "\uFEFFsilence\u00a0  timeout " },
    { code: 1011, reason: "\tidle-timeout " },
    { code: 1006, reason: "\u0000\u001f " },
    { code: 1011, reason: "bad\u0000\n stream" },
    { reason: "x".repeat(118) + "\u{1f600}" },
    { reason: "x".repeat(117) + "\u{1f600}ab" },
  ].map((frame) => JSON.stringify(frame)),
].map((data) => {
  const close = parseVoiceCloseFrame(data);
  return { data, ...close, notice: describeVoiceSelfStop({ kind: "close", ...close }) };
});

let Processor;
globalThis.AudioWorkletProcessor = class {
  chunks = [];
  port = { postMessage: (buffer) => this.chunks.push(Buffer.from(buffer).toString("hex")) };
};
globalThis.registerProcessor = (name, ctor) => {
  assert.equal(name, "voice-recorder");
  Processor = ctor;
};
await import("../../public/voice-recorder-worklet.js");

// Repeat a clipped waveform continuously across render quanta. Record
// each call's messages separately, including ones with no complete chunk.
const waveform = [-1.25, -1, -0.75, -0.1, 0, 0.1, 0.5, 0.99, 1, 1.25, 0.25];
function capture(rate, lengths) {
  globalThis.sampleRate = rate;
  const processor = new Processor();
  let i = 0;
  const calls = lengths.map((length) => {
    const channel = Float32Array.from({ length }, () => waveform[i++ % waveform.length]);
    assert.equal(processor.process([length ? [channel] : []]), true);
    return { length, chunks: processor.chunks.splice(0) };
  });
  return { rate, calls };
}

const fixture = {
  gone: describeVoiceSelfStop({ kind: "gone" }),
  frames,
  waveform,
  captures: [
    capture(16000, [799, 0, 1, 1600]),
    capture(44100, [127, 0, ...Array(34).fill(128)]),
    capture(48000, [128, 1, 0, 2270, 1, 128]),
  ],
};
const out = new URL("../app/crates/claudius-composer/tests/fixtures/voice_client_golden.json", import.meta.url);
writeFileSync(out, JSON.stringify(fixture, null, 2) + "\n");
