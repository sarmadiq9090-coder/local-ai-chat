// firstrun.js — the first-run welcome dialog (once, until settings.firstrun_done):
// the hardware the engine sees, "the starter model is ready" (a model shipped in
// <exe>\models\starter\, works offline) with the first-answer warm-up note, «تجهيز ليمون»
// (features/setup: every capability this PC can have, ticks, «نزّل كل شيء» in the background
// downloads manager, the tools that are off), a "use my Ollama" link (or back to the built-in
// engine), and the uninstall note with an "export chats" button. The same note and
// button are added to Settings ("settings-open"). A portable copy without the engine
// folder shows the "download the Lemon engine" card instead (Lemon stays on Ollama
// until it is installed). Closing the dialog during a download asks first.
// Cross-feature deps: settings (saveSettings, settingsLoaded), models (selectModel, setEngine,
// currentEngine, hwNodes, engineDownloadCard; catalog.js loadCatalog), setup (setupPanel),
// exporter (conversationToMarkdown).

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { el, openModal, confirmDialog, toast } from "../../core/dom.js";
import { t, registerStrings, localizeDigits, setLanguage, getLanguage } from "../../core/i18n.js";
import { saveSettings, settingsLoaded, promptForLanguage } from "../settings/settings.js";
import { selectModel, setEngine, currentEngine, hwNodes, engineDownloadCard } from "../models/models.js";
import { loadCatalog } from "../models/catalog.js";
import { setupPanel } from "../setup/setup.js";
import { conversationToMarkdown } from "../exporter/exporter.js";
import strings from "./strings.js";

registerStrings("firstrun", strings);

/** All conversations in one Markdown file under Documents\LocalAiChat\ (existing exporter API). */
export async function exportAllConversations() {
  try {
    const metas = (await api.listConversations() || []).filter(c => !c.corrupt);
    const parts = [];
    for (const m of metas) {
      try { parts.push(conversationToMarkdown(await api.getConversation(m.id))); } catch { /* skip unreadable */ }
    }
    if (!parts.length) { toast(t("fr_exportNone")); return; }
    const name = `Lemon-conversations-${new Date().toISOString().slice(0, 10)}.md`;
    const res = await api.exportMarkdown(name, parts.join("\n\n---\n\n"));
    toast(t("fr_exported", { n: localizeDigits(parts.length), path: res?.path ?? "" }), "success", 7000);
  } catch (e) {
    toast(t("fr_exportFailed", { error: e.message }), "error");
  }
}

/** The uninstall note + export button (first run and Settings). */
const dataNote = () => el("div", { class: "fr-data" },
  el("h3", {}, t("fr_dataTitle")),
  el("p", {}, t("fr_uninstall")),
  el("button", { type: "button", class: "btn small", onclick: exportAllConversations }, t("fr_export")));

/** First run, before the welcome: the user picks the UI language (owner, 2026-11-28).
 *  Bilingual on purpose (the language isn't known yet). Closing keeps the current one. */
const LANG_CHOSEN = "ui.langChosen";
function chooseLanguage() {
  try { if (localStorage.getItem(LANG_CHOSEN)) return Promise.resolve(); } catch { /* no storage: ask */ }
  return new Promise(resolve => {
    const pick = code => async () => {
      try {
        await saveSettings({ language: code, system_prompt: promptForLanguage(state.settings?.system_prompt, code) });
      } catch { /* keep going in the picked language even if saving failed */ }
      setLanguage(code, state.settings?.digits);
      try { localStorage.setItem(LANG_CHOSEN, code); } catch { /* asked again next first run */ }
      m.close(true);
    };
    const btn = (code, label) => el("button", {
      type: "button", class: `btn lang-pick${getLanguage() === code ? " primary" : ""}`,
      lang: code, dir: code === "ar" ? "rtl" : "ltr", onclick: pick(code),
    }, label);
    const m = openModal({
      title: "اختر اللغة · Choose your language",
      className: "firstrun lang-choice",
      body: el("div", { class: "lang-picks" }, btn("ar", "العربية"), btn("en", "English")),
      onClose: () => resolve(),
    });
  });
}

async function showFirstRun() {
  // Both at once: the engine status lists the GPUs (about 2 s), the catalog is instant.
  const statusP = api.getEngineStatus().catch(() => null);
  let cat = null;
  try { cat = await loadCatalog(true); } catch (e) { console.warn("catalog failed", e); }
  const engineDl = (await statusP)?.engine_download || null;
  const starter = cat?.starter || null;
  const ollama = currentEngine() === "ollama";

  // A chat model the user already downloaded counts as ready too (not only the shipped starter).
  const haveModel = starter || cat?.entries?.some(e => e.kind === "chat" && e.installed) ||
    (state.models || []).some(m => !(m.capabilities || []).includes("embedding"));
  const ready = haveModel
    ? el("div", { class: "fr-ready" }, el("span", { class: "fr-ok" }, "✔"),
      el("div", {}, el("p", {}, t(starter ? "fr_starterReady" : "fr_modelReady")), el("p", { class: "fr-note" }, t("fr_warmup"))))
    : el("div", { class: "fr-ready none" }, el("div", {}, el("p", {}, t("fr_noStarter")), el("p", { class: "fr-note" }, t("fr_warmup"))));

  // «تجهيز ليمون»: the recommended model and every other part this PC can have.
  const recBox = [el("h3", {}, t("setup_title")), setupPanel().node];

  // No engine folder (portable copy): download it; until then Lemon uses Ollama.
  const edl = engineDl ? engineDownloadCard(engineDl, () => { m.close(true); showFirstRun(); }) : null;
  const engineLink = edl
    ? (ollama ? el("div", { class: "fr-links" }, el("span", { class: "muted" }, t("fr_ollamaActive"))) : null)
    : ollama
    ? el("div", { class: "fr-links" }, el("span", { class: "muted" }, t("fr_ollamaActive")),
      el("button", { type: "button", class: "link-btn", onclick: async () => { await setEngine("llama"); m.close(); } }, t("fr_useBuiltIn")))
    : el("div", { class: "fr-links" },
      el("button", { type: "button", class: "link-btn", onclick: async () => { await setEngine("ollama"); m.close(); } }, t("fr_useOllama")));

  const startBtn = el("button", { type: "button", class: "btn primary", onclick: () => m.close() }, t("fr_start"));
  const m = openModal({
    title: t("fr_title"),
    className: "firstrun",
    body: el("div", { class: "form" },
      el("p", { class: "fr-intro" }, t("fr_intro")),
      cat?.hardware && el("div", { class: "hw-summary" }, `${t("fr_hw")} `, ...hwNodes(cat.hardware)),
      edl?.node,
      ollama || edl ? null : ready,
      ollama || edl ? null : recBox,
      engineLink,
      dataNote()),
    actions: [startBtn],
    beforeClose: () => {
      // The engine download keeps going only while the dialog is open: ask first (BH-7).
      // Model downloads belong to the server and keep going in the downloads manager.
      const running = [edl].filter(d => d?.busy());
      if (!running.length) return true;
      confirmDialog(t("cancelDownloadConfirm"),
        { title: t("cancelDownloadTitle"), okText: t("stopDownload"), cancelText: t("keepDownloading"), danger: true })
        .then(ok => { if (ok) { running.forEach(d => d.abort()); m.close(true); } });
      return false;
    },
    onClose: () => {
      saveSettings({ firstrun_done: true }).catch(() => {});
      if (!state.model && starter && currentEngine() === "llama") selectModel(starter, false);
      // A first chat right away: the composer gets the focus.
      setTimeout(() => document.querySelector("#input")?.focus(), 0);
    },
  });
}

export default {
  name: "firstrun",
  init() {
    on("settings-open", ({ form }) => form.append(dataNote()));
  },
  async start() {
    await settingsLoaded;
    if (!state.settings?.firstrun_done) { await chooseLanguage(); await showFirstRun(); }
  },
};
