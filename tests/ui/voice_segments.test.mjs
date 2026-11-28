// node --test tests/ui — the pure helpers of streamed dictation (ui/features/voice/segments.js).
import test from "node:test";
import assert from "node:assert/strict";
import { SEGMENT, Segmenter, joinSegments, insertAt, isNoise } from "../../ui/features/voice/segments.js";

const RATE = 16000;
const BLOCK = 128; // AudioWorklet block
/** Feed `pattern`: [[ms, loud], ...]; returns the pieces in seconds. */
function run(pattern) {
  const s = new Segmenter(RATE);
  const out = [];
  for (const [ms, loud] of pattern) {
    for (let n = Math.round((ms / 1000) * RATE / BLOCK); n > 0; n--) {
      const p = s.push(BLOCK, loud);
      if (p) out.push(p);
    }
  }
  const last = s.finish();
  if (last) out.push(last);
  return out.map(p => [+(p.start / RATE).toFixed(2), +(p.end / RATE).toFixed(2)]);
}

test("cuts at short pauses once a piece is 2 s long", () => {
  const p = run([[2500, true], [400, false], [2000, true], [400, false], [800, true], [1200, false]]);
  assert.equal(p.length, 3);
  // first cut in the middle of the first 300 ms of quiet
  assert.ok(p[0][0] === 0 && p[0][1] > 2.6 && p[0][1] < 2.7, JSON.stringify(p));
  assert.equal(p[1][0], p[0][1], "pieces are contiguous");
  // the last piece ends TAIL_MS after the last speech, not after the 1.2 s of silence
  const speechEnd = 2.5 + 0.4 + 2 + 0.4 + 0.8;
  assert.ok(p[2][1] > speechEnd + 0.2 && p[2][1] <= speechEnd + SEGMENT.TAIL_MS / 1000 + 0.02, JSON.stringify(p));
});

test("no cut before 2 s; pauses inside a short piece are kept", () => {
  const p = run([[800, true], [400, false], [600, true], [1200, false]]);
  assert.equal(p.length, 1);
  assert.equal(p[0][0], 0);
});

test("a tail of silence or a cough is not sent", () => {
  const p = run([[2500, true], [500, false], [100, true], [1500, false]]);
  assert.equal(p.length, 1, JSON.stringify(p));
  assert.deepEqual(run([[3000, false]]), []);
});

test("joins pieces, drops noise and repeated overlap", () => {
  assert.equal(joinSegments(["Please remind me", "to call my brother."]), "Please remind me to call my brother.");
  assert.equal(joinSegments(["call my brother", "my brother tomorrow"]), "call my brother tomorrow");
  assert.equal(joinSegments(["Hello.", "[BLANK_AUDIO]", "(music)", "  ", "World"]), "Hello. World");
  assert.equal(joinSegments(["ذكّرني أن أتصل", "أن أتصل بأخي غدًا"]), "ذكّرني أن أتصل بأخي غدًا");
  assert.equal(joinSegments(["Call me now.", "call me NOW tomorrow"]), "Call me now. tomorrow", "case and punctuation do not matter");
  assert.equal(joinSegments(["very", "very good"]), "very very good", "one repeated word is kept");
  assert.equal(joinSegments([]), "");
  assert.ok(isNoise("[BLANK_AUDIO]") && isNoise("...") && !isNoise("ok"));
});

test("inserts at the caret with spaces", () => {
  assert.deepEqual(insertAt("", 0, 0, "hi"), { value: "hi", caret: 2 });
  assert.deepEqual(insertAt("find", 4, 4, "notes"), { value: "find notes", caret: 10 });
  assert.deepEqual(insertAt("a  b", 2, 2, "x"), { value: "a x b", caret: 3 });
  assert.deepEqual(insertAt("ab", 1, 1, "x"), { value: "a x b", caret: 3 });
  assert.deepEqual(insertAt("old text", 0, 3, "new"), { value: "new text", caret: 3 });
});
