// segments.js — pure helpers for streamed dictation (voice.js), tested by
// tests/ui/voice_segments.test.mjs (`node --test tests/ui`):
//  • Segmenter: fed one audio block at a time (its RMS loudness and length), it says
//    where to cut the utterance at a short pause, so each piece can be transcribed
//    while the user is still talking, and where the final piece ends (trailing
//    silence trimmed: whisper invents "Thank you." on silence);
//  • joinSegments: the pieces' texts as one text (drops noise, de-duplicates words
//    a piece repeats from the end of the previous one);
//  • insertAt: put dictated text into a field's value at the caret.

export const SEGMENT = {
  MIN_MS: 2000,      // never cut a piece shorter than this (short audio decodes badly)
  PAUSE_MS: 300,     // a quiet run this long is a pause to cut at
  MIN_VOICED_MS: 250, // a piece with less speech than this is not sent
  TAIL_MS: 500,      // keep this much quiet after the last speech (less made turbo loop)
};

/**
 * Cut decisions in samples. `push(n, loud)` for each block of n samples; it returns
 * a piece `{ start, end }` to send now, or null. `finish(total)` returns the last
 * piece (or null when it holds no speech).
 */
export class Segmenter {
  constructor(rate, opts = {}) {
    this.rate = rate;
    this.o = { ...SEGMENT, ...opts };
    this.start = 0;      // first sample of the current piece
    this.at = 0;         // samples seen
    this.quiet = 0;      // samples in the current quiet run
    this.voiced = 0;     // loud samples in the current piece
    this.lastLoud = 0;   // end of the last loud block
  }

  ms(samples) { return (samples / this.rate) * 1000; }

  push(n, loud) {
    this.at += n;
    if (loud) { this.quiet = 0; this.voiced += n; this.lastLoud = this.at; return null; }
    this.quiet += n;
    const len = this.at - this.start;
    if (this.ms(this.quiet) < this.o.PAUSE_MS || this.ms(len) < this.o.MIN_MS) return null;
    if (this.ms(this.voiced) < this.o.MIN_VOICED_MS) return null; // only noise so far: keep waiting
    // The middle of the pause, but at most TAIL_MS after the speech (a long silence
    // is reached here only when the piece got 2 s long during it).
    const tail = Math.floor((this.o.TAIL_MS / 1000) * this.rate);
    const cut = Math.min(this.at - Math.floor(this.quiet / 2), this.lastLoud + tail);
    const piece = { start: this.start, end: cut };
    this.start = cut;
    this.voiced = 0;
    this.quiet = this.at - cut; // the rest of this pause belongs to the next piece
    return piece;
  }

  finish(total = this.at) {
    if (this.ms(this.voiced) < this.o.MIN_VOICED_MS) return null;
    const tail = Math.floor((this.o.TAIL_MS / 1000) * this.rate);
    const end = Math.min(total, Math.max(this.lastLoud + tail, this.start + 1));
    return end > this.start ? { start: this.start, end } : null;
  }
}

/** whisper's markers for non-speech ([BLANK_AUDIO], (music), ...) or no letters at all. */
export function isNoise(text) {
  const s = (text || "").trim();
  return !s || /^[[(（].*[\])）]$/.test(s) || !/[\p{L}\p{N}]/u.test(s);
}

const word = w => w.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

/** Pieces' texts as one: noise dropped, a repeated overlap of 2-6 words removed (one word
 *  may be real speech: the audio of two pieces never overlaps). */
export function joinSegments(parts) {
  let out = "";
  for (const raw of parts) {
    if (isNoise(raw)) continue;
    let next = raw.trim().split(/\s+/);
    if (out) {
      const prev = out.split(/\s+/);
      for (let k = Math.min(6, prev.length, next.length); k >= 2; k--) {
        const a = prev.slice(-k).map(word).join(" ");
        const b = next.slice(0, k).map(word).join(" ");
        if (a && a === b) { next = next.slice(k); break; }
      }
    }
    if (next.length) out = out ? `${out} ${next.join(" ")}` : next.join(" ");
  }
  return out;
}

/** `value` with `text` replacing [start, end), spaced from its neighbours; the caret after it. */
export function insertAt(value, start, end, text) {
  const before = value.slice(0, start), after = value.slice(end);
  const pre = before && !/\s$/.test(before) ? " " : "";
  const post = after && !/^\s/.test(after) ? " " : "";
  const ins = pre + text + post;
  return { value: before + ins + after, caret: before.length + pre.length + text.length };
}
