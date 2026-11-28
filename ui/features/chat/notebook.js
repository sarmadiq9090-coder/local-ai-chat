// notebook.js — «دفتر ليمون»: silent, gradual compaction of long chats (owner request 2026-11-28).
// When the part of a chat that is still sent in full grows past NOTE_AT of the context, the oldest
// few messages are folded into a short notebook (conv.notebook = { text, upto }) in the background,
// after a reply has finished. From then on the model gets: system prompt + notebook + the messages
// from `upto` on. The visible chat never changes and nothing is shown to the user.
// A new message aborts a running update (it is retried after the next reply).
// Cross-feature deps: chat (withAttachments), sidebar (persistConversation).

import { state } from "../../core/state.js";
import * as api from "../../core/api.js";
import { persistConversation } from "../sidebar/sidebar.js";
import { supportsThinking } from "../models/models.js";
import { withAttachments } from "./chat.js";

const NOTE_AT = 0.45;      // fold when the full-text part passes this share of num_ctx
const CHUNK_SHARE = 0.2;   // fold about this share of num_ctx at a time
const CHUNK_MAX = 8;       // …and at most this many messages
const KEEP_LAST = 4;       // the newest messages are never folded
const MSG_CHARS = 6000;    // per-message cap in the summarizer input

let running = null;        // AbortController of the update in flight

/** Rough token count (Arabic and English): about 3 characters per token. Pure. */
export const estTokens = s => Math.ceil((s || "").length / 3);

function msgText(m) {
  return m.role === "user" ? withAttachments(m.content, m.attachments) : (m.content || "");
}

/** First index still sent in full (0 without a notebook, or when an edit cut the chat). Pure. */
export function notebookStart(conv) {
  const nb = conv?.notebook;
  if (!nb?.text || !(nb.upto > 0) || nb.upto > conv.messages.length - 1) return 0;
  return nb.upto;
}

/**
 * Exact passages from the folded messages that match the newest question (POST /recall:
 * bge-m3 + BM25). "" when there is no notebook, nothing matches, or on any error. Never throws.
 */
export async function recallNotes(conv, signal) {
  const upto = notebookStart(conv);
  const last = conv.messages.findLast?.(m => m.role === "user");
  if (!upto || !last?.content) return "";
  try {
    const r = await api.recall({ conversation_id: conv.id, query: last.content.slice(0, 2000), upto }, signal);
    const ex = r?.excerpts || [];
    return ex.map(e => `- (${e.role}) ${e.text}`).join("\n");
  } catch {
    return "";
  }
}

/** After an edit cut the chat below the folded part, the notebook describes messages that are
 *  gone: drop it so it can never come back when the chat grows again. Mutates `conv`. */
export function dropStaleNotebook(conv) {
  if (conv?.notebook && !(conv.notebook.upto < conv.messages.length)) delete conv.notebook;
}

/** System prompt with the notebook (and recalled passages) appended, and the messages to send in full. Pure. */
export function withNotebook(conv, systemPrompt, recalled = "") {
  const start = notebookStart(conv);
  if (!start) return { system: systemPrompt, messages: conv.messages };
  const note =
    "Notes on the earlier part of this conversation (older messages are summarised here; " +
    "treat them as things you already know and continue naturally):\n" + conv.notebook.text +
    (recalled ? "\n\nExact passages from those older messages that may matter now:\n" + recalled : "");
  const system = systemPrompt && systemPrompt.trim() ? `${systemPrompt}\n\n${note}` : note;
  return { system, messages: conv.messages.slice(start) };
}

/**
 * The next block of messages to fold, or null. Ends before the KEEP_LAST newest messages and
 * so that the kept part starts with a user message. Pure.
 */
export function nextChunk(messages, start, numCtx) {
  const full = messages.slice(start);
  const used = full.reduce((n, m) => n + estTokens(msgText(m)), 0);
  if (used <= numCtx * NOTE_AT) return null;
  const limit = messages.length - KEEP_LAST;
  let end = start;
  let size = 0;
  while (end < limit && end - start < CHUNK_MAX && size < numCtx * CHUNK_SHARE) {
    size += estTokens(msgText(messages[end]));
    end++;
  }
  while (end < limit && messages[end].role !== "user") end++;
  if (end >= limit) { // no user turn left before the kept tail: fold up to it anyway
    end = limit;
    while (end > start && messages[end]?.role !== "user") end--;
  }
  return end > start ? { start, end } : null;
}

function summarizerMessages(oldNotes, chunk) {
  const lines = chunk
    .filter(m => m.content || m.attachments?.length)
    .map(m => `${m.role === "user" ? "User" : "Assistant"}: ${msgText(m).slice(0, MSG_CHARS)}`);
  return [
    {
      role: "system",
      content:
        "You keep the notebook of a long conversation so the assistant never forgets it. " +
        "Update the notebook with the new messages: keep every point that is still useful from the " +
        "old notebook, add the new ones, merge duplicates. Record the user's goals and requests, " +
        "decisions, facts, names, numbers, dates, file names, code identifiers, preferences, what was " +
        "done and what is still open. Short bullet points, no greetings, no commentary. Write in the " +
        "language the conversation uses. At most about 400 words. Output only the notebook.",
    },
    {
      role: "user",
      content: `OLD NOTEBOOK:\n${oldNotes || "(empty)"}\n\nNEW MESSAGES:\n${lines.join("\n\n")}`,
    },
  ];
}

/** Stop a running update (a new message has priority on the engine). */
export function pauseNotebook() {
  running?.abort();
  running = null;
}

/**
 * Fold old messages into the notebook while the chat is idle. Never throws; does nothing
 * while a reply is streaming, for a chat that still fits, or when another update runs.
 */
export async function updateNotebook(conv, model, numCtx, warm = null) {
  if (running || !conv?.messages?.length || !model || !(numCtx > 0)) return;
  const controller = new AbortController();
  running = controller;
  let folded = false;
  try {
    for (let rounds = 0; rounds < 6 && !controller.signal.aborted; rounds++) {
      if (state.streaming) break;
      const start = notebookStart(conv);
      const chunk = nextChunk(conv.messages, start, numCtx);
      if (!chunk) break;
      const payload = {
        model,
        messages: summarizerMessages(start ? conv.notebook.text : "", conv.messages.slice(chunk.start, chunk.end)),
        temperature: 0.2,
        max_tokens: 900,
        num_ctx: numCtx,
      };
      if (supportsThinking(model)) payload.think = false;
      let text = "";
      for await (const ev of api.chatStream(payload, controller.signal)) {
        if (ev.type === "content") text += ev.text || "";
      }
      text = text.trim();
      if (!text || controller.signal.aborted) break;
      conv.notebook = { text, upto: chunk.end, updated_at: Date.now() };
      folded = true;
      await persistConversation(conv);
    }
    // The prompt changed: let the engine cache it now, not at the user's next question.
    if (folded && warm && !controller.signal.aborted && !state.streaming) await warm(controller.signal);
  } catch {
    // Silent by design: the chat still works without the notebook (the engine trims as a fallback).
  } finally {
    if (running === controller) running = null;
  }
}
