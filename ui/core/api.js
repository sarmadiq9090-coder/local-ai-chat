// api.js — every network call the UI makes, in one place.
// Every endpoint lives under /api/app/... (local engine and Ollama: /api/app/engine/...)
// (see docs/API.md). Errors are thrown as Error(message) where message is the
// backend's {"error": "..."} text when available. Streaming endpoints (chat,
// pull) are exposed as async generators yielding parsed NDJSON objects.

const JSON_HEADERS = { "Content-Type": "application/json" };

async function httpError(res) {
  let message = `HTTP ${res.status}`;
  let code;
  try {
    const j = await res.json();
    if (j && j.error) message = j.error;
    if (j && j.code) code = j.code; // e.g. "ollama_unreachable", "disk_full", "corrupt", "reindex_required"
  } catch { /* body was not JSON */ }
  const err = new Error(message);
  err.status = res.status;
  if (code) err.code = code;
  return err;
}

async function request(method, path, body, signal) {
  const opts = { method, signal };
  if (body !== undefined) { opts.headers = JSON_HEADERS; opts.body = JSON.stringify(body); }
  const res = await fetch(path, opts);
  if (!res.ok) throw await httpError(res);
  const text = await res.text();
  return text ? JSON.parse(text) : null;
}

/** Parse an NDJSON response body into objects, one per line. */
export async function* readNdjson(res) {
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buf = "";
  let done = false;
  try {
    while (!done) {
      const chunk = await reader.read();
      done = chunk.done;
      buf += chunk.value ? decoder.decode(chunk.value, { stream: true }) : decoder.decode();
      let nl;
      while ((nl = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (line) yield JSON.parse(line);
      }
    }
    if (buf.trim()) yield JSON.parse(buf.trim());
  } finally {
    if (!done) { try { await reader.cancel(); } catch { /* already aborted */ } }
  }
}

async function* streamPost(path, body, signal) {
  const res = await fetch(path, { method: "POST", headers: JSON_HEADERS, body: JSON.stringify(body), signal });
  if (!res.ok) throw await httpError(res);
  for await (const obj of readNdjson(res)) {
    if (obj && obj.error) throw Object.assign(new Error(obj.error), obj.code ? { code: obj.code } : {});
    yield obj;
  }
}

const enc = encodeURIComponent;

// ---------- app ----------
export const getStatus = () => request("GET", "/api/app/status");
export const startOllama = () => request("POST", "/api/app/ollama/start");
export const getSystemInfo = () => request("GET", "/api/app/system");
export const getSettings = () => request("GET", "/api/app/settings");
export const saveSettings = settings => request("PUT", "/api/app/settings", settings);
export const listConversations = () => request("GET", "/api/app/conversations");
export const getConversation = id => request("GET", `/api/app/conversations/${enc(id)}`);
export const saveConversation = conv => request("PUT", `/api/app/conversations/${enc(conv.id)}`, conv);
export const deleteConversation = id => request("DELETE", `/api/app/conversations/${enc(id)}`);
export const exportMarkdown = (filename, content) => request("POST", "/api/app/export", { filename, content });

// ---------- local engine: bundled llama-server or the user's Ollama (models, chat, firstrun) ----------
// `engine` ("llama" | "ollama") is optional everywhere: the backend uses the `engine` setting.
export const getEngineStatus = () => request("GET", "/api/app/engine/status");
export const listModels = engine => request("GET", `/api/app/engine/models${engine ? `?engine=${enc(engine)}` : ""}`);
export const getCatalog = () => request("GET", "/api/app/engine/catalog");
export const warmModel = model => request("POST", "/api/app/engine/warmup", { model });
export const deleteModel = model => request("DELETE", "/api/app/engine/delete", { model });
/** «دفتر ليمون»: old passages of a chat matching a question. → {excerpts:[{role,text}], mode}. */
export const recall = (body, signal) => request("POST", "/api/app/recall", body, signal);

/** Stream a chat completion. Yields ChatEvent objects ({type: "loading" | "content" | "reasoning" | "tool_calls" | "done", ...}). */
export const chatStream = (payload, signal) => streamPost("/api/app/engine/chat", payload, signal);

/** Background downloads of catalog models (the server owns them; closing a dialog doesn't stop them). → {jobs: [{id, name, state, done, total, speed, error, code}]} */
export const listDownloads = () => request("GET", "/api/app/downloads");
/** Start (or join) the download of catalog entry `id` (chat, embedding, speech or image model). → {job} */
export const startDownload = id => request("POST", "/api/app/downloads", { id });
export const cancelDownload = id => request("POST", "/api/app/downloads/cancel", { id });

/** Pull an Ollama model by tag. Yields Ollama's {status, digest?, total?, completed?}. */
export const pullModel = (model, signal) => streamPost("/api/app/engine/pull", { engine: "ollama", model }, signal);

/** Download the bundled engine (portable build only). Yields {status: "downloading", completed, total} | {status: "verifying"} | {status: "extracting"} | {status: "success"}. */
export const installEngine = signal => streamPost("/api/app/engine/install", {}, signal);

// ---------- update (features/update) ----------
/** Update check. params: {force:1} skips the 10-min cache, {local:1} skips the network. */
export const getUpdateInfo = (params = {}) => request("GET", `/api/app/update/check?${new URLSearchParams(params)}`);
/** The "updated to ..." notice was shown: the backend forgets it (GET /update/check never does). */
export const ackUpdateNotice = () => request("POST", "/api/app/update/ack", {});
/** Install the available update. Yields {status:"downloading", downloaded, total} | {status:"verifying"} | {status:"restarting"}. */
export const installUpdate = signal => streamPost("/api/app/update/install", {}, signal);

// ---------- crash notice (features/crash) ----------
/** {new: bool, path} — crash.txt changed since the notice was last shown. */
export const getCrashInfo = () => request("GET", "/api/app/crash");
export const markCrashSeen = () => request("POST", "/api/app/crash/seen");
export const openCrashFolder = () => request("POST", "/api/app/crash/open");

// ---------- support (features/support) ----------
/** Third-party licence notices: plain text (THIRD-PARTY-NOTICES.txt embedded in the exe). */
export async function getNotices() {
  const res = await fetch("/api/app/notices");
  if (!res.ok) throw await httpError(res);
  return res.text();
}

// ---------- more from FastKiwi (features/morefrom) ----------
/** The other FastKiwi apps (vendored apps.json compiled into the exe; no internet request). */
export const getMoreFrom = () => request("GET", "/api/app/more-from");

// ---------- online mode (features/online) ----------
/** The sites ({sites: [{id, name, home, embedded}]}); embedded is false without a window. */
export const getOnline = () => request("GET", "/api/app/online");
/** rect = {x, y, w, h, scale} in CSS pixels of this page. */
export const showOnline = (site, rect) => request("POST", "/api/app/online/show", { site, rect });
export const moveOnline = rect => request("POST", "/api/app/online/bounds", rect);
export const hideOnline = () => request("POST", "/api/app/online/hide");
export const clearOnline = () => request("POST", "/api/app/online/clear");
/** Long poll (up to 25 s): the first event with seq > after ({seq, kind, site}). */
export const onlineEvents = (after, signal) => request("GET", `/api/app/online/events?after=${after}`, undefined, signal);
// ---------- Kiwi tools (features/tools) ----------
/** {enabled, engine_ok, instafind: {found, alias, picked}, store_url, reminders_dir}. */
export const getToolsStatus = () => request("GET", "/api/app/tools/status");
/** Chat turn with tools: chatStream's events plus tool_start | tool_result | tool_confirm | tool_trace. */
export const toolsChatStream = (payload, signal) => streamPost("/api/app/tools/chat", payload, signal);
/** Answer a confirmation card (tool_confirm.confirm_id). */
export const confirmTool = (confirmId, ok) => request("POST", "/api/app/tools/confirm", { confirm_id: confirmId, ok });
/** Native Open dialog: a file Lemon may read. → {path | null}. */
export const pickToolFile = (title, label) => request("POST", "/api/app/tools/pick-file", { title, label });
/** Native Open dialog for InstaFind's bahth.exe (saved in settings). → {path | null}. */
export const pickInstaFind = (title, label) => request("POST", "/api/app/tools/pick-instafind", { title, label });
export const openReminders = () => request("POST", "/api/app/tools/open-reminders");
/** «التحكم بالملفات»: allow / remove a folder read without a card. → {allowed_folders}. */
export const allowToolFolder = path => request("POST", "/api/app/tools/folders", { add: path });
export const removeToolFolder = path => request("POST", "/api/app/tools/folders", { remove: path });
/** Undo the PC tools' last change (`id`: only if that entry is still the last). → {ok, undone: {op, path, to, recycle_bin}}; 400 nothing_to_undo | not_last. */
export const undoToolChange = id => request("POST", "/api/app/tools/undo", id ? { id } : {});
/** «⏹ إيقاف»: stop every screen task now (features/screen). */
export const stopScreen = () => request("POST", "/api/app/screen/stop");

// ---------- chat attachments (the composer's «+» menu) ----------
/** Text of a PDF or Word file (`blob` = the file). → {name, text, truncated, warning}. */
export async function extractAttachment(name, blob) {
  const res = await fetch(`/api/app/attach/extract?name=${enc(name)}`, {
    method: "POST", headers: { "Content-Type": "application/octet-stream" }, body: blob,
  });
  if (!res.ok) throw await httpError(res);
  return res.json();
}
/** Stop the bundled engine's model now (it starts again, e.g. with a new vision file, on the next request). */
export const unloadEngine = () => request("POST", "/api/app/engine/unload");
// ---------- writing (features/writing) ----------
/** The user's own prompt templates → {templates: [{id, title, text}]}. */
export const getWritingTemplates = () => request("GET", "/api/app/writing/templates");
/** Save the whole list of the user's templates → the saved list. */
export const saveWritingTemplates = templates => request("PUT", "/api/app/writing/templates", { templates });

// «ذاكرة ليمون» (features/memory)
export const getMemory = () => request("GET", "/api/app/memory");
export const addMemory = text => request("POST", "/api/app/memory", { text });
export const editMemory = (id, text) => request("PUT", `/api/app/memory/${enc(id)}`, { text });
export const deleteMemory = id => request("DELETE", `/api/app/memory/${enc(id)}`);
export const clearMemory = () => request("DELETE", "/api/app/memory");
export const getMemoryPrompt = () => request("GET", "/api/app/memory/prompt");
// «البحث في الإنترنت» (features/memory)
export const getWebSources = () => request("GET", "/api/app/web/sources");
export const continueResearch = (researchId, source) => request("POST", "/api/app/web/research/continue", source ? { research_id: researchId, source } : { research_id: researchId });

// Background tasks «المهام» (features/tasks; src/tasks).
export const listTasks = () => request("GET", "/api/app/tasks");
export const startTask = (goal, model) => request("POST", "/api/app/tasks", { goal, model });
export const getTask = id => request("GET", `/api/app/tasks/${enc(id)}`);
export const taskAction = (id, action) => request("POST", `/api/app/tasks/${enc(id)}/${enc(action)}`);

// «حفظ كملف» under a reply (chat): format "docx" | "pdf" | "md" | "txt"; pdf takes `html`.
export const saveReply = body => request("POST", "/api/app/save-reply", body);
export const revealSavedReply = path => request("POST", "/api/app/save-reply/reveal", { path });
