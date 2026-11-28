// voice.js — voice chat, fully local:
//  • read aloud: a speaker button on every assistant reply (Web Speech `speechSynthesis`
//    with the Windows voices installed on this PC; local voices only, never online ones);
//    each paragraph gets an Arabic or English voice by its script;
//  • speech-to-text: the mic button records (getUserMedia + AudioWorklet at 16 kHz) and
//    stops on silence (RMS). While the user talks, the utterance is cut at short pauses
//    (segments.js) and each piece is sent at once as a 16 kHz mono WAV to
//    POST /api/app/voice/transcribe (whisper.cpp, docs/API.md) with the text so far as
//    `prompt` and the first piece's language, so after the last word only the last
//    short piece is left to decode;
//  • dictation into any text field: the composer's mic, a mic in the sidebar search box,
//    or Ctrl+Shift+Space / F9 for whichever text box has focus (Esc cancels); the text
//    goes in at the caret and an `input` event lets the field react (search filters live);
//  • «محادثة صوتية»: listen → send → read the reply aloud → listen again, until Esc,
//    the button, silence or an error/stopped reply;
//  • Settings: a «تحويل الكلام إلى نص» section picks the speech model (auto by hardware).
// Cross-feature deps: chat/chat.js send() (the turn), models/downloads.js offerCatalog(), models/models.js openModelManager()
// and fmtSize(), settings "settings-open" (contribute). Buttons are added to chat's DOM
// (#box .box-row, .msg.ai .actions) and the sidebar search box (#search) from here.

import { on, state } from "../../core/state.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { getLanguage, registerStrings, t } from "../../core/i18n.js";
import { send } from "../chat/chat.js";
import { fmtSize, openModelManager } from "../models/models.js";
import { offerCatalog } from "../models/downloads.js";
import { Segmenter, insertAt, isNoise, joinSegments } from "./segments.js";
import strings from "./strings.js";

registerStrings("voice", strings);

const SVG = path => `<svg class="ic" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${path}</svg>`;
const ICON = {
  mic: SVG('<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>'),
  speaker: SVG('<path d="M4 9v6h4l5 4V5L8 9Z"/><path d="M16.5 8.5a5 5 0 0 1 0 7M19 6a8.5 8.5 0 0 1 0 12"/>'),
  stop: SVG('<rect x="6" y="6" width="12" height="12" rx="2"/>'),
  wave: SVG('<path d="M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4"/>'),
};

const RATE = 16000;
const SILENCE_MS = 1200;   // end of the utterance after this much quiet
const NO_SPEECH_MS = 8000; // give up when nobody talks
const MAX_MS = 60000;
const MIN_SPEECH_MS = 350;
const HOLD_MS = 400;       // a longer press is hold-to-talk
const AR_HINT_KEY = "voice.arHintShown";

let micBtn, modeBtn, statusEl;
const fieldMics = [];   // { btn, field }: mics next to other text fields (sidebar search)
let voiceStatus = null; // GET /api/app/voice/status
let voiceMode = false;
let rec = null;         // the running recording
let recField = null;    // the field the running dictation writes into
let speaking = null;    // { btn, cancelled }
let transcribing = false;
let cancels = 0;       // bumped by stopVoiceMode: a recording still starting up must not begin
let holding = false;    // the mic button is being held down (hold-to-talk)

// ---------- read aloud ----------

const ARABIC = /[؀-ۿݐ-ݿﭐ-﷿ﹰ-﻿]/g;
const LATIN = /[A-Za-z]/g;
const count = (s, re) => (s.match(re) || []).length;

/** Paragraphs of a rendered reply, without code, tables, the thinking box or notes. */
function paragraphs(content) {
  const out = [];
  const walk = node => {
    for (const n of node.children) {
      if (n.matches("pre, .codebox, table, .errmsg, .loading-note, .cursor, details")) continue;
      if (n.matches("ul, ol, blockquote, div")) walk(n);
      else out.push(n.textContent);
    }
  };
  walk(content);
  return out
    .map(s => s.replace(/https?:\/\/\S+/g, "").replace(/[*_#`>|~]+/g, " ").replace(/\s+/g, " ").trim())
    .filter(s => /[\p{L}\p{N}]/u.test(s));
}

/** Local (offline) voices only; the first one for the language, preferring the UI region. */
function voiceFor(lang) {
  const voices = speechSynthesis.getVoices().filter(v => v.localService && v.lang.toLowerCase().startsWith(lang));
  return voices.find(v => v.default) || voices[0] || null;
}

/** A dialog with an OK button (and an optional primary action before it). */
function notice(title, body, action) {
  const m = openModal({ title, body, actions: [
    action && el("button", { type: "button", class: "btn primary", onclick: () => { m.close(); action.run(); } }, action.label),
    el("button", { type: "button", class: action ? "btn" : "btn primary", onclick: () => m.close() }, t(action ? "cancel" : "voice_ok")),
  ].filter(Boolean) });
}

function showArabicHint() {
  try { if (localStorage.getItem(AR_HINT_KEY)) return; localStorage.setItem(AR_HINT_KEY, "1"); } catch { /* no storage */ }
  notice(t("voice_arTitle"), el("div", { class: "voice-hint", dir: "auto" },
    el("p", {}, t("voice_arIntro")),
    el("ol", {}, t("voice_arSteps").map(s => el("li", {}, s))),
    el("p", { class: "muted" }, t("voice_arNote"))));
}

/** Speak a reply's paragraphs; resolves when done or stopped. */
function speak(content, btn) {
  stopSpeaking();
  const ar = voiceFor("ar");
  const en = voiceFor("en");
  // The voice of the paragraph's main script; a mixed paragraph falls back to the other one.
  const parts = paragraphs(content).map(text => {
    const a = count(text, ARABIC), l = count(text, LATIN);
    return { text, arabic: a >= l, voice: a >= l ? ar || (l ? en : null) : en || (a ? ar : null) };
  });
  if (parts.some(p => p.arabic) && !ar && speechSynthesis.getVoices().length) showArabicHint(); // empty = not loaded yet
  const queue = parts.filter(p => p.voice);
  if (!queue.length) { toast(t("voice_nothingToRead")); return Promise.resolve(); }
  const job = { btn, cancelled: false, utterances: [] };
  speaking = job;
  setSpeakButton(btn, true);
  setStatus(voiceMode ? "voice_speaking" : null);
  return new Promise(resolve => {
    let i = 0;
    const next = () => {
      if (job.cancelled || i >= queue.length) { finish(); return; }
      const p = queue[i++];
      const u = new SpeechSynthesisUtterance(p.text);
      u.voice = p.voice;
      u.lang = u.voice.lang;
      u.onend = next;
      u.onerror = next;
      job.utterances.push(u); // keep a reference: Chromium may drop the events of a collected utterance
      speechSynthesis.speak(u);
    };
    const finish = () => {
      if (speaking === job) speaking = null;
      setSpeakButton(btn, false);
      if (!voiceMode) setStatus(null);
      resolve();
    };
    job.finish = finish;
    next();
  });
}

function stopSpeaking() {
  if (!speaking) return false;
  const job = speaking;
  job.cancelled = true;
  speechSynthesis.cancel();
  job.finish?.();
  return true;
}

function setSpeakButton(btn, on) {
  if (!btn) return;
  btn.innerHTML = on ? ICON.stop : ICON.speaker;
  btn.title = t(on ? "voice_stopSpeaking" : "voice_speak");
  btn.setAttribute("aria-label", btn.title);
  btn.classList.toggle("voice-on", on);
}

/** Add a speaker button to every finished assistant reply (chat re-renders them often). */
function decorate() {
  for (const msg of $("#list").querySelectorAll(":scope > .msg.ai")) {
    const actions = msg.querySelector(":scope > .actions");
    const content = msg.querySelector(":scope > .body > .content");
    if (!actions || !content || actions.querySelector(".voice-speak") || !content.textContent.trim()) continue;
    const btn = el("button", { type: "button", class: "icon-btn voice-speak" });
    setSpeakButton(btn, false);
    btn.addEventListener("click", () => (speaking?.btn === btn ? stopSpeaking() : speak(content, btn)));
    actions.querySelector(".meta") ? actions.querySelector(".meta").before(btn) : actions.append(btn);
  }
}

// ---------- recording ----------

function encodeWav(samples) {
  const buf = new ArrayBuffer(44 + samples.length * 2);
  const v = new DataView(buf);
  const str = (o, s) => [...s].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
  str(0, "RIFF"); v.setUint32(4, 36 + samples.length * 2, true); str(8, "WAVE");
  str(12, "fmt "); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, RATE, true); v.setUint32(28, RATE * 2, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  str(36, "data"); v.setUint32(40, samples.length * 2, true);
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i]));
    v.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return new Blob([buf], { type: "audio/wav" });
}

/**
 * Record one utterance. Pieces cut at short pauses go to `onPiece(samples)` while the
 * user is still talking. Resolves to `{ last, pieces, cancelled }`: `last` = the final
 * piece's samples (null when it holds no speech), `pieces` = how many went to onPiece.
 */
async function record(onPiece) {
  const ticket = cancels;
  const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
  const ctx = new AudioContext({ sampleRate: RATE });
  await ctx.audioWorklet.addModule("features/voice/recorder.worklet.js");
  const src = ctx.createMediaStreamSource(stream);
  const node = new AudioWorkletNode(ctx, "lemon-recorder");
  src.connect(node);
  if (ticket !== cancels) { // stopped while the microphone was opening
    stream.getTracks().forEach(tr => tr.stop());
    ctx.close();
    return { last: null, pieces: 0, cancelled: true };
  }
  let buf = new Float32Array(RATE * 8), len = 0;
  const append = d => {
    if (len + d.length > buf.length) {
      const b = new Float32Array(Math.max(buf.length * 2, len + d.length));
      b.set(buf.subarray(0, len));
      buf = b;
    }
    buf.set(d, len);
    len += d.length;
  };
  const seg = new Segmenter(RATE);
  let floor = 0, frames = 0, voicedMs = 0, quietMs = 0, totalMs = 0, pieces = 0;
  return new Promise(resolve => {
    const done = (keep, cancelled = false) => {
      if (!rec || rec.done) return;
      rec.done = true;
      node.port.onmessage = null;
      src.disconnect();
      stream.getTracks().forEach(tr => tr.stop());
      ctx.close();
      rec = null;
      setMic();
      const p = keep && voicedMs >= MIN_SPEECH_MS ? seg.finish(len) : null;
      resolve({ last: p ? buf.slice(p.start, p.end) : null, pieces, cancelled });
    };
    rec = { stop: () => done(true), cancel: () => done(false, true) };
    setMic();
    node.port.onmessage = ({ data }) => {
      append(data);
      const ms = (data.length / RATE) * 1000;
      totalMs += ms;
      let sum = 0;
      for (const x of data) sum += x * x;
      const rms = Math.sqrt(sum / data.length);
      // The first ~200 ms set the room noise, capped: the user may already be talking (hold-to-talk).
      if (frames++ < 25) floor = Math.min(Math.max(floor, rms), 0.02);
      const loud = rms > Math.max(0.015, floor * 2.5);
      if (loud) { voicedMs += ms; quietMs = 0; } else quietMs += ms;
      const piece = seg.push(data.length, loud);
      if (piece) { pieces++; onPiece(buf.slice(piece.start, piece.end)); }
      if (holding) return; // hold-to-talk: the release ends it
      if ((voicedMs >= MIN_SPEECH_MS && quietMs >= SILENCE_MS) || totalMs >= MAX_MS) done(true);
      else if (!voicedMs && totalMs >= NO_SPEECH_MS) done(false);
    };
  });
}

/** POST one WAV; `{ text, language }` ("" for noise). */
async function transcribeWav(wav, { prompt = "", language = "" } = {}) {
  const q = new URLSearchParams({ lang: getLanguage() });
  if (prompt) q.set("prompt", prompt);
  if (language) q.set("language", language);
  const res = await fetch(`/api/app/voice/transcribe?${q}`, { method: "POST", headers: { "Content-Type": "audio/wav" }, body: wav });
  const j = await res.json().catch(() => ({}));
  if (!res.ok) throw Object.assign(new Error(j.error || `HTTP ${res.status}`), { code: j.code });
  // whisper writes [BLANK_AUDIO], (music)… for noise: not speech.
  const text = (j.text || "").trim();
  return { text: isNoise(text) ? "" : text, language: j.language || "" };
}

/** The pieces of one utterance, transcribed one after another as they arrive. */
class Stream {
  constructor() { this.texts = []; this.lang = ""; this.chain = Promise.resolve(); this.error = null; this.dropped = false; }
  add(samples) {
    this.chain = this.chain.then(async () => {
      if (this.error || this.dropped) return;
      try {
        // The text so far is whisper's context; later pieces keep the first one's language.
        const r = await transcribeWav(encodeWav(samples), { prompt: joinSegments(this.texts), language: this.lang });
        if (!this.lang && (r.language === "arabic" || r.language === "english")) this.lang = r.language;
        this.texts.push(r.text);
      } catch (e) { this.error = e; }
    });
  }
  async result() {
    await this.chain;
    if (this.error) throw this.error;
    return joinSegments(this.texts);
  }
}

/** Listen once: record (pieces transcribed meanwhile) → the rest. Returns the text
 *  ("" = nothing heard), or null after an error or a cancel. */
async function listen() {
  if (!(await ready())) return null;
  setStatus("voice_listening");
  const stream = new Stream();
  let r;
  try { r = await record(samples => stream.add(samples)); } catch (e) {
    console.error(e);
    setStatus(null);
    showError(e.name === "NotAllowedError" || e.name === "NotFoundError" ? "mic" : e);
    return null;
  }
  setStatus(null);
  if (r.cancelled) { stream.dropped = true; return null; }
  if (r.last) stream.add(r.last);
  if (!r.pieces && !r.last) return "";
  transcribing = true;
  setStatus("voice_transcribing");
  setMic();
  try { return await stream.result(); } catch (e) { showError(e); return null; } finally {
    transcribing = false;
    setStatus(null);
    setMic();
  }
}

function showError(e) {
  if (e === "mic") toast(t("voice_micDenied"), "error", 8000);
  else if (e.code === "voice_runtime_missing") notice(t("voice_runtimeTitle"), el("p", { dir: "auto" }, t("voice_runtimeText")));
  else if (e.code === "voice_model_missing" || e.code === "voice_engine_missing") { voiceStatus = null; ready(); }
  else toast(t("voice_failed", { error: e.message }), "error", 8000);
}

const modelName = id => voiceStatus?.models?.find(m => m.id === id)?.name || id;

/** Speech-to-text available? Otherwise explain (engine missing) or offer the model download. */
async function ready() {
  await refreshStatus();
  if (!voiceStatus) return false;
  if (!voiceStatus.engine) { toast(t("voice_engineMissing"), "error", 8000); return false; }
  if (!voiceStatus.model) {
    // One click: the recommended speech model downloads in the background (models/downloads.js).
    if (await offerCatalog(voiceStatus.model_id, { title: t("voice_modelTitle") })) return false;
    notice(t("voice_modelTitle"), el("p", { dir: "auto" }, t("voice_modelText", { name: modelName(voiceStatus.model_id), size: fmtSize(voiceStatus.model_size) })),
      { label: t("voice_openModels"), run: openModelManager });
    return false;
  }
  return true;
}

async function refreshStatus() {
  try { voiceStatus = await (await fetch("/api/app/voice/status")).json(); } catch { /* keep the last one */ }
}

// ---------- dictation and voice mode ----------

/** A text box dictation can write into (not passwords, not read-only). */
function textField(node) {
  if (!node || node.disabled || node.readOnly) return null;
  if (node.tagName === "TEXTAREA") return node;
  if (node.tagName === "INPUT" && (node.type === "text" || node.type === "search")) return node;
  return null;
}

/** Record and put the transcript into `field` at its caret (the user sends it). */
async function dictate(field = $("#input")) {
  if (rec || recField || transcribing || voiceMode || !field) return;
  recField = field;
  let text;
  try { text = await listen(); } finally { recField = null; setMic(); }
  if (text === "") toast(t("voice_nothingHeard"));
  if (!text || !field.isConnected) return;
  if (field.type === "search") text = text.replace(/[.!?؟،,]+$/u, ""); // a query, not a sentence
  const at = field.selectionStart ?? field.value.length;
  const r = insertAt(field.value, at, field.selectionEnd ?? at, text);
  field.value = r.value;
  field.focus();
  field.setSelectionRange?.(r.caret, r.caret);
  field.dispatchEvent(new Event("input", { bubbles: true })); // chat: grow the box; search: filter
}

async function startVoiceMode() {
  if (voiceMode || rec || !(await ready())) return;
  voiceMode = true;
  setMode();
  while (voiceMode) {
    const text = await listen();
    if (!voiceMode) break;
    if (!text) { if (text === "") toast(t("voice_noSpeech")); break; }
    const before = state.current?.messages.length ?? 0;
    await send(text); // returns at once without a model or while another reply streams
    if (!voiceMode) break;
    const msgs = state.current?.messages || [];
    const reply = msgs.at(-1);
    if (msgs.length < before + 2 || reply?.role !== "assistant" || reply.error || reply.stopped || !reply.content) break;
    const msg = $("#list").lastElementChild;
    decorate();
    const content = msg?.querySelector(".body > .content");
    if (content) await speak(content, msg.querySelector(".voice-speak"));
  }
  stopVoiceMode();
}

function stopVoiceMode() {
  const was = voiceMode || !!rec || !!speaking;
  voiceMode = false;
  cancels++;
  rec?.cancel();
  stopSpeaking();
  setStatus(null);
  setMode();
  return was;
}

/** Ctrl+Shift+Space or F9: start/stop dictation into the focused text box (else the
 *  composer). Esc while recording cancels it before anything else (a dialog stays open). */
function onKey(e) {
  if (e.key === "Escape" && rec) {
    e.preventDefault();
    e.stopPropagation();
    stopVoiceMode();
    return;
  }
  const plain = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey;
  const combo = (e.ctrlKey && e.shiftKey && !e.altKey && e.code === "Space") || (e.key === "F9" && plain);
  if (!combo) return;
  e.preventDefault();
  if (e.repeat) return;
  if (rec) rec.stop();
  else if (recField && !transcribing) stopVoiceMode(); // a second press while the mic opens: cancel
  else if (!transcribing && !voiceMode) dictate(textField(document.activeElement) || $("#input"));
}

// ---------- buttons ----------

function setMicButton(btn, on, idle) {
  btn.innerHTML = on ? ICON.wave : ICON.mic;
  btn.title = t(on ? "voice_micStop" : idle);
  btn.setAttribute("aria-label", btn.title);
  btn.classList.toggle("voice-rec", on);
  btn.classList.toggle("voice-busy", transcribing);
  btn.disabled = transcribing;
}

function setMic() {
  // The composer's mic shows every recording except one into a field with its own mic.
  const own = fieldMics.find(m => m.field === recField);
  if (micBtn) setMicButton(micBtn, !!rec && !own, "voice_mic");
  for (const m of fieldMics) setMicButton(m.btn, !!rec && m === own, "voice_fieldMic");
}

function setMode() {
  if (!modeBtn) return;
  modeBtn.classList.toggle("voice-on", voiceMode);
  modeBtn.setAttribute("aria-pressed", String(voiceMode));
  modeBtn.title = voiceMode ? t("voice_modeOn") : t("voice_mode");
  modeBtn.lastChild.textContent = t("voice_mode");
}

function setStatus(key) {
  if (!statusEl) return;
  statusEl.textContent = key ? t(key) : "";
  statusEl.hidden = !key;
}

/** A small mic inside another text box (the sidebar search). */
function addFieldMic(field) {
  if (!field) return;
  const btn = el("button", { type: "button", class: "icon-btn voice-field-mic" });
  btn.addEventListener("pointerdown", e => e.preventDefault()); // keep the caret in the field
  btn.addEventListener("click", () => {
    if (rec) rec.stop();
    else if (recField && !transcribing) stopVoiceMode();
    else if (!transcribing && !voiceMode) dictate(field);
  });
  field.after(btn);
  fieldMics.push({ btn, field });
}

/** «تحويل الكلام إلى نص» in Settings: the speech model ("auto" by hardware, or one). */
function settingsSection({ form, draft, contribute }) {
  if (!form || !voiceStatus?.models) return; // a backend without voice
  const st = voiceStatus;
  const sel = el("select", { class: "input", id: "voiceModel" },
    el("option", { value: "auto" }, t("voice_setAuto", { name: modelName(st.recommended) })),
    st.models.map(m => el("option", { value: m.id, dir: "auto" },
      `${m.name} (${fmtSize(m.size)})${m.installed ? "" : ` — ${t("voice_setMissing")}`}`)));
  const want = (draft ?? state.settings)?.voice_model;
  sel.value = st.models.some(m => m.id === want) ? want : "auto";
  contribute?.(() => ({ voice_model: sel.value }));
  form.append(el("div", { class: "field voice-settings" },
    el("label", { class: "field-label", for: "voiceModel" }, t("voice_setTitle")),
    sel,
    el("p", { class: "muted voice-set-note", dir: "auto" }, t(st.gpu ? "voice_setGpu" : "voice_setCpu"), " ", t("voice_setArabic")),
    el("p", { class: "muted voice-set-note", dir: "auto" }, t("voice_setShortcut"))));
}

function initVoice() {
  const row = $("#box .box-row");
  const sendBtn = $("#send");
  if (!row || !sendBtn) return;
  micBtn = el("button", { id: "voiceMic", type: "button", class: "icon-btn round voice-mic" });
  modeBtn = el("button", { id: "voiceMode", type: "button", class: "voice-mode", "aria-pressed": "false" },
    el("span", { class: "voice-mode-ic", html: ICON.wave }), el("span", {}));
  statusEl = el("span", { class: "voice-status muted", dir: "auto", "aria-live": "polite", hidden: true });
  sendBtn.before(statusEl, modeBtn, micBtn);
  addFieldMic($("#search"));
  setMic();
  setMode();

  // Press: start (a short press then records until silence or the next click; a long one
  // records until release). In voice mode a press while Lemon speaks interrupts it.
  let pressStarted = false;
  let holdTimer = 0;
  const begin = () => {
    if (voiceMode) stopSpeaking();
    else dictate($("#input"));
  };
  micBtn.addEventListener("pointerdown", () => {
    pressStarted = !rec && !transcribing;
    if (pressStarted) begin();
    holdTimer = setTimeout(() => { holding = true; }, HOLD_MS);
  });
  const release = () => {
    clearTimeout(holdTimer);
    if (holding) { holding = false; rec?.stop(); }
  };
  micBtn.addEventListener("pointerup", release);
  micBtn.addEventListener("pointerleave", release);
  micBtn.addEventListener("click", () => {
    if (pressStarted) { pressStarted = false; return; } // this press already started it
    if (rec) rec.stop();
    else if (!transcribing) begin(); // keyboard (Enter/Space) has no pointerdown
  });
  modeBtn.addEventListener("click", () => (voiceMode ? stopVoiceMode() : startVoiceMode()));
  window.addEventListener("keydown", onKey, true);

  new MutationObserver(decorate).observe($("#list"), { childList: true });
  decorate();
  on("language", onLanguage);
  on("settings-open", settingsSection);
  on("settings", () => { refreshStatus(); }); // the speech model may have changed
}

function onLanguage() {
  setMic();
  setMode();
  document.querySelectorAll(".voice-speak").forEach(b => setSpeakButton(b, speaking?.btn === b));
}

async function startFeature() {
  speechSynthesis.getVoices(); // starts loading the voice list (filled on "voiceschanged")
  await refreshStatus();
}

export default { name: "voice", init: initVoice, start: startFeature, onEscape: stopVoiceMode };
