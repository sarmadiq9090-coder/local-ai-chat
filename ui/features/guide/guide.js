// guide.js — «دليل ليمون»: Lemon explains itself (owner, 2026-11-29). When a message is about Lemon
// (its features, settings, how to do X in it) or asks for a tool that is off, chat.js appends
// selfNote(text) to that turn's user message — like recall, so the cached prompt prefix stays the
// same: the fitting guide sections (sections.js, UI names from the feature strings) plus a compact
// snapshot of the current settings and installed parts (no paths, folders, prompts or memory facts).
// withSelf(system) adds one fixed line to the system prompt. offToolBar(text) shows a bar above the
// composer when the message asks for a tool that is off, with «شغّله» (enableTool; coding and screen
// control ask first; the tools' own cards still ask on every use).
// Cross-feature deps: settings (saveSettings), models (chatModels, displayName; catalog.js
// loadCatalog; downloads.offerDownload: the drawing model), tools (toolsFor).

import { state, on } from "../../core/state.js";
import { $, el, toast, confirmDialog } from "../../core/dom.js";
import { t, registerStrings, getLanguage } from "../../core/i18n.js";
import { saveSettings } from "../settings/settings.js";
import { chatModels, displayName } from "../models/models.js";
import { loadCatalog } from "../models/catalog.js";
import { offerDownload } from "../models/downloads.js";
import { toolsFor } from "../tools/tools.js";
import sections from "./sections.js";
import { isAboutLemon, rankSections, offTools, snapshot, toolPatch, toolState, TOOLS } from "./match.js";
import { dictionary, resolve, fill } from "./names.js";
import strings from "./strings.js";

registerStrings("guide", strings);

const MAX_SECTIONS = 3;
const FACTS_MS = 30_000;
let factsCache = null; // { at, value }

const getJson = url => fetch(url).then(r => (r.ok ? r.json() : null)).catch(() => null);

/** Installed parts and the current model's abilities (cached 30 s). Every field may be missing. */
export async function lemonFacts(force = false) {
  if (!force && factsCache && Date.now() - factsCache.at < FACTS_MS) return factsCache.value;
  const [cat, voice, image] = await Promise.all([
    loadCatalog(true).catch(() => null), getJson("/api/app/voice/status"), getJson("/api/app/imagegen/status")]);
  const entry = id => cat?.entries?.find(e => e.id === id);
  const model = state.model;
  const value = {
    cat, voice, image,
    model: model ? displayName(model) : null,
    vision: model ? (state.caps?.[model] || []).includes("vision") : null,
    tools: model ? !!toolsFor(model) : null,
    chatModels: chatModels().length,
    stt: voice ? !!voice.model : null,
    tts: voice?.tts ? !!voice.tts.model : null,
    draw: image ? (image.gate?.mode === "off" ? "unsuitable" : image.model ? "yes" : "no") : null,
    search: entry("bge-m3") ? !!entry("bge-m3").installed : null,
    ocr: entry("nuqta-ocr-4b") ? !!entry("nuqta-ocr-4b").installed : null,
  };
  factsCache = { at: Date.now(), value };
  return value;
}

/** The language of the answer: the question's script (Arabic letters → ar), else the UI's. */
const langOf = text => (/[؀-ۿ]/.test(text) ? "ar" : /[a-z]/i.test(text) ? "en" : getLanguage());

/** The per-turn note for `text`, or "" when it is neither about Lemon nor asks for an off tool. */
export async function selfNote(text) {
  const s = state.settings || {};
  const asks = offTools(text, s).length || isAboutLemon(text, sections);
  const facts = asks || /ارسم|رسم|draw|image|picture|صوره/i.test(text) ? await lemonFacts().catch(() => ({})) : {};
  const offs = offTools(text, s, facts);
  if (!isAboutLemon(text, sections) && !offs.length) return "";
  const lang = langOf(text);
  const dict = dictionary(lang);
  const label = (k, vars) => fill(dict[k] ?? k, vars);
  const picked = rankSections(text, sections, MAX_SECTIONS).map(x => x.section);
  for (const o of offs) { // the asked-for tool's section first
    const sec = sections.find(x => x.id === TOOLS.find(tl => tl.id === o.id)?.section);
    if (sec && !picked.includes(sec)) picked.unshift(sec);
  }
  if (!picked.length) picked.push(sections[0]); // a general question about Lemon: where things are
  const names = st => offs.filter(o => o.state === st).map(o => label(TOOLS.find(x => x.id === o.id).label)).join("، ");
  return [
    label("gd_note_head"),
    label("gd_note_guide"),
    ...picked.slice(0, MAX_SECTIONS).map(x => `- ${resolve(x[lang] || x.ar, dict)}`),
    snapshot(s, facts, label),
    names("off") && label("gd_note_off", { tools: names("off") }),
    names("ollama") && label("gd_note_ollama", { tools: names("ollama") }),
    names("missing") && label("gd_note_missing"),
    names("unsuitable") && label("gd_note_unsuitable"),
  ].filter(Boolean).join("\n") + ")";
}

/** The system prompt plus the one fixed line about Lemon (same text every turn: cache-safe). */
export function withSelf(system) {
  const line = t("gd_system_line");
  return String(system ?? "").trim() ? `${system}\n\n${line}` : line;
}

/**
 * Turn tool `id` on (every switch it needs). Coding and screen control ask first. Drawing: when its
 * model is missing, the download is offered instead. Returns true when something was turned on.
 */
export async function enableTool(id) {
  const tool = TOOLS.find(x => x.id === id);
  if (!tool) return false;
  if (id === "draw" && toolState("draw", state.settings || {}) === "on") { await offerDrawModel(); return true; }
  if (tool.confirm) {
    const ok = await confirmDialog(t(`gd_confirm_${id}`), { title: t("gd_confirm_title"), okText: t("gd_confirm_ok") });
    if (!ok) return false;
  }
  try { await saveSettings(toolPatch(id)); } catch { return false; }
  toast(t("gd_turned_on", { tool: t(tool.label) }), "success", 5000);
  if (id === "draw") await offerDrawModel();
  factsCache = null;
  return true;
}

/** Offer the drawing model's download when it is missing (and this PC can draw). */
async function offerDrawModel() {
  const img = (await lemonFacts(true)).image;
  if (img && !img.model && img.entry && img.gate?.mode !== "off") {
    offerDownload({ ...img.entry, size: Math.max(0, (img.size || 0) - (img.partial || 0)) + (img.engine_download || 0) });
  }
}

let bar = null;

/** Show the "this tool is off" bar for `text` (hidden when nothing it asks for is off). */
export async function offToolBar(text) {
  const facts = offTools(text, state.settings || {}).length || /ارسم|رسم|draw/i.test(text) ? await lemonFacts().catch(() => ({})) : {};
  const offs = offTools(text, state.settings || {}, facts);
  bar?.remove();
  bar = null;
  if (!offs.length) return;
  const rows = offs.map(o => {
    const tool = TOOLS.find(x => x.id === o.id);
    const name = t(tool.label);
    const onBtn = o.state === "off" || o.state === "missing"
      ? el("button", { class: "btn small primary", type: "button", onclick: async e => {
          e.currentTarget.disabled = true;
          if (await enableTool(o.id)) row.remove(); else e.currentTarget.disabled = false;
          if (bar && !bar.querySelector(".gd-row")) close();
        } }, t(o.state === "missing" ? "gd_bar_get" : "gd_bar_on"))
      : null;
    const row = el("div", { class: "gd-row" },
      el("span", { class: "gd-text", dir: "auto" }, t(`gd_bar_${o.state}`, { tool: name })), onBtn);
    return row;
  });
  const close = () => { bar?.remove(); bar = null; };
  bar = el("div", { class: "gd-bar gd-off", role: "status" }, el("div", { class: "gd-rows" }, rows),
    el("button", { class: "icon-btn gd-close", type: "button", title: t("gd_bar_close"), "aria-label": t("gd_bar_close"), onclick: close }, "×"));
  $("#box")?.before(bar);
}

export default {
  name: "guide",
  init() {
    // Fresh facts after a download or a model switch.
    for (const ev of ["download-done", "model", "settings"]) on(ev, () => { factsCache = null; });
  },
};
