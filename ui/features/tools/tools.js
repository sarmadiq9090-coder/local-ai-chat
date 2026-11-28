// tools.js — Kiwi tools (setting `kiwi_tools`, on by default). The model may search
// files with InstaFind, read a found or picked file, write amounts in words and create a reminder
// (.ics for Remember Me). The loop runs in the backend (src/tools, POST /api/app/tools/chat);
// this feature shows the confirmation cards (read a file, create a reminder), the list of tools a
// reply used (with "open folder" and the Remember Me import steps), the settings section
// «أدوات كيوي» with the InstaFind status, and a composer button to pick a file to read.
// With the sub-switch «التحكم بالملفات» (`kiwi_pc_tools`) also the PC tools (list, find, open, create,
// copy, move, rename, delete to the Recycle Bin, launch an app, undo): their cards, results with an undo
// button, and the allowed folders (read without a card) in the settings section.
// With «التحكم بالشاشة» (`kiwi_screen_tools`) also the screen tools: their cards, steps and the
// stop banner come from features/screen (this file emits "screen-active" while a screen task runs).
// Exports for chat.js: toolsEnabled(), toolsFor(model), markNoTools(model), isToolsUnsupported(e),
// toolChat(payload, ai, signal), toolsEl(list). Which models take tool turns: gate.js.
// Cross-feature deps: settings ("settings-open", "settings" events; state.settings);
// screen (isScreenTool, screenCard, screenStepEl).

import { state, on, emit } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { t, registerStrings, formatDate, formatNumber } from "../../core/i18n.js";
import strings from "./strings.js";
import { isScreenTool, screenCard, screenStepEl } from "../screen/screen.js";
import { modelUsesTools, isToolsUnsupported } from "./gate.js";

export { isToolsUnsupported };

registerStrings("tools", strings);

// Same as tools::instafind::STORE_URL (the window opens only this Store link form).
const STORE_URL = "ms-windows-store://pdp/?productid=9MTK4KMFQ657";

let pickBtn;

/** Tools are on and the built-in engine is used (Ollama is not supported). */
export function toolsEnabled() {
  const s = state.settings || {};
  return !!s.kiwi_tools && s.engine !== "ollama";
}

// Models whose template refused tools this session (tools_unsupported): plain chat from then on.
const noTools = new Set();

/** Does a turn with `model` go through the tools route? Tools on and the model can take them. */
export const toolsFor = model => toolsEnabled() && !noTools.has(model) && modelUsesTools(state.caps?.[model]);

/** `model` refused tools: its next turns are plain chat (until the app restarts). */
export const markNoTools = model => { if (model) noTools.add(model); };

const TOOL_NAMES = /^(search_files|read_file|amount_in_words|create_reminder|list_folder|find_files|open_path|create_folder|copy_path|move_path|rename_path|delete_path|launch_app|undo_last|ask_folder|compare_files|pdf_pages|pdf_tables_to_excel)$/;
const PC_TOOLS = /^(list_folder|find_files|open_path|create_folder|copy_path|move_path|rename_path|delete_path|launch_app|undo_last|ask_folder|compare_files|pdf_pages|pdf_tables_to_excel)$/;
// Document tools (src/tools/docs) that only read; pdf_tables_to_excel writes a new file.
const DOC_READ = /^(ask_folder|compare_files|pdf_pages)$/;
// Other features' tools (features/writing, features/memory): name → view, every field optional except a title:
// { title() | name(), card(ev), yes?(ev), done(step), confirm?(ev, signal) → Promise<bool>, step?(s) → <li>, keep?(ev) → fields }.
// `confirm` replaces the whole card (else confirmCard uses card/yes); `step` replaces the whole result line,
// failures included (else a failure is the usual line and `done` draws a success).
const extraTools = new Map();
/** Lets another feature show the card and the result line of its own Kiwi tools. */
export function registerToolView(name, view) { extraTools.set(name, view); }
/** Same hook as registerToolView (the name features/memory uses). */
export const registerToolUI = registerToolView;
const extraTitle = name => { const v = extraTools.get(name); return v?.title?.() ?? v?.name?.(); };
const toolName = name => (TOOL_NAMES.test(name) || isScreenTool(name) ? t(`kt_tool_${name}`) : extraTitle(name) || String(name || ""));
// launch_app names (same list as tools::pc::APPS).
const APP_NAMES = /^(calculator|notepad|paint|explorer|task_manager|settings|settings_(display|sound|bluetooth|network|wifi|battery|update|apps|language|date_time|privacy))$/;
const appName = n => (APP_NAMES.test(n) ? t(`kt_app_${n}`) : String(n || ""));
const opName = op => (/^(create_folder|copy|move|rename|delete)$/.test(op) ? t(`kt_op_${op}`) : String(op || ""));

/** The card body of a PC tool: what will happen, and the path(s) in full. */
function pcCardBody(ev) {
  const path = (label, p) => p ? [el("p", { class: "kt-note" }, label), el("code", { class: "kt-path", dir: "ltr" }, p)] : [];
  const what = ev.name === "launch_app" ? t("kt_pc_card_launch_app", { app: appName(ev.app) })
    : ev.name === "undo_last" ? t("kt_pc_card_undo_last", { op: opName(ev.op) })
    : ev.name === "find_files" || ev.name === "ask_folder" ? t(`kt_pc_card_${ev.name}`, { query: ev.query || "" })
    : t(`kt_pc_card_${ev.name}`);
  return el("div", { class: "kt-card" },
    el("p", { dir: "auto" }, what),
    ...path(ev.to ? t("kt_pc_from") : "", ev.path),
    ...path(t("kt_pc_to"), ev.to),
    el("p", { class: "kt-note" }, t(ev.name === "delete_path" ? "kt_pc_note_delete" : ev.name === "open_path" || ev.name === "launch_app" || ev.name === "list_folder" || ev.name === "find_files" || DOC_READ.test(ev.name) ? "kt_pc_note_open" : "kt_pc_note_change")));
}

const whenText = when => {
  const d = new Date(when); // "YYYY-MM-DDTHH:MM" is read as local time
  return Number.isFinite(d.getTime()) ? formatDate(d, { dateStyle: "full", timeStyle: "short" }) : String(when || "");
};

/** The saved allowed folders into state.settings (a later settings save sends the whole object). */
function keepFolders(r) {
  const list = Array.isArray(r?.allowed_folders) ? r.allowed_folders : [];
  state.settings = { ...state.settings, kiwi_allowed_folders: list };
  return list;
}

/** A confirmation card; resolves true when the user allows. Closed (declined) if `signal` aborts. */
export function confirmCard(ev, signal) {
  return new Promise(resolve => {
    let ok = false;
    const isRead = ev.name === "read_file";
    const isSearch = ev.name === "search_files";
    const isPc = PC_TOOLS.test(ev.name);
    const extra = extraTools.get(ev.name)?.card ? extraTools.get(ev.name) : null;
    const yes = el("button", { class: "btn primary", type: "button", onclick: () => { ok = true; m.close(true); } },
      extra?.yes ? extra.yes(ev) : t(isRead || isSearch || ev.name === "list_folder" || ev.name === "find_files" || DOC_READ.test(ev.name) ? "kt_allow" : ev.name === "delete_path" ? "kt_pc_recycle" : isPc ? "kt_pc_do" : "kt_create"));
    // read_file with the PC tools on: also allow the file's folder (no card for it next time).
    const allowFolder = (isRead || DOC_READ.test(ev.name)) && ev.folder ? el("button", { class: "btn", type: "button", onclick: async () => {
      try { keepFolders(await api.allowToolFolder(ev.folder)); ok = true; } catch (e) { toast(e.message, "error"); }
      m.close(true);
    } }, t("kt_allow_folder")) : null;
    const no = el("button", { class: "btn", type: "button", onclick: () => m.close(true) }, t("kt_deny"));
    const row = (label, value, ltr) => el("div", { class: "kt-row" },
      el("span", { class: "kt-label" }, label), el("span", { class: "kt-value", dir: ltr ? "ltr" : "auto" }, value));
    const body = extra ? extra.card(ev) : isPc ? pcCardBody(ev) : isSearch
      ? el("div", { class: "kt-card" },
        el("p", {}, t("kt_card_search")),
        el("code", { class: "kt-path", dir: "auto" }, ev.query || ""),
        el("p", { class: "kt-note" }, t("kt_card_search_note")))
      : isRead
      ? el("div", { class: "kt-card" },
        el("p", {}, t("kt_card_read")),
        el("code", { class: "kt-path", dir: "ltr" }, ev.path || ""),
        el("p", { class: "kt-note" }, t("kt_card_read_note")),
        ev.folder ? el("p", { class: "kt-note" }, t("kt_allow_folder_note"), " ", el("code", { dir: "ltr" }, ev.folder)) : null)
      : el("div", { class: "kt-card" },
        el("p", {}, t("kt_card_reminder")),
        row(t("kt_field_title"), ev.title || ""),
        row(t("kt_field_when"), whenText(ev.when)),
        row(t("kt_field_repeat"), t(`kt_repeat_${/^(daily|weekly|monthly|yearly)$/.test(ev.repeat) ? ev.repeat : "none"}`)));
    const sc = screenCard(ev); // features/screen: the screen task grant, risky key combos
    if (sc) yes.textContent = sc.yes;
    const m = openModal({
      title: sc ? sc.title : isPc || extra ? toolName(ev.name) : t(isSearch ? "kt_card_search_title" : isRead ? "kt_card_read_title" : "kt_card_reminder_title"),
      className: "small kt-confirm",
      body: sc ? sc.body : body,
      actions: allowFolder && !sc ? [no, allowFolder, yes] : [no, yes],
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
  for (const k of ["code", "message", "query", "count", "path", "truncated", "words", "title", "when", "to", "app", "op", "undoable", "recycle_bin", "journal_id", "width", "height", "chars", "keys",
    "command", "cwd", "language", "exit_code", "timed_out", "truncated", "output", "approval", "added", "removed", "new_file", "files", "task_id", "goal", "status"]) {
    if (ev[k] != null) out[k] = ev[k];
  }
  return { ...out, ...extraTools.get(ev.name)?.keep?.(ev) };
};

/**
 * One chat turn with tools (payload as for /engine/chat plus `conversation_id`). Yields the same
 * events as api.chatStream (loading, content, reasoning, done); handles the cards itself and
 * records results on `ai.tools` and the history messages on `ai.tool_messages`.
 */
export async function* toolChat(payload, ai, signal) {
  const log = [];
  let screen = false;
  try {
  for await (const ev of api.toolsChatStream(payload, signal)) {
    if (!screen && (ev.type === "tool_confirm" || ev.type === "tool_start") && isScreenTool(ev.name)) {
      screen = true;
      emit("screen-active", true);
    }
    if (ev.type === "tool_confirm") {
      const ok = await (extraTools.get(ev.name)?.confirm ?? confirmCard)(ev, signal);
      try { await api.confirmTool(ev.confirm_id, ok); } catch { /* the turn ended meanwhile */ }
    } else if (ev.type === "tool_result") {
      if (ev.code === "needs_vision") emit("needs-vision"); // models/downloads.js offers the vision file
      log.push(keep(ev));
      ai.tools = log;
    } else if (ev.type === "tool_trace") {
      ai.tool_messages = ev.messages;
    } else if (ev.type !== "tool_start") {
      yield ev;
    }
  }
  } finally {
    if (screen) emit("screen-active", false);
  }
}

/** «تراجع عن آخر تغيير» (POST /tools/undo; the click is the confirmation). */
export async function undoLast(btn, id) {
  if (btn) btn.disabled = true;
  try {
    const r = await api.undoToolChange(id);
    toast(t(r?.undone?.recycle_bin ? "kt_undo_recycle" : "kt_undo_done"));
  } catch (e) {
    toast(e.code === "nothing_to_undo" ? t("kt_undo_nothing") : e.code === "not_last" ? t("kt_undo_not_last") : e.message, "error");
    if (btn) btn.disabled = false;
  }
}

async function openFolder() {
  try { await api.openReminders(); } catch (e) { toast(e.message, "error"); }
}

function stepEl(s) {
  const extra = extraTools.get(s.name)?.step;
  if (extra) return extra(s);
  const name = toolName(s.name);
  const sc = isScreenTool(s.name) ? screenStepEl(s, name) : null;
  if (sc) return sc;
  if (!s.ok) {
    if (s.code === "instafind_missing") {
      return el("li", { class: "kt-bad" }, t("kt_missing"), " ",
        el("a", { href: STORE_URL, class: "kt-link" }, t("kt_if_store")));
    }
    const key = s.code === "bad_json" ? "kt_bad_json" : s.code === "declined" ? "kt_declined" : s.code === "not_allowed" ? "kt_not_allowed" : s.code === "too_many_cards" ? "kt_too_many_cards" : "kt_failed";
    return el("li", { class: "kt-bad", dir: "auto" }, t(key, { name, error: s.message || s.code || "" }));
  }
  if (extraTools.get(s.name)?.done) return extraTools.get(s.name).done(s);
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
    case "launch_app":
      return el("li", { dir: "auto" }, t("kt_pc_done_launch_app", { app: appName(s.app) }));
    case "undo_last":
      return el("li", { dir: "auto" }, t(s.recycle_bin ? "kt_undo_recycle" : "kt_pc_done_undo_last", { op: opName(s.op) }));
    default:
      if (PC_TOOLS.test(s.name)) {
        const undo = s.undoable && s.journal_id ? el("button", { class: "btn small", type: "button", onclick: e => undoLast(e.currentTarget, s.journal_id) }, t("kt_undo")) : null;
        return el("li", {},
          el("span", { dir: "auto" }, t(`kt_pc_done_${s.name}`, { count: formatNumber(s.count || 0), query: s.query || "" }), " "),
          s.path ? el("code", { dir: "ltr" }, s.path) : null,
          s.to ? [el("span", {}, " ", t("kt_pc_arrow"), " "), el("code", { dir: "ltr" }, s.to)] : null,
          s.name === "delete_path" ? el("p", { class: "kt-how" }, t("kt_pc_note_delete")) : null,
          undo);
      }
      return el("li", { dir: "auto" }, name);
  }
}

/** The tools a reply used (collapsible; open when it created a reminder or something failed). */
export function toolsEl(list) {
  if (!Array.isArray(list) || !list.length) return null;
  const open = list.some(s => !s.ok || s.name === "create_reminder" || (s.undoable && (PC_TOOLS.test(s.name) || extraTools.has(s.name))));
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
  const pcBox = el("input", { type: "checkbox", id: "kt-pc-enabled" });
  pcBox.checked = !!s.kiwi_pc_tools;
  contribute?.(() => ({ kiwi_tools: box.checked, kiwi_pc_tools: pcBox.checked }));
  const pcList = el("div", { class: "kt-folders" });
  const showFolders = (folders, last) => {
    pcList.replaceChildren(...[
      el("p", { class: "kt-note" }, t(folders?.length ? "kt_folders" : "kt_folders_none")),
      folders?.length ? el("ul", {}, folders.map(f => el("li", {},
        el("code", { dir: "ltr" }, f), " ",
        el("button", { class: "btn small", type: "button", onclick: async () => {
          try { showFolders(keepFolders(await api.removeToolFolder(f)), last); } catch (e) { toast(e.message, "error"); }
        } }, t("kt_folder_remove"))))) : null,
      last ? el("div", { class: "kt-actions" },
        el("span", { class: "kt-note", dir: "auto" }, t("kt_last_change", { op: opName(last.op) }), " ", el("code", { dir: "ltr" }, last.to || last.path || "")),
        el("button", { class: "btn small", type: "button", onclick: e => undoLast(e.currentTarget) }, t("kt_undo"))) : null,
    ].filter(c => c != null));
  };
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
  api.getToolsStatus().then(st => { showStatus(st); if (st?.pc?.enabled) showFolders(st.pc.allowed_folders, st.pc.last_change); }).catch(() => showStatus(null));
  form.append(el("div", { class: "field kt-section" },
    el("span", { class: "field-label" }, t("kt_section")),
    el("label", { class: "kt-toggle", for: "kt-enabled" }, box, el("span", {}, t("kt_toggle"))),
    el("p", { class: "kt-about" }, t("kt_about")),
    el("label", { class: "kt-toggle kt-sub", for: "kt-pc-enabled" }, pcBox, el("span", {}, t("kt_pc_toggle"))),
    el("p", { class: "kt-about kt-sub" }, t("kt_pc_about")),
    pcList,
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
