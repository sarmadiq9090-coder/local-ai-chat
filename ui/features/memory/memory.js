// memory.js — «ذاكرة ليمون» (long-term memory, setting `memory_enabled`) and «البحث في الإنترنت»
// (setting `web_search`, per-source `web_sources_off`). Owns: the «ذاكرتي» dialog (list, add, edit,
// delete, «امسح الكل»), both settings sections, the cards and result lines of the remember / forget /
// web_search / fetch_url / research tools, and research's «أكمل البحث» / «ارجع إلى …» buttons.
// Exports for chat.js: withMemory(systemPrompt) → the prompt plus the memory block (sync, cached).
// Cross-feature deps: tools (registerToolUI), settings ("settings-open", "settings"; state.settings).
// The research buttons send a chat message by filling #input and clicking #send (as the user would).

import { state, on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { t, registerStrings, formatDate, formatNumber } from "../../core/i18n.js";
import { registerToolUI } from "../tools/tools.js";
import strings from "./strings.js";

registerStrings("memory", strings);

// ---------- the system prompt block ----------

let block = ""; // from GET /memory/prompt (empty when off or empty)

async function refreshBlock() {
  try { block = (await api.getMemoryPrompt())?.block || ""; } catch { block = ""; }
}

/** `systemPrompt` with the memory block appended (unchanged when the memory is off or empty). */
export function withMemory(systemPrompt) {
  if (!block || state.settings?.memory_enabled === false) return systemPrompt;
  return String(systemPrompt ?? "").trim() ? `${systemPrompt}\n\n${block}` : block;
}

const errText = e => e?.code === "not_a_fact" ? t("mem_not_a_fact") : e?.code === "memory_full" ? t("mem_full") : e?.message || String(e);

// ---------- «ذاكرتي» ----------

export async function openMemory() {
  const list = el("ul", { class: "mem-list" });
  const input = el("input", { class: "input", dir: "auto", maxlength: "300", placeholder: t("mem_add_placeholder") });
  const addBtn = el("button", { class: "btn primary", type: "button" }, t("mem_add"));
  const clearBtn = el("button", { class: "btn danger", type: "button" }, t("mem_clear_all"));
  const offNote = el("p", { class: "kt-note", hidden: state.settings?.memory_enabled !== false }, t("mem_off_note"));
  let facts = [];

  const row = f => {
    const text = el("span", { class: "mem-text", dir: "auto" }, f.text);
    const when = el("span", { class: "kt-note" }, formatDate(new Date(f.created), { dateStyle: "medium" }), f.conversation ? ` · ${t("mem_from_chat")}` : "");
    const li = el("li", { class: "mem-row" });
    const view = () => li.replaceChildren(el("div", { class: "mem-main" }, text, when),
      el("button", { class: "btn small", type: "button", onclick: edit }, t("mem_edit")),
      el("button", { class: "btn small", type: "button", onclick: remove }, t("mem_delete")));
    function edit() {
      const box = el("input", { class: "input", dir: "auto", maxlength: "300" });
      box.value = f.text;
      const save = async () => {
        try { const n = await api.editMemory(f.id, box.value); f.text = n.text; text.textContent = n.text; view(); await refreshBlock(); } catch (e) { toast(errText(e), "error"); }
      };
      box.addEventListener("keydown", e => { if (e.key === "Enter") save(); });
      li.replaceChildren(box, el("button", { class: "btn small primary", type: "button", onclick: save }, t("mem_save")),
        el("button", { class: "btn small", type: "button", onclick: view }, t("cancel")));
      box.focus();
    }
    async function remove() {
      try { await api.deleteMemory(f.id); await load(); } catch (e) { toast(errText(e), "error"); }
    }
    view();
    return li;
  };

  async function load() {
    try { facts = (await api.getMemory())?.facts || []; } catch (e) { toast(errText(e), "error"); }
    list.replaceChildren(...(facts.length ? facts.map(row) : [el("li", { class: "kt-note" }, t("mem_empty"))]));
    clearBtn.disabled = !facts.length;
    await refreshBlock();
  }
  async function add() {
    const text = input.value.trim();
    if (!text) return;
    try { await api.addMemory(text); input.value = ""; toast(t("mem_saved_toast"), "success"); await load(); } catch (e) { toast(errText(e), "error"); }
  }
  addBtn.addEventListener("click", add);
  input.addEventListener("keydown", e => { if (e.key === "Enter") add(); });
  clearBtn.addEventListener("click", () => {
    const yes = el("button", { class: "btn danger", type: "button", onclick: async () => {
      try { await api.clearMemory(); toast(t("mem_cleared")); } catch (e) { toast(errText(e), "error"); }
      c.close(true); await load();
    } }, t("mem_clear_all"));
    const c = openModal({ title: t("mem_clear_title"), className: "small", body: el("p", {}, t("mem_clear_text", { count: formatNumber(facts.length) })),
      actions: [el("button", { class: "btn", type: "button", onclick: () => c.close() }, t("cancel")), yes] });
  });
  openModal({
    title: t("mem_title"),
    className: "mem-dialog",
    body: el("div", { class: "form" }, offNote, el("p", { class: "kt-about" }, t("mem_about")), list,
      el("div", { class: "mem-add" }, input, addBtn)),
    actions: [clearBtn],
  });
  await load();
}

// ---------- settings ----------

// name → group, from GET /web/sources (the Rust source list is the only list).
let knownSources = new Map();
async function loadSources() {
  const r = await api.getWebSources();
  knownSources = new Map((r?.sources || []).map(x => [x.name, x.group]));
  return r;
}

function renderSettings({ form, draft, contribute } = {}) {
  if (!form) return;
  const s = draft ?? state.settings ?? {};
  const memBox = el("input", { type: "checkbox", id: "mem-enabled" });
  memBox.checked = s.memory_enabled !== false;
  const webBox = el("input", { type: "checkbox", id: "web-enabled" });
  webBox.checked = !!s.web_search;
  const off = new Set(Array.isArray(s.web_sources_off) ? s.web_sources_off : []);
  const srcBox = el("div", { class: "web-sources kt-sub" });
  contribute?.(() => ({ memory_enabled: memBox.checked, web_search: webBox.checked, web_sources_off: [...off] }));
  loadSources().then(r => {
    const all = r?.sources || [];
    const groups = [...new Set(all.map(x => x.group))];
    srcBox.replaceChildren(el("span", { class: "kt-note" }, t("web_sources")),
      ...groups.map(g => {
        const items = all.filter(x => x.group === g);
        if (!items.length) return null;
        return el("fieldset", { class: "web-group" }, el("legend", {}, t(`web_group_${g}`)),
          items.map(x => {
            const cb = el("input", { type: "checkbox" });
            cb.checked = !off.has(x.name);
            cb.addEventListener("change", () => { if (cb.checked) off.delete(x.name); else off.add(x.name); });
            return el("label", { class: "kt-toggle" }, cb, el("span", {}, t(`web_src_${x.name}`)));
          }));
      }));
  }).catch(() => {});
  form.append(
    el("div", { class: "field kt-section" },
      el("span", { class: "field-label" }, t("mem_section")),
      el("label", { class: "kt-toggle", for: "mem-enabled" }, memBox, el("span", {}, t("mem_toggle"))),
      el("p", { class: "kt-about" }, t("mem_about")),
      el("div", { class: "kt-actions" }, el("button", { class: "btn small", type: "button", onclick: () => openMemory() }, t("mem_open")))),
    el("div", { class: "field kt-section" },
      el("span", { class: "field-label" }, t("web_section")),
      el("label", { class: "kt-toggle", for: "web-enabled" }, webBox, el("span", {}, t("web_toggle"))),
      el("p", { class: "kt-about" }, t("web_about")),
      srcBox));
}

// ---------- tool cards and result lines ----------

/** A yes/no card; resolves true when the user allows. Closed (declined) if `signal` aborts. */
function card({ title, body, yes, no = t("web_no") }, signal) {
  return new Promise(resolve => {
    let ok = false;
    const yesBtn = el("button", { class: "btn primary", type: "button", onclick: () => { ok = true; m.close(true); } }, yes);
    const noBtn = el("button", { class: "btn", type: "button", onclick: () => m.close(true) }, no);
    const m = openModal({ title, className: "small kt-confirm", body: el("div", { class: "kt-card" }, body), actions: [noBtn, yesBtn],
      onClose: () => { signal?.removeEventListener("abort", onAbort); resolve(ok); } });
    const onAbort = () => m.close(true);
    signal?.addEventListener("abort", onAbort);
    yesBtn.focus();
  });
}

const quote = text => el("blockquote", { class: "kt-path mem-quote", dir: "auto" }, text || "");
const srcName = n => (knownSources.has(n) ? t(`web_src_${n}`) : String(n || ""));
const fmtTime = unix => formatDate(new Date(unix * 1000), { timeStyle: "short" });

function failedLine(s, name) {
  const key = s.code === "declined" ? "mem_declined" : "mem_failed";
  const error = s.code === "rate_limited" ? t("web_rate_limited", { error: s.message || "" }) : s.code === "not_a_fact" ? t("mem_not_a_fact") : s.message || s.code || "";
  return el("li", { class: "kt-bad", dir: "auto" }, t(key, { name, error }));
}

const links = results => Array.isArray(results) && results.length
  ? el("ul", { class: "web-results" }, results.slice(0, 8).map(r => el("li", {},
    el("a", { href: r.url, target: "_blank", rel: "noopener noreferrer", class: "kt-link", dir: "auto" }, r.title || r.url),
    el("span", { class: "kt-note" }, " · ", srcName(r.source)), r.agree ? el("span", { class: "kt-ok" }, " ✓ ", t("web_agree")) : null)))
  : null;

/** Sends `text` as the user's next message (the composer's own path), only in conversation `convId`
 *  and never while a reply is streaming (#send is the stop button then). */
function sendAsUser(text, convId) {
  const input = $("#input");
  const send = $("#send");
  if (!input || !send) return;
  if (state.streaming) { toast(t("web_wait_reply")); return; }
  if ((state.current?.id ?? null) !== convId) { toast(t("web_other_chat")); return; }
  input.value = text;
  input.dispatchEvent(new Event("input"));
  send.click();
}

async function continueResearch(id, source, box) {
  if (state.streaming) { toast(t("web_wait_reply")); return; }
  const convId = state.current?.id ?? null;
  try {
    const r = await api.continueResearch(id, source);
    const go = () => sendAsUser(source ? t("web_retry_msg", { source: srcName(source), id }) : t("web_continue_msg", { id }), convId);
    const wait = source && r?.until ? r.until * 1000 - Date.now() : 0;
    if (wait <= 0) return go();
    // Pressed before the source is free again: count down, then go once (never faster than the limit).
    const line = el("p", { class: "kt-note" });
    box.append(line);
    const tick = () => {
      const secs = Math.ceil((r.until * 1000 - Date.now()) / 1000);
      if (secs <= 0) { clearInterval(timer); line.remove(); go(); return; }
      line.textContent = t("web_waiting", { source: srcName(source), secs: formatNumber(secs) });
    };
    const timer = setInterval(tick, 1000);
    tick();
  } catch (e) { toast(e.message, "error"); }
}

function researchLine(s) {
  const box = el("li", { class: "web-research" },
    el("span", { dir: "auto" }, t("web_done_research", { round: formatNumber(s.round || 1), requests: formatNumber(s.requests || 0), sources: (s.sources_read || []).map(srcName).join("، ") || "—" })),
    el("span", { class: "kt-note" }, " · ", t("web_read_count", { count: formatNumber(s.read?.length || 0) })),
    links(s.results));
  for (const c of s.cooled || []) {
    box.append(el("p", { class: "kt-note", dir: "auto" }, t("web_cooled", { source: srcName(c.source), time: fmtTime(c.until) }), " ",
      el("button", { class: "btn small", type: "button", onclick: e => { e.currentTarget.disabled = true; continueResearch(s.research_id, c.source, box); } }, t("web_retry", { source: srcName(c.source) }))));
  }
  if (s.can_continue && s.research_id) {
    const actions = el("div", { class: "kt-actions" });
    actions.append(
      el("button", { class: "btn small primary", type: "button", onclick: () => { if (state.streaming) { toast(t("web_wait_reply")); return; } actions.remove(); continueResearch(s.research_id, null, box); } }, t("web_continue")),
      el("button", { class: "btn small", type: "button", onclick: () => actions.replaceChildren(el("span", { class: "kt-note" }, t("web_stopped"))) }, t("web_stop")));
    box.append(actions);
  }
  return box;
}

const KEEP = ["fact", "fact_id", "query", "query_en", "sources", "results", "url", "title", "research_id", "round", "requests", "read", "sources_read", "cooled", "can_continue"];
const keep = ev => Object.fromEntries(KEEP.filter(k => ev[k] != null).map(k => [k, ev[k]]));

function registerTools() {
  registerToolUI("remember", {
    name: () => t("mem_tool_remember"),
    keep,
    confirm: (ev, signal) => card({ title: t("mem_card_remember_title"), yes: t("mem_yes_save"), no: t("mem_no"),
      body: [el("p", {}, t("mem_card_remember")), quote(ev.fact), el("p", { class: "kt-note" }, t("mem_card_note"))] }, signal),
    step: s => {
      if (!s.ok) return failedLine(s, t("mem_tool_remember"));
      refreshBlock();
      return el("li", { dir: "auto" }, t("mem_done_remember", { fact: s.fact || "" }), " ",
        el("button", { class: "btn small", type: "button", onclick: () => openMemory() }, t("mem_open")));
    },
  });
  registerToolUI("forget", {
    name: () => t("mem_tool_forget"),
    keep,
    confirm: (ev, signal) => card({ title: t("mem_card_forget_title"), yes: t("mem_yes_forget"), no: t("mem_no"),
      body: [el("p", {}, t("mem_card_forget")), quote(ev.fact)] }, signal),
    step: s => {
      if (!s.ok) return failedLine(s, t("mem_tool_forget"));
      refreshBlock();
      return el("li", { dir: "auto" }, t("mem_done_forget", { fact: s.fact || "" }));
    },
  });
  const searchBody = ev => [el("p", {}, ev.name === "research" ? t("web_card_research", { max: formatNumber(ev.max_requests || 25) }) : t("web_card_search")),
    quote(ev.query), ev.query_en ? quote(ev.query_en) : null,
    ev.hosts?.length ? el("p", { class: "kt-note", dir: "ltr" }, t("web_card_hosts", { hosts: ev.hosts.join(", ") })) : null,
    ev.sources?.length ? el("p", { class: "kt-note" }, (ev.sources || []).map(srcName).join("، ")) : null,
    el("p", { class: "kt-note" }, t("web_card_note"))];
  registerToolUI("web_search", {
    name: () => t("web_tool_web_search"),
    keep,
    confirm: (ev, signal) => card({ title: t("web_card_search_title"), yes: t("web_yes_send"), body: searchBody(ev) }, signal),
    step: s => s.ok
      ? el("li", {}, el("span", { dir: "auto" }, t("web_done_search", { sources: (s.sources || []).map(srcName).join("، "), query: s.query || "" })), links(s.results))
      : failedLine(s, t("web_tool_web_search")),
  });
  registerToolUI("fetch_url", {
    name: () => t("web_tool_fetch_url"),
    keep,
    confirm: (ev, signal) => card({ title: t("web_card_fetch_title"), yes: t("web_yes_open"),
      body: [el("p", {}, t("web_card_fetch")), el("code", { class: "kt-path", dir: "ltr" }, ev.url || ""), el("p", { class: "kt-note" }, t("web_card_note"))] }, signal),
    step: s => s.ok
      ? el("li", {}, el("span", {}, t("web_done_fetch"), " "), el("a", { href: s.url, target: "_blank", rel: "noopener noreferrer", class: "kt-link", dir: "auto" }, s.title || s.url))
      : failedLine(s, t("web_tool_fetch_url")),
  });
  registerToolUI("research", {
    name: () => t("web_tool_research"),
    keep,
    confirm: (ev, signal) => card({ title: t("web_card_research_title"), yes: t("web_yes_send"), body: searchBody(ev) }, signal),
    step: s => s.ok ? researchLine(s) : failedLine(s, t("web_tool_research")),
  });
}

export default {
  name: "memory",
  init() {
    registerTools();
    on("settings-open", renderSettings);
    on("settings", refreshBlock);
  },
  start: () => Promise.all([refreshBlock(), loadSources().catch(() => {})]),
};
