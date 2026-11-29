// guide/names.js — the UI names the guide quotes, in either language (pure: the feature strings
// are plain modules, so node tests can check every [[key]] of sections.js exists in ar and en).

import core from "../../core/strings.js";
import settings from "../settings/strings.js";
import setup from "../setup/strings.js";
import memory from "../memory/strings.js";
import models from "../models/strings.js";
import chat from "../chat/strings.js";
import tools from "../tools/strings.js";
import codeRun from "../code-run/strings.js";
import screen from "../screen/strings.js";
import imagegen from "../imagegen/strings.js";
import voice from "../voice/strings.js";
import assistants from "../assistants/strings.js";
import writing from "../writing/strings.js";
import tasks from "../tasks/strings.js";
import mode from "../mode/strings.js";
import update from "../update/strings.js";
import firstrun from "../firstrun/strings.js";
import guide from "./strings.js";

/** Every strings module the guide may quote (tests check each [[key]] is in its ar and en). */
export const ALL = [core, settings, setup, memory, models, chat, tools, codeRun, screen, imagegen, voice, assistants, writing, tasks, mode, update, firstrun, guide];

/** Every key → its text in `lang` ("ar" | "en"), Arabic as the fallback. */
export function dictionary(lang) {
  const out = {};
  for (const s of ALL) Object.assign(out, s.ar || {});
  if (lang !== "ar") for (const s of ALL) Object.assign(out, s[lang] || {});
  return out;
}

/** `[[key]]` → «UI name» (names may end in "…" or carry a ":" explanation: cut there). Pure. */
export function resolve(text, dict) {
  return String(text).replace(/\[\[(\w+)\]\]/g, (m, k) => {
    if (!(k in dict)) return m;
    const name = String(dict[k]).replace(/…$/, "").trim();
    return `«${name}»`;
  });
}

/** `{name}` placeholders of a guide string filled from `vars`. Pure. */
export const fill = (s, vars) => String(s ?? "").replace(/\{(\w+)\}/g, (m, k) => (vars && k in vars ? String(vars[k]) : m));
