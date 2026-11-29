// setup.js — «تجهيز ليمون» (owner, 2026-11-29: "no page suggesting everything needed to work fully",
// "no option to download all of it"): one row per capability (the recommended chat model for this PC,
// image reader, speech to text, Arabic voice, drawing, smart search, accurate OCR) with its status,
// size and a one-line explanation; ticks + «نزّل كل شيء» queue the missing ones in the background
// downloads manager (total size and free space shown); a list of the tools that are off, each with
// «شغّل». setupPanel() is embedded in the first-run dialog; openSetup() is the dialog (model menu,
// Settings → «الذكاء والنماذج», the notice). A small dismissible notice says when something important
// is missing. explainNoVision() is the dialog chat shows when an image can't be read by the model.
// Events: listens to "open-setup", "downloads", "no-vision-file"; reads "download-done" via downloads.
// Cross-feature deps: models (fmtSize, selectModel, chatModels, displayName, currentEngine;
// catalog.loadCatalog; downloads.startDownload), settings (settingsLoaded), guide (enableTool, TOOLS, toolState).

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { t, registerStrings, localizeDigits } from "../../core/i18n.js";
import { settingsLoaded } from "../settings/settings.js";
import { fmtSize, selectModel, chatModels, displayName, currentEngine } from "../models/models.js";
import { loadCatalog } from "../models/catalog.js";
import { startDownload } from "../models/downloads.js";
import { enableTool } from "../guide/guide.js";
import { TOOLS, toolState } from "../guide/match.js";
import { setupRows, selectable, totalBytes, missingImportant } from "./plan.js";
import strings from "./strings.js";

registerStrings("setup", strings);

let jobs = [];
const getJson = url => fetch(url).then(r => (r.ok ? r.json() : null)).catch(() => null);
const size = b => `⁦${fmtSize(b)}⁩`;

/** Everything the rows need, read fresh. */
async function readAll() {
  const [cat, voice, image, dl] = await Promise.all([
    loadCatalog(true).catch(() => null), getJson("/api/app/voice/status"), getJson("/api/app/imagegen/status"),
    api.listDownloads().catch(() => null)]);
  if (dl?.jobs) jobs = dl.jobs;
  const rows = setupRows({ cat, voice, image, caps: state.caps || {}, jobs, engine: currentEngine() });
  return { cat, rows };
}

const STATUS_KEY = { installed: "setup_s_installed", missing: "setup_s_missing", downloading: "setup_s_downloading",
  with_chat: "setup_s_with_chat", unsuitable: "setup_s_unsuitable", na: "setup_s_na", ollama: "setup_s_ollama" };

/** Tool switches that are off (Kiwi tools that Ollama can't run are left out: the note says so). */
const offList = () => TOOLS.filter(x => toolState(x.id, state.settings || {}) === "off");

/** The «تجهيز ليمون» list (rows, ticks, «نزّل كل شيء», the off switches). Returns { node, refresh }. */
export function setupPanel() {
  const node = el("div", { class: "setup-panel" }, el("p", { class: "muted" }, "…"));
  const ticked = new Map(); // row key -> checked (kept across refreshes)
  let busyStart = false;

  async function refresh() {
    const { cat, rows } = await readAll();
    const free = Number(cat?.models_free_bytes) || null;
    const list = el("ul", { class: "setup-rows" });
    const foot = el("div", { class: "setup-foot" });
    const update = () => {
      const chosen = rows.filter(r => selectable(r) && ticked.get(r.key) !== false);
      const total = totalBytes(chosen);
      const short = free != null && total > free;
      const btn = el("button", { class: "btn primary", type: "button", disabled: !chosen.length || short || busyStart },
        chosen.length === rows.filter(selectable).length ? `${t("setup_all")} (${size(total)})` : t("setup_all_n", { size: size(total) }));
      btn.addEventListener("click", async () => {
        busyStart = true;
        btn.disabled = true;
        const ids = [...new Set(chosen.map(r => r.id))];
        let n = 0;
        for (const id of ids) if (await startDownload(id)) n++;
        busyStart = false;
        if (n) toast(t("setup_started", { n: localizeDigits(n) }), "info", 6000);
        refresh();
      });
      foot.replaceChildren(...[ // replaceChildren() would print a null: keep only nodes
        rows.some(selectable) ? btn : el("p", { class: "setup-ok" }, t("setup_nothing")),
        free != null ? el("span", { class: "muted setup-free" }, t("setup_free", { free: size(free) })) : null,
        short ? el("p", { class: "setup-warn", dir: "auto" }, t("setup_no_space", { size: size(total), free: size(free) })) : null].filter(Boolean));
    };
    for (const r of rows) {
      const can = selectable(r);
      const box = can ? el("input", { type: "checkbox", id: `setup-${r.key}` }) : null;
      if (box) {
        box.checked = ticked.get(r.key) !== false;
        box.addEventListener("change", () => { ticked.set(r.key, box.checked); update(); });
      }
      const desc = r.key === "vision" && r.none ? t("setup_d_vision_none")
        : r.key === "draw" && r.status === "unsuitable" && r.reason ? t(`ig_off_${r.reason}`) : t(`setup_d_${r.key}`);
      list.append(el("li", { class: `setup-row s-${r.status}` },
        el("label", { class: "setup-main", for: box ? box.id : null },
          box || el("span", { class: "setup-dot", "aria-hidden": "true" }),
          el("span", { class: "setup-text" },
            el("span", { class: "setup-name" }, t(`setup_r_${r.key}`), r.name ? [" · ", el("bdi", { dir: "ltr" }, r.name)] : null),
            el("span", { class: "setup-desc", dir: "auto" }, desc))),
        el("span", { class: "setup-side" },
          el("span", { class: "setup-status" }, t(STATUS_KEY[r.status])),
          r.bytes ? el("span", { class: "muted setup-size" }, size(r.bytes)) : null)));
    }
    const offs = offList();
    const offBox = el("div", { class: "setup-off" },
      el("h4", {}, t("setup_off_title")),
      offs.length ? el("p", { class: "muted" }, t("setup_off_intro")) : el("p", { class: "muted" }, t("setup_off_none")),
      offs.length ? el("ul", { class: "setup-off-list" }, offs.map(x => el("li", {},
        el("span", {}, t(x.label)),
        el("button", { class: "btn small", type: "button", onclick: async () => { if (await enableTool(x.id)) refresh(); } }, t("setup_turn_on"))))) : null);
    node.replaceChildren(...[
      el("p", { class: "setup-intro", dir: "auto" }, t("setup_intro")),
      currentEngine() === "ollama" ? el("p", { class: "setup-warn", dir: "auto" }, t("setup_ollama_note")) : null,
      list, foot, offBox].filter(Boolean));
    update();
  }

  refresh().catch(e => node.replaceChildren(el("p", { class: "setup-warn" }, String(e?.message || e))));
  // Live: a job started, progressed or ended.
  let last = "";
  let seenOnPage = false;
  const off = on("downloads", list => {
    if (node.isConnected) seenOnPage = true;
    else if (seenOnPage) { off(); return; } // the dialog was closed
    const sig = (list || []).map(j => `${j.id}:${j.state}`).join(",");
    if (sig !== last && node.isConnected) { last = sig; refresh().catch(() => {}); }
  });
  return { node, refresh };
}

let openHandle = null;

/** The «تجهيز ليمون» dialog. */
export function openSetup() {
  if (openHandle) return;
  const panel = setupPanel();
  openHandle = openModal({
    title: t("setup_title"),
    className: "setup-modal",
    body: panel.node,
    actions: [el("button", { class: "btn", type: "button", onclick: () => openHandle?.close() }, t("voice_ok"))],
    onClose: () => { openHandle = null; },
  });
}

// ---------- startup notice ----------

const NOTICE_KEY = "setup.noticeDismissed";

async function showNotice() {
  await settingsLoaded;
  if (!state.settings?.firstrun_done) return; // the first-run dialog shows the full list
  // The image reader is read from the models' capabilities: wait for the first model list.
  await new Promise(resolve => {
    if (state.models.length) { resolve(); return; }
    const off = on("models", () => { off(); resolve(); });
    setTimeout(resolve, 15000);
  });
  const { rows } = await readAll();
  const missing = missingImportant(rows);
  if (!missing.length) return;
  let dismissed = [];
  try { dismissed = JSON.parse(localStorage.getItem(NOTICE_KEY) || "[]"); } catch { /* none */ }
  if (missing.every(r => dismissed.includes(r.key))) return;
  const close = () => {
    try { localStorage.setItem(NOTICE_KEY, JSON.stringify([...new Set([...dismissed, ...missing.map(r => r.key)])])); } catch { /* shown again */ }
    bar.remove();
  };
  const bar = el("div", { class: "gd-bar setup-notice", role: "status" },
    el("div", { class: "gd-rows" }, el("div", { class: "gd-row" },
      el("span", { class: "gd-text", dir: "auto" }, t("setup_notice", { list: missing.map(r => t(`setup_r_${r.key}`)).join("، ") })),
      el("button", { class: "btn small primary", type: "button", onclick: () => { bar.remove(); openSetup(); } }, t("setup_notice_btn")))),
    el("button", { class: "icon-btn gd-close", type: "button", title: t("gd_bar_close"), "aria-label": t("gd_bar_close"), onclick: close }, "×"));
  $("#box")?.before(bar);
}

// ---------- "this model can't read images" ----------

let visOpen = false;

/**
 * Explain why an image can't be read and offer the fix: the current model's image reader (download),
 * an installed model that reads images (switch), the recommended one (download), and «اقرأ النص من
 * الصورة» (`readText()`, the OCR helper) or its download.
 */
export async function explainNoVision({ readText } = {}) {
  if (visOpen) return;
  visOpen = true;
  const model = state.model;
  let cat = null;
  try { cat = await loadCatalog(true); } catch { /* Ollama or offline: switch suggestions only */ }
  const llama = currentEngine() === "llama";
  const byFile = f => cat?.entries?.find(e => e.model?.file?.toLowerCase() === String(f || "").toLowerCase());
  const own = llama && model ? byFile(model) : null;
  const parts = [el("p", { dir: "auto" }, model ? t("vis_explain", { model: displayName(model) }) : t("vis_explain_nomodel"))];
  const actions = [];
  const go = (label, fn, primary) => {
    const b = el("button", { class: `btn${primary ? " primary" : ""}`, type: "button" }, label);
    b.addEventListener("click", async () => { b.disabled = true; m.close(); await fn(); });
    return b;
  };
  const download = async (id, name) => { if (await startDownload(id)) toast(t("dl_started", { name }), "info", 6000); };

  if (own?.mmproj) {
    parts.push(el("p", { class: "muted", dir: "auto" }, t("vis_get_note")));
    actions.push(go(t("vis_get", { size: size(own.mmproj.size) }), () => download(own.id, own.name), true));
  } else {
    const seeing = chatModels().filter(x => x.name !== model && (state.caps?.[x.name] || []).includes("vision")).slice(0, 3);
    if (seeing.length) {
      parts.push(el("p", { class: "muted" }, t("vis_use_note")));
      seeing.forEach((x, i) => actions.push(go(t("vis_use", { model: displayName(x.name) }), () => selectModel(x.name), i === 0)));
    } else if (llama && cat) {
      const rec = cat.entries.find(e => e.id === cat.recommended?.id && e.mmproj) || cat.entries.find(e => e.kind === "chat" && e.mmproj && !e.installed);
      if (rec) {
        parts.push(el("p", { class: "muted" }, t("vis_dl_model_note")));
        actions.push(go(t("vis_dl_model", { model: rec.name, size: size(Math.max(0, rec.total_size - (rec.partial || 0))) }), () => download(rec.id, rec.name), true));
      }
    }
  }
  const ocr = llama ? cat?.entries?.find(e => e.id === "nuqta-ocr-4b") : null;
  if (ocr && readText) {
    parts.push(el("p", { class: "muted", dir: "auto" }, t("vis_ocr_note")));
    actions.push(ocr.installed
      ? go(t("vis_ocr"), readText, !actions.length)
      : go(t("vis_ocr_get", { size: size(Math.max(0, ocr.total_size - (ocr.partial || 0))) }), () => download(ocr.id, ocr.name), false));
  }
  const m = openModal({
    title: t("vis_title"),
    className: "small vis-modal",
    body: el("div", { class: "vis-body" }, parts),
    actions: [el("button", { class: "btn", type: "button", onclick: () => m.close() }, t("cancel")), ...actions],
    onClose: () => { visOpen = false; },
  });
}

export default {
  name: "setup",
  init() {
    on("open-setup", openSetup);
    on("downloads", list => { jobs = list || []; });
    on("no-vision-file", () => explainNoVision());
    // The recommended chat model arrived while the starter (or nothing) is in use: switch to it.
    on("download-done", async j => {
      const cat = await loadCatalog().catch(() => null);
      const rec = cat?.entries?.find(e => e.id === cat?.recommended?.id);
      const onStarter = !state.model || state.models.find(m => m.name === state.model)?.source === "starter";
      if (rec && j?.id === rec.id && currentEngine() === "llama" && onStarter) selectModel(rec.model.file);
    });
  },
  start() { showNotice().catch(() => {}); },
};
