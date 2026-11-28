// tasks.js — «المهام» (background tasks; backend src/tasks, /api/app/tasks). A sidebar button with
// a badge (a card waits, or a task finished and was not opened yet), a list with progress and
// pause/resume/cancel, a log per task, a form to start a task with the current model, and the
// cards of a task (the same cards as the chat: tools.js confirmCard, answered with
// POST /tools/confirm). Polls every few seconds while the PC tools are on; shows a toast when a task
// finishes or needs approval. Also the start_task / task_status lines of a reply (registerToolView).
// Cross-feature deps: tools (toolsEnabled, confirmCard, registerToolView); state.model, state.settings.

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { t, registerStrings, formatNumber, formatDate } from "../../core/i18n.js";
import { toolsEnabled, confirmCard, registerToolView } from "../tools/tools.js";
import strings from "./strings.js";

registerStrings("tasks", strings);

const POLL_MS = 4000;
let btn, badge, listModal, listBody, timer;
let tasks = [];
const lastStatus = new Map();
const answering = new Set();

const enabled = () => toolsEnabled() && !!state.settings?.kiwi_pc_tools;
const statusText = s => t(`tk_status_${s}`);

async function refresh() {
  if (!enabled()) return;
  let r;
  try { r = await api.listTasks(); } catch { return; }
  tasks = Array.isArray(r?.tasks) ? r.tasks : [];
  for (const task of tasks) {
    const before = lastStatus.get(task.id);
    if (before && before !== task.status) {
      if (task.status === "waiting") toast(t("tk_toast_card", { goal: short(task.goal) }), "info", 8000);
      else if (task.status === "done") toast(t("tk_toast_done", { goal: short(task.goal) }), "info", 8000);
      else if (task.status === "failed") toast(t("tk_toast_failed", { goal: short(task.goal) }), "error", 8000);
    }
    lastStatus.set(task.id, task.status);
  }
  const n = r?.attention || 0;
  badge.textContent = n ? formatNumber(n) : "";
  badge.hidden = !n;
  if (listModal) renderList();
}

const short = text => (String(text || "").length > 60 ? `${String(text).slice(0, 60)}…` : String(text || ""));

async function act(id, action) {
  try { await api.taskAction(id, action); } catch (e) { toast(e.message, "error"); }
  refresh();
}

/** Shows the task's open card; the answer goes to /tools/confirm. */
async function review(task) {
  const ev = task.pending;
  if (!ev?.confirm_id || answering.has(ev.confirm_id)) return;
  answering.add(ev.confirm_id);
  try {
    const ok = await confirmCard(ev);
    try { await api.confirmTool(ev.confirm_id, ok); } catch (e) { toast(e.message, "error"); }
  } finally {
    answering.delete(ev.confirm_id);
    refresh();
  }
}

function rowEl(task) {
  const b = (key, onclick, primary) => el("button", { class: `btn small${primary ? " primary" : ""}`, type: "button", onclick }, t(key));
  const actions = [];
  if (task.status === "waiting" && task.pending) actions.push(b("tk_review", () => review(task), true));
  if (["queued", "running", "waiting"].includes(task.status)) actions.push(b("tk_pause", () => act(task.id, "pause")));
  if (["paused", "failed"].includes(task.status)) actions.push(b("tk_resume", () => act(task.id, "resume"), true));
  if (!["done", "failed", "cancelled"].includes(task.status)) actions.push(b("tk_cancel", () => act(task.id, "cancel")));
  actions.push(b("tk_log", () => openLog(task.id)));
  const pct = Math.min(100, Math.round(((task.step || 0) / (task.max_steps || 12)) * 100));
  return el("li", { class: `tk-row${task.attention ? " tk-attention" : ""}`, "data-id": task.id },
    el("div", { class: "tk-goal", dir: "auto" }, task.goal),
    el("div", { class: "tk-meta" },
      el("span", { class: `tk-status tk-${task.status}` }, statusText(task.status)),
      el("span", { class: "kt-note" }, t("tk_progress", { step: formatNumber(task.step || 0), max: formatNumber(task.max_steps || 12) }))),
    el("div", { class: "tk-bar", role: "progressbar", "aria-valuenow": String(pct), "aria-valuemin": "0", "aria-valuemax": "100" },
      el("span", { style: { inlineSize: `${task.status === "done" ? 100 : pct}%` } })),
    el("div", { class: "kt-actions" }, actions));
}

function renderList() {
  if (!listBody) return;
  const goal = listBody.querySelector("#tk-goal");
  const keep = goal ? goal.value : "";
  listBody.replaceChildren(
    newTaskForm(keep),
    tasks.length ? el("ul", { class: "tk-list" }, tasks.map(rowEl)) : el("p", { class: "kt-note" }, t("tk_none")));
}

function newTaskForm(value) {
  const input = el("textarea", { id: "tk-goal", class: "tk-goal-input", rows: "3", dir: "auto", placeholder: t("tk_goal_placeholder") });
  input.value = value || "";
  const start = el("button", { class: "btn primary", type: "button", onclick: async () => {
    const goal = input.value.trim();
    if (!goal) return input.focus();
    if (!state.model) return toast(t("tk_no_model"), "error");
    start.disabled = true;
    try { await api.startTask(goal, state.model); input.value = ""; toast(t("tk_started")); } catch (e) { toast(e.message, "error"); }
    start.disabled = false;
    refresh();
  } }, t("tk_start"));
  return el("div", { class: "tk-new" },
    el("label", { for: "tk-goal", class: "field-label" }, t("tk_new")),
    input,
    el("p", { class: "kt-note", dir: "auto" }, t("tk_new_note")),
    el("div", { class: "kt-actions" }, start));
}

function openList() {
  if (listModal) return;
  listModal = openModal({
    title: t("tk_title"),
    className: "tk-modal",
    body: el("div", {}),
    onClose: () => { listModal = null; listBody = null; },
  });
  listBody = listModal.body.firstChild;
  renderList();
  refresh();
}

function stepEl(s) {
  const when = s.ts ? formatDate(new Date(s.ts * 1000), { timeStyle: "short" }) : "";
  if (s.kind === "tool") {
    return el("li", { class: s.ok === false ? "kt-bad" : "" },
      el("span", { class: "kt-note" }, when, " "),
      el("code", { dir: "ltr" }, s.name || ""), " ",
      s.ok === false ? el("span", { dir: "auto" }, t("tk_step_failed", { message: s.text || s.ui?.code || "" })) : el("span", { dir: "auto" }, t("tk_step_ok")),
      s.ui?.command ? el("pre", { class: "cr-pre", dir: "ltr" }, s.ui.command) : null,
      s.ui?.output ? el("pre", { class: "cr-pre", dir: "ltr" }, s.ui.output) : null);
  }
  return el("li", { class: s.kind === "note" ? "kt-note" : "" }, el("span", { class: "kt-note" }, when, " "), el("span", { dir: "auto", class: "tk-text" }, s.text || ""));
}

async function openLog(id) {
  let task;
  try { task = await api.getTask(id); } catch (e) { return toast(e.message, "error"); }
  if (["done", "failed", "cancelled"].includes(task.status) && !task.seen) {
    api.taskAction(id, "seen").then(refresh).catch(() => {});
  }
  openModal({
    title: t("tk_log_title"),
    className: "tk-modal",
    body: el("div", { class: "tk-log" },
      el("p", { class: "tk-goal", dir: "auto" }, task.goal),
      el("p", {}, el("span", { class: `tk-status tk-${task.status}` }, statusText(task.status)), " ",
        el("span", { class: "kt-note" }, t("tk_progress", { step: formatNumber(task.step || 0), max: formatNumber(task.max_steps || 12) }))),
      task.result ? [el("h3", {}, t("tk_result")), el("div", { class: "tk-text", dir: "auto" }, task.result)] : null,
      task.error ? el("p", { class: "kt-bad", dir: "auto" }, task.error) : null,
      el("h3", {}, t("tk_steps")),
      (task.steps || []).length ? el("ol", { class: "tk-steps" }, task.steps.map(stepEl)) : el("p", { class: "kt-note" }, t("tk_no_steps"))),
  });
}

function updateButton() {
  if (!btn) return;
  btn.hidden = !enabled();
  if (enabled() && !timer) {
    timer = setInterval(refresh, POLL_MS);
    refresh();
  } else if (!enabled() && timer) {
    clearInterval(timer);
    timer = null;
  }
}

// ---------- the chat's task tools ----------

registerToolView("start_task", {
  title: () => t("tk_tool_start_task"),
  card: ev => el("div", { class: "kt-card" },
    el("p", { dir: "auto" }, t("tk_card_start")),
    el("div", { class: "kt-path tk-text", dir: "auto" }, ev.goal || ""),
    el("p", { class: "kt-note", dir: "auto" }, t("tk_card_start_note"))),
  yes: () => t("tk_start"),
  done: s => el("li", { dir: "auto" }, t("tk_done_start"), " ",
    el("button", { class: "btn small", type: "button", onclick: openList }, t("tk_title"))),
});

registerToolView("task_status", {
  title: () => t("tk_tool_task_status"),
  card: () => el("div"),
  done: s => el("li", { dir: "auto" }, t("tk_done_status", { status: statusText(s.status || "queued") })),
});

export default {
  name: "tasks",
  init() {
    const models = $("#openModels");
    if (!models) return;
    badge = el("span", { class: "tk-badge", hidden: true, "aria-live": "polite" });
    btn = el("button", { id: "openTasks", class: "side-btn", type: "button", hidden: true, onclick: openList },
      el("span", { html: icon("wrench", 18) }), el("span", {}, t("tk_title")), badge);
    models.before(btn);
    on("settings", updateButton);
    on("language", () => { btn.children[1].textContent = t("tk_title"); });
  },
  start() {
    updateButton();
  },
};
