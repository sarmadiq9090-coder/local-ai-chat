// guide/match.js — pure helpers of «دليل ليمون» (no DOM; tests/ui/guide.test.mjs):
//  * isAboutLemon(text): is the message about Lemon itself (its features, settings, how to do X in it)?
//  * rankSections(text, sections, n): the guide sections that fit the message best (word overlap).
//  * offTools(text, settings): tools the message asks for whose switch is off (or that Ollama can't run).
//  * TOOLS / toolState(id, settings) / snapshot(settings, facts, label): the per-turn state note.

/** Arabic folded for matching: no diacritics/tatweel, أإآ→ا, ة→ه, ى→ي, lower case. Pure. */
export function normalizeAr(text) {
  return String(text ?? "")
    .toLowerCase()
    .replace(/[ً-ٰٟـ]/g, "")
    .replace(/[أإآٱ]/g, "ا")
    .replace(/ة/g, "ه")
    .replace(/ى/g, "ي")
    .replace(/ؤ/g, "و")
    .replace(/ئ/g, "ي");
}

const tokens = n => n.split(/[^\p{L}\p{N}_-]+/u).filter(Boolean);
/** A token and its forms without common Arabic prefixes (و، ال، بال، لل، فال، كال). */
function forms(tok) {
  const out = new Set([tok]);
  for (const p of ["وال", "بال", "فال", "كال", "لل", "ال", "و", "ب", "ل", "ف"]) {
    if (tok.startsWith(p) && tok.length - p.length >= 3) out.add(tok.slice(p.length));
  }
  return out;
}
const tokenSet = n => new Set(tokens(n).flatMap(x => [...forms(x)]));

const FRUIT = /(عصير|وصفه|طعم|حامض|شجره|ليمونا|ليموناده|قشر|juice|recipe|fruit|lemonade|lemon tree|lemon cake)/;
const APP = /(ليمون|\blemon\b|البرنامج|التطبيق|برنامجك|تطبيقك|هذا البرنامج|this app)/;
const SETTINGS = /(اعدادات|الاعداد|اعداداتي|\bsettings?\b|preferences)/;
const HOW = /(كيف|وين|اين|من وين|هل يمكن|هل استطيع|هل اقدر|هل تقدر|هل تستطيع|ممكن|\bhow (do|can|to)\b|\bwhere\b|\bcan i\b|\bcan you\b)/;
const ACTION = /(افعل|فعل|اشغل|شغل|اطفي|اطفئ|اوقف|وقف|تفعيل|تشغيل|اطفاء|ايقاف|اضيف|انزل|نزل|تنزيل|اغير|غير|تغيير|اختار|استخدم|استعمل|\benable\b|\bturn (on|off)\b|\bdisable\b|\bactivate\b|\bswitch\b|\bdownload\b|\bchange\b|\buse\b|\badd\b)/;
const ABOUT = /(ماذا تستطيع|ماذا يمكنك|ما الذي تستطيع|ما هي ميزات|ما ميزات|مميزاتك|ميزاتك|قدراتك|شو تقدر|what can you do|your features|what are you able)/;

/** Is `text` about Lemon itself? `sections` (optional) lets a how-to question count when it hits the guide. Pure. */
export function isAboutLemon(text, sections) {
  const n = normalizeAr(text);
  if (!n.trim()) return false;
  if (SETTINGS.test(n) || ABOUT.test(n)) return true;
  if (APP.test(n) && !FRUIT.test(n)) return true;
  if (HOW.test(n) && ACTION.test(n) && sections) return (rankSections(text, sections, 1)[0]?.score || 0) >= 2;
  return false;
}

/** Score of one section for `n` (normalised) / `toks` (its token forms): a phrase hit is 2, a word 1. */
function score(section, n, toks) {
  let s = 0;
  for (const w of section.words || []) {
    const x = normalizeAr(w);
    if (x.includes(" ")) { if (n.includes(x)) s += 2; } else if (toks.has(x)) s += 1;
  }
  return s;
}

/** The `max` best sections for `text` ([{section, score}], score > 0, best first). Pure. */
export function rankSections(text, sections, max = 3) {
  const n = normalizeAr(text);
  const toks = tokenSet(n);
  return sections.map(section => ({ section, score: score(section, n, toks) }))
    .filter(x => x.score > 0)
    .sort((a, b) => b.score - a.score)
    .slice(0, max);
}

// ---------- tools and their switches ----------

/**
 * Each tool a message may ask for: `need` = the switches it needs (all on), `patch` = turning it on,
 * `kiwi` = a Kiwi tool (not with Ollama), `section` = its guide section, `ask` = regex of a request for it.
 */
export const TOOLS = [
  { id: "web", label: "gd_tool_web", section: "web", kiwi: true, need: ["kiwi_tools", "web_search"],
    ask: /((ابحث|بحث|دور|فتش|شوف)\b.{0,40}(الانترنت|انترنت|النت|الويب|جوجل|غوغل|google|ويكيبيديا))|((اخر|احدث|اليوم) .{0,10}(الاخبار|اخبار))|(الاخبار اليوم)|(سعر .{0,30} (اليوم|الان))|(search (the )?(web|internet|online))|(look (it |this )?up online)|(latest news)/ },
  { id: "code", label: "gd_tool_code", section: "coding", kiwi: true, need: ["kiwi_tools", "kiwi_pc_tools", "kiwi_code_tools"], confirm: true,
    // A request to RUN something (not to write a script: the model writes code without tools).
    ask: /((شغل|نفذ|جرب)( لي)?( هذا| هذه| ذا)? ?(الامر|الكود|السكربت|السكريبت|امر|كود|سكربت|سكريبت|الاوامر)|(شغل|نفذ) .{0,30}(باورشل|powershell|بايثون|python|cmd|terminal)|\b(run|execute) (this |the |a |my |that )?(powershell |python |node )?(code|command|script)s?\b|\brun (it|this) (in|on) (powershell|cmd|the terminal)\b)/ },
  { id: "screen", label: "gd_tool_screen", section: "screen", kiwi: true, need: ["kiwi_tools", "kiwi_screen_tools"], confirm: true,
    ask: /((اضغط|انقر|كبس) على .{0,30}(الشاشه|زر|الزر|ايقونه))|(على شاشتي)|(في شاشتي)|(تحكم (في|ب)(ال)?شاشه)|(حرك (الماوس|الفاره))|(click (on )?(the |this )?(button|icon|screen))|(on my screen)|(control (my|the) screen)/ },
  { id: "pc", label: "gd_tool_pc", section: "pc-tools", kiwi: true, need: ["kiwi_tools", "kiwi_pc_tools"],
    ask: /(ملفاتي|مجلدي|مجلد (التنزيلات|المستندات|الصور)|(على|في) سطح المكتب|(احذف|انسخ|انقل|رتب|نظم|افتح|اعد تسميه) (ال)?(ملف|ملفات|مجلد)|افتح (برنامج|تطبيق)|my files|my folder|(on|in) (the |my )desktop|downloads folder|(delete|copy|move|rename|organi[sz]e|open) (the |my |this )?(file|files|folder))/ },
  { id: "memory", label: "gd_tool_memory", section: "memory", kiwi: false, need: ["memory_enabled"],
    ask: /(تذكر (ان|اني|انني|هذا|هذه)|احفظ (في|ب)ذاكرتك|احفظ هذه المعلومه|لا تنس (ان|اني)|remember (that|this|my)|save (this|that) (to|in) (your )?memory)/ },
  { id: "draw", label: "gd_tool_draw", section: "draw", kiwi: true, need: ["kiwi_tools"],
    ask: /(ارسم|ارسملي|ارسم لي|(صمم|ولد|اصنع|انشئ) (لي )?صوره|\bdraw\b|(generate|make|create) (me )?an? (image|picture))/ },
];

/** Whole patch turning tool `id` on (all the switches it needs). */
export const toolPatch = id => Object.fromEntries((TOOLS.find(x => x.id === id)?.need || []).map(k => [k, true]));

/**
 * "on" | "off" | "ollama" (a Kiwi tool can't run on Ollama) for tool `id` with `settings`; drawing
 * also "missing" (its model isn't downloaded) or "unsuitable" (this PC can't draw), from `facts.draw`. Pure.
 */
export function toolState(id, settings = {}, facts = {}) {
  const tool = TOOLS.find(x => x.id === id);
  if (!tool) return "off";
  if (tool.kiwi && settings.engine === "ollama") return "ollama";
  if (id === "draw" && facts.draw === "unsuitable") return "unsuitable";
  if (id === "draw" && facts.draw === "no") return "missing";
  // memory_enabled defaults to on (missing = on); the others are on only when true.
  const on = k => (k === "memory_enabled" ? settings[k] !== false : !!settings[k]);
  return tool.need.every(on) ? "on" : "off";
}

/** Tools `text` asks for that can't run now: [{id, state}] (toolState's, never "on"). Pure. */
export function offTools(text, settings = {}, facts = {}) {
  const n = normalizeAr(text);
  return TOOLS.filter(x => x.ask.test(n))
    .map(x => ({ id: x.id, state: toolState(x.id, settings, facts) }))
    .filter(x => x.state !== "on");
}

/**
 * The compact state note (one string, a few lines) for a Lemon question. `label(key, vars?)` gives the
 * text in the answer's language (strings gd_*). `facts` (all optional): { model, vision, tools,
 * chatModels, stt, tts, draw: "yes"|"no"|"unsuitable", search, ocr }. Never paths, folders or prompts. Pure.
 */
export function snapshot(settings = {}, facts = {}, label = k => k) {
  const yes = v => label(v ? "gd_yes" : "gd_no");
  const lines = [label("gd_snap_head")];
  const theme = settings.theme || "dark";
  lines.push(`- ${label("gd_snap_general", {
    lang: label(settings.language === "en" ? "gd_lang_en" : "gd_lang_ar"),
    theme,
    engine: label(settings.engine === "ollama" ? "gd_engine_ollama" : "gd_engine_builtin"),
  })}`);
  if (facts.model) {
    lines.push(`- ${label("gd_snap_model", { model: facts.model })}` +
      (facts.vision != null ? ` · ${label("gd_snap_vision")}: ${yes(facts.vision)}` : "") +
      (facts.tools != null ? ` · ${label("gd_snap_tools")}: ${yes(facts.tools)}` : ""));
  } else lines.push(`- ${label("gd_snap_nomodel")}`);
  const states = TOOLS.map(x => [x, toolState(x.id, settings)]);
  const named = list => list.map(([x]) => label(x.label)).join("، ");
  const on = states.filter(([, s]) => s === "on");
  const off = states.filter(([, s]) => s !== "on");
  // The other switches people ask about.
  const extra = [
    ["gd_sw_kiwi", settings.engine !== "ollama" && !!settings.kiwi_tools],
    ["gd_sw_think", !!settings.think],
    ["gd_sw_update", settings.auto_update !== false],
    ["gd_sw_noask", !!settings.kiwi_code_no_ask],
    ["gd_sw_autosend", !!settings.voice_auto_send],
  ];
  const onNames = [...on.map(([x]) => label(x.label)), ...extra.filter(([, v]) => v).map(([k]) => label(k))];
  const offNames = [...off.map(([x]) => label(x.label)), ...extra.filter(([, v]) => !v).map(([k]) => label(k))];
  lines.push(`- ${label("gd_snap_on")}: ${onNames.join("، ") || "—"}`);
  lines.push(`- ${label("gd_snap_off")}: ${offNames.join("، ") || "—"}`);
  if (settings.engine === "ollama" && off.length) lines.push(`- ${label("gd_snap_ollama", { tools: named(off.filter(([, s]) => s === "ollama")) })}`);
  const parts = [
    facts.chatModels != null && `${label("gd_c_chat")}: ${facts.chatModels}`,
    facts.stt != null && `${label("gd_c_stt")}: ${yes(facts.stt)}`,
    facts.tts != null && `${label("gd_c_tts")}: ${yes(facts.tts)}`,
    facts.draw && `${label("gd_c_draw")}: ${facts.draw === "unsuitable" ? label("gd_unsuitable") : yes(facts.draw === "yes")}`,
    facts.search != null && `${label("gd_c_search")}: ${yes(facts.search)}`,
    facts.ocr != null && `${label("gd_c_ocr")}: ${yes(facts.ocr)}`,
  ].filter(Boolean);
  if (parts.length) lines.push(`- ${label("gd_snap_installed")}: ${parts.join(" · ")}`);
  return lines.join("\n");
}
