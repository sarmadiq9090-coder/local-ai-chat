// settings.js — app settings: load/save via /api/app/settings, theme, UI
// language and digit application, and the settings modal (language, digits in the
// Arabic UI, system prompt, temperature, context length, theme, Ollama URL). Emits "settings" after every change and "ollama-url-changed"
// when the Ollama address is edited. Owns the sidebar "settings" button.
// The dialog has tabs (owner, 2026-11-29: "settings are badly ordered"): عام, المحادثة, الذكاء والنماذج,
// الأدوات, الصوت والصور, الخصوصية والإنترنت, متقدم, حول. What other features append on "settings-open" is
// moved into its tab afterwards (placeContributed). Every panel stays in the DOM (hidden), so Save
// still reads every control. The AI tab opens «تجهيز ليمون» ("open-setup", features/setup) and the
// models dialog (the sidebar's #openModels button).
// Other features wait for `settingsLoaded` before using state.settings at startup.
// "settings-open" payload: { form, draft, contribute(fn) } — a feature may append a section to
// `form`, read its initial values from `draft`, and register fn() → partial settings patch that is
// saved with the dialog's Save (and kept as the draft across a live language rebuild); Cancel drops it.
// Writes localStorage "ui.theme" (read by core/boot.js before first paint) whenever the saved theme changes.

import { state, emit } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { t, registerStrings, setLanguage, getLanguage, previousLanguage, browserPrefersArabic, formatNumber } from "../../core/i18n.js";
import strings from "./strings.js";

registerStrings("settings", strings);

/** Built-in system prompts per UI language (must match config.rs DEFAULT_PROMPT_*). */
export const DEFAULT_PROMPTS = {
  ar: "أنت مساعد ذكي ومفيد. أجب دائمًا بنفس لغة المستخدم؛ إذا كتب بالعربية فأجب بعربية فصحى واضحة. ضع أي كود داخل كتل ``` مع اسم اللغة.",
  en: "You are a helpful, smart assistant. Always reply in the user's language; if they write in English, answer in clear, natural English. Put any code inside ``` blocks with the language name.",
};

/** A prompt still equal to a built-in default follows the language; custom ones are kept. Pure. */
export function promptForLanguage(prompt, lang) {
  const isDefault = Object.values(DEFAULT_PROMPTS).includes(String(prompt ?? "").trim());
  return isDefault ? DEFAULT_PROMPTS[lang] ?? DEFAULT_PROMPTS.ar : prompt;
}

const LANGUAGES = [["ar", "العربية"], ["en", "English"]]; // endonyms: readable in either UI language

// Only used when the backend can't be read: the language at startup (core/i18n.js: the last
// one, else Arabic). The backend's own first-run default follows Windows (config.rs).
export const DEFAULT_SETTINGS = {
  ollama_url: "http://127.0.0.1:11434",
  system_prompt: DEFAULT_PROMPTS[getLanguage()] ?? DEFAULT_PROMPTS.ar,
  temperature: 0.7,
  num_ctx: 8192,
  num_ctx_auto: true,      // «تلقائي»: the backend picks num_ctx from the PC's RAM (config.rs auto_num_ctx)
  theme: "dark",
  default_model: null,
  think: false,
  language: getLanguage(),
  digits: "latn", // Arabic UI: "latn" 123 (owner default) or "arab" ١٢٣
  auto_update: true,
  idle_unload_minutes: 10, // local engine: unload after N idle minutes (0 = never)
  engine: "llama",         // local backend: "llama" (built-in) or "ollama"
  mode: "local",           // "local" (on this device) or "online" (features/mode)
  firstrun_done: false,    // the first-run screen was closed (features/firstrun)
  kiwi_tools: true,        // «أدوات كيوي» (features/tools); every change still asks on a card
  instafind_path: "",      // user-picked bahth.exe (features/tools)
  kiwi_pc_tools: true,     // «التحكم بالملفات» (features/tools): looking needs no card, changes do
  kiwi_allowed_folders: [], // folders read without a card (features/tools)
  kiwi_screen_tools: false, // «التحكم بالشاشة (تجريبي)» (features/screen)
  memory_enabled: true,    // «ذاكرة ليمون» (features/memory)
  web_search: false,       // «البحث في الإنترنت» (features/memory)
  web_sources_off: [],     // web sources the user unticked (features/memory)
  voice_model: "auto",     // speech-to-text model: "auto" or a speech catalog id (features/voice)
  voice_auto_send: false,  // voice chat sends the recognised text by itself (features/voice)
  kiwi_code_tools: false,   // «البرمجة» (features/code-run)
  kiwi_code_no_ask: false,  // «تنفيذ بدون سؤال» (features/code-run)
};

const CTX_OPTIONS = [2048, 4096, 8192, 16384, 32768];
const darkQuery = window.matchMedia?.("(prefers-color-scheme: dark)");

/**
 * The themes in picker order (config.rs `Theme`). `base` is the dark/light token set the
 * theme starts from (data-theme); a named theme adds data-palette="<id>" (core/base.css).
 * core/boot.js has the same id → base table for the first paint.
 */
export const THEMES = [
  { id: "system", label: "themeSystem" },
  { id: "dark", base: "dark", label: "themeDark" },
  { id: "light", base: "light", label: "themeLight" },
  { id: "lemon", base: "dark", palette: true, label: "themeLemon" },
  { id: "navy", base: "dark", palette: true, label: "themeNavy" },
  { id: "sage", base: "light", palette: true, label: "themeSage" },
  { id: "contrast", base: "dark", palette: true, label: "themeContrast" },
];

/** Resolve "system" to dark/light and set <html data-theme> (and data-palette for a named theme). */
export function applyTheme(theme) {
  const root = document.documentElement;
  const th = THEMES.find(x => x.id === theme) ?? THEMES[1];
  root.dataset.theme = th.id === "system" ? (darkQuery?.matches ? "dark" : "light") : th.base;
  if (th.palette) root.dataset.palette = th.id;
  else delete root.dataset.palette;
}

const THEME_KEY = "ui.theme"; // read by core/boot.js before first paint
/** Persist the saved (not previewed) theme for the next startup. */
function rememberTheme(theme) {
  try { localStorage.setItem(THEME_KEY, theme || "dark"); } catch { /* storage unavailable */ }
}

darkQuery?.addEventListener?.("change", () => {
  if (state.settings?.theme === "system") applyTheme("system");
});

let markLoaded;
/** Resolves once the first loadSettings() has finished (startup ordering). */
export const settingsLoaded = new Promise(resolve => { markLoaded = resolve; });

// True once settings were read from the backend. Until then state.settings holds
// defaults, and saving them would overwrite the real file: saveSettings() retries the load first.
let loadedFromServer = false;
// True while the settings dialog is open: it owns the live theme/language preview, so saves made
// meanwhile (e.g. the auto-update toggle) must not re-apply the saved theme/language over it.
let previewing = false;

async function fetchSettings() {
  const s = (await api.getSettings()) || {};
  loadedFromServer = true;
  return s;
}

/** Fetch settings from the backend (defaults on failure) and apply the theme. */
export async function loadSettings() {
  let s = {};
  try { s = await fetchSettings(); } catch (e) { loadedFromServer = false; console.warn("settings load failed", e); }
  const { language_unsaved: languageUnsaved, ...saved } = s;
  state.settings = { ...DEFAULT_SETTINGS, ...saved };
  // No language saved yet, so the backend proposes the Windows display language. Someone
  // who already used the app (an earlier run stored its language) keeps that language:
  // only a real first run follows Windows. Arabic-first: a WebView that prefers Arabic keeps
  // Arabic even when Windows' display language isn't. Saving makes it the user's saved choice.
  const before = languageUnsaved ? previousLanguage() || (browserPrefersArabic() ? "ar" : null) : null;
  if (before && before !== state.settings.language) {
    try {
      await saveSettings({ language: before, system_prompt: promptForLanguage(state.settings.system_prompt, before) });
    } catch { /* toast shown by saveSettings; the backend's language stays for this run */ }
  }
  applyTheme(state.settings.theme);
  if (loadedFromServer) rememberTheme(state.settings.theme);
  setLanguage(state.settings.language, state.settings.digits);
  emit("settings");
  markLoaded();
  return state.settings;
}

/** Merge `patch` into settings and persist. Returns the saved settings. */
let saveChain = Promise.resolve();

export async function saveSettings(patch) {
  if (!loadedFromServer) {
    // Startup load failed: never PUT defaults over the real file. Retry the load first.
    try {
      state.settings = { ...DEFAULT_SETTINGS, ...(await fetchSettings()) };
    } catch (e) {
      toast(t("settingsLoadFailed", { error: e.message }), "error");
      throw e;
    }
  }
  state.settings = { ...state.settings, ...patch };
  // Serialize saves so a slower earlier response can't overwrite a newer one.
  const snapshot = { ...state.settings };
  const request = saveChain.then(() => api.saveSettings(snapshot));
  saveChain = request.catch(() => {});
  try {
    const saved = await request;
    if (saved && typeof saved === "object") state.settings = { ...DEFAULT_SETTINGS, ...saved };
    rememberTheme(state.settings.theme);
  } catch (e) {
    const error = e.code === "invalid_ollama_url" ? t("invalidOllamaUrl") : e.message;
    toast(t("settingsSaveFailed", { error }), "error");
    throw e;
  } finally {
    if (!previewing) {
      applyTheme(state.settings.theme);
      setLanguage(state.settings.language, state.settings.digits);
    }
    emit("settings");
  }
  return state.settings;
}

let fieldSeq = 0;
/** Labelled form row; the label is tied to `control` (or its first form control) via for/id. */
const field = (label, control, hintKey) => {
  const target = control.matches("input, select, textarea") ? control : control.querySelector("input, select, textarea");
  if (target && !target.id) target.id = `set-field-${++fieldSeq}`;
  const hint = hintKey ? el("p", { class: "set-hint", id: `${target?.id}-hint`, dir: "auto" }, t(hintKey)) : null;
  if (hint && target) target.setAttribute("aria-describedby", hint.id);
  return el("div", { class: "field" }, el("label", { class: "field-label", for: target?.id }, label), control, hint);
};

/** The tabs in order (strings set_tab_<key>). */
const TABS = ["general", "chat", "ai", "tools", "media", "privacy", "advanced", "about"];
let activeTab = "general"; // kept while the app runs (also across a live language rebuild)

/** One tab's panel; every panel stays in the DOM (hidden) so Save reads all of them. */
function section(key, children) {
  return el("section", { class: "set-section", "data-sec": key, role: "tabpanel", id: `set-panel-${key}`, "aria-labelledby": `set-tab-${key}` },
    el("div", { class: "set-body" }, children));
}

/** Tab of a block another feature appended on "settings-open" (by its switches/classes). */
function sectionFor(node) {
  if (node.querySelector?.("#kt-enabled, #sc-enabled, #cr-enabled")) return "tools";
  if (node.querySelector?.("#mem-enabled")) return "chat";
  if (node.querySelector?.("#web-enabled")) return "privacy";
  if (node.classList?.contains("voice-settings")) return "media";
  if (node.classList?.contains("upd-section") || node.classList?.contains("fr-data")) return "privacy";
  return "about"; // About, support, more from FastKiwi, anything new
}

/** Move what other features appended to `form` into its tab; tabs left empty get no tab button. */
function placeContributed(form) {
  const sections = new Map([...form.querySelectorAll(":scope > .set-section")].map(sec => [sec.dataset.sec, sec]));
  for (const node of [...form.children]) {
    if (node.classList.contains("set-section") || node.classList.contains("set-tabs")) continue;
    const body = sections.get(sectionFor(node))?.querySelector(".set-body");
    // A tab's own closing card (setup, drawing) stays last.
    const last = body?.querySelector(":scope > .set-tail");
    if (node.querySelector?.("#web-enabled")) body?.prepend(node); // web search leads «الخصوصية والإنترنت»
    else if (last) last.before(node);
    else body?.append(node);
  }
  return [...sections.values()].filter(sec => sec.querySelector(".set-body").children.length);
}

/** The tab row over `panels`; arrow keys move between tabs (RTL aware), Home/End jump. */
function tabBar(panels) {
  if (!panels.some(p => p.dataset.sec === activeTab)) activeTab = panels[0]?.dataset.sec || "general";
  const buttons = panels.map(p => el("button", {
    type: "button", role: "tab", class: "set-tab", id: `set-tab-${p.dataset.sec}`, "aria-controls": p.id,
    onclick: () => select(p.dataset.sec, true),
  }, t(`set_tab_${p.dataset.sec}`)));
  const bar = el("div", { class: "set-tabs", role: "tablist", "aria-label": t("set_tabs_label") }, buttons);
  function select(key, focus) {
    activeTab = key;
    for (const [i, p] of panels.entries()) {
      const on = p.dataset.sec === key;
      p.hidden = !on;
      buttons[i].setAttribute("aria-selected", String(on));
      buttons[i].tabIndex = on ? 0 : -1;
      if (on && focus) { buttons[i].focus(); buttons[i].scrollIntoView?.({ block: "nearest", inline: "nearest" }); }
    }
  }
  bar.addEventListener("keydown", e => {
    const i = buttons.indexOf(document.activeElement);
    if (i < 0) return;
    const rtl = document.documentElement.dir === "rtl";
    const step = { ArrowRight: rtl ? -1 : 1, ArrowLeft: rtl ? 1 : -1 }[e.key];
    let next = null;
    if (step) next = (i + step + buttons.length) % buttons.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = buttons.length - 1;
    if (next == null) return;
    e.preventDefault();
    select(panels[next].dataset.sec, true);
  });
  select(activeTab, false);
  return bar;
}

/** A small card with a title, a plain hint and optional buttons (the AI and media tabs). */
const card = (title, hint, ...buttons) => el("div", { class: "field set-card" },
  el("span", { class: "field-label" }, title),
  el("p", { class: "set-hint", dir: "auto" }, hint),
  buttons.length ? el("div", { class: "kt-actions" }, buttons) : null);
const openSetupBtn = () => el("button", { class: "btn small primary", type: "button", onclick: () => emit("open-setup") }, t("setup_open"));

/** Theme picker: one radio per theme with a small preview drawn in that theme's own tokens. */
function themePicker(current, onPick) {
  const name = `set-theme-${++fieldSeq}`;
  const part = (base, palette) => el("span", { class: "sw-part", "data-theme": base, "data-palette": palette || null },
    el("span", { class: "sw-side" }),
    el("span", { class: "sw-main" }, el("span", { class: "sw-line" }), el("span", { class: "sw-bubble" }), el("span", { class: "sw-accent" })));
  const swatch = th => el("span", { class: "sw", "aria-hidden": "true" },
    th.id === "system" ? [part("light"), part("dark")] : part(th.base, th.palette ? th.id : null));
  const group = el("div", { class: "theme-grid", role: "radiogroup" },
    THEMES.map(th => {
      const radio = el("input", { type: "radio", name, value: th.id, class: "theme-radio" });
      radio.checked = th.id === current;
      radio.addEventListener("change", () => { if (radio.checked) onPick(th.id); });
      return el("label", { class: "theme-opt" }, radio, swatch(th), el("span", { class: "theme-name" }, t(th.label)));
    }));
  if (!group.querySelector(":checked")) group.querySelector(`[value="dark"]`).checked = true;
  return { el: group, value: () => group.querySelector(":checked")?.value || "dark" };
}

/**
 * Open the settings dialog. `draft` (unsaved field values) is used when the
 * dialog rebuilds itself after a live language switch.
 */
export function openSettings(draft) {
  previewing = true;
  const s = { ...(state.settings || DEFAULT_SETTINGS), ...(draft || {}) };

  const prompt = el("textarea", { rows: 6, dir: "auto", class: "input" });
  prompt.value = s.system_prompt || "";

  const oneDecimal = x => formatNumber(Number(x), { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  const tempOut = el("output", { class: "range-val", dir: "ltr" }, oneDecimal(s.temperature));
  const temp = el("input", { type: "range", min: "0", max: "2", step: "0.1", class: "range" });
  temp.value = String(s.temperature);
  temp.addEventListener("input", () => { tempOut.textContent = oneDecimal(temp.value); });

  // «تلقائي» shows the value the backend picked for this PC (GET num_ctx_auto_value); a manual
  // value outside the list gets its own option so saving never changes it.
  const autoValue = Number(s.num_ctx_auto_value) || 0;
  const manual = Number(s.num_ctx) || 8192;
  const ctxValues = CTX_OPTIONS.includes(manual) ? CTX_OPTIONS : [...CTX_OPTIONS, manual].sort((a, b) => a - b);
  const ctx = el("select", { class: "input" },
    el("option", { value: "auto" }, autoValue ? t("ctxAuto", { n: formatNumber(autoValue) }) : t("ctxAutoPlain")),
    ctxValues.map(n => el("option", { value: String(n), dir: "ltr" }, formatNumber(n))));
  ctx.value = s.num_ctx_auto !== false ? "auto" : String(manual);
  const ctxPatch = () => ctx.value === "auto"
    ? { num_ctx_auto: true, num_ctx: manual }
    : { num_ctx_auto: false, num_ctx: Number(ctx.value) };

  const theme = themePicker(s.theme || "dark", applyTheme); // live preview

  const url = el("input", { type: "url", class: "input", dir: "ltr", spellcheck: false });
  url.value = s.ollama_url || DEFAULT_SETTINGS.ollama_url;

  const language = el("select", { class: "input" },
    LANGUAGES.map(([code, name]) => el("option", { value: code, lang: code, dir: code === "ar" ? "rtl" : "ltr" }, name)));
  language.value = getLanguage();
  // Digits only matter in the Arabic UI; the English dialog keeps the saved value.
  const digits = el("select", { class: "input" },
    el("option", { value: "latn" }, t("digitsWestern")),
    el("option", { value: "arab" }, t("digitsArabic")));
  digits.value = s.digits === "arab" ? "arab" : "latn";
  // Sections added by other features (see "settings-open"): each returns a partial patch.
  const contributors = [];
  const contributed = () => Object.assign({}, ...contributors.map(fn => { try { return fn() || {}; } catch { return {}; } }));

  // Live switch: apply the language, then rebuild the dialog in it, keeping unsaved edits.
  language.addEventListener("change", () => {
    const next = language.value;
    const values = {
      ...(draft || {}),
      ...contributed(),
      system_prompt: promptForLanguage(prompt.value, next),
      temperature: Number(temp.value),
      ...ctxPatch(),
      theme: theme.value(),
      ollama_url: url.value,
      digits: digits.value,
    };
    rebuilding = true;
    m.close(true);
    setLanguage(next);
    openSettings(values);
  });

  let saved = false;
  let rebuilding = false;
  const saveBtn = el("button", { class: "btn primary", type: "button" }, t("save"));
  const cancelBtn = el("button", { class: "btn", type: "button", onclick: () => m.close() }, t("cancel"));

  saveBtn.addEventListener("click", async () => {
    const oldUrl = state.settings?.ollama_url;
    saveBtn.disabled = true;
    try {
      await saveSettings({
        ...contributed(),
        system_prompt: prompt.value,
        temperature: Number(temp.value),
        ...ctxPatch(),
        theme: theme.value(),
        language: language.value,
        digits: digits.value,
        ollama_url: url.value.trim() || DEFAULT_SETTINGS.ollama_url,
      });
      saved = true;
      previewing = false;
      applyTheme(state.settings.theme);
      setLanguage(state.settings.language, state.settings.digits);
      toast(t("saved"), "success");
      m.close(true);
      if (state.settings.ollama_url !== oldUrl) emit("ollama-url-changed");
    } catch {
      saveBtn.disabled = false;
    }
  });

  const m = openModal({
    title: t("settingsTitle"),
    className: "settings",
    body: el("div", { class: "form set-form" },
      section("general", [
        field(t("language"), language, "languageHint"),
        getLanguage() === "ar" ? field(t("digits"), digits, "digitsHint") : null,
        el("div", { class: "field" },
          el("span", { class: "field-label", id: "set-theme-label" }, t("themeColors")),
          theme.el,
          el("p", { class: "set-hint", dir: "auto" }, t("themeHint"))),
      ]),
      section("chat", [
        field(t("systemPrompt"), prompt, "systemPromptHint"),
        field(t("temperature"), el("div", { class: "range-row" }, temp, tempOut), "temperatureHint"),
      ]),
      section("ai", [
        card(t("set_model_title"),
          `${state.model ? t("set_model_current", { model: state.model }) : t("set_model_none")} ${t("set_model_hint")}`,
          el("button", { class: "btn small", type: "button", onclick: () => $("#openModels")?.click() }, t("set_model_manage"))),
        card(t("setup_title"), t("setup_set_hint"), openSetupBtn()),
        card(t("set_tasks_title"), t("set_tasks_hint")),
      ]),
      section("tools", [el("p", { class: "set-hint set-intro", dir: "auto" }, t("set_tools_intro"))]),
      section("media", [el("div", { class: "set-tail" }, card(t("set_draw_title"), t("set_draw_hint"), openSetupBtn()))]),
      section("privacy", []),
      section("advanced", [
        el("p", { class: "set-hint set-intro", dir: "auto" }, t("set_sec_advanced_hint")),
        field(t("contextLength"), ctx, "contextLengthHint"),
        field(t("ollamaUrl"), url, "ollamaUrlHint"),
      ]),
      section("about", [])),
    actions: [cancelBtn, saveBtn],
    onClose: () => { // undo live previews
      if (rebuilding) return; // reopened right away in the new language
      previewing = false;
      if (saved) return;
      applyTheme(state.settings?.theme);
      setLanguage(state.settings?.language);
    },
  });
  // Other features may append a section to the form (e.g. update) and add to the draft.
  const form = m.body.firstChild;
  form.querySelector(".theme-grid").setAttribute("aria-labelledby", "set-theme-label");
  emit("settings-open", { form, draft: s, contribute: fn => contributors.push(fn) });
  const panels = placeContributed(form);
  for (const sec of form.querySelectorAll(":scope > .set-section")) if (!panels.includes(sec)) sec.remove();
  form.prepend(tabBar(panels));
}

export default {
  name: "settings",
  init() { $("#openSettings").addEventListener("click", () => openSettings()); },
  start: loadSettings,
};
