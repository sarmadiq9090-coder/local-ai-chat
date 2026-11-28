// code-run.js — «البرمجة» (setting `kiwi_code_tools`, with the PC tools; backend src/tools/code):
// the cards and result lines of code_search, apply_patch, run_powershell and run_code (through
// tools.js registerToolView), and the settings switches under «أدوات كيوي»: the coding tools and
// «تنفيذ بدون سؤال» (`kiwi_code_no_ask`, off by default, with a strong warning). Every command that
// ran is listed in the reply's tools list, also when no card was shown.
// (Not features/code: that one is the code blocks in messages.)
// Cross-feature deps: tools (registerToolView, undoLast, .kt-section); settings ("settings-open").

import { state, on } from "../../core/state.js";
import { el } from "../../core/dom.js";
import { t, registerStrings, formatNumber } from "../../core/i18n.js";
import { registerToolView, undoLast } from "../tools/tools.js";
import strings from "./strings.js";

registerStrings("code-run", strings);

const pre = (text, cls = "") => el("pre", { class: `cr-pre ${cls}`, dir: "ltr" }, String(text ?? ""));

/** A diff with added and removed lines coloured. */
function diffEl(diff) {
  const lines = String(diff || "").split("\n").map(line => {
    const cls = line.startsWith("+") && !line.startsWith("+++") ? "cr-add"
      : line.startsWith("-") && !line.startsWith("---") ? "cr-del"
      : line.startsWith("@@") ? "cr-hunk" : "";
    return el("span", { class: cls }, `${line}\n`);
  });
  return el("pre", { class: "cr-pre cr-diff", dir: "ltr" }, lines);
}

const why = ev => ev.why ? el("p", { class: "kt-bad", dir: "auto" }, t(ev.why === "risky" ? "cr_why_risky" : "cr_why_untrusted")) : null;

function card(ev) {
  switch (ev.name) {
    case "run_powershell":
      return el("div", { class: "kt-card" },
        el("p", { dir: "auto" }, t("cr_card_ps")),
        pre(ev.command),
        el("p", { class: "kt-note" }, t("cr_cwd")), el("code", { class: "kt-path", dir: "ltr" }, ev.cwd || ""),
        el("p", { class: "kt-note", dir: "auto" }, t("cr_card_ps_note", { seconds: formatNumber(ev.timeout_s || 60) })),
        why(ev));
    case "run_code":
      return el("div", { class: "kt-card" },
        el("p", { dir: "auto" }, t("cr_card_code", { language: ev.language || "" })),
        pre(ev.code),
        el("p", { class: "kt-note", dir: "auto" }, t("cr_card_code_note", { seconds: formatNumber(ev.timeout_s || 30) })),
        why(ev));
    case "apply_patch":
      return el("div", { class: "kt-card" },
        el("p", { dir: "auto" }, t(ev.new_file ? "cr_card_patch_new" : "cr_card_patch",
          { added: formatNumber(ev.added || 0), removed: formatNumber(ev.removed || 0) })),
        el("code", { class: "kt-path", dir: "ltr" }, ev.path || ""),
        diffEl(ev.diff),
        el("p", { class: "kt-note", dir: "auto" }, t("cr_card_patch_note")));
    default: // code_search
      return el("div", { class: "kt-card" },
        el("p", { dir: "auto" }, t("cr_card_search")),
        el("code", { class: "kt-path", dir: "ltr" }, ev.path || ""),
        el("code", { class: "kt-path", dir: "auto" }, ev.query || ""),
        el("p", { class: "kt-note", dir: "auto" }, t("cr_card_search_note")));
  }
}

function done(s) {
  if (s.name === "run_powershell" || s.name === "run_code") {
    const exit = s.timed_out ? t("cr_timed_out") : t("cr_exit", { code: String(s.exit_code ?? "?") });
    return el("li", { class: "cr-run" },
      el("span", { dir: "auto" }, t(s.name === "run_code" ? "cr_done_code" : "cr_done_ps", { language: s.language || "" }), " "),
      s.approval === "no_ask" ? el("span", { class: "cr-badge", dir: "auto" }, t("cr_no_ask_badge")) : null,
      pre(s.name === "run_code" ? s.code : s.command, "cr-cmd"),
      el("span", { class: s.exit_code === 0 ? "kt-ok" : "kt-bad", dir: "auto" }, exit),
      s.output ? el("details", { class: "cr-out" }, el("summary", {}, t("cr_output")), pre(s.output)) : null);
  }
  if (s.name === "apply_patch") {
    const undo = s.undoable && s.journal_id ? el("button", { class: "btn small", type: "button", onclick: e => undoLast(e.currentTarget, s.journal_id) }, t("kt_undo")) : null;
    return el("li", {},
      el("span", { dir: "auto" }, t(s.new_file ? "cr_done_patch_new" : "cr_done_patch", { added: formatNumber(s.added || 0), removed: formatNumber(s.removed || 0) }), " "),
      el("code", { dir: "ltr" }, s.path || ""), undo);
  }
  return el("li", { dir: "auto" }, t("cr_done_search", { count: formatNumber(s.count || 0), query: s.query || "" }));
}

const YES = { run_powershell: "cr_run", run_code: "cr_run", apply_patch: "cr_apply", code_search: "kt_allow" };

for (const name of ["code_search", "apply_patch", "run_powershell", "run_code"]) {
  registerToolView(name, { title: () => t(`cr_tool_${name}`), card, yes: () => t(YES[name]), done });
}

// ---------- settings: two switches under «أدوات كيوي» ----------

function renderSetting({ form, draft, contribute } = {}) {
  if (!form) return;
  const s = draft ?? state.settings ?? {};
  const box = el("input", { type: "checkbox", id: "cr-enabled" });
  box.checked = !!s.kiwi_code_tools;
  const noAsk = el("input", { type: "checkbox", id: "cr-no-ask" });
  noAsk.checked = !!s.kiwi_code_no_ask;
  noAsk.addEventListener("change", () => {
    if (noAsk.checked && !window.confirm(t("cr_no_ask_confirm"))) noAsk.checked = false;
  });
  contribute?.(() => ({ kiwi_code_tools: box.checked, kiwi_code_no_ask: noAsk.checked }));
  const parts = [
    el("label", { class: "kt-toggle kt-sub", for: "cr-enabled" }, box, el("span", {}, t("cr_toggle"))),
    el("p", { class: "kt-about kt-sub" }, t("cr_about")),
    el("label", { class: "kt-toggle kt-sub cr-sub2", for: "cr-no-ask" }, noAsk, el("span", {}, t("cr_no_ask"))),
    el("p", { class: "kt-about kt-sub cr-sub2 cr-warn", dir: "auto" }, t("cr_no_ask_warn")),
  ];
  const section = form.querySelector(".kt-section");
  const status = section?.querySelector(".kt-status");
  if (status) status.before(...parts);
  else if (section) section.append(...parts);
  else form.append(el("div", { class: "field kt-section" }, ...parts));
}

export default {
  name: "code-run",
  init() {
    on("settings-open", renderSetting);
  },
};
