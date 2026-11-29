// chat.js — the conversation view and composer:
// message rendering (user bubbles, full-width assistant replies, hover actions),
// sending + NDJSON streaming over POST /api/app/engine/chat (ChatEvent lines; rAF-throttled
// painting, stop, tokens/s, a "loading the model… N s" note while a model is loaded),
// regenerate, edit-and-resend, attachments from the «+» menu and drag & drop (text files read here;
// PDF/Word text via POST /api/app/attach/extract; images resized to JPEG and sent as image parts
// to a model with the "vision" capability, else the Image item offers the catalog's vision file),
// empty state with example prompts, smart auto-scroll and a scroll-to-bottom button.
// While a reply runs the send button is a labelled «⏹ إيقاف» button; stopping before any output
// cancels the send (the message goes back to the composer). Every user message has «نسخ» and
// «✏️ تعديل» (also while a reply runs: it stops it first); ↑ in an empty composer edits the last one.
// Every reply has «💾 حفظ كملف» (Word / PDF / Markdown / text, POST /api/app/save-reply).
// Esc: stops a running generation, else leaves edit mode.
// Events: emits "ollama-maybe-down" when a reply fails because the engine/Ollama can't be reached
// (the status feature re-checks and updates the status line).
// Cross-feature deps: sidebar (persistConversation, titleFrom), models (supportsThinking,
// chatModels + openModelManager: the "no model installed" note in the empty state),
// exporter (fenceFor), assistants (prepareAssistantTurn, sourcesEl: RAG turns + sources list),
// tools (toolsFor, isToolsUnsupported, toolChat, toolsEl: Kiwi tools turns for models that can take
// them, one plain-chat retry when a template refuses tools, the "tools used" list),
// report (reportButton: «Report this response» on every answer),
// models (currentEngine, fmtSize, loadCatalog; downloads.offerVisionFile: the vision-file download;
// downloads.offerCatalog: the OCR helper download). «+» → «اقرأ النص من صورة بدقة»: POST /api/app/ocr
// (the catalog's OCR helper; works with any chat model) → the text as an attachment.
// guide (selfNote: «دليل ليمون» on a turn about Lemon, withSelf: its one system line, offToolBar),
// setup (explainNoVision: an image the model can't read → the image reader / another model / OCR).

import { state, on, emit } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, iconButton, copyText, toast, openModal } from "../../core/dom.js";
import { renderMarkdown } from "../../core/markdown.js";
import { persistConversation, titleFrom } from "../sidebar/sidebar.js";
import { supportsThinking, chatModels, openModelManager, currentEngine, fmtSize } from "../models/models.js";
import { offerVisionFile, offerCatalog } from "../models/downloads.js";
import { loadCatalog } from "../models/catalog.js";
import { fenceFor } from "../exporter/exporter.js";
import { prepareAssistantTurn, sourcesEl } from "../assistants/assistants.js";
import { toolsFor, isToolsUnsupported, toolChat, toolsEl } from "../tools/tools.js";
import { reportButton } from "../report/report.js";
import { withNotebook, updateNotebook, pauseNotebook, recallNotes, dropStaleNotebook } from "./notebook.js";
import { withMemory } from "../memory/memory.js";
import { selfNote, withSelf, offToolBar } from "../guide/guide.js";
import { explainNoVision } from "../setup/setup.js";
import { icon } from "../../core/icons.js";
import { t, registerStrings, localizeDigits } from "../../core/i18n.js";
import strings from "./strings.js";

registerStrings("chat", strings);

const MAX_FILE_BYTES = 200 * 1024;      // plain text files (read in the browser)
const MAX_DOC_BYTES = 20 * 1024 * 1024; // PDF / Word (text extracted by the server)
const MAX_TEXT_CHARS = 200_000;         // the server's cap on extracted text
const MAX_IMAGES = 4;                   // per message (each save re-sends the whole conversation)
const IMAGE_MAX_PX = 1568;              // long side of an attached image
const DOC_EXTS = ["pdf", "docx"];
const IMAGE_EXTS = ["png", "jpg", "jpeg", "webp"];
const STICK_PX = 120;      // "near bottom" threshold for auto-scroll
const MAX_INPUT_PX = 240;  // composer auto-grow limit

let listEl, msgsEl, inputEl, sendBtn, chipsEl, boxEl;
let stickToBottom = true;
let running = null; // the running generate() promise (edit while streaming waits for it)
let relabelAfterStream = false; // language changed mid-stream: re-render once the reply ends

// ---------- pure helpers ----------

/** True for an image attachment (`{ name, kind: "image", data }`). Pure. */
export const isImageAttachment = a => a?.kind === "image";

/** User text + text attachments in the form sent to the model (images go as separate parts). */
export function withAttachments(content, attachments) {
  let s = content || "";
  for (const a of attachments || []) {
    if (isImageAttachment(a)) continue;
    const f = fenceFor(a.content);
    s += `\n\n--- ${t("fileHeader")}: ${a.name} ---\n${f}\n${a.content}\n${f}`;
  }
  return s;
}

/** A user message's `content`: text, or OpenAI parts (text + data-URL images) when `vision`. Pure. */
export function userContent(m, vision) {
  const text = withAttachments(m.content, m.attachments);
  const images = vision ? (m.attachments || []).filter(isImageAttachment) : [];
  if (!images.length) return text;
  return [{ type: "text", text }, ...images.map(a => ({ type: "image_url", image_url: { url: a.data } }))];
}

/**
 * Stored messages → chat messages (system prompt first). Images are sent only when `vision`
 * (the model can see them); otherwise they are left out, so older chats keep working.
 */
export function buildChatMessages(messages, systemPrompt, vision = false) {
  const out = [];
  if (systemPrompt && systemPrompt.trim()) out.push({ role: "system", content: systemPrompt });
  for (const m of messages) {
    if (m.role === "assistant" && Array.isArray(m.tool_messages)) out.push(...m.tool_messages); // tools: calls + results
    if (m.role === "assistant" && !m.content) continue; // failed/empty replies
    out.push({ role: m.role, content: m.role === "user" ? userContent(m, vision) : m.content });
  }
  return out;
}

/** Can `model` see images? Its capabilities include "vision" (llama: its projector file is present). */
export const canSee = model => !!model && (state.caps[model] || []).includes("vision");

/** Width and height scaled so the long side is at most `max` (never enlarged). Pure. */
export function fitSize(w, h, max = IMAGE_MAX_PX) {
  const s = Math.min(1, max / Math.max(w, h, 1));
  return [Math.max(1, Math.round(w * s)), Math.max(1, Math.round(h * s))];
}

/** Lowercased extension of a file name ("" if none). Pure. */
export const extOf = name => (/\.([^.\\/]+)$/.exec(name || "")?.[1] || "").toLowerCase();

/** How an attached file is read: "image" | "doc" (PDF/Word, on the server) | "text". Pure. */
export function fileKind(file) {
  const ext = extOf(file.name);
  if (/^image\/(png|jpeg|webp)$/.test(file.type || "") || IMAGE_EXTS.includes(ext)) return "image";
  return DOC_EXTS.includes(ext) ? "doc" : "text";
}

/** Human-readable size: bytes below 1 KB, else KB with one decimal. Pure. */
export const formatSize = bytes => localizeDigits(bytes < 1024 ? `${bytes} B` : `${(bytes / 1024).toFixed(1)} KB`);

/**
 * Decode a text file's bytes. UTF-8 first; if that gives many U+FFFD and the bytes look like
 * Windows ANSI Arabic (Windows-1256, common for files saved by older Arabic Windows tools),
 * decode as Windows-1256 instead. Returns null for binary / undecodable content. Pure.
 */
export function decodeText(bytes) {
  const utf8 = new TextDecoder("utf-8").decode(bytes);
  if (utf8.includes("\u0000")) return null;
  const tooMany = s => (s.match(/�/g) || []).length > Math.max(8, s.length / 100);
  if (!tooMany(utf8)) return utf8.replace(/^﻿/, "");
  let ansi;
  try { ansi = new TextDecoder("windows-1256").decode(bytes); } catch { return null; }
  const high = bytes.reduce((n, b) => n + (b >= 0x80 ? 1 : 0), 0);
  const arabic = (ansi.match(/[؀-ۿ]/g) || []).length;
  return high && arabic >= high * 0.5 && !tooMany(ansi) ? ansi : null;
}

/** Friendly text for a failed reply; also signals the status feature when the backend looks down. */
function replyError(e, model) {
  const msg = String(e?.message || e || "");
  const known = { engine_missing: "errEngineMissing", engine_start: "errEngineStart", model_not_found: "errModelMissing" }[e?.code];
  if (known) {
    if (e.code !== "model_not_found") emit("ollama-maybe-down");
    return t(known, { model: model || "" });
  }
  if (e?.code === "ollama_unreachable" || e?.status === 502 ||
      /ollama_unreachable|not reachable|غير متاح|failed to fetch|network ?error|connection refused/i.test(msg)) {
    emit("ollama-maybe-down");
    return t("errOllamaDown");
  }
  if (/does not support (chat|generate)/i.test(msg)) return t("errNoChatSupport", { model: model || "" });
  if (/context_too_long/.test(msg)) return t("errContextTooLong");
  if (/tool_args_invalid|Failed to parse tool call arguments/.test(msg)) return t("errToolArgs");
  return t("errorPrefix") + msg;
}

const newId = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 8);

function createConversation() {
  const now = Date.now();
  return { id: newId(), title: "", model: state.model, created_at: now, updated_at: now, messages: [] };
}

// ---------- init ----------

export function initChat() {
  listEl = $("#list");
  msgsEl = $("#msgs");
  inputEl = $("#input");
  sendBtn = $("#send");
  chipsEl = $("#chips");
  boxEl = $("#box");

  inputEl.addEventListener("input", () => { autoGrow(); updateSendButton(); });
  inputEl.addEventListener("keydown", e => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      if (!state.streaming) send();
      else if (inputEl.value.trim()) toast(t("chat_waitOrStop"));
    } else if (e.key === "ArrowUp" && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.isComposing &&
               !inputEl.value && !state.pendingAttachments.length && state.editIndex == null) {
      const i = state.current?.messages.findLastIndex(m => m.role === "user") ?? -1;
      if (i >= 0) { e.preventDefault(); startEdit(i); }
    }
  });
  sendBtn.addEventListener("click", () => (state.streaming ? stopGeneration() : send()));

  setupPlusMenu();
  $("#cancelEdit").addEventListener("click", () => cancelEdit(true));
  $("#toBottom").addEventListener("click", () => { stickToBottom = true; scrollToBottom(true, true); });

  msgsEl.addEventListener("scroll", () => {
    stickToBottom = distanceFromBottom() < STICK_PX;
    updateToBottomButton();
  }, { passive: true });

  setupDragAndDrop();
  document.addEventListener("mousedown", e => {
    if (saveMenu && !saveMenu.contains(e.target) && !saveMenu.owner.contains(e.target)) closeSaveMenu();
  });
  renderExamples();
  // Empty state with no chat model installed: say so and offer Models (instead of the examples).
  $("#greeting").append(el("div", { id: "noModelNote", class: "no-model-note", hidden: true },
    el("p", { dir: "auto", "data-i18n": "chat_noModelText" }, t("chat_noModelText")),
    el("button", { type: "button", class: "btn primary", "data-i18n": "chat_openModels", onclick: () => openModelManager() }, t("chat_openModels"))));
  on("models", updateNoModelNote);

  on("current", () => { cancelEdit(false); renderConversation(); });
  on("current-title", renderTitle);
  on("streaming", updateSendButton);
  on("focus-composer", () => inputEl.focus());
  on("language", () => {
    renderExamples();
    updateSendButton();
    // Re-render messages (code-block buttons, action tooltips) unless a reply is streaming.
    if (state.streaming) { relabelAfterStream = true; renderTitle(); }
    else rerenderKeepingScroll();
  });

  renderConversation();
  updateSendButton();
}

// ---------- rendering ----------

function renderTitle() {
  $("#convTitle").textContent = state.current?.title || "";
  document.title = state.current?.title ? `${state.current.title} — ${t("appTitle")}` : t("appTitle");
}

/** Full re-render of the current conversation (or the empty state). */
export function renderConversation() {
  const conv = state.current;
  const empty = !conv || !conv.messages.length;
  $("#main").classList.toggle("is-empty", empty);
  renderTitle();
  if (empty) { listEl.replaceChildren(); updateToBottomButton(); return; }
  listEl.replaceChildren(...conv.messages.map((m, i) => messageEl(m, i, conv)));
  stickToBottom = true;
  scrollToBottom(true);
}

/** Re-render the conversation (e.g. new UI language) without jumping the scroll position. */
function rerenderKeepingScroll() {
  const top = msgsEl.scrollTop;
  renderConversation();
  msgsEl.scrollTop = top;
}

/** Show the "no model" note once the model list loaded (backend up) and has no chat model. */
function updateNoModelNote() {
  const none = !$("#modelBtn").disabled && !chatModels().length;
  $("#noModelNote").hidden = !none;
  $("#main").classList.toggle("no-model", none);
}

function renderExamples() {
  const box = $("#examples");
  box.replaceChildren(...t("examples").map(ex => el("button", {
    type: "button",
    class: "example",
    onclick: () => { if (!state.streaming) send(ex.text); },
  }, el("span", { class: "ex-title" }, ex.title), el("span", { class: "ex-text", dir: "auto" }, ex.text))));
}

function attachmentChip(a, onRemove) {
  if (isImageAttachment(a)) {
    return el("span", { class: "chip chip-img", title: a.name },
      el("button", { type: "button", class: "chip-thumb", "aria-label": a.name, onclick: () => previewAttachment(a) },
        el("img", { src: a.data, alt: a.name })),
      onRemove && iconButton("x", t("removeAttachment"), onRemove, "chip-x"));
  }
  return el("span", { class: "chip", title: a.truncated ? `${a.name} — ${t("attach_truncatedTip", { n: localizeDigits(MAX_TEXT_CHARS / 1000) })}` : a.name },
    el("span", { class: "chip-icon", html: icon("file", 14) }),
    el("button", { type: "button", class: "chip-name", dir: "auto", onclick: () => previewAttachment(a) }, a.name),
    a.truncated ? el("span", { class: "chip-cut" }, t("attach_truncated")) : null,
    el("span", { class: "chip-size", dir: "ltr" }, formatSize(new Blob([a.content]).size)),
    onRemove && iconButton("x", t("removeAttachment"), onRemove, "chip-x"));
}

function previewAttachment(a) {
  if (isImageAttachment(a)) {
    openModal({ title: a.name, className: "wide", body: el("img", { class: "attach-preview", src: a.data, alt: a.name }) });
    return;
  }
  openModal({
    title: a.name,
    className: "wide",
    body: el("div", { class: "codebox", dir: "ltr" }, el("pre", {}, el("code", {}, a.content))),
  });
}

/** Build one message element. `streaming` omits the action row. */
function messageEl(m, index, conv, streaming = false) {
  if (m.role === "user") {
    const images = (m.attachments || []).filter(isImageAttachment);
    const files = (m.attachments || []).filter(a => !isImageAttachment(a));
    const node = el("div", { class: "msg user", dataset: { index } },
      images.length ? el("div", { class: "msg-images" }, images.map(a =>
        el("button", { type: "button", class: "msg-image", "aria-label": a.name, title: a.name, onclick: () => previewAttachment(a) },
          el("img", { src: a.data, alt: a.name, loading: "lazy" })))) : null,
      files.length ? el("div", { class: "msg-chips" }, files.map(a => attachmentChip(a))) : null,
      m.content ? el("div", { class: "bubble", dir: "auto" }, m.content) : null,
      el("div", { class: "actions" },
        iconButton("copy", t("copy"), e => copyWithFeedback(e.currentTarget, userCopyText(m)), "icon-btn copy-btn"),
        el("button", { type: "button", class: "act-btn edit-btn", title: t("chat_editTip"), onclick: () => startEdit(index) },
          el("span", { html: icon("edit", 15) }), el("span", {}, t("edit")))));
    return node;
  }
  const body = el("div", { class: "body" });
  fillAssistant(body, m, streaming);
  const isLast = index === conv.messages.length - 1;
  return el("div", { class: "msg ai", dataset: { index } },
    body,
    streaming ? null : sourcesEl(m.sources), // assistants: collapsible "Sources" list
    streaming ? null : toolsEl(m.tools), // tools: collapsible "Tools used" list
    streaming ? null : el("div", { class: "actions" },
      m.content ? iconButton("copy", t("copy"), e => copyWithFeedback(e.currentTarget, m.content)) : null,
      m.content ? saveButton(m, conv) : null,
      reportButton(m),
      isLast ? iconButton("refresh", t("regenerate"), regenerate) : null,
      el("span", { class: "meta", dir: "ltr" }, [m.model, m.stats && localizeDigits(m.stats)].filter(Boolean).join(" · ")),
      m.stopped ? el("span", { class: "meta stopped" }, t("stopped")) : null));
}

/** What «نسخ» on a user message copies: its text and the names of its attachments. Pure. */
export function userCopyText(m) {
  const names = (m.attachments || []).map(a => a.name).filter(Boolean);
  return [m.content || "", ...names.map(n => `📎 ${n}`)].filter(Boolean).join("\n");
}

// ---------- «حفظ كملف» ----------

let saveMenu = null; // the open menu (one at a time)

function closeSaveMenu() {
  if (!saveMenu) return false;
  saveMenu.remove();
  saveMenu.owner?.setAttribute("aria-expanded", "false");
  saveMenu = null;
  return true;
}

/** File name part for a saved reply: its first heading, else the chat title. Pure. */
export function replyTitle(content, fallback) {
  const h = /^\s{0,3}#{1,6}\s+(.+?)\s*#*\s*$/m.exec(content || "")?.[1];
  return (h || fallback || "").replace(/[*_`]/g, "").trim().slice(0, 120);
}

function saveButton(m, conv) {
  const btn = el("button", { type: "button", class: "act-btn save-btn", "aria-haspopup": "menu", "aria-expanded": "false", title: t("save_button") },
    el("span", { html: icon("download", 15) }), el("span", {}, t("save_button")));
  btn.addEventListener("click", () => {
    const wasMine = saveMenu?.owner === btn;
    closeSaveMenu();
    if (wasMine) return;
    const item = (fmt, key) => el("button", { type: "button", class: "plus-item", role: "menuitem", onclick: () => { closeSaveMenu(); saveReplyAs(m, conv, fmt); } },
      el("span", { class: "plus-ic", html: icon("file", 16) }), el("span", {}, t(key)));
    saveMenu = el("div", { class: "plus-menu save-menu", role: "menu" },
      item("docx", "save_docx"), item("pdf", "save_pdf"), item("md", "save_md"), item("txt", "save_txt"));
    saveMenu.owner = btn;
    btn.setAttribute("aria-expanded", "true");
    btn.after(saveMenu);
    saveMenu.querySelector("button")?.focus();
  });
  return btn;
}

async function saveReplyAs(m, conv, format) {
  const title = replyTitle(m.content, conv?.title);
  const body = { format, title };
  if (format === "pdf") {
    const box = el("div", { html: renderMarkdown(m.content) });
    box.querySelectorAll(".codebar").forEach(n => n.remove());
    body.html = box.innerHTML;
  } else body.markdown = m.content;
  toast(t("save_saving"), "info", 1500);
  try {
    const r = await api.saveReply(body);
    const name = String(r.path).split(/[\\/]/).pop();
    toast(el("span", {}, t("save_done", { name }), " ",
      el("button", { type: "button", class: "link-btn", onclick: () => api.revealSavedReply(r.path).catch(() => {}) }, t("save_open"))),
      "success", 8000);
  } catch (e) {
    toast(e?.code === "pdf_unavailable" ? t("save_noPdf") : t("save_failed", { error: e?.message || e }), "error", 8000);
  }
}

/**
 * (Re)fill an assistant body. The <details> thinking box is kept between
 * frames so the user's open/closed choice survives streaming updates.
 */
function fillAssistant(body, m, streaming) {
  let think = body.querySelector(":scope > details.think");
  if (m.thinking?.trim()) { // never an empty box (whitespace-only reasoning, or stopped before any)
    if (!think) {
      think = el("details", { class: "think" },
        el("summary", {}, el("span", { class: "think-ic", html: icon("bulb", 15) }), el("span", { class: "think-label" })),
        el("div", { class: "think-text", dir: "auto" }));
      think.open = !!streaming;
      body.prepend(think);
    }
    think.querySelector(".think-label").textContent = streaming && !m.content ? t("thinkingLive") : t("thinking");
    think.querySelector(".think-text").textContent = m.thinking;
    if (streaming && m.content && !think.dataset.autoClosed) { think.open = false; think.dataset.autoClosed = "1"; }
  } else if (think) {
    think.remove();
  }

  let content = body.querySelector(":scope > .content");
  if (!content) { content = el("div", { class: "content" }); body.append(content); }
  content.innerHTML = renderMarkdown(m.content || ""); // renderMarkdown escapes all text
  if (m.error) content.append(el("p", { class: "errmsg", dir: "auto" }, m.error));
  // Loading a model into memory can take from ~2 s (first GPU run) to minutes (large models).
  if (streaming && m.loadingSince && !m.content && !m.thinking) {
    const secs = Math.floor((Date.now() - m.loadingSince) / 1000);
    content.append(el("p", { class: "loading-note muted", dir: "auto" },
      secs >= 1 ? t("loadingModelFor", { s: localizeDigits(secs) }) : t("loadingModel")));
  }
  if (streaming) appendCursor(content, !m.content && !m.thinking);
}

/** Put the blinking cursor at the end of the last rendered block. */
function appendCursor(content, waiting) {
  let target = content.lastElementChild;
  if (target?.classList.contains("codebox")) target = target.querySelector("code");
  else {
    while (target?.lastElementChild && /^(UL|OL|LI|BLOCKQUOTE|DIV|TABLE|TBODY|TR)$/.test(target.tagName)) {
      target = target.lastElementChild;
    }
  }
  (target || content).append(el("span", { class: waiting ? "cursor waiting" : "cursor" }));
}

async function copyWithFeedback(btn, text) {
  const ok = await copyText(text);
  if (!ok) { toast(t("copyFailed"), "error"); return; }
  btn.innerHTML = icon("check");
  btn.classList.add("done");
  setTimeout(() => { btn.innerHTML = icon("copy"); btn.classList.remove("done"); }, 1400);
}

// ---------- scrolling ----------

const distanceFromBottom = () => msgsEl.scrollHeight - msgsEl.scrollTop - msgsEl.clientHeight;

function scrollToBottom(force = false, smooth = false) {
  if (force || stickToBottom) msgsEl.scrollTo({ top: msgsEl.scrollHeight, behavior: smooth ? "smooth" : "auto" });
  updateToBottomButton();
}

function updateToBottomButton() {
  const show = !$("#main").classList.contains("is-empty") && distanceFromBottom() > STICK_PX * 2;
  $("#toBottom").classList.toggle("show", show);
}

// ---------- composer ----------

function autoGrow() {
  inputEl.style.height = "auto";
  inputEl.style.height = Math.min(inputEl.scrollHeight, MAX_INPUT_PX) + "px";
}

function updateSendButton() {
  const streaming = state.streaming;
  sendBtn.classList.toggle("stop", streaming);
  sendBtn.innerHTML = streaming ? `${icon("stop", 16)}<span class="send-label"></span>` : icon("arrowUp", 18);
  if (streaming) sendBtn.querySelector(".send-label").textContent = t("stop");
  sendBtn.title = streaming ? t("chat_stopTip") : t("send");
  sendBtn.setAttribute("aria-label", streaming ? t("stop") : t("send"));
  sendBtn.disabled = !streaming && !inputEl.value.trim() && !state.pendingAttachments.length;
  document.body.classList.toggle("streaming", streaming);
}

function renderChips() {
  chipsEl.replaceChildren(...state.pendingAttachments.map((a, i) =>
    attachmentChip(a, () => { state.pendingAttachments.splice(i, 1); renderChips(); updateSendButton(); })));
  chipsEl.hidden = !state.pendingAttachments.length;
}

function setComposer(text, attachments = []) {
  inputEl.value = text;
  state.pendingAttachments = attachments.map(a => ({ ...a }));
  renderChips();
  autoGrow();
  updateSendButton();
}

// ---------- attachments ----------

const readBytes = file => file.arrayBuffer().then(b => new Uint8Array(b));

/** A picked image → JPEG data URL, long side ≤ IMAGE_MAX_PX, transparency on white. */
async function imageToJpeg(file) {
  const bmp = await createImageBitmap(file);
  const [w, h] = fitSize(bmp.width, bmp.height);
  const canvas = el("canvas", { width: w, height: h });
  const g = canvas.getContext("2d");
  g.fillStyle = "#fff";
  g.fillRect(0, 0, w, h);
  g.drawImage(bmp, 0, 0, w, h);
  bmp.close?.();
  return canvas.toDataURL("image/jpeg", 0.85);
}

/** Read one picked/dropped file into an attachment, or toast why not (returns null). */
async function readAttachment(file) {
  const kind = fileKind(file);
  try {
    if (kind === "image") {
      if (!canSee(state.model)) { toast(t("attach_noVision"), "error", 6000); return null; }
      if (state.pendingAttachments.filter(isImageAttachment).length >= MAX_IMAGES) {
        toast(t("attach_tooManyImages", { n: localizeDigits(MAX_IMAGES) }), "error"); return null;
      }
      return { name: file.name, kind: "image", data: await imageToJpeg(file) };
    }
    if (kind === "doc") {
      if (file.size > MAX_DOC_BYTES) { toast(t("attach_tooBigMB", { name: file.name, limit: localizeDigits(MAX_DOC_BYTES / 1024 / 1024) }), "error"); return null; }
      const r = await api.extractAttachment(file.name, file);
      const a = { name: file.name, content: r.text };
      if (r.truncated) a.truncated = true;
      return a;
    }
    if (file.size > MAX_FILE_BYTES) { toast(t("fileTooBig", { name: file.name, limit: MAX_FILE_BYTES / 1024 }), "error"); return null; }
    const text = decodeText(await readBytes(file));
    if (text == null) { toast(t("fileNotText", { name: file.name }), "error", 6000); return null; }
    return { name: file.name, content: text };
  } catch (e) {
    const key = { no_text: "attach_noText", unsupported: "attach_unsupported" }[e?.code];
    toast(t(key || (kind === "image" ? "attach_imageFailed" : "fileReadFailed"), { name: file.name }), "error", 6000);
    return null;
  }
}

/** Catalog id of the OCR helper (src/server/routes/ocr.rs). */
const OCR_ID = "nuqta-ocr-4b";

/** «اقرأ النص من صورة بدقة»: each picked image → its text (the OCR helper) as a text attachment. */
async function addOcrFiles(fileList) {
  for (const file of fileList || []) {
    if (fileKind(file) !== "image") { toast(t("attach_unsupported", { name: file.name }), "error"); continue; }
    toast(t("attach_ocrReading", { name: file.name }), "info", 8000);
    try {
      const res = await fetch("/api/app/ocr", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ image: await imageToJpeg(file) }) });
      const j = await res.json().catch(() => ({}));
      if (!res.ok) throw Object.assign(new Error(j.error || `HTTP ${res.status}`), { code: j.code });
      if (!j.text?.trim()) { toast(t("attach_ocrEmpty", { name: file.name }), "error", 6000); continue; }
      state.pendingAttachments.push({ name: t("attach_ocrName", { name: file.name }), content: j.text });
      renderChips();
    } catch (e) {
      if (e.code === "ocr_model_missing") { await offerOcrModel(); return; }
      toast(t("attach_ocrFailed", { name: file.name, error: e.message }), "error", 8000);
    }
  }
  updateSendButton();
  inputEl.focus();
}

/** Offer the OCR helper's download (background manager). False when it is installed or unknown. */
const offerOcrModel = () => offerCatalog(OCR_ID, { title: t("attach_ocrDlTitle"), text: t("attach_ocrDlText") });

/** Read dropped/picked files: text (≤200 KB), PDF/Word (text from the server), images (vision models). */
export async function addFiles(fileList) {
  const unreadable = []; // images the current model can't see: one explanation for all of them
  for (const file of fileList || []) {
    if (fileKind(file) === "image" && !canSee(state.model)) { unreadable.push(file); continue; }
    const a = await readAttachment(file);
    if (a) { state.pendingAttachments.push(a); renderChips(); }
  }
  if (unreadable.length) explainNoVision({ readText: () => addOcrFiles(unreadable) });
  renderChips();
  updateSendButton();
  inputEl.focus();
}

// ---------- «+» menu ----------

let plusBtn, plusMenu, imageItem, visionNote, ocrInput;

function setupPlusMenu() {
  plusBtn = $("#attachBtn");
  const fileInput = $("#fileInput");
  const imageInput = el("input", { type: "file", multiple: true, hidden: true, accept: ".png,.jpg,.jpeg,.webp,image/png,image/jpeg,image/webp" });
  ocrInput = el("input", { type: "file", multiple: true, hidden: true, accept: imageInput.accept });
  fileInput.after(imageInput, ocrInput);
  ocrInput.addEventListener("change", e => { addOcrFiles([...e.target.files]); e.target.value = ""; });
  // Copy the FileList first: clearing the input empties the live list while addFiles still awaits.
  for (const input of [fileInput, imageInput]) {
    input.addEventListener("change", e => { addFiles([...e.target.files]); e.target.value = ""; });
  }

  const item = (iconName, key, subKey, onClick) => el("button", { type: "button", class: "plus-item", role: "menuitem", tabindex: "-1", onclick: onClick },
    el("span", { class: "plus-ic", html: icon(iconName, 18) }),
    el("span", { class: "plus-text" }, el("span", { "data-i18n": key }, t(key)), el("small", { "data-i18n": subKey }, t(subKey))));
  const fileItem = item("file", "attach_file", "attach_fileSub", () => { closePlusMenu(); fileInput.click(); });
  imageItem = item("image", "attach_image", "attach_imageSub", () => {
    if (imageItem.getAttribute("aria-disabled") === "true") { closePlusMenu(false); explainNoVision({ readText: () => ocrInput.click() }); return; }
    closePlusMenu();
    imageInput.click();
  });
  visionNote = el("div", { class: "plus-note", dir: "auto", hidden: true });
  // Not installed yet: offer the download instead of the file picker.
  const ocrItem = item("search", "attach_ocr", "attach_ocrSub", async () => {
    closePlusMenu(false);
    if (!(await offerOcrModel())) ocrInput.click();
  });
  plusMenu = el("div", { id: "plusMenu", class: "plus-menu", role: "menu", hidden: true, "aria-labelledby": "attachBtn" },
    fileItem, imageItem, visionNote, ocrItem);
  boxEl.append(plusMenu);

  plusBtn.setAttribute("aria-haspopup", "menu");
  plusBtn.setAttribute("aria-expanded", "false");
  plusBtn.setAttribute("aria-controls", "plusMenu");
  plusBtn.addEventListener("click", () => (plusMenu.hidden ? openPlusMenu() : closePlusMenu()));
  plusMenu.addEventListener("keydown", e => {
    const items = [...plusMenu.querySelectorAll('[role="menuitem"]')];
    const i = items.indexOf(document.activeElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      items[(i + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
    } else if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      items[e.key === "Home" ? 0 : items.length - 1].focus();
    } else if (e.key === "Tab") closePlusMenu(false);
  });
  document.addEventListener("mousedown", e => {
    if (!plusMenu.hidden && !plusMenu.contains(e.target) && !plusBtn.contains(e.target)) closePlusMenu(false);
  });
}

function openPlusMenu() {
  updateVisionItem();
  plusMenu.hidden = false;
  plusBtn.setAttribute("aria-expanded", "true");
  plusMenu.querySelector('[role="menuitem"]')?.focus();
}

/** Close the menu; `refocus` gives focus back to the «+» button. Returns true if it was open. */
function closePlusMenu(refocus = true) {
  if (!plusMenu || plusMenu.hidden) return false;
  plusMenu.hidden = true;
  plusBtn.setAttribute("aria-expanded", "false");
  if (refocus) plusBtn.focus();
  return true;
}

/** Image item: on for a model that can see; else disabled with a hint (and the catalog's vision file). */
function updateVisionItem() {
  const ok = canSee(state.model);
  imageItem.setAttribute("aria-disabled", ok ? "false" : "true");
  imageItem.classList.toggle("disabled", !ok);
  visionNote.hidden = ok;
  if (ok) return;
  visionNote.replaceChildren(el("span", {}, t(state.model ? "attach_noVision" : "noModelSelected")));
  imageItem.setAttribute("aria-describedby", "plusVisionNote");
  visionNote.id = "plusVisionNote";
  const model = state.model;
  if (!model || currentEngine() !== "llama") return;
  loadCatalog().then(cat => {
    const entry = cat?.entries?.find(e => e.mmproj && e.model.file.toLowerCase() === model.toLowerCase());
    if (!entry || state.model !== model || plusMenu.hidden) return;
    visionNote.append(el("button", { type: "button", class: "link-btn plus-get", role: "menuitem", tabindex: "-1", onclick: () => getVisionFile(entry) },
      t("attach_getVision", { size: `⁦${fmtSize(entry.mmproj.size)}⁩` })));
  }).catch(() => {});
}

/** Offer the vision file of `entry` (one small dialog; it downloads in the background, models/downloads.js). */
function getVisionFile(entry) {
  closePlusMenu(false);
  offerVisionFile(entry.model.file);
}

function setupDragAndDrop() {
  // Never let a stray drop navigate the WebView away from the app.
  window.addEventListener("dragover", e => e.preventDefault());
  window.addEventListener("drop", e => e.preventDefault());
  let depth = 0;
  const hasFiles = e => [...(e.dataTransfer?.types || [])].includes("Files");
  boxEl.addEventListener("dragenter", e => { if (!hasFiles(e)) return; depth++; boxEl.classList.add("drag"); });
  boxEl.addEventListener("dragleave", () => { if (--depth <= 0) { depth = 0; boxEl.classList.remove("drag"); } });
  boxEl.addEventListener("drop", e => {
    e.preventDefault();
    depth = 0;
    boxEl.classList.remove("drag");
    if (e.dataTransfer?.files?.length) addFiles(e.dataTransfer.files);
  });
}

// ---------- edit ----------

/** Edit a user message (a running reply is stopped first; a cancelled send needs no edit). */
async function startEdit(index) {
  const conv = state.current;
  const m = conv?.messages[index];
  if (!m) return;
  if (state.streaming) {
    stopGeneration();
    await running?.catch(() => {});
    // Stopped before any output: the send was cancelled and the text is in the composer already.
    if (state.current !== conv || conv.messages[index] !== m) { inputEl.focus(); return; }
  }
  state.editIndex = index;
  setComposer(m.content || "", m.attachments || []);
  $("#editBar").hidden = false;
  listEl.querySelectorAll(".msg.editing").forEach(n => n.classList.remove("editing"));
  listEl.querySelector(`.msg[data-index="${index}"]`)?.classList.add("editing");
  inputEl.focus();
}

/** Leave edit mode; `clear` also empties the composer. */
export function cancelEdit(clear) {
  if (state.editIndex == null) return;
  state.editIndex = null;
  $("#editBar").hidden = true;
  listEl.querySelectorAll(".msg.editing").forEach(n => n.classList.remove("editing"));
  if (clear) setComposer("");
}

// ---------- send / generate ----------

/** Send the composer contents (or `presetText`, e.g. an example prompt). */
export async function send(presetText) {
  if (state.streaming) return;
  const text = (presetText ?? inputEl.value).trim();
  const attachments = presetText != null ? [] : state.pendingAttachments;
  if (!text && !attachments.length) return;
  if (!state.model) { toast(t("noModelSelected"), "error"); return; }
  if (attachments.some(isImageAttachment) && !canSee(state.model)) { explainNoVision({ readText: () => ocrInput.click() }); return; }

  let conv = state.current;
  const isNew = !conv;
  if (isNew) conv = createConversation();
  if (isNew && state.assistantId) conv.assistant_id = state.assistantId; // assistants: bind the new chat
  const editing = isNew ? null : state.editIndex;
  if (editing != null) { conv.messages = conv.messages.slice(0, editing); dropStaleNotebook(conv); }
  state.editIndex = null;
  $("#editBar").hidden = true;

  // Editing the first message of a chat whose title came from it (not renamed): retitle it.
  if (editing === 0 && !conv.title_custom) conv.title = "";
  const userMsg = { role: "user", content: text };
  if (attachments.length) userMsg.attachments = attachments.map(a => ({ ...a }));
  conv.messages.push(userMsg);
  if (!conv.title) conv.title = titleFrom(text || attachments[0]?.name) || t("untitled");

  setComposer("");
  offToolBar(text).catch(() => {});
  if (isNew) { state.current = conv; emit("current"); } // also renders
  else renderConversation();
  persistConversation(conv);
  await track(generate(conv, true));
}

/** Remember the running generate() so an edit can wait for it to finish. */
async function track(p) {
  running = p;
  try { await p; } finally { if (running === p) running = null; }
}

/** Drop the last assistant reply and generate it again. */
export async function regenerate() {
  const conv = state.current;
  if (state.streaming || !conv) return;
  if (!state.model) { toast(t("noModelSelected"), "error"); return; }
  if (conv.messages.at(-1)?.role === "assistant") conv.messages.pop();
  if (!conv.messages.length) return;
  listEl.lastElementChild?.classList.contains("ai") && listEl.lastElementChild.remove();
  await track(generate(conv));
}

/** Abort the running generation (no-op if idle). Returns true if it stopped one. */
export function stopGeneration() {
  if (!state.controller) return false;
  state.controller.abort();
  return true;
}

/** `fromSend`: stopping before any output cancels the send (the text goes back to the composer). */
async function generate(conv, fromSend = false) {
  pauseNotebook(); // the reply has priority on the engine
  const model = state.model;
  const s = state.settings || {};
  // «دفتر ليمون»: older messages may be folded into conv.notebook (notebook.js).
  let recalled = ""; // exact old passages for this question (filled below, notebook chats only)
  let selfText = ""; // «دليل ليمون» for a question about Lemon (guide.js), on the same user turn
  // Recalled passages ride on the newest user turn, not in the system prompt, so the cached
  // prompt prefix (system + notebook + history) stays the same from one turn to the next.
  const toSend = (system, m) => {
    const nb = withNotebook(conv, system);
    const out = buildChatMessages(nb.messages, nb.system, canSee(m));
    const i = out.findLastIndex(x => x.role === "user");
    const note = (recalled ? `\n\n(Passages from earlier in this chat that may help:\n${recalled})` : "") + (selfText ? `\n\n${selfText}` : "");
    if (note && i >= 0) {
      const c = out[i].content;
      out[i] = { ...out[i], content: typeof c === "string" ? c + note : [...c, { type: "text", text: note }] };
    }
    return out;
  };
  const payload = {
    model,
    messages: toSend(withSelf(withMemory(s.system_prompt)), model),
    temperature: Number(s.temperature ?? 0.7),
    num_ctx: Number(s.num_ctx ?? 8192),
  };
  if (supportsThinking(model)) payload.think = !!s.think;

  const ai = { role: "assistant", model, content: "", thinking: "" };
  conv.messages.push(ai);
  conv.model = model;
  const index = conv.messages.length - 1;
  const aiEl = messageEl(ai, index, conv, true);
  const body = aiEl.querySelector(".body");
  listEl.append(aiEl);
  stickToBottom = true;
  scrollToBottom(true);

  const controller = new AbortController();
  state.controller = controller;
  state.streaming = true;
  emit("streaming", true);

  // rAF-throttled painting; `finished` guarantees no late frame re-adds the cursor.
  let frame = 0;
  let finished = false;
  let loadingTimer = 0;
  const paint = () => {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (finished) return;
      fillAssistant(body, ai, true);
      scrollToBottom();
    });
  };

  let rag = null;
  let useTools = false; // this turn goes through the Kiwi tools route (decided once rag is known)
  try {
    recalled = await recallNotes(conv, controller.signal);
    const lastUser = conv.messages.findLast(x => x.role === "user");
    selfText = lastUser ? await selfNote(lastUser.content || "").catch(() => "") : "";
    if (recalled || selfText) payload.messages = toSend(withSelf(withMemory(s.system_prompt)), model);
    // Assistants (RAG): retrieve knowledge and use the assistant's system prompt/model (features/assistants).
    rag = conv.assistant_id ? await prepareAssistantTurn(conv, controller.signal) : null;
    if (rag) {
      if (rag.model) {
        payload.model = ai.model = conv.model = rag.model;
        payload.think = supportsThinking(rag.model) ? !!s.think : undefined;
      }
      payload.messages = toSend(rag.system, payload.model); // the empty `ai` is skipped
      if (rag.sources.length) ai.sources = rag.sources;
      // assistants (deep understanding): per-assistant context length and thinking switch
      if (rag.num_ctx) payload.num_ctx = rag.num_ctx;
      if (typeof rag.think === "boolean" && supportsThinking(payload.model)) payload.think = rag.think;
    }
    // Kiwi tools (features/tools): not in assistant chats, only for models that can take them.
    useTools = !rag && toolsFor(payload.model);
    const consume = async events => { // paints the reply as its events arrive
      for await (const ev of events) {
        if (ev.type === "loading") {
          ai.loadingSince = Date.now();
          loadingTimer = setInterval(paint, 1000);
        } else if (ev.type === "content") ai.content += ev.text || "";
        else if (ev.type === "reasoning") ai.thinking += ev.text || "";
        else if (ev.type === "done") {
          const tps = Number(ev.timings?.predicted_per_second);
          if (tps > 0) ai.stats = `${tps.toFixed(1)} tokens/s`;
        }
        if (ev.type !== "loading" && loadingTimer) { clearInterval(loadingTimer); loadingTimer = 0; }
        paint();
      }
    };
    if (!useTools) await consume(api.chatStream(payload, controller.signal));
    else {
      try {
        await consume(toolChat({ ...payload, conversation_id: conv.id }, ai, controller.signal));
      } catch (e) {
        // The model's template cannot take tools: answer this turn once without them.
        if (!isToolsUnsupported(e) || ai.content || ai.thinking || ai.tools?.length) throw e;
        useTools = false;
        if (loadingTimer) { clearInterval(loadingTimer); loadingTimer = 0; }
        delete ai.tool_messages;
        await consume(api.chatStream(payload, controller.signal));
      }
    }
  } catch (e) {
    if (e.name === "AbortError") ai.stopped = true;
    else ai.error = replyError(e, ai.model);
  } finally {
    finished = true;
    if (frame) cancelAnimationFrame(frame);
    if (loadingTimer) clearInterval(loadingTimer);
    delete ai.loadingSince;
    if (!ai.thinking?.trim()) delete ai.thinking;
    state.controller = null;
    state.streaming = false;
    // Only in the open chat: the text must land in the composer the user sees.
    const cancelled = fromSend && state.current === conv && ai.stopped && !ai.content && !ai.thinking &&
      !ai.tools?.length && conv.messages.at(-1) === ai && conv.messages.at(-2)?.role === "user";
    if (cancelled) {
      conv.messages.pop();
      const userMsg = conv.messages.pop();
      if (state.current === conv) {
        cancelEdit(false);
        const typed = inputEl.value.trim(); // typed while waiting: kept after the message
        setComposer([userMsg.content, typed].filter(Boolean).join("\n"),
          [...(userMsg.attachments || []), ...state.pendingAttachments]);
        inputEl.focus();
      }
      if (!conv.messages.length && !conv.title_custom) conv.title = "";
    }
    emit("streaming", false);
    if (cancelled) {
      if (state.current === conv) renderConversation();
      toast(t("chat_sendCancelled"));
      await persistConversation(conv);
      if (!conv.messages.length) { // a new chat whose only message went back: no empty chat in the list
        await api.deleteConversation(conv.id).catch(() => {});
        state.conversations = state.conversations.filter(c => c.id !== conv.id);
        emit("conversations");
      }
      return;
    }
    if (relabelAfterStream) {
      // The language changed while streaming: older messages still carry the old
      // labels (Copy/Run, tooltips), so re-render everything now that the reply is done.
      relabelAfterStream = false;
      const follow = stickToBottom;
      rerenderKeepingScroll();
      if (follow) scrollToBottom(true);
    } else if (state.current === conv && aiEl.isConnected) {
      aiEl.replaceWith(messageEl(ai, index, conv));
      scrollToBottom();
    }
    await persistConversation(conv);
    // Quietly fold old messages into the notebook while the user reads (never awaited).
    // After a fold, re-read the new prompt once (1 token) so the next reply starts at full speed.
    // Plain chats only: assistant/tool turns build a different prompt.
    // Tool turns: the server builds that prompt (tool definitions), so no warm-up for them.
    const warm = !rag && !useTools
      ? async signal => {
          const nb = withNotebook(conv, withSelf(withMemory(s.system_prompt)));
          for await (const _ of api.chatStream({ ...payload, messages: buildChatMessages(nb.messages, nb.system, canSee(payload.model)), max_tokens: 1 }, signal)) { /* drain */ }
        }
      : null;
    if (!ai.error && !ai.stopped) updateNotebook(conv, payload.model, payload.num_ctx, warm);
  }
}

/** Esc: stop generation first; otherwise leave edit mode (clearing the composer). */
function onEscape() {
  if (closePlusMenu()) return true;
  if (closeSaveMenu()) return true;
  if (stopGeneration()) return true;
  if (state.editIndex == null) return false;
  cancelEdit(true);
  return true;
}

export default { name: "chat", init: initChat, onEscape };
