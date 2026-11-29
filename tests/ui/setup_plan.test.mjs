// node --test tests/ui — «تجهيز ليمون» rows (ui/features/setup/plan.js) from the server's answers.
import test from "node:test";
import assert from "node:assert/strict";
import { setupRows, selectable, totalBytes, missingImportant } from "../../ui/features/setup/plan.js";

const GB = 1024 ** 3;
const chat = (over = {}) => ({ id: "qwen3.6-35b-a3b", name: "Qwen3.6 35B", kind: "chat", installed: true, partial: 0,
  model: { file: "Qwen3.6.gguf", size: 20 * GB }, mmproj: { file: "mm.gguf", size: GB }, total_size: 21 * GB, ...over });
const cat = (entries, rec = "qwen3.6-35b-a3b") => ({ recommended: { id: rec }, entries });
const helper = (id, installed, size = 2 * GB) => ({ id, name: id, kind: "x", installed, partial: 0, model: { size }, total_size: size });
const voice = { engine: true, engine_download: null, model: true, model_id: "qwen3-asr-1.7b", model_size: GB, recommended: "qwen3-asr-1.7b",
  tts: { engine: true, engine_download: null, model: true, model_id: "mms-tts-ara", model_size: 100 } };
const image = { engine: true, engine_download: null, model: true, entry: { id: "z-image-turbo" }, size: 5 * GB, partial: 0, gate: { mode: "gpu" } };
const byKey = rows => Object.fromEntries(rows.map(r => [r.key, r]));

test("all installed: nothing to tick", () => {
  const rows = setupRows({ cat: cat([chat(), helper("bge-m3", true), helper("nuqta-ocr-4b", true)]), voice, image, caps: { "Qwen3.6.gguf": ["vision"] } });
  assert.deepEqual(rows.map(r => r.key), ["chat", "vision", "stt", "tts", "draw", "search", "ocr"]);
  assert.ok(rows.every(r => r.status === "installed"), JSON.stringify(rows));
  assert.equal(rows.filter(selectable).length, 0);
});

test("smart search missing, vision file missing", () => {
  const r = byKey(setupRows({ cat: cat([chat(), helper("bge-m3", false, 1.2 * GB), helper("nuqta-ocr-4b", true)]), voice, image, caps: { "Qwen3.6.gguf": [] } }));
  assert.equal(r.search.status, "missing");
  assert.equal(r.search.bytes, 1.2 * GB);
  assert.equal(r.vision.status, "missing");
  assert.equal(r.vision.bytes, GB); // only the projector: the model is there
  assert.equal(r.vision.id, "qwen3.6-35b-a3b");
  assert.deepEqual(missingImportant(Object.values(r)).map(x => x.key), ["vision"]);
});

test("chat model missing: the image reader comes with it, counted once", () => {
  const rows = setupRows({ cat: cat([chat({ installed: false, partial: GB })]), caps: {} });
  const r = byKey(rows);
  assert.equal(r.chat.status, "missing");
  assert.equal(r.chat.bytes, 20 * GB);
  assert.equal(r.vision.status, "with_chat");
  assert.equal(totalBytes(rows.filter(selectable)), 20 * GB);
});

test("a running download shows as downloading", () => {
  const r = byKey(setupRows({ cat: cat([helper("bge-m3", false)]), jobs: [{ id: "bge-m3", state: "downloading" }] }));
  assert.equal(r.search.status, "downloading");
});

test("drawing on a weak PC is not suitable; portable build adds the engine size", () => {
  assert.equal(byKey(setupRows({ image: { ...image, model: false, gate: { mode: "off", reason: "weak" } } })).draw.status, "unsuitable");
  const r = byKey(setupRows({ voice: { ...voice, engine: false, engine_download: 50, model: false }, image: { ...image, model: false, partial: GB } }));
  assert.equal(r.stt.bytes, GB + 50);
  assert.equal(r.draw.bytes, 4 * GB);
});

test("Ollama: built-in models are marked, not offered", () => {
  const r = byKey(setupRows({ cat: cat([chat({ installed: false }), helper("bge-m3", false)]), engine: "ollama" }));
  assert.equal(r.chat.status, "ollama");
  assert.equal(r.search.status, "ollama");
  assert.equal(selectable(r.chat), false);
});
