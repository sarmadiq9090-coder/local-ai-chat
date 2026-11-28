// mode.js — the top-level mode switch «على جهازي | على الإنترنت» at the top of the
// sidebar, remembered in settings (`mode`: "local" | "online"). "Online" shows the
// online panel in place of the chat (body.mode-online); in this build the panel is a
// placeholder for the online tabs (WP6) with the not-affiliated notice. Opening a
// conversation or starting a new chat switches back to "On my device".
// Cross-feature deps: settings (saveSettings, settingsLoaded).

import { state } from "../../core/state.js";
import { $, el } from "../../core/dom.js";
import { t, registerStrings } from "../../core/i18n.js";
import { saveSettings, settingsLoaded } from "../settings/settings.js";
import strings from "./strings.js";

registerStrings("mode", strings);

const MODES = ["local", "online"];
let buttons = [];

/** The current mode: "local" or "online". */
export const currentMode = () => (document.body.classList.contains("mode-online") ? "online" : "local");

function apply(mode) {
  const online = mode === "online";
  document.body.classList.toggle("mode-online", online);
  for (const b of buttons) {
    const on = b.dataset.mode === mode;
    b.setAttribute("aria-checked", String(on));
    b.tabIndex = on ? 0 : -1;
  }
}

/** Switch to `mode` and remember it. */
export function setMode(mode) {
  if (!MODES.includes(mode) || mode === currentMode()) return;
  apply(mode);
  if (state.settings?.mode !== mode) saveSettings({ mode }).catch(() => {});
}

function init() {
  buttons = MODES.map(mode => el("button", {
    type: "button", class: "mode-btn", role: "radio", "aria-checked": "false", dataset: { mode },
    "data-i18n": `mode_${mode}`, onclick: () => setMode(mode),
  }, t(`mode_${mode}`)));
  const group = el("div", { class: "mode-switch", role: "radiogroup", "aria-label": t("mode_label"), "data-i18n-aria-label": "mode_label" }, ...buttons);
  // Arrow keys move between the two options (radio group pattern).
  group.addEventListener("keydown", e => {
    if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
    e.preventDefault();
    const next = currentMode() === "local" ? "online" : "local";
    setMode(next);
    buttons.find(b => b.dataset.mode === next)?.focus();
  });
  $("#side .side-head").after(group);

  const panel = el("section", { id: "onlinePanel", "aria-labelledby": "onlineTitle" },
    el("h2", { id: "onlineTitle", "data-i18n": "mode_onlineTitle" }, t("mode_onlineTitle")),
    el("p", { class: "online-soon", "data-i18n": "mode_onlineSoon" }, t("mode_onlineSoon")),
    el("p", { "data-i18n": "mode_onlineNotice" }, t("mode_onlineNotice")),
    el("button", { type: "button", class: "btn", "data-i18n": "mode_backLocal", onclick: () => setMode("local") }, t("mode_backLocal")));
  $("#main").append(panel);
  apply("local");

  // The user opens a conversation or starts a new chat: back to the local chat.
  for (const sel of ["#convs .conv", "#newChat", "#newChatTop"]) {
    document.addEventListener("click", e => { if (e.target.closest(sel)) setMode("local"); }, true);
  }
}

async function start() {
  await settingsLoaded;
  apply(state.settings?.mode === "online" ? "online" : "local");
}

export default { name: "mode", init, start };
