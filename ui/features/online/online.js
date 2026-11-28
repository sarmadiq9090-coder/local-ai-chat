// online.js — the «على الإنترنت» panel (#onlinePanel, created by features/mode): a tab
// bar of AI chat websites, the not-affiliated notice, «فتح في المتصفح», «تسجيل الخروج
// ومسح البيانات», and the area where the window shows the site itself. The site is a
// separate native WebView2 pane drawn over `.onl-view` (src/online): this page only
// tells the backend where that area is, and hides the pane while a Lemon dialog is
// open or the mode is "On my device". Sites with embedded=false (Gemini, the kill
// switch, or `--serve` without a window) are links that open in the user's browser.
// Cross-feature deps: mode (the "mode" event, currentMode).

import { on } from "../../core/state.js";
import { el, toast, confirmDialog, hasOpenModal } from "../../core/dom.js";
import { t, registerStrings } from "../../core/i18n.js";
import * as api from "../../core/api.js";
import { currentMode } from "../mode/mode.js";
import strings from "./strings.js";

registerStrings("online", strings);

let sites = [];
let current = null;   // id of the site shown, or null (intro)
let shown = "";       // last site+rect sent to the backend ("" = hidden)
let bar, view, alertBox, alertText, browserLink, clearBtn, intro;

const site = id => sites.find(s => s.id === id);

function rectOf(node) {
  const r = node.getBoundingClientRect();
  return { x: r.left, y: r.top, w: r.width, h: r.height, scale: window.devicePixelRatio || 1 };
}

/** Show or hide the native pane so it matches what this page shows. */
async function sync() {
  const s = current && site(current);
  const visible = s?.embedded && currentMode() === "online" && !hasOpenModal() && view.isConnected
    && view.offsetWidth > 0 && view.offsetHeight > 0;
  if (!visible) {
    if (shown) { shown = ""; api.hideOnline().catch(() => {}); }
    return;
  }
  const rect = rectOf(view);
  const key = `${s.id}|${Math.round(rect.x)},${Math.round(rect.y)},${Math.round(rect.w)},${Math.round(rect.h)},${rect.scale}`;
  if (key === shown) return;
  const sameSite = shown.startsWith(`${s.id}|`);
  shown = key;
  try {
    await (sameSite ? api.moveOnline(rect) : api.showOnline(s.id, rect));
  } catch {
    shown = "";
    toast(t("onl_failed"), "error");
  }
}

let queued = false;
function queueSync() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => { queued = false; sync(); });
}

function render() {
  for (const b of bar.querySelectorAll("[data-site]")) {
    const on = b.dataset.site === current;
    if (b.getAttribute("role") === "tab") {
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on || (!current && b === bar.querySelector("[role=tab]")) ? 0 : -1;
    }
  }
  const s = current && site(current);
  browserLink.hidden = !s;
  if (s) browserLink.href = s.home;
  intro.hidden = !!s;
  view.classList.toggle("onl-live", !!s);
  queueSync();
}

function select(id) {
  current = id;
  hideAlert();
  render();
}

function showAlert(siteId) {
  const s = site(siteId);
  alertText.textContent = t("onl_google");
  alertBox.querySelector("a").href = s ? s.home : "#";
  alertBox.hidden = false;
  queueSync();
}

function hideAlert() {
  if (alertBox.hidden) return;
  alertBox.hidden = true;
  queueSync();
}

async function clearData() {
  const ok = await confirmDialog(t("onl_clearConfirm"), { title: t("onl_clear"), okText: t("onl_clear"), danger: true });
  if (!ok) return;
  // Forget the tab first, so closing the dialog can't show a pane again meanwhile.
  current = null;
  render();
  try {
    await api.clearOnline();
    shown = ""; // the result (cleared / pending / failed) arrives as an event
  } catch (e) {
    toast(e.message, "error");
  }
}

function browserTag() {
  return el("span", { class: "onl-ext", "aria-hidden": "true" }, "↗");
}

function buildBar() {
  bar.replaceChildren();
  const tabs = el("div", { class: "onl-tabs", role: "tablist", "aria-label": t("onl_tabs"), "data-i18n-aria-label": "onl_tabs" });
  for (const s of sites) {
    // Names are text only: no logos or icons of these services.
    if (s.embedded) {
      tabs.append(el("button", { type: "button", class: "onl-tab", role: "tab", "aria-selected": "false", dataset: { site: s.id },
        onclick: () => select(s.id) }, el("bdi", {}, s.name)));
    } else {
      tabs.append(el("a", { class: "onl-tab onl-tab-ext", href: s.home, target: "_blank", rel: "noopener noreferrer", dataset: { site: s.id },
        title: t("onl_inBrowser"), "data-i18n-title": "onl_inBrowser" },
        el("bdi", {}, s.name), browserTag(), el("span", { class: "onl-sr", "data-i18n": "onl_inBrowser" }, t("onl_inBrowser"))));
    }
  }
  // Arrow keys move between the embedded tabs (tabs pattern; RTL-aware).
  tabs.addEventListener("keydown", e => {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
    const list = [...tabs.querySelectorAll("[role=tab]")];
    const i = list.indexOf(document.activeElement);
    if (i < 0) return;
    e.preventDefault();
    const rtl = getComputedStyle(tabs).direction === "rtl";
    const step = (e.key === "ArrowRight") !== rtl ? 1 : -1;
    const next = e.key === "Home" ? 0 : e.key === "End" ? list.length - 1 : (i + step + list.length) % list.length;
    list[next].focus();
    select(list[next].dataset.site);
  });
  const anyEmbedded = sites.some(s => s.embedded);
  clearBtn.hidden = !anyEmbedded;
  intro.querySelector("p").textContent = t(anyEmbedded ? "onl_intro" : "onl_introBrowser");
  intro.querySelector("p").dataset.i18n = anyEmbedded ? "onl_intro" : "onl_introBrowser";
  bar.append(tabs, el("div", { class: "onl-actions" }, browserLink, clearBtn));
}

function init() {
  const panel = document.getElementById("onlinePanel");
  bar = el("div", { class: "onl-bar" });
  browserLink = el("a", { class: "btn small", target: "_blank", rel: "noopener noreferrer", hidden: true },
    el("span", { "data-i18n": "onl_openBrowser" }, t("onl_openBrowser")), browserTag());
  clearBtn = el("button", { type: "button", class: "btn small", onclick: clearData, "data-i18n": "onl_clear" }, t("onl_clear"));
  alertText = el("span", { dir: "auto" });
  alertBox = el("div", { class: "onl-alert", role: "alert", hidden: true }, alertText,
    el("div", { class: "onl-alert-actions" },
      el("a", { class: "btn small primary", target: "_blank", rel: "noopener noreferrer", onclick: hideAlert },
        el("span", { "data-i18n": "onl_openBrowser" }, t("onl_openBrowser")), browserTag()),
      el("button", { type: "button", class: "btn small", onclick: hideAlert, "data-i18n": "onl_googleOk" }, t("onl_googleOk"))));
  intro = el("div", { class: "onl-intro" },
    el("h2", { "data-i18n": "onl_introTitle" }, t("onl_introTitle")),
    el("p", {}, t("onl_intro")));
  view = el("div", { class: "onl-view" }, intro);
  const notice = el("p", { class: "onl-notice", "data-i18n": "onl_notice" }, t("onl_notice"));
  const reportNote = el("p", { class: "onl-notice", "data-i18n": "onl_report_note" }, t("onl_report_note"));
  panel.append(bar, notice, reportNote, alertBox, view);
  buildBar();
  render();

  on("mode", queueSync);
  new ResizeObserver(queueSync).observe(view);
  window.addEventListener("resize", queueSync);
  // A Lemon dialog opens or closes (overlays are appended to <body>): the native
  // pane would cover it, so hide it meanwhile.
  new MutationObserver(queueSync).observe(document.body, { childList: true });
}

async function pollEvents(after) {
  for (;;) {
    try {
      const e = await api.onlineEvents(after);
      if (e.seq > after) {
        after = e.seq;
        if (e.kind === "google") showAlert(e.site);
        // Honest result of "clear data": deleted, signed out but files still locked, or not done.
        else if (e.kind === "cleared") toast(t("onl_cleared"));
        else if (e.kind === "cleared_pending") toast(t("onl_clearedPending"));
        else if (e.kind === "clear_failed") toast(t("onl_clearFailed"), "error");
      }
    } catch {
      await new Promise(r => setTimeout(r, 5000));
    }
  }
}

async function start() {
  let info;
  try {
    info = await api.getOnline();
  } catch {
    return;
  }
  sites = info.sites;
  buildBar();
  render();
  if (sites.some(s => s.embedded)) pollEvents(info.seq);
}

export default { name: "online", init, start };
