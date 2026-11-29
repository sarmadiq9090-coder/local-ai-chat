// node --test tests/ui — «دليل ليمون» (ui/features/guide): when a message is about Lemon, which guide
// sections fit, which asked-for tools are off, the state snapshot, and that every UI name the guide
// quotes exists in Arabic and English.
import test from "node:test";
import assert from "node:assert/strict";
import sections from "../../ui/features/guide/sections.js";
import { isAboutLemon, rankSections, offTools, snapshot, toolState, toolPatch } from "../../ui/features/guide/match.js";
import { dictionary, resolve, ALL } from "../../ui/features/guide/names.js";

const DEFAULTS = { kiwi_tools: true, kiwi_pc_tools: true, kiwi_screen_tools: false, kiwi_code_tools: false, memory_enabled: true, web_search: false, engine: "llama" };

test("questions about Lemon trigger the guide (owner's examples)", () => {
  for (const q of ["كيف أشغّل البحث في الإنترنت؟", "ما الإعدادات المطفأة عندي؟", "كيف أفعّل التحكم بالشاشة؟",
    "ماذا تستطيع أن تفعل؟", "هل يستطيع ليمون قراءة الصور؟", "How do I turn on web search?", "Where are Lemon's settings?",
    "كيف أنزل قارئ الصور؟"]) {
    assert.equal(isAboutLemon(q, sections), true, q);
  }
});

test("ordinary questions don't", () => {
  for (const q of ["اكتب وصفة عصير ليمون بالنعناع", "ما عاصمة فرنسا؟", "اشرح لي نظرية فيثاغورس", "Write a poem about the sea", "lemon cake recipe please", ""]) {
    assert.equal(isAboutLemon(q, sections), false, q);
  }
});

test("the best section is the one asked about", () => {
  assert.equal(rankSections("كيف أشغّل البحث في الإنترنت؟", sections)[0].section.id, "web");
  assert.equal(rankSections("كيف أفعّل التحكم بالشاشة؟", sections)[0].section.id, "screen");
  assert.equal(rankSections("أين تغيير اللغة إلى الإنجليزية؟", sections)[0].section.id, "general");
  assert.equal(rankSections("ما الإعدادات المطفأة عندي؟", sections)[0].section.id, "settings");
  assert.equal(rankSections("how do I use voice dictation?", sections)[0].section.id, "voice");
});

test("a request for a tool that is off is found", () => {
  assert.deepEqual(offTools("ابحث في الإنترنت عن سعر الذهب اليوم", DEFAULTS), [{ id: "web", state: "off" }]);
  assert.deepEqual(offTools("شغّل هذا الأمر في PowerShell", DEFAULTS), [{ id: "code", state: "off" }]);
  assert.deepEqual(offTools("ارسم لي قطة", { ...DEFAULTS, kiwi_tools: false }), [{ id: "draw", state: "off" }]);
  assert.deepEqual(offTools("تذكّر أنني أسكن في بغداد", { ...DEFAULTS, memory_enabled: false }), [{ id: "memory", state: "off" }]);
  assert.deepEqual(offTools("ابحث في الإنترنت عن الطقس", { ...DEFAULTS, web_search: true }), []);
  assert.deepEqual(offTools("رتب ملفات سطح المكتب", { ...DEFAULTS, engine: "ollama" }), [{ id: "pc", state: "ollama" }]);
  assert.deepEqual(offTools("ما معنى كلمة سلام؟", DEFAULTS), []);
});

test("writing code or talking about the internet is not a tool request", () => {
  for (const q of ["اكتب لي سكربت PowerShell يسرد الملفات", "Write a PowerShell script that lists files", "ما هو الإنترنت؟",
    "explain how the terminal works", "ما هو سطح المكتب في ويندوز؟", "I read it on the internet"]) {
    assert.deepEqual(offTools(q, DEFAULTS), [], q);
  }
  assert.deepEqual(offTools("نفّذ هذا الأمر في باورشل", DEFAULTS), [{ id: "code", state: "off" }]);
});

test("drawing: a missing model or a weak PC is reported, not hidden", () => {
  assert.deepEqual(offTools("ارسم لي قطة", DEFAULTS, { draw: "no" }), [{ id: "draw", state: "missing" }]);
  assert.deepEqual(offTools("ارسم لي قطة", DEFAULTS, { draw: "unsuitable" }), [{ id: "draw", state: "unsuitable" }]);
  assert.deepEqual(offTools("ارسم لي قطة", DEFAULTS, { draw: "yes" }), []);
});

test("a child switch counts as off while its parent is off", () => {
  assert.equal(toolState("code", { kiwi_tools: true, kiwi_pc_tools: false, kiwi_code_tools: true }), "off");
  assert.equal(toolState("memory", {}), "on"); // missing = on (config default)
  assert.deepEqual(toolPatch("code"), { kiwi_tools: true, kiwi_pc_tools: true, kiwi_code_tools: true });
});

test("the snapshot lists on/off switches and installed parts, never paths or prompts", () => {
  const dict = dictionary("ar");
  const label = (k, v) => String(dict[k] ?? k).replace(/\{(\w+)\}/g, (m, x) => (v && x in v ? v[x] : m));
  const s = { ...DEFAULTS, system_prompt: "SECRET PROMPT", instafind_path: "C:\\Users\\me\\bahth.exe", kiwi_allowed_folders: ["D:\\private"] };
  const text = snapshot(s, { model: "Qwen3.6", vision: true, tools: true, chatModels: 2, stt: true, tts: false, draw: "yes", search: false, ocr: true }, label);
  assert.match(text, /مطفأ: .*البحث في الإنترنت/);
  assert.match(text, /مشغّل: .*التحكم بالملفات/);
  assert.match(text, /Qwen3\.6/);
  assert.doesNotMatch(text, /SECRET|bahth|private|\\\\/);
});

test("every [[key]] in the guide exists in Arabic and English", () => {
  const has = (lang, key) => ALL.some(s => key in (s[lang] || {}));
  const used = new Set();
  for (const sec of sections) {
    assert.ok(sec.ar && sec.en, sec.id);
    for (const lang of ["ar", "en"]) {
      for (const [, key] of sec[lang].matchAll(/\[\[(\w+)\]\]/g)) {
        assert.ok(has("ar", key) && has("en", key), `${sec.id}: ${key} must exist in ar and en`);
        used.add(key);
      }
      assert.doesNotMatch(resolve(sec[lang], dictionary(lang)), /\[\[/, sec.id);
    }
  }
  assert.ok(used.size > 20);
});
