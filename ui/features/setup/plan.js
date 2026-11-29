// setup/plan.js — what «تجهيز ليمون» shows (pure; tests/ui/setup_plan.test.mjs).
// setupRows() turns the server's answers into one row per capability:
//   { key, id (POST /downloads id, or null), name?, status, bytes, important }
// status: "installed" | "missing" | "downloading" | "with_chat" (comes with the chat model's job)
//       | "unsuitable" (the server says this PC can't run it) | "na" (not in this build) | "ollama".
// Suitability comes only from the server: the catalog's `recommended`, imagegen's `gate`, voice's pick.

const ACTIVE = new Set(["queued", "downloading", "verifying"]);

/**
 * `cat` = GET /engine/catalog, `voice` = GET /voice/status, `image` = GET /imagegen/status,
 * `caps` = { modelFile: [capabilities] }, `jobs` = GET /downloads jobs, `engine` = "llama" | "ollama".
 * Any input may be null (that row is left out).
 */
export function setupRows({ cat, voice, image, caps = {}, jobs = [], engine = "llama" } = {}) {
  const busy = id => jobs.some(j => j.id === id && ACTIVE.has(j.state));
  const entry = id => cat?.entries?.find(e => e.id === id) || null;
  const ollama = engine === "ollama";
  const rows = [];
  const row = (key, r) => rows.push({ key, id: null, bytes: 0, important: false, ...r });
  const left = e => Math.max(0, (e.total_size ?? e.model?.size ?? 0) - (e.partial || 0));
  const status = (installed, id) => (installed ? "installed" : busy(id) ? "downloading" : "missing");

  const rec = entry(cat?.recommended?.id);
  if (rec) {
    if (ollama) row("chat", { name: rec.name, status: "ollama" });
    else row("chat", { id: rec.id, name: rec.name, status: status(rec.installed, rec.id), bytes: rec.installed ? 0 : left(rec), important: true });
    if (!rec.mmproj) row("vision", { status: "unsuitable", none: true });
    else if (ollama) row("vision", { status: "ollama" });
    else if (!rec.installed) row("vision", { status: "with_chat", bytes: 0 });
    else {
      const sees = (caps[rec.model.file] || []).includes("vision");
      row("vision", { id: rec.id, status: status(sees, rec.id), bytes: sees ? 0 : rec.mmproj.size, important: true });
    }
  }

  // Speech to text (flattened in /voice/status) and the Arabic voice (voice.tts).
  if (voice) {
    const id = voice.model_id || voice.recommended || null;
    const ready = !!voice.model && !!voice.engine;
    const canGet = voice.engine || voice.engine_download != null;
    row("stt", id && canGet
      ? { id, status: status(ready, id), bytes: ready ? 0 : (voice.model ? 0 : voice.model_size || 0) + (voice.engine ? 0 : voice.engine_download || 0), important: true }
      : { status: ready ? "installed" : "na" });
    const tts = voice.tts;
    if (tts) {
      const ok = !!tts.model && !!tts.engine;
      const can = tts.engine || tts.engine_download != null;
      row("tts", tts.model_id && can
        ? { id: tts.model_id, status: status(ok, tts.model_id), bytes: ok ? 0 : (tts.model ? 0 : tts.model_size || 0) + (tts.engine ? 0 : tts.engine_download || 0) }
        : { status: ok ? "installed" : "na" });
    }
  }

  if (image) {
    const id = image.entry?.id || null;
    const ok = !!image.model && !!image.engine;
    if (image.gate?.mode === "off") row("draw", { status: "unsuitable", reason: image.gate.reason || null });
    else if (!image.engine && image.engine_download == null) row("draw", { status: ok ? "installed" : "na" });
    else row("draw", { id, status: status(ok, id), bytes: ok ? 0 : (image.model ? 0 : Math.max(0, (image.size || 0) - (image.partial || 0))) + (image.engine ? 0 : image.engine_download || 0) });
  }

  for (const [key, cid] of [["search", "bge-m3"], ["ocr", "nuqta-ocr-4b"]]) {
    const e = entry(cid);
    if (!e) continue;
    if (ollama) row(key, { status: "ollama" });
    else row(key, { id: e.id, status: status(e.installed, e.id), bytes: e.installed ? 0 : left(e) });
  }
  return rows;
}

/** Rows the user can tick (missing, with a download id). */
export const selectable = r => r.status === "missing" && !!r.id;

/** Total bytes of the ticked rows; rows sharing a download id are counted once. Pure. */
export function totalBytes(rows) {
  const seen = new Map();
  for (const r of rows) if (r.id) seen.set(r.id, (seen.get(r.id) || 0) + r.bytes);
  return [...seen.values()].reduce((a, b) => a + b, 0);
}

/** Important rows still missing (the startup notice). Pure. */
export const missingImportant = rows => rows.filter(r => r.important && r.status === "missing");
