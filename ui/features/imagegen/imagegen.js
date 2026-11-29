// imagegen.js — optional image generation (src/imagegen, /api/app/imagegen/*):
// - «🎨 ارسم» in the composer is a mode switch (like a selected chip): on, it is highlighted with an
//   ✕, the message box asks for a picture description, and Enter / send draws instead of chatting.
//   The mode stays on until the user turns it off (the button, its ✕ or Esc). Turning it on checks
//   the PC first (off with a clear reason) and downloads the model (with its licence) on first use.
//   chat.js is not edited: capture-phase listeners on #box take Enter and the send click.
// - While drawing, chat sending is blocked (state.streaming) and the chat's stop button cancels the
//   drawing (state.controller); the server pauses the chat model meanwhile.
// - Images live as files in Documents\Lemon\Images and are shown under assistant messages that
//   carry `images: [{file, prompt}]` («ارسم») or a `generate_image` tool step (`path`). chat.js is
//   not edited: a MutationObserver on #list adds them after each render.
// - The Kiwi tool `generate_image`: its confirmation card and result line (tools.registerToolView).
// Cross-feature deps: tools (registerToolView), sidebar (persistConversation, titleFrom), models (offerDownload); #input,
// #list and #box .box-row from index.html/chat; state.current/model/streaming/controller and the
// "current"/"streaming" events.

import { state, on, emit } from "../../core/state.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { t, registerStrings, formatNumber } from "../../core/i18n.js";
import { registerToolView } from "../tools/tools.js";
import { persistConversation, titleFrom } from "../sidebar/sidebar.js";
import { offerDownload } from "../models/downloads.js";
import strings from "./strings.js";

registerStrings("imagegen", strings);

const BASE = "/api/app/imagegen";
let btn, status = null, drawMode = false;

async function call(method, path, body, signal) {
  const res = await fetch(BASE + path, {
    method, signal,
    headers: body ? { "Content-Type": "application/json" } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  });
  const j = await res.json().catch(() => null);
  if (!res.ok) throw Object.assign(new Error(j?.error || `HTTP ${res.status}`), { code: j?.code });
  return j;
}

async function refresh() {
  try { status = await call("GET", "/status"); } catch { status = null; }
  if (btn) btn.classList.toggle("ig-off", !status || status.gate?.mode === "off" || !status.engine);
  return status;
}

/** `file` name of an image from a tool step's `path` (`...\lemon-<n>-<hex>.jpg`). */
export const fileOf = path => String(path || "").split(/[\\/]/).pop();
const imageUrl = file => `${BASE}/images/${encodeURIComponent(file)}`;
const isImageFile = f => /^lemon-[0-9a-z-]+\.jpg$/.test(f);

/** The images of one message (from «ارسم» or the Kiwi tool). Pure. */
export function imagesOf(m) {
  const out = [];
  for (const i of m?.images || []) if (isImageFile(i.file)) out.push({ file: i.file, prompt: i.prompt || "" });
  for (const s of m?.tools || []) {
    if (s.name === "generate_image" && s.ok && isImageFile(fileOf(s.path))) out.push({ file: fileOf(s.path), prompt: s.title || "" });
  }
  return out;
}

function sizeText(bytes) {
  return `⁦${formatNumber(bytes / 1024 ** 3, { maximumFractionDigits: 1 })} GB⁩`; // LTR isolate inside Arabic text
}

function errorText(e) {
  if (/^unsafe_/.test(e.code)) return t("ig_err_unsafe");
  if (e.code === "translate_failed") return t("ig_err_translate");
  if (e.code === "imagegen_busy") return t("ig_err_busy");
  if (e.code === "imagegen_runtime_missing") return t("ig_err_runtime");
  if (e.code === "imagegen_engine_missing") return t("ig_engine_missing");
  return t("ig_err_failed", { error: e.message });
}

function showOff(reason) {
  openModal({
    title: t("ig_off_title"),
    className: "small",
    body: el("p", { dir: "auto" }, t(`ig_off_${/^(arch|ram|weak)$/.test(reason) ? reason : "weak"}`)),
  });
}

/** Licence, size and «تنزيل الآن» (models/downloads.js: it downloads in the background; the server
 *  queues every missing file of this PC's model under its main entry's id). Resolves false: drawing
 *  works with the next «ارسم» once the download is done. */
async function downloadModel() {
  const e = status.entry;
  const total = status.size || e.model.size;
  // Portable build without the engine: the same job fetches it first (engine/SD_PIN.toml).
  const engine = status.engine ? 0 : status.engine_download || 0;
  const left = status.model ? 0 : Math.max(0, total - (status.partial || 0));
  offerDownload({ ...e, size: engine + left }, {
    title: t("ig_dl_title"),
    text: engine
      ? t("ig_engine_dl_text", { name: e.name, size: sizeText(engine + (status.model ? 0 : total)) })
      : t("ig_dl_text", { name: e.name, size: sizeText(total) }),
  });
  return false;
}

const newId = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 8);

/** Engine, hardware and model ready (downloads the model after asking); false with a message. */
async function ready() {
  await refresh();
  if (!status) { toast(t("ig_err_failed", { error: "status" }), "error"); return false; }
  if (!status.engine && !status.engine_download) { toast(t("ig_engine_missing"), "error", 6000); return false; }
  if (status.gate.mode === "off") { showOff(status.gate.reason); return false; }
  return (status.engine && status.model) || downloadModel();
}

/** Draw mode on/off: the button looks selected (with ✕) and the message box asks for a picture. */
function setMode(on) {
  drawMode = on;
  btn.classList.toggle("ig-on", on);
  btn.setAttribute("aria-pressed", String(on));
  btn.querySelector(".ig-x").hidden = !on;
  setLabels();
  const input = $("#input");
  if (input) {
    input.dataset.i18nPlaceholder = on ? "ig_placeholder" : "inputPlaceholder";
    input.placeholder = t(input.dataset.i18nPlaceholder);
    input.focus();
  }
}

async function toggleMode() {
  if (drawMode) { setMode(false); return; }
  if (await ready()) setMode(true);
}

/** Draw the composer's text into the current chat (a new chat when there is none). */
async function draw() {
  if (state.streaming) { toast(t("ig_busy_chat")); return; }
  const input = $("#input");
  const text = (input?.value || "").trim();
  if (!text) { toast(t("ig_need_text")); input?.focus(); return; }
  if (!(await ready())) return;

  let conv = state.current;
  const isNew = !conv;
  if (isNew) {
    const now = Date.now();
    conv = { id: newId(), title: "", model: state.model, created_at: now, updated_at: now, messages: [] };
  }
  conv.messages.push({ role: "user", content: text });
  if (!conv.title) conv.title = titleFrom(text) || "";
  input.value = "";
  input.dispatchEvent(new Event("input")); // chat: auto-grow + send button
  if (isNew) state.current = conv;
  emit("current");

  const controller = new AbortController();
  state.controller = controller;
  state.streaming = true;
  emit("streaming", true);
  // The reply shows in the chat at once, like a normal answer, and becomes the picture.
  const reply = { role: "assistant", model: status.entry.name, content: t(status.gate.mode === "cpu" ? "ig_drawing_cpu" : "ig_drawing") };
  conv.messages.push(reply);
  emit("current");
  try {
    const img = await call("POST", "/generate", { prompt: text, model: state.model || "" }, controller.signal);
    reply.content = t("ig_caption", { prompt: text });
    reply.images = [{ file: img.file, prompt: img.prompt }];
  } catch (e) {
    if (e.name === "AbortError") Object.assign(reply, { content: "", stopped: true });
    else Object.assign(reply, { content: "", error: errorText(e) });
  } finally {
    state.controller = null;
    state.streaming = false;
    emit("streaming", false);
  }
  emit("current");
  persistConversation(conv);
}

// ---------- images in the chat ----------

function preview(img) {
  openModal({
    title: t("ig_disclosure"),
    className: "wide",
    body: el("div", { class: "ig-preview" },
      el("img", { src: imageUrl(img.file), alt: img.prompt }),
      img.prompt ? el("p", { dir: "auto", class: "ig-note" }, img.prompt) : null),
  });
}

function imagesEl(list) {
  return el("div", { class: "ig-images" },
    list.map(img => el("button", { type: "button", class: "ig-image", title: t("ig_open"), "aria-label": t("ig_open"), onclick: () => preview(img) },
      el("img", { src: imageUrl(img.file), alt: img.prompt, loading: "lazy" }))),
    el("div", { class: "ig-disclosure", dir: "auto" }, t("ig_disclosure")));
}

/** Add the images under every rendered assistant message that has some. */
function decorate() {
  const msgs = state.current?.messages;
  if (!msgs) return;
  for (const node of document.querySelectorAll("#list > .msg.ai")) {
    if (node.querySelector(":scope > .ig-images")) continue;
    const list = imagesOf(msgs[Number(node.dataset.index)]);
    if (list.length) node.querySelector(":scope > .body")?.after(imagesEl(list));
  }
}

function setLabels() {
  const tip = t(drawMode ? "ig_mode_off_tip" : "ig_button_tip");
  btn.title = tip;
  btn.setAttribute("aria-label", tip);
  btn.querySelector(".ig-btn-label").textContent = t("ig_button");
}

/** In draw mode, Enter in the message box and the send button draw (not while a reply runs:
 *  the send button is then the stop button and chat.js keeps it). */
function intercept(box) {
  const take = e => { e.preventDefault(); e.stopImmediatePropagation(); draw(); };
  box.addEventListener("keydown", e => {
    if (drawMode && !state.streaming && e.target.id === "input" && e.key === "Enter" && !e.shiftKey && !e.isComposing) take(e);
  }, true);
  box.addEventListener("click", e => {
    if (drawMode && !state.streaming && e.target.closest?.("#send")) take(e);
  }, true);
}

// ---------- the Kiwi tool ----------

function toolCard(ev) {
  return el("div", { class: "kt-card" },
    el("p", {}, t("ig_tool_card")),
    el("code", { class: "kt-path", dir: "ltr" }, ev.prompt || ""),
    el("p", { class: "kt-note" }, t("ig_pause_note")));
}

export default {
  name: "imagegen",
  init() {
    registerToolView("generate_image", {
      title: () => t("ig_tool_title"),
      card: toolCard,
      yes: () => t("ig_tool_yes"),
      done: () => el("li", { dir: "auto" }, t("ig_tool_done")),
    });
    const row = $("#box .box-row");
    if (row) {
      btn = el("button", { class: "icon-btn round ig-btn", type: "button", "aria-pressed": "false" },
        el("span", { "aria-hidden": "true" }, "🎨"), el("span", { class: "ig-btn-label" }),
        el("span", { class: "ig-x", "aria-hidden": "true", hidden: true }, "✕"));
      setLabels();
      on("language", setLabels);
      btn.addEventListener("click", toggleMode);
      row.querySelector(".spacer")?.before(btn);
      intercept($("#box"));
    }
    const list = $("#list");
    if (list) new MutationObserver(decorate).observe(list, { childList: true });
  },
  async start() {
    await refresh();
  },
  onEscape() {
    if (!drawMode) return false;
    setMode(false);
    return true;
  },
};
