// status.js — local backend status: the top-bar status text, the banner when the
// backend can't be used, and polling (with backoff, 2.5 s → 15 s, for as long as it
// stays down) until it can. Two backends (GET /api/app/engine/status, setting `engine`):
//  * bundled engine ("llama"): usable when its files are next to the exe; if they are
//    missing the banner says so (nothing to start);
//  * the user's Ollama: the "Ollama is not running" banner with its "Start Ollama" button
//    and "Get Ollama" link (fixed URL OLLAMA_DOWNLOAD; opens in the browser via window.rs).
// Loads the installed models once the backend is usable, clears/disables the model
// picker while it is down, and re-checks when the Ollama URL or the backend changes
// ("ollama-url-changed", "engine-changed") or when another feature emits
// "ollama-maybe-down" (e.g. a chat request failed). Keeps the last response in
// state.engineStatus (plus state.status = { ok, engine, version }).
// Cross-feature deps: settings (settingsLoaded), models (loadModels, clearModels, chatModels).

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, setStatus, toast } from "../../core/dom.js";
import { t, registerStrings } from "../../core/i18n.js";
import { settingsLoaded } from "../settings/settings.js";
import { loadModels, clearModels, chatModels } from "../models/models.js";
import strings from "./strings.js";

registerStrings("status", strings);

const POLL_FIRST_MS = 2500;
const POLL_MAX_MS = 15000;
const START_SLOW_MS = 20000; // "Start Ollama": give the button back after this long
const OLLAMA_DOWNLOAD = "https://ollama.com/download";

let connecting = false; // a status request is in flight
let checked = false;    // at least one status request has finished

/** Engine status response → { ok, engine, version } (null = the app's server is unreachable). Pure. */
export function summarize(s) {
  if (!s) return null;
  const engine = s.engine === "ollama" ? "ollama" : "llama";
  const b = s[engine] || {};
  return { ok: !!b.available, engine, version: b.version || null };
}

function showBanner(sum) {
  const down = !!sum && !sum.ok;
  $("#banner").hidden = !down;
  if (!down) return;
  const ollama = sum.engine === "ollama";
  const text = $("#banner [data-i18n='ollamaDownBanner'], #banner [data-i18n='engineMissingBanner']");
  text.dataset.i18n = ollama ? "ollamaDownBanner" : "engineMissingBanner";
  text.textContent = t(text.dataset.i18n);
  $("#startOllama").hidden = !ollama;
  $("#getOllama").hidden = !ollama;
}

const downText = sum => (!sum ? t("backendDown") : sum.engine === "ollama" ? t("ollamaDown") : t("engineMissing"));
const upText = sum => (sum.engine === "ollama"
  ? t("statusConnected") + (sum.version ? ` · Ollama ${sum.version}` : "")
  : t("engineReady"));

const sleep = ms => new Promise(r => setTimeout(r, ms));
let recheck = false; // a check was requested while one was in flight (e.g. the backend changed)

const fetchStatus = () => api.getEngineStatus().catch(() => null);

/** Ask the backend whether the local engine can be used; load models, or show the banner and keep polling. */
export async function checkStatus() {
  if (connecting) { recheck = true; return; }
  setStatus(t("statusConnecting"));
  connecting = true;
  let status;
  do {
    recheck = false;
    status = await fetchStatus();
  } while (recheck);
  connecting = false;
  await applyStatus(status);
}

/** Render `raw` (null = app server unreachable); start polling while the backend is down. */
async function applyStatus(raw) {
  checked = true;
  state.engineStatus = raw;
  const sum = summarize(raw);
  state.status = sum;
  showBanner(sum);
  if (sum?.ok) {
    setStatus(upText(sum), "ok");
    await loadModels(); // also sets the "no chat model" status when needed
    return;
  }
  setStatus(downText(sum), "err");
  clearModels();
  pollUntilUp();
}

let polling = false;

/** Keep checking while the backend is down, backing off from 2.5 s to 15 s. */
async function pollUntilUp() {
  if (polling) return;
  polling = true;
  let delay = POLL_FIRST_MS;
  try {
    for (;;) {
      await sleep(delay);
      delay = Math.min(POLL_MAX_MS, Math.round(delay * 1.5));
      if (state.status?.ok) return; // someone else already saw it come back
      if (connecting) continue;
      const raw = await fetchStatus();
      const sum = summarize(raw);
      if (sum?.ok) {
        polling = false;
        await applyStatus(raw);
        return;
      }
      if (!!sum !== !!state.status || sum?.engine !== state.status?.engine) {
        state.status = sum;
        state.engineStatus = raw;
        showBanner(sum);
        setStatus(downText(sum), "err");
      }
    }
  } finally {
    polling = false;
  }
}

/** Re-render the status line from the last known status (after a language switch). */
function renderStatusText() {
  const s = state.status;
  if (connecting) setStatus(t("statusConnecting"));
  else if (!checked) { /* nothing shown yet */ }
  else if (!s?.ok) setStatus(downText(s), "err");
  else if (!state.models.length) setStatus(t("noModels"), "err");
  else if (!chatModels().length) setStatus(t("noChatModels"), "err");
  else setStatus(upText(s), "ok");
  const btn = $("#startOllama");
  if (btn.disabled) btn.textContent = t("startingOllama");
}

let startRun = 0; // id of the latest "Start Ollama" attempt

async function startOllama() {
  const btn = $("#startOllama");
  const run = ++startRun;
  let gaveUp = false;
  btn.disabled = true;
  btn.textContent = t("startingOllama");
  const restoreBtn = () => { btn.disabled = false; btn.textContent = t("startOllama"); };
  // Don't leave the button stuck on "Starting…" (e.g. an unreachable/remote URL): give it back
  // after 20 s; the request keeps going and the poller picks Ollama up if it does start.
  const slow = setTimeout(() => {
    gaveUp = true;
    if (run === startRun) restoreBtn();
    toast(t("startSlow"), "error", 8000);
  }, START_SLOW_MS);
  try {
    const res = await api.startOllama();
    if (!res?.ok && !gaveUp) toast(t("startFailed"), "error");
  } catch (e) {
    if (!gaveUp) toast(`${t("startFailed")} (${e.message})`, "error");
  } finally {
    clearTimeout(slow);
    if (run === startRun) restoreBtn();
    await checkStatus();
  }
}

export default {
  name: "status",
  init() {
    $("#startOllama").addEventListener("click", startOllama);
    // target=_blank: the native window opens http(s) links in the default browser (window.rs).
    // data-i18n: re-translated by setLanguage() like the rest of the banner.
    $("#startOllama").after(el("a", { id: "getOllama", class: "btn", href: OLLAMA_DOWNLOAD, target: "_blank",
      rel: "noopener noreferrer", "data-i18n": "getOllama" }, t("getOllama")));
    on("ollama-url-changed", checkStatus);
    on("engine-changed", checkStatus);
    // Emitted by other features (chat) on network/502 errors: re-check right away.
    on("ollama-maybe-down", () => { if (!polling) checkStatus(); });
    on("language", renderStatusText);
    on("models", renderStatusText); // e.g. a chat model was just downloaded / deleted
  },
  // Models depend on settings.default_model, so wait for settings first.
  async start() {
    await settingsLoaded;
    await checkStatus();
  },
};
