// models.js — everything about local models (bundled engine or the user's Ollama):
//  * the top-bar model switcher (custom dropdown) + "deep thinking" toggle,
//  * capabilities from GET /api/app/engine/models (cached in state.caps),
//  * the model manager modal: backend switch (bundled engine | Ollama), installed list
//    with delete (the starter model is read-only), the curated catalog (catalog.js) with
//    verified, resumable downloads and licence links, and for Ollama a tag box
//    (hidden in Store mode),
//  * the "download the Lemon engine" card (portable build without an engine folder;
//    also used by the first-run screen): progress, cancel, retry, then the bundled
//    engine becomes the backend. Until then Lemon stays on Ollama.
// Emits "model" when the selection changes, "models" when the list reloads and
// "engine-changed" after the backend switch (the status feature re-checks).
// Embedding-only models are never auto-selected nor offered in the chat picker.
// clearModels() empties/disables the picker while the backend is down (status feature).
// Esc: closes the model dropdown. The installed list is first loaded by the status
// feature once the backend is reachable.
// Cross-feature deps: settings (saveSettings).

import { state, emit, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, iconButton, openModal, confirmDialog, toast, setStatus } from "../../core/dom.js";
import { saveSettings } from "../settings/settings.js";
import { icon } from "../../core/icons.js";
import { t, registerStrings, localizeDigits } from "../../core/i18n.js";
import { loadCatalog, describe, downloadTimeText, hardwareParts } from "./catalog.js";
import strings from "./strings.js";

registerStrings("models", strings);

/** Bytes → "4.7" (GB, one decimal). Pure. */
export const toGB = bytes => (Number(bytes || 0) / 1024 ** 3).toFixed(1);

/** Bytes → "4.7 GB", or "45 MB" below 0.1 GB (so small models don't show "0.0 GB"), in the UI digits. */
export function fmtSize(bytes) {
  const n = Number(bytes || 0);
  if (n >= 0.1 * 1024 ** 3) return localizeDigits(`${toGB(n)} GB`);
  return localizeDigits(`${Math.max(n > 0 ? 1 : 0, Math.round(n / 1024 ** 2))} MB`);
}

const EMBED_NAME = /embed|bge|minilm|nomic|e5-/i; // same heuristic as features/assistants

/** The active local backend: "llama" (bundled) or "ollama". */
export const currentEngine = () => (state.settings?.engine === "ollama" ? "ollama" : "llama");

/**
 * Can `m` (a model entry, or a name) chat? Uses `capabilities` when known
 * (embedding-only = has "embedding" but not "completion"), else the name.
 */
export function isChatModel(m) {
  const name = typeof m === "string" ? m : m?.name || "";
  const caps = (typeof m === "object" && Array.isArray(m?.capabilities) && m.capabilities.length)
    ? m.capabilities : state.caps[name];
  if (Array.isArray(caps) && caps.length) return caps.includes("completion") || !caps.includes("embedding");
  return !EMBED_NAME.test(name);
}

/** Installed models that can chat (what the top-bar picker offers). */
export const chatModels = () => state.models.filter(isChatModel);

/** Does the given model support a thinking switch? */
export const supportsThinking = name => (state.caps[name] || []).includes("thinking");

/**
 * Is `name` installed? A tag-less name also matches its ":latest" tag (Ollama). With the bundled
 * engine models are .gguf files: "bge-m3" also matches the embedding model file "bge-m3-Q8_0.gguf".
 */
export function modelInstalled(name) {
  if (!name) return false;
  if (state.models.some(m => m.name === name || m.name === `${name}:latest`)) return true;
  if (currentEngine() !== "llama") return false;
  const base = String(name).replace(/\.gguf$/i, "").toLowerCase();
  return state.models.some(m => {
    const n = m.name.replace(/\.gguf$/i, "").toLowerCase();
    return n === base || (!isChatModel(m) && n.startsWith(base));
  });
}

/** Capabilities of `name` (from the model list); [] if unknown. Kept async for callers. */
export async function loadCaps(name) {
  return state.caps[name] || [];
}

let menuOpen = false;
let lastModel = null; // selection before clearModels(), restored when the backend comes back

export function initModels() {
  $("#modelBtn").addEventListener("click", e => { e.stopPropagation(); toggleModelMenu(); });
  document.addEventListener("click", e => { if (menuOpen && !e.target.closest("#modelMenu")) closeModelMenu(); });
  $("#think").addEventListener("change", e => {
    $("#thinkLbl").classList.toggle("on", e.target.checked);
    saveSettings({ think: e.target.checked }).catch(() => {});
  });
  $("#openModels").addEventListener("click", () => openModelManager());
  renderModelButton();
  updateThinkToggle();
  on("language", () => { closeModelMenu(); renderModelButton(); updateThinkToggle(); });
}

/**
 * Fetch installed models of the active backend, rebuild the picker and pick the
 * active chat model: the current one, else settings.default_model, else the
 * recommended/largest catalog model, else the first chat-capable one.
 */
export async function loadModels() {
  try {
    const j = await api.listModels();
    state.models = (j?.models || []).map(m => ({ ...m, name: m.id })).sort((a, b) => a.name.localeCompare(b.name));
    for (const m of state.models) if (Array.isArray(m.capabilities) && m.capabilities.length) state.caps[m.name] = m.capabilities;
  } catch (e) {
    state.models = [];
    console.warn("model list failed", e);
  }
  $("#modelBtn").disabled = false;
  const names = chatModels().map(m => m.name);
  const preferred = [state.model, lastModel, state.settings?.default_model].find(n => n && names.includes(n));
  lastModel = null;
  await selectModel(preferred || bestDefault() || null, false);
  if (!state.models.length) setStatus(t("noModels"), "err");
  else if (!names.length) setStatus(t("noChatModels"), "err");
  emit("models");
}

/** Empty and disable the picker (backend down); loadModels() restores the selection. */
export function clearModels() {
  if (state.model) lastModel = state.model;
  closeModelMenu();
  state.models = [];
  state.model = null;
  $("#modelBtn").disabled = true;
  renderModelButton();
  updateThinkToggle();
  emit("model", null);
  emit("models");
}

/** A downloaded model before the starter one (it is the better pick), largest first. */
function bestDefault() {
  const chat = chatModels();
  const rank = m => (m.source === "user" ? 0 : 1);
  return chat.slice().sort((a, b) => rank(a) - rank(b) || (b.size || 0) - (a.size || 0))[0]?.name || null;
}

/** Make `name` the active model; optionally remember it as default_model. */
export async function selectModel(name, remember = true) {
  state.model = name;
  renderModelButton();
  updateThinkToggle();
  emit("model", name);
  // Load it in the background now, so the first answer doesn't wait for the model load.
  if (name && currentEngine() === "llama") api.warmModel(name).catch(() => {});
  if (remember && name && state.settings?.default_model !== name) {
    saveSettings({ default_model: name }).catch(() => {});
  }
}

/** Switch the local backend ("llama" | "ollama") and reload. */
export async function setEngine(engine) {
  if (currentEngine() === engine) return;
  await saveSettings({ engine });
  state.model = null;
  emit("engine-changed");
}

/** Hardware line parts, each in its own <bdi> so the RTL line keeps its order. */
export const hwNodes = hw => hardwareParts(hw).flatMap((p, i) => [i ? " · " : null, el("bdi", {}, p)]).filter(Boolean);

/** Model id → readable name: the catalog name of an installed catalog file ("Gemma 4 E2B"),
 *  else the id without ".gguf" ("Qwen3.5-4B-Q4_K_M.gguf" → "Qwen3.5-4B-Q4_K_M"). */
export const displayName = name => state.models.find(m => m.name === name)?.display_name
  || String(name || "").replace(/\.gguf$/i, "");

function renderModelButton() {
  const none = $("#modelBtn").disabled ? t("modelsUnavailable")
    : state.models.length && !chatModels().length ? t("noChatModel") : t("noModels");
  $("#modelName").textContent = state.model ? displayName(state.model) : none;
}

function updateThinkToggle() {
  const can = !!state.model && supportsThinking(state.model);
  const box = $("#think");
  box.disabled = !can;
  box.checked = can && !!state.settings?.think;
  const lbl = $("#thinkLbl");
  lbl.classList.toggle("disabled", !can);
  lbl.classList.toggle("on", box.checked); // class instead of :has() — more reliable repaint
  lbl.title = can ? t("deepThinking") : t("thinkUnsupported");
}

// ---------- dropdown ----------
function toggleModelMenu() { menuOpen ? closeModelMenu() : openModelMenu(); }

function openModelMenu() {
  const list = $("#modelList");
  const items = chatModels().map(m => el("button", {
    type: "button",
    class: "dd-item" + (m.name === state.model ? " active" : ""),
    role: "menuitemradio",
    "aria-checked": String(m.name === state.model),
    onclick: () => { closeModelMenu(); selectModel(m.name); },
  },
  el("span", { class: "dd-name", dir: "ltr" }, displayName(m.name)),
  el("span", { class: "dd-meta", dir: "ltr" }, fmtSize(m.size)),
  el("span", { class: "dd-check", html: m.name === state.model ? icon("check", 16) : "" })));

  list.replaceChildren(
    ...(items.length ? items : [el("div", { class: "dd-empty" }, state.models.length ? t("noChatModels") : t("noModels"))]),
    el("div", { class: "dd-sep" }),
    el("button", { type: "button", class: "dd-item", onclick: () => { closeModelMenu(); openModelManager(); } },
      el("span", { class: "dd-icon", html: icon("cube", 16) }), el("span", { class: "dd-name" }, t("manageModels"))));
  list.hidden = false;
  menuOpen = true;
  $("#modelBtn").setAttribute("aria-expanded", "true");
}

/** Close the model dropdown. Returns true if it was open (for Esc handling). */
export function closeModelMenu() {
  if (!menuOpen) return false;
  $("#modelList").hidden = true;
  $("#modelBtn").setAttribute("aria-expanded", "false");
  menuOpen = false;
  return true;
}

// ---------- downloads ----------

/** A pull/download error (code from the backend) → localized text. */
export function pullErrorText(e) {
  const key = { disk_full: "dl_disk_full", checksum: "dl_checksum", network: "dl_network", io: "dl_io",
    busy: "dl_busy", store_mode: "dl_store", ollama_unreachable: "dl_ollama" }[e?.code];
  if (key) return t(key);
  const m = String(e?.message || e || "");
  if (/file does not exist|manifest unknown|not found/i.test(m)) return t("pull_notFound");
  return m;
}

/**
 * Download catalog entry `entry` with a progress UI: returns { node, start(), busy() }.
 * `onDone(ok)` runs when it ends (ok = verified and installed). Used by the manager and the first-run screen.
 */
export function catalogDownloader(entry, onDone) {
  const bar = el("div", { class: "progress-bar" });
  const progress = el("div", { class: "progress", hidden: true }, bar);
  const status = el("div", { class: "pull-status muted", dir: "auto" });
  const error = el("div", { class: "pull-error", dir: "auto", hidden: true });
  let ctl = null;
  const cancel = el("button", { class: "btn small", type: "button", hidden: true, onclick: () => ctl?.abort() }, t("cancel"));
  const start = async () => {
    if (ctl) return;
    let ok = false;
    ctl = new AbortController();
    progress.hidden = false;
    cancel.hidden = false;
    error.hidden = true;
    status.textContent = t("downloading");
    try {
      for await (const p of api.pullCatalog(entry.id, ctl.signal)) {
        if (p.status === "verifying") { status.textContent = t("pull_verifying"); bar.style.width = "100%"; continue; }
        if (p.total) {
          const pct = Math.min(100, ((p.completed || 0) / p.total) * 100);
          bar.style.width = pct.toFixed(1) + "%";
          status.textContent = `${t("pull_downloading")} — ⁦${fmtSize(p.completed)} / ${fmtSize(p.total)} (${localizeDigits(pct.toFixed(0))}%)⁩`;
        }
      }
      toast(t("downloadDone", { name: entry.name }), "success");
      status.textContent = "";
      ok = true;
      await loadModels();
    } catch (e) {
      status.textContent = "";
      if (e.name === "AbortError") toast(t("downloadPaused"));
      else {
        const msg = pullErrorText(e);
        error.replaceChildren(el("div", {}, t("downloadFailed", { error: msg })),
          msg !== e.message && el("small", { class: "muted", dir: "ltr" }, e.message));
        error.hidden = false;
      }
    } finally {
      ctl = null;
      progress.hidden = true;
      cancel.hidden = true;
      onDone?.(ok);
    }
  };
  const node = el("div", { class: "dl-box" }, el("div", { class: "dl-line" }, progress, cancel), status, error);
  return { node, start, busy: () => !!ctl, abort: () => ctl?.abort() };
}

// ---------- engine download (portable build) ----------

/**
 * The "download the Lemon engine" card for `info` (status.engine_download: {size, partial}).
 * Returns { node, busy(), abort() }; `onDone()` runs after the engine is installed and active.
 */
export function engineDownloadCard(info, onDone) {
  // The same MB as fmtSize (1024²), rounded to tens: "about 40 MB".
  const mb = localizeDigits(String(Math.max(1, Math.round(info.size / 1024 ** 2 / 10)) * 10));
  const bar = el("div", { class: "progress-bar" });
  const progress = el("div", { class: "progress", hidden: true }, bar);
  const status = el("div", { class: "pull-status muted", dir: "auto" });
  const error = el("div", { class: "pull-error", dir: "auto", hidden: true });
  let ctl = null;
  const btn = el("button", { class: "btn small primary", type: "button", html: icon("download", 14) },
    info.partial > 0 ? t("resumeDownload") : t("download"));
  const cancel = el("button", { class: "btn small", type: "button", hidden: true, onclick: () => ctl?.abort() }, t("cancel"));
  const card = el("div", { class: "suggest-card lvl-best engine-dl" },
    el("div", { class: "suggest-head" }, el("span", { class: "model-name" }, t("eng_dlTitle", { mb })), el("span", { class: "spacer" }), btn),
    el("p", { class: "suggest-desc" }, t("eng_dlExplain")),
    el("div", { class: "dl-box" }, el("div", { class: "dl-line" }, progress, cancel), status, error));
  const setLabel = key => { btn.lastChild.textContent = t(key); };
  btn.addEventListener("click", async () => {
    if (ctl) return;
    ctl = new AbortController();
    btn.disabled = true;
    progress.hidden = cancel.hidden = false;
    error.hidden = true;
    status.textContent = t("downloading");
    let ok = false;
    try {
      for await (const p of api.installEngine(ctl.signal)) {
        if (p.status === "verifying") { status.textContent = t("pull_verifying"); bar.style.width = "100%"; }
        else if (p.status === "extracting") status.textContent = t("eng_extracting");
        else if (p.status === "success") ok = true;
        else if (p.total) {
          const pct = Math.min(100, ((p.completed || 0) / p.total) * 100);
          bar.style.width = pct.toFixed(1) + "%";
          status.textContent = `${t("pull_downloading")} — ⁦${fmtSize(p.completed)} / ${fmtSize(p.total)} (${localizeDigits(pct.toFixed(0))}%)⁩`;
        }
      }
      if (!ok) throw Object.assign(new Error("the download ended early"), { code: "network" });
      status.textContent = "";
      card.replaceChildren(el("p", { class: "suggest-fact ok" }, `✔ ${t("eng_ready")}`));
      toast(t("eng_ready"), "success");
      await engineInstalled();
      onDone?.();
    } catch (e) {
      status.textContent = "";
      if (e.name === "AbortError") { toast(t("downloadPaused")); setLabel("resumeDownload"); }
      else {
        const msg = pullErrorText(e);
        error.replaceChildren(el("div", {}, t("downloadFailed", { error: msg })),
          msg !== e.message && el("small", { class: "muted", dir: "ltr" }, e.message));
        error.hidden = false;
        setLabel(e.code === "network" ? "resumeDownload" : "eng_retry");
      }
    } finally {
      ctl = null;
      btn.disabled = false;
      progress.hidden = cancel.hidden = true;
    }
  });
  return { node: card, busy: () => !!ctl, abort: () => ctl?.abort() };
}

/** After the engine download: the bundled engine is the backend (the server saved it too). */
async function engineInstalled() {
  await saveSettings({ engine: "llama" }).catch(() => {});
  state.model = null;
  emit("engine-changed");
}

// ---------- model manager modal ----------
export function openModelManager() {
  const engine = currentEngine();
  const rows = el("div", { class: "model-rows" });
  const downloads = new Set(); // running downloaders (closing the dialog pauses them)
  // One download at a time: while one runs, the other catalog Download buttons are disabled.
  let catalogBtns = [];
  const syncCatalogBtns = () => {
    const busy = [...downloads].some(d => d.busy());
    for (const b of catalogBtns) b.disabled = busy;
  };

  const renderRows = () => {
    if (!state.models.length) { rows.replaceChildren(el("p", { class: "muted" }, t("noModels"))); return; }
    rows.replaceChildren(...state.models.map(m => {
      const meta = fmtSize(m.size);
      return el("div", { class: "model-row" },
        el("div", { class: "model-info" },
          el("div", { class: "model-name", dir: "ltr" }, displayName(m.name),
            m.source === "starter" && el("span", { class: "model-tag", dir: "auto", title: t("starterHint") }, t("starterTag")),
            !isChatModel(m) && el("span", { class: "model-tag", dir: "auto", title: t("embedModelHint") }, t("embedModelTag"))),
          el("div", { class: "model-meta", dir: "ltr" }, meta,
            m.licence_url && m.licence && el("a", { class: "licence-link", dir: document.documentElement.dir || "auto", href: m.licence_url, target: "_blank", rel: "noopener noreferrer" },
              `${t("licence")}: `, el("bdi", {}, m.licence)))),
        m.source === "starter" ? null : iconButton("trash", t("delete"), () => removeModel(m.name), "icon-btn danger"));
    }));
  };

  const removeModel = async name => {
    const ok = await confirmDialog(t("deleteModelConfirm", { name: displayName(name) }), { title: t("deleteModelTitle"), okText: t("delete"), danger: true });
    if (!ok) return;
    try {
      await api.deleteModel(name);
      toast(t("modelDeleted", { name: displayName(name) }), "success");
      if (state.model === name) state.model = null;
      await loadModels();
      renderRows();
      renderCatalog(true);
    } catch (e) {
      toast(t("modelDeleteFailed", { error: e.message }), "error");
    }
  };

  // backend switch
  const engineSwitch = el("div", { class: "seg", role: "radiogroup", "aria-label": t("engineLabel") },
    ...[["llama", t("engineBundled")], ["ollama", "Ollama"]].map(([value, label]) => el("button", {
      type: "button", class: "seg-btn" + (engine === value ? " on" : ""), role: "radio", "aria-checked": String(engine === value),
      onclick: async () => {
        if (engine === value || [...downloads].some(d => d.busy())) return;
        await setEngine(value);
        m.close(true);
        openModelManager();
      },
    }, label)));

  // catalog (bundled engine)
  const catalogBox = el("div", { class: "catalog" });
  const renderCatalog = async (force = false) => {
    let cat;
    try { cat = await loadCatalog(force); } catch (e) {
      catalogBox.replaceChildren(el("p", { class: "pull-error" }, t("catalogFailed", { error: e.message })));
      return;
    }
    // Recommended first, then the other chat models, then embedding models.
    const rank = e => (e.id === cat.recommended?.id ? 0 : e.kind === "chat" ? 1 : 2);
    catalogBtns = [];
    const cards = cat.entries.slice().sort((x, y) => rank(x) - rank(y)).map(e => catalogCard(e, cat));
    catalogBox.replaceChildren(
      el("div", { class: "hw-summary" }, `${t("hwYour")} `, ...hwNodes(cat.hardware)),
      el("p", { class: "suggest-explain muted" }, t("catalogExplain")),
      ...cards);
    syncCatalogBtns();
  };
  const catalogCard = (e, cat) => {
    const rec = cat.recommended?.id === e.id;
    const dl = catalogDownloader(e, ok => {
      downloads.delete(dl);
      syncCatalogBtns();
      if (ok) { renderRows(); renderCatalog(true); } else if (btn.tagName === "BUTTON") btn.lastChild.textContent = t("resumeDownload");
    });
    const btn = e.installed ? el("span", { class: "suggest-fact ok" }, `✔ ${t("suggestInstalled")}`)
      : el("button", { class: "btn small primary", type: "button", html: icon("download", 14),
        onclick: () => { downloads.add(dl); dl.start(); syncCatalogBtns(); } },
        e.partial > 0 ? t("resumeDownload") : t("download"));
    if (btn.tagName === "BUTTON") catalogBtns.push(btn);
    const fact = (label, value) => el("span", { class: "suggest-fact" }, el("span", { class: "muted" }, `${label}: `), el("bdi", {}, value));
    return el("div", { class: "suggest-card catalog-card" + (rec ? " lvl-best" : "") },
      el("div", { class: "suggest-head" },
        el("span", { class: "model-name", dir: "ltr" }, e.name),
        rec && el("span", { class: "suggest-badge" }, t("recommendedBadge")),
        e.kind === "embed" && el("span", { class: "model-tag" }, t("embedModelTag")),
        el("span", { class: "spacer" }), btn),
      el("p", { class: "suggest-desc" }, describe(e)),
      el("div", { class: "suggest-facts" },
        fact(t("suggestSize"), fmtSize(e.total_size)),
        fact(t("suggestParams"), e.params),
        fact(t("suggestArabic"), t(`arabic_${e.arabic}`)),
        !e.installed && el("span", { class: "suggest-fact muted" }, downloadTimeText(e.total_size - (e.partial || 0))),
        el("a", { class: "suggest-fact licence-link", href: e.licence_url, target: "_blank", rel: "noopener noreferrer" }, `${t("licence")}: `, el("bdi", {}, e.licence))),
      !e.installed && el("p", { class: "muted small-note" }, t("offlineAfterDownload")),
      dl.node);
  };

  // Ollama: pull by tag (not in Store mode)
  const ollamaBox = () => {
    const nameInput = el("input", { class: "input", dir: "ltr", placeholder: t("downloadPlaceholder"), spellcheck: "false" });
    const pullBtn = el("button", { class: "btn primary", type: "button", html: icon("download", 16) }, t("download"));
    const bar = el("div", { class: "progress-bar" });
    const progress = el("div", { class: "progress", hidden: true }, bar);
    const pullStatus = el("div", { class: "pull-status muted", dir: "auto" });
    const pullError = el("div", { class: "pull-error", dir: "auto", hidden: true });
    let ctl = null;
    const cancelPull = el("button", { class: "btn", type: "button", hidden: true, onclick: () => ctl?.abort() }, t("cancel"));
    const busy = { busy: () => !!ctl, abort: () => ctl?.abort() };
    const startPull = async () => {
      const name = nameInput.value.trim();
      if (!name || ctl) return;
      ctl = new AbortController();
      downloads.add(busy);
      pullBtn.disabled = nameInput.disabled = true;
      progress.hidden = cancelPull.hidden = false;
      bar.style.width = "0%";
      pullStatus.textContent = t("downloading");
      pullError.hidden = true;
      try {
        for await (const p of api.pullModel(name, ctl.signal)) {
          let text = pullStatusText(p.status);
          if (p.total) {
            const pct = Math.min(100, ((p.completed || 0) / p.total) * 100);
            bar.style.width = pct.toFixed(1) + "%";
            text += ` — ⁦${fmtSize(p.completed)} / ${fmtSize(p.total)} (${localizeDigits(pct.toFixed(0))}%)⁩`;
          }
          pullStatus.textContent = text;
        }
        toast(t("downloadDone", { name }), "success");
        nameInput.value = "";
        await loadModels();
        renderRows();
      } catch (e) {
        if (e.name === "AbortError") toast(t("downloadCanceled"));
        else {
          const msg = pullErrorText(e);
          pullError.replaceChildren(el("div", {}, t("downloadFailed", { error: msg })),
            msg !== e.message && el("small", { class: "muted", dir: "ltr" }, e.message));
          pullError.hidden = false;
        }
        pullStatus.textContent = "";
      } finally {
        ctl = null;
        downloads.delete(busy);
        pullBtn.disabled = nameInput.disabled = false;
        progress.hidden = cancelPull.hidden = true;
      }
    };
    pullBtn.addEventListener("click", startPull);
    nameInput.addEventListener("keydown", e => { if (e.key === "Enter") { e.preventDefault(); startPull(); } });
    return el("div", { class: "form" }, el("p", { class: "suggest-explain muted" }, t("ollamaPullExplain")),
      el("div", { class: "pull-row" }, nameInput, pullBtn, cancelPull), progress, pullStatus, pullError);
  };

  // Portable build without an engine: offer the download first.
  const engineBox = el("div", { class: "engine-dl-box" });
  api.getEngineStatus().then(st => {
    if (!st?.engine_download) return;
    const card = engineDownloadCard(st.engine_download, () => { downloads.delete(card); m.close(true); openModelManager(); });
    downloads.add(card);
    engineBox.replaceChildren(card.node);
  }).catch(() => {});

  const refreshBtn = iconButton("refresh", t("refresh"), async () => { await loadModels(); renderRows(); });
  const storeMode = !!state.engineStatus?.store_mode;

  const m = openModal({
    title: t("modelsTitle"),
    className: "models",
    body: el("div", { class: "form" },
      engineBox,
      el("div", { class: "section-head" }, el("h3", {}, t("engineLabel")), engineSwitch),
      el("div", { class: "section-head" }, el("h3", {}, t("installedModels")), refreshBtn),
      rows,
      engine === "llama" ? [el("h3", {}, t("downloadModel")), catalogBox]
        : storeMode ? el("p", { class: "muted" }, t("ollamaOwnModels"))
          : [el("h3", {}, t("downloadModel")), ollamaBox()]),
    beforeClose: () => {
      const running = [...downloads].filter(d => d.busy());
      if (!running.length) return true;
      confirmDialog(t("cancelDownloadConfirm"),
        { title: t("cancelDownloadTitle"), okText: t("stopDownload"), cancelText: t("keepDownloading"), danger: true })
        .then(ok => { if (ok) { running.forEach(d => d.abort()); m.close(true); } });
      return false;
    },
  });
  renderRows();
  if (engine === "llama") renderCatalog(true);
  loadModels().then(renderRows);
}

// ---------- Ollama pull status ----------
const PULL_STATUS = [
  [/^pulling manifest$/i, "pull_manifest"],
  [/^(pulling [0-9a-f]{6,}|downloading)/i, "pull_downloading"],
  [/^verifying (sha256 )?digest$/i, "pull_verifying"],
  [/^writing manifest$/i, "pull_writing"],
  [/^removing (any )?unused layers$/i, "pull_cleanup"],
  [/^success$/i, "pull_success"],
];

/** Ollama pull status → localized text; unknown statuses are shown as-is. */
export function pullStatusText(status) {
  const s = String(status || "").trim();
  const hit = PULL_STATUS.find(([re]) => re.test(s));
  return hit ? t(hit[1]) : s;
}

export default { name: "models", init: initModels, onEscape: closeModelMenu };
