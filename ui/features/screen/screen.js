// screen.js — «التحكم بالشاشة (تجريبي)» (setting `kiwi_screen_tools`, inside the Kiwi tools section;
// backend src/tools/screen). This feature: the settings switch, the card bodies (the task grant
// «اسمح لليمون بالتحكم بالشاشة لهذه المهمة» and risky key combos), the screen steps in a reply's
// tools list, and the stop banner at the top of Lemon's window while a screen task runs
// (POST /api/app/screen/stop). The native topmost «⏹ إيقاف» window and Ctrl+Alt+S are in the backend.
// Exports for tools.js: isScreenTool(name), screenCard(ev), screenStepEl(s).
// Cross-feature deps: settings ("settings-open"), tools ("screen-active" event, .kt-section).

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { el, toast } from "../../core/dom.js";
import { t, registerStrings, formatNumber } from "../../core/i18n.js";
import strings from "./strings.js";

registerStrings("screen", strings);

const SCREEN_TOOLS = /^(screenshot|click|move_mouse|scroll|type_text|press_keys)$/;

/** A screen tool, or one of the screen cards (screen_control). */
export const isScreenTool = name => SCREEN_TOOLS.test(name) || name === "screen_control";

/** The card for `ev` (tool_confirm): { title, body, yes } or null when it is not a screen card. */
export function screenCard(ev) {
  if (ev.name === "screen_control") {
    return {
      title: t("sc_card_title"),
      yes: t("sc_allow"),
      body: el("div", { class: "kt-card" },
        el("p", { dir: "auto" }, el("strong", {}, t("sc_card_text"))),
        el("p", { class: "kt-note", dir: "auto" }, t("sc_card_note", { count: formatNumber(ev.max_actions || 60), minutes: formatNumber(ev.minutes || 10) })),
        el("p", { class: "kt-note", dir: "auto" }, t("sc_card_stop"))),
    };
  }
  if (ev.name === "press_keys") {
    return {
      title: t("sc_keys_title"),
      yes: t("sc_keys_allow"),
      body: el("div", { class: "kt-card" },
        el("p", { dir: "auto" }, t("sc_keys_text")),
        el("code", { class: "kt-path", dir: "ltr" }, String(ev.keys || "")),
        el("p", { class: "kt-note", dir: "auto" }, t("sc_keys_note"))),
    };
  }
  return null;
}

/** One screen step of a reply's tools list (`s` as kept by tools.js). */
export function screenStepEl(s, name) {
  if (!s.ok) {
    const key = { needs_vision: "sc_err_needs_vision", lemon_window: "sc_err_lemon_window", sensitive: "sc_err_sensitive",
      user_takeover: "sc_err_user_takeover", stopped: "sc_err_stopped", busy: "sc_err_busy" }[s.code];
    if (!key) return null; // tools.js shows the generic text
    return el("li", { class: "kt-bad", dir: "auto" }, t(key, { name }));
  }
  const text = s.name === "screenshot" ? t("sc_done_screenshot", { width: String(s.width || 0), height: String(s.height || 0) })
    : s.op === "type" ? t("sc_done_type", { count: formatNumber(s.chars || 0) })
    : s.op === "keys" ? t("sc_done_keys", { keys: "" })
    : t(`sc_done_${s.op === "move" ? "move" : s.op === "scroll" ? "scroll" : "click"}`);
  return el("li", { dir: "auto" }, text, s.op === "keys" ? el("code", { dir: "ltr" }, String(s.keys || "")) : null);
}

// ---------- the stop banner in Lemon's window ----------

let banner;

async function stopNow(btn) {
  btn.disabled = true;
  try { await api.stopScreen(); toast(t("sc_stopped")); } catch (e) { toast(e.message, "error"); }
  btn.disabled = false;
}

function showBanner(on) {
  if (!banner) {
    const btn = el("button", { class: "btn sc-stop", type: "button", onclick: () => stopNow(btn) }, t("sc_stop"));
    banner = el("div", { class: "sc-banner", role: "status", hidden: true },
      el("span", { class: "sc-dot", "aria-hidden": "true" }),
      el("span", { dir: "auto" }, t("sc_banner")),
      btn,
      el("span", { class: "sc-hint", dir: "auto" }, t("sc_stop_hint")));
    document.body.append(banner);
  }
  banner.hidden = !on;
}

// ---------- settings: the switch under «أدوات كيوي» ----------

function renderSetting({ form, draft, contribute } = {}) {
  if (!form) return;
  const s = draft ?? state.settings ?? {};
  const box = el("input", { type: "checkbox", id: "sc-enabled" });
  box.checked = !!s.kiwi_screen_tools;
  contribute?.(() => ({ kiwi_screen_tools: box.checked }));
  const parts = [
    el("label", { class: "kt-toggle kt-sub", for: "sc-enabled" }, box, el("span", {}, t("sc_toggle"))),
    el("p", { class: "kt-about kt-sub" }, t("sc_about")),
  ];
  const section = form.querySelector(".kt-section");
  const status = section?.querySelector(".kt-status");
  if (status) status.before(...parts);
  else if (section) section.append(...parts);
  else form.append(el("div", { class: "field kt-section" }, ...parts));
}

export default {
  name: "screen",
  init() {
    on("settings-open", renderSetting);
    on("screen-active", active => showBanner(!!active));
  },
};
