// tools.js — Kiwi tools (experimental; setting `kiwi_tools`, off by default). The model may search
// files with InstaFind, read a found or picked file, write amounts in words and create a reminder
// (.ics for Remember Me). The loop runs in the backend (src/tools, POST /api/app/tools/chat);
// this feature shows the confirmation cards (read a file, create a reminder), the list of tools a
// reply used (with "open folder" and the Remember Me import steps), the settings section
// «أدوات كيوي (تجريبي)» with the InstaFind status, and a composer button to pick a file to read.
// Exports for chat.js: toolsEnabled(), toolChat(payload, ai, signal), toolsEl(list).
// Cross-feature deps: settings ("settings-open", "settings" events; state.settings).

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { t, registerStrings, formatDate, formatNumber } from "../../core/i18n.js";
import strings from "./strings.js";

registerStrings("tools", strings);

// Same as tools::instafind::STORE_URL (the window opens only this Store link form).
const STORE_URL = "ms-windows-store://pdp/?productid=9MTK4KMFQ657";

let pickBtn;

/** Tools are on and the built-in engine is used (Ollama is not supported). */
export function toolsEnabled() {
  const s = state.settings || {};
  return !!s.kiwi_tools && s.engine !== "ollama";
}

const toolName = name => (/^(search_files|read_file|amount_in_words|create_reminder)$/.test(name) ? t(`kt_tool_${name}`) : String(name || ""));

const whenText = when => {
  const d = new Date(when); // "YYYY-MM-DDTHH:MM" is read as local time
  return Number.isFinite(d.getTime()) ? formatDate(d, { dateStyle: "full", timeStyle: "short" }) : String(when || "");
};

/** A confirmation card; resolves true when the user allows. Closed (declined) if `signal` aborts. */
function confirmCard(ev, signal) {
  return new Promise(resolve => {
    let ok = false;
    const isRead = ev.name === "read_file";
    const isSearch = ev.name === "search_files";
    const yes = el("button", { class: "btn primary", type: "button", onclick: () => { ok = true; m.close(true); } },
      t(isRead || isSearch ? "kt_allow" : "kt_create"));
    const no = el("button", { class: "btn", type: "button", onclick: () => m.close(true) }, t("kt_deny"));
    const row = (label, value, ltr) => el("div", { class: "kt-row" },
      el("span", { class: "kt-label" }, label), el("span", { class: "kt-value", dir: ltr ? "ltr" : "auto" }, value));
    const body = isSearch
      ? el("div", { class: "kt-card" },
        el("p", {}, t("kt_card_search")),
        el("code", { class: "kt-path", dir: "auto" }, ev.query || ""),
        el("p", { class: "kt-note" }, t("kt_card_search_note")))
      : isRead
      ? el("div", { class: "kt-card" },
        el("p", {}, t("kt_card_read")),
        el("code", { class: "kt-path", dir: "ltr" }, ev.path || ""),
        el("p", { class: "kt-note" }, t("kt_card_read_note")))
      : el("div", { class: "kt-card" },
        el("p", {}, t("kt_card_reminder")),
        row(t("kt_field_title"), ev.title || ""),
        row(t("kt_field_when"), whenText(ev.when)),
        row(t("kt_field_repeat"), t(`kt_repeat_${/^(daily|weekly|monthly|yearly)$/.test(ev.repeat) ? ev.repeat : "none"}`)));
    const m = openModal({
      title: t(isSearch ? "kt_card_search_title" : isRead ? "kt_card_read_title" : "kt_card_reminder_title"),
      className: "small kt-confirm",
      body,
      actions: [no, yes],
      onClose: () => { signal?.removeEventListener("abort", onAbort); resolve(ok); },
    });
    const onAbort = () => m.close(true);
    signal?.addEventListener("abort", onAbort);
    yes.focus();
  });
}

/** What a reply keeps of each tool result (shown by toolsEl, saved with the conversation). */
const keep = ev => {
  const out = { name: ev.name, ok: !!ev.ok };
  for (const k of ["code", "message", "query", "count", "path", "truncated", "words", "title", "when"]) {
    if (ev[k] != null) out[k] = ev[k];
  }
  return out;
};

/**
 * One chat turn with tools (payload as for /engine/chat plus `conversation_id`). Yields the same
 * events as api.chatStream (loading, content, reasoning, done); handles the cards itself and
 * records results on `ai.tools` and the history messages on `ai.tool_messages`.
 */
export async function* toolChat(payload, ai, signal) {
  const log = [];
  for await (const ev of api.toolsChatStream(payload, signal)) {
    if (ev.type === "tool_confirm") {
      const ok = await confirmCard(ev, signal);
      try { await api.confirmTool(ev.confirm_id, ok); } catch { /* the turn ended meanwhile */ }
    } else if (ev.type === "tool_result") {
      log.push(keep(ev));
      ai.tools = log;
    } else if (ev.type === "tool_trace") {
      ai.tool_messages = ev.messages;
    } else if (ev.type !== "tool_start") {
      yield ev;
    }
  }
}

async function openFolder() {
  try { await api.openReminders(); } catch (e) { toast(e.message, "error"); }
}

function stepEl(s) {
  const name = toolName(s.name);
  if (!s.ok) {
    if (s.code === "instafind_missing") {
      return el("li", { class: "kt-bad" }, t("kt_missing"), " ",
        el("a", { href: STORE_URL, class: "kt-link" }, t("kt_if_store")));
    }
    const key = s.code === "declined" ? "kt_declined" : s.code === "not_allowed" ? "kt_not_allowed" : s.code === "too_many_cards" ? "kt_too_many_cards" : "kt_failed";
    return el("li", { class: "kt-bad", dir: "auto" }, t(key, { name, error: s.message || s.code || "" }));
  }
  switch (s.name) {
    case "search_files":
      return el("li", { dir: "auto" }, t("kt_search_done", { query: s.query || "", count: formatNumber(s.count || 0) }));
    case "read_file":
      return el("li", {}, el("span", { dir: "auto" }, t("kt_read_done", { path: "" })),
        el("code", { dir: "ltr" }, s.path || ""), s.truncated ? el("span", { class: "kt-note" }, " ", t("kt_read_cut")) : null);
    case "amount_in_words":
      return el("li", { dir: "auto" }, t("kt_amount_done", { words: s.words || "" }));
    case "create_reminder":
      return el("li", {},
        el("span", { dir: "auto" }, t("kt_reminder_done", { path: "" })), el("code", { dir: "ltr" }, s.path || ""),
        el("p", { class: "kt-how" }, t("kt_reminder_how")),
        el("button", { class: "btn small", type: "button", onclick: openFolder }, el("span", { html: icon("file", 14) }), t("kt_open_folder")));
    default:
      return el("li", { dir: "auto" }, name);
  }
}

/** The tools a reply used (collapsible; open when it created a reminder or something failed). */
export function toolsEl(list) {
  if (!Array.isArray(list) || !list.length) return null;
  const open = list.some(s => !s.ok || s.name === "create_reminder");
  return el("details", { class: "kt-steps", open },
    el("summary", {}, el("span", { html: icon("wrench", 14) }), t("kt_steps", { count: formatNumber(list.length) })),
    el("ol", {}, list.map(stepEl)));
}

// ---------- settings section ----------

function renderSettingsSection({ form, draft, contribute } = {}) {
  if (!form) return;
  const s = draft ?? state.settings ?? {};
  const box = el("input", { type: "checkbox", id: "kt-enabled" });
  box.checked = !!s.kiwi_tools;
  contribute?.(() => ({ kiwi_tools: box.checked }));
  const status = el("div", { class: "kt-status", dir: "auto" });
  const showStatus = st => {
    const found = st?.instafind?.found;
    const picked = st?.instafind?.picked;
    status.replaceChildren(...[
      el("span", { class: found ? "kt-ok" : "kt-bad" }, found ? t("kt_if_found") : t("kt_if_missing")),
      picked ? el("span", { class: "kt-note" }, " ", t("kt_if_picked", { path: "" }), el("code", { dir: "ltr" }, picked)) : null,
      el("div", { class: "kt-actions" },
        found ? null : el("a", { href: st?.store_url || STORE_URL, class: "btn small" }, t("kt_if_store")),
        el("button", { class: "btn small", type: "button", onclick: pickExe }, t("kt_if_pick"))),
    ].filter(Boolean));
  };
  async function pickExe() {
    try {
      const r = await api.pickInstaFind(t("kt_if_pick_title"), t("kt_if_pick_label"));
      if (r?.path) {
        state.settings = { ...state.settings, instafind_path: r.path };
        showStatus(await api.getToolsStatus());
      }
    } catch (e) { toast(e.message, "error"); }
  }
  api.getToolsStatus().then(showStatus).catch(() => showStatus(null));
  form.append(el("div", { class: "field kt-section" },
    el("span", { class: "field-label" }, t("kt_section")),
    el("label", { class: "kt-toggle", for: "kt-enabled" }, box, el("span", {}, t("kt_toggle"))),
    el("p", { class: "kt-about" }, t("kt_about")),
    s.engine === "ollama" ? el("p", { class: "kt-bad" }, t("kt_engine_note")) : null,
    status));
}

// ---------- composer: pick a file to read ----------

async function pickForChat() {
  try {
    const r = await api.pickToolFile(t("kt_pick_title"), t("kt_pick_label"));
    if (!r?.path) return;
    const input = $("#input");
    const note = t("kt_picked_note", { path: r.path });
    input.value = input.value.trim() ? `${input.value.trimEnd()}\n${note}` : note;
    input.dispatchEvent(new Event("input")); // chat.js: auto-grow and the send button
    input.focus();
  } catch (e) { toast(e.message, "error"); }
}

function updatePickButton() {
  if (pickBtn) pickBtn.hidden = !toolsEnabled();
}

export default {
  name: "tools",
  init() {
    on("settings-open", renderSettingsSection);
    on("settings", updatePickButton);
    const attach = $("#attachBtn");
    if (attach) {
      pickBtn = el("button", { class: "icon-btn round", type: "button", hidden: true, title: t("kt_pick_file"), "aria-label": t("kt_pick_file"), onclick: pickForChat },
        el("span", { html: icon("file", 18) }));
      attach.after(pickBtn);
      on("language", () => { pickBtn.title = t("kt_pick_file"); pickBtn.setAttribute("aria-label", t("kt_pick_file")); });
    }
  },
};
