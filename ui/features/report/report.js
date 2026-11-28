// report.js — Store policy 11.16 (council plan 2026-11-28, WP10):
// - «إبلاغ عن هذا الرد»: a button on every answer from the local model (chat.js calls
//   reportButton(message)). It opens a dialog that shows the e-mail text, then a
//   mailto: link to support@fastkiwi.app that the user sends from their own mail app.
//   Nothing is sent by Lemon. The text is cut to fit a mail link (MAX_REPLY_CHARS,
//   MAX_URL_CHARS); the full text goes to the clipboard when the link is clicked.
//   The native window opens only exactly this shape of mailto: (src/window.rs
//   is_report_mailto), so keep SUBJECT and the query keys in step with it.
// - The AI disclosure line under the composer.
// - An "About" section appended to the settings dialog ("settings-open"): version, the
//   generative-AI disclosure, where data goes, the Store note, the privacy page.
// Cross-feature deps: settings ("settings-open" event), core/api (getUpdateInfo), chat (calls reportButton).

import { on } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, iconButton, copyText, openModal, toast } from "../../core/dom.js";
import { t, registerStrings, getLanguage } from "../../core/i18n.js";
import strings from "./strings.js";

registerStrings("report", strings);

const SUPPORT_EMAIL = "support@fastkiwi.app"; // must match SUPPORT_MAILTO in src/window.rs
const SUBJECT = "Lemon%20AI%20report";        // must match REPORT_SUBJECT in src/window.rs
const MAX_REPLY_CHARS = 1500;
const MAX_URL_CHARS = 1900;                   // mail clients and ShellExecute choke above ~2000
const PRIVACY = { ar: "https://fastkiwi.app/ar/privacy/", en: "https://fastkiwi.app/privacy/" };

let version = ""; // filled from /update/check?local=1 at start

/** The mailto: link for a body text. RFC 6068: line breaks in the body are CRLF (%0D%0A), also when measuring the length. Pure. */
export function mailtoFor(text) {
  const body = String(text).replace(/\r\n|\r|\n/g, "\r\n");
  return `mailto:${SUPPORT_EMAIL}?subject=${SUBJECT}&body=${encodeURIComponent(body)}`;
}

/**
 * The report e-mail for one response. Pure.
 * Returns { text, mailto, truncated, kept }: `text` is what the mail body holds (shown to
 * the user), `mailto` the link, `truncated` whether the reply was cut, `kept` its length.
 */
export function buildReport({ model, version: v, reply }) {
  const head = [t("rep_mail_head"), "", t("rep_mail_model", { model: model || "?" }), t("rep_mail_version", { version: v || "?" }), "", t("rep_mail_reply")];
  const tail = ["", t("rep_mail_why")];
  const compose = piece => [...head, piece, ...tail].join("\n");
  const url = mailtoFor;
  const chars = [...(reply || "")];
  let keep = Math.min(chars.length, MAX_REPLY_CHARS);
  let text = compose(chars.slice(0, keep).join(""));
  // Arabic costs 6 URL characters per letter: shrink until the whole link fits.
  while (url(text).length > MAX_URL_CHARS && keep > 0) {
    keep = Math.floor(keep * 0.9);
    text = compose(chars.slice(0, keep).join(""));
  }
  return { text, mailto: url(text), truncated: keep < chars.length, kept: keep };
}

/** The same e-mail text with the whole reply (for the clipboard). */
function fullText(m) {
  return [t("rep_mail_head"), "", t("rep_mail_model", { model: m.model || "?" }), t("rep_mail_version", { version: version || "?" }),
    "", t("rep_mail_reply"), m.content, "", t("rep_mail_why")].join("\n");
}

function openReport(m) {
  const full = fullText(m);
  const r = buildReport({ model: m.model, version, reply: m.content });
  const preview = el("textarea", { class: "rep-preview", readonly: "", "aria-label": t("rep_preview"), dir: "auto" });
  preview.value = r.text;
  const open = el("a", { class: "btn primary rep-open", href: r.mailto }, t("rep_open"));
  // The whole reply goes to the clipboard, because the mail link holds only part of it.
  open.addEventListener("click", () => { if (r.truncated) copyText(full); });
  const copy = el("button", { class: "btn", type: "button" }, t("rep_copy"));
  copy.addEventListener("click", async () => toast(await copyText(full) ? t("rep_copied") : t("rep_copyFailed"), "success"));
  openModal({
    title: t("rep_title"),
    className: "wide",
    body: el("div", {},
      el("p", { class: "rep-intro" }, t("rep_intro")),
      r.truncated ? el("p", { class: "rep-note" }, t("rep_truncated", { n: r.kept })) : null,
      preview,
      el("div", { class: "rep-actions" }, open, copy)),
  });
}

/** The «Report this response» icon button for one assistant message (an empty reply has none). */
export function reportButton(m) {
  if (!m?.content) return null;
  return iconButton("alert", t("rep_button"), () => openReport(m));
}

/** "About" section for the settings form (see features/settings "settings-open"). */
function renderAbout({ form } = {}) {
  if (!form) return;
  const lang = getLanguage();
  const ver = el("p", { class: "rep-ver", dir: "auto" }, t("rep_about_version", { version: version || "…" }));
  const store = el("p", { dir: "auto", hidden: true }, t("rep_about_store"));
  api.getUpdateInfo({ local: 1 }).then(info => {
    if (info?.current) { version = info.current; ver.textContent = t("rep_about_version", { version }); }
    store.hidden = !info?.store;
  }).catch(() => {});
  form.append(el("div", { class: "field rep-about" },
    el("span", { class: "field-label" }, t("rep_about_section")),
    ver,
    el("p", { dir: "auto" }, t("rep_about_ai")),
    el("p", { dir: "auto" }, t("rep_about_local")),
    el("p", { dir: "auto" }, t("rep_about_online")),
    store,
    el("a", { href: PRIVACY[lang] ?? PRIVACY.en, target: "_blank", rel: "noopener noreferrer" }, t("rep_about_privacy"))));
}

export default {
  name: "report",
  init() {
    // The disclosure sits right under the hint line of the composer.
    const composer = $("#composer");
    if (composer) composer.append(el("div", { class: "ai-note", "data-i18n": "rep_disclosure" }, t("rep_disclosure")));
    on("settings-open", renderAbout);
  },
  async start() {
    try { version = (await api.getUpdateInfo({ local: 1 }))?.current || ""; } catch { /* the report then says "?" */ }
  },
};
