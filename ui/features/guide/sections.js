// guide/sections.js — «دليل ليمون»: what Lemon can do and where each setting is (owner, 2026-11-29:
// "when I ask Lemon about its settings it knows nothing"). Pure data, no DOM, so node tests read it.
// `[[key]]` is replaced by the UI string `key` (in the answer's language, «…» quoted; names.js), so
// the guide always uses the names the user sees. tests/ui/guide.test.mjs checks every key exists in ar and en.
// `words`: extra search words (normalised by match.js; Arabic without diacritics, alef/yaa/taa forms folded).
// Keep every section short: a few of them ride on one chat turn.

export default [
  {
    id: "settings",
    words: ["اعدادات", "الاعدادات", "اعداد", "خيارات", "تبويب", "settings", "options", "preferences", "tab"],
    ar: "الإعدادات: زر [[settings]] أسفل الشريط الجانبي. تبويباتها: [[set_tab_general]] (اللغة، شكل الأرقام، الألوان)، [[set_tab_chat]] (تعليمات النظام، درجة الإبداع، ذاكرة ليمون)، [[set_tab_ai]] (النموذج الرئيسي، [[setup_title]]، المهام)، [[set_tab_tools]] (أدوات كيوي، التحكم بالملفات، البرمجة، التحكم بالشاشة)، [[set_tab_media]] (تحويل الكلام إلى نص، الرسم)، [[set_tab_privacy]] (البحث في الإنترنت، التحديثات، بياناتك)، [[set_tab_advanced]] (طول السياق، عنوان Ollama)، [[set_tab_about]]. التغييرات تُحفظ بزر [[save]].",
    en: "Settings: the [[settings]] button at the bottom of the sidebar. Tabs: [[set_tab_general]] (language, digits, colours), [[set_tab_chat]] (system prompt, creativity, Lemon's memory), [[set_tab_ai]] (main model, [[setup_title]], tasks), [[set_tab_tools]] (Kiwi tools, file control, coding, screen control), [[set_tab_media]] (speech to text, drawing), [[set_tab_privacy]] (web search, updates, your data), [[set_tab_advanced]] (context length, Ollama address), [[set_tab_about]]. Changes are kept with [[save]].",
  },
  {
    id: "general",
    words: ["لغه", "اللغه", "انجليزي", "عربي", "ارقام", "الارقام", "هنديه", "الوان", "داكن", "فاتح", "ثيم", "مظهر", "language", "english", "arabic", "digits", "theme", "dark", "light", "colours", "colors"],
    ar: "تبويب [[set_tab_general]]: [[language]] تغيّر لغة القوائم (النموذج يردّ بلغة سؤالك دائمًا)، [[digits]] (123 افتراضيًا أو ١٢٣)، [[themeColors]]: داكن (افتراضي)، فاتح، حسب النظام، ليموني، أزرق ليلي، أخضر هادئ، تباين عالٍ.",
    en: "[[set_tab_general]] tab: [[language]] changes the menus' language (the model always answers in your language), [[digits]] (123 by default, or ١٢٣), [[themeColors]]: dark (default), light, system, lemon, night blue, calm green, high contrast.",
  },
  {
    id: "chat-settings",
    words: ["تعليمات", "النظام", "برومبت", "ابداع", "حراره", "temperature", "system", "prompt", "creativity", "اسلوب", "باختصار"],
    ar: "تبويب [[set_tab_chat]]: [[systemPrompt]] تعليمات ثابتة يقرؤها النموذج قبل كل محادثة (مثل «أجب باختصار»)؛ [[temperature]] من 0 إلى 2، الافتراضي 0.7 (الأقل أدق، الأعلى أكثر خيالًا).",
    en: "[[set_tab_chat]] tab: [[systemPrompt]] = standing instructions read before every chat (e.g. \"keep answers short\"); [[temperature]] from 0 to 2, default 0.7 (lower = more exact, higher = more imaginative).",
  },
  {
    id: "memory",
    words: ["ذاكره", "الذاكره", "تذكر", "تتذكر", "تذكرني", "اسمي", "معلومات عني", "انسى", "memory", "remember", "forget", "notebook", "دفتر"],
    ar: "[[mem_section]] (تبويب [[set_tab_chat]]): مفتاح [[mem_toggle]]، مشغّل افتراضيًا. يحفظ معلومات قصيرة عنك على جهازك فقط وبعد موافقتك على بطاقة؛ زر [[mem_open]] يعرضها ويعدّلها ويحذفها. وفي المحادثات الطويلة يلخّص «دفتر ليمون» الرسائل القديمة تلقائيًا ويستعيد منها ما يلزم.",
    en: "[[mem_section]] ([[set_tab_chat]] tab): switch [[mem_toggle]], on by default. It keeps short facts about you on this PC only, after you approve a card; [[mem_open]] shows, edits and deletes them. In long chats \"Lemon's notebook\" folds old messages automatically and recalls what is needed.",
  },
  {
    id: "models",
    words: ["نموذج", "النموذج", "موديل", "الموديل", "موديلات", "نماذج", "تغيير النموذج", "تنزيل", "تحميل", "حذف", "مقترح", "اقوى", "اسرع", "qwen", "gemma", "model", "models", "download", "switch model", "recommended", "ollama", "engine", "محرك"],
    ar: "النماذج: قائمة اسم النموذج أعلى المحادثة تبدّل النموذج الحالي، وفيها [[manageModels]] و[[setup_title]]. نافذة [[modelsTitle]] (زر [[models]] في الشريط الجانبي) تعرض المثبّت وتنزّل من القائمة مع تقييم لجهازك و[[recommendedBadge]]؛ التنزيل يستمر في الخلفية ويظهر تقدّمه على زر [[models]]. [[starterTag]]: النموذج المبدئي، يعمل بلا إنترنت. يمكن استعمال برنامج Ollama بدل [[engineBundled]].",
    en: "Models: the model name menu at the top of the chat switches the current model; it also has [[manageModels]] and [[setup_title]]. The [[modelsTitle]] window ([[models]] in the sidebar) lists installed models and downloads from the catalog with a rating for this PC and [[recommendedBadge]]; downloads go on in the background and show on the [[models]] button. [[starterTag]]: the starter model, works offline. Ollama can be used instead of the [[engineBundled]].",
  },
  {
    id: "setup",
    words: ["تجهيز", "جهز", "كل شيء", "ينقص", "ناقص", "ما الذي ينقص", "تنزيل الكل", "مكونات", "setup", "everything", "missing", "components", "download all"],
    ar: "[[setup_title]]: صفحة تعرض كل قدرة (نموذج المحادثة المقترح لجهازك، قارئ الصور، تحويل الكلام إلى نص، الرسم، البحث الذكي، قراءة النص من الصور) وحالتها وحجمها، مع زر [[setup_all]] الذي ينزّل الناقص المناسب لجهازك في الخلفية. تفتح من قائمة النموذج ومن تبويب [[set_tab_ai]] في الإعدادات.",
    en: "[[setup_title]]: a page listing each capability (the recommended chat model for this PC, image reader, speech to text, drawing, smart search, reading text from images) with its status and size, and [[setup_all]] to download what is missing and suits this PC, in the background. Open it from the model menu or the [[set_tab_ai]] tab in Settings.",
  },
  {
    id: "images",
    words: ["صوره", "صور", "الصوره", "ارفق", "ارفاق", "قارئ الصور", "رؤيه", "ملف الرؤيه", "يرى", "تشوف", "vision", "image", "picture", "photo", "attach", "mmproj"],
    ar: "إرفاق صورة: زر «+» بجانب مربع الكتابة ← [[attach_image]] (أو اسحب الصورة). يحتاج نموذجًا يرى الصور: نماذج Qwen وGemma في القائمة لها «قارئ صور» (ملف الرؤية) يُنزَّل مرة واحدة؛ إن نقص يعرض ليمون زر تنزيله. [[attach_ocr]] يستخرج النص من صورة أو صفحة ممسوحة بأي نموذج، ويحتاج تنزيل قارئ النص (Nuqta) أول مرة.",
    en: "Attaching an image: the «+» button next to the message box → [[attach_image]] (or drag the picture in). It needs a model that can see: the catalog's Qwen and Gemma models have an image reader (vision file) downloaded once; when it is missing Lemon offers it. [[attach_ocr]] takes the text out of a picture or scanned page with any model; it needs the text reader (Nuqta) downloaded the first time.",
  },
  {
    id: "files-attach",
    words: ["ملف", "ارفاق ملف", "pdf", "وورد", "word", "file", "حفظ الرد", "حفظ كملف", "تعديل", "اعاده", "نسخ", "export", "save", "edit", "regenerate", "تصدير"],
    ar: "في المحادثة: «+» ← [[attach_file]] (نص أو كود أو PDF أو Word). تحت كل رد: [[copy]]، [[regenerate]]، [[save_button]] (Word أو PDF أو Markdown أو نص). تحت رسالتك: [[edit]] (أو ↑ في مربع فارغ). زر التصدير أعلى المحادثة يحفظها في «المستندات».",
    en: "In a chat: «+» → [[attach_file]] (text, code, PDF or Word). Under every reply: [[copy]], [[regenerate]], [[save_button]] (Word, PDF, Markdown or text). Under your message: [[edit]] (or ↑ in an empty box). The export button at the top saves the chat to Documents.",
  },
  {
    id: "thinking",
    words: ["تفكير", "تفكير عميق", "فكر", "think", "thinking", "reasoning"],
    ar: "[[deepThinking]]: مفتاح أعلى المحادثة بجانب اسم النموذج، للنماذج التي تدعمه؛ يفكّر النموذج قبل أن يجيب (أدق وأبطأ). مطفأ افتراضيًا.",
    en: "[[deepThinking]]: a switch at the top next to the model name, for models that support it; the model thinks before answering (more exact, slower). Off by default.",
  },
  {
    id: "kiwi-tools",
    words: ["ادوات", "اداه", "ادوات كيوي", "كيوي", "تذكير", "بحث سريع", "instafind", "مبلغ", "تفقيط", "بالحروف", "tools", "kiwi", "reminder", "amount in words"],
    ar: "[[kt_section]] (تبويب [[set_tab_tools]]): مفتاح [[kt_toggle]]، مشغّل افتراضيًا، ويعمل مع المحرك المدمج فقط وبنموذج يدعم الأدوات. يبحث عن ملفاتك بالاسم عبر «بحث سريع» (InstaFind)، ويقرأ ملفًا وجده أو اخترته، ويكتب المبالغ بالحروف، وينشئ تذكيرًا لتطبيق «تذكّرني». كل ما يغيّر شيئًا يسألك على بطاقة أولًا.",
    en: "[[kt_section]] ([[set_tab_tools]] tab): switch [[kt_toggle]], on by default; built-in engine only, with a model that takes tools. It finds your files by name with InstaFind, reads a file it found or you picked, writes amounts in words and creates a reminder for Remember Me. Anything that changes something asks on a card first.",
  },
  {
    id: "pc-tools",
    words: ["ملفاتي", "مجلد", "مجلدات", "انسخ", "انقل", "احذف", "اعاده تسميه", "افتح", "تطبيق", "سطح المكتب", "التحكم بالملفات", "files", "folder", "copy", "move", "delete", "rename", "open", "launch", "undo", "تراجع", "وورد", "اكسل", "عرض تقديمي", "docx", "xlsx", "pptx", "ترجمه ملف"],
    ar: "[[kt_pc_toggle]] (تبويب [[set_tab_tools]]، تحت أدوات كيوي، مشغّل افتراضيًا): يتصفّح المجلدات ويبحث فيها، يفتح الملفات والتطبيقات، ينشئ وينسخ وينقل ويعيد التسمية، ويحذف إلى سلة المحذوفات فقط؛ كل تغيير على بطاقة ويمكن التراجع عنه. ومعه أدوات الكتابة: إنشاء ملف وورد أو إكسل أو عرض تقديمي وترجمة ملف.",
    en: "[[kt_pc_toggle]] ([[set_tab_tools]] tab, under Kiwi tools, on by default): browses and searches folders, opens files and apps, creates, copies, moves and renames, and deletes to the Recycle Bin only; every change is on a card and can be undone. With it come the writing tools: create a Word, Excel or PowerPoint file and translate a file.",
  },
  {
    id: "coding",
    words: ["برمجه", "كود", "powershell", "باورشل", "امر", "اوامر", "سكربت", "بايثون", "python", "node", "شغل الكود", "نفذ", "terminal", "cmd", "code", "coding", "script", "run"],
    ar: "[[cr_toggle]] (تبويب [[set_tab_tools]]، مطفأ افتراضيًا، يحتاج التحكم بالملفات): يبحث في مجلد الكود، يعدّل ملفًا بعد أن يريك التغيير، ويشغّل أمر PowerShell أو كود Python/Node؛ ترى كل أمر على بطاقة قبل تشغيله. [[cr_no_ask]] اختياري ومطفأ افتراضيًا.",
    en: "[[cr_toggle]] ([[set_tab_tools]] tab, off by default, needs file control): searches a code folder, edits a file after showing the change, runs a PowerShell command or Python/Node code; you see every command on a card first. [[cr_no_ask]] is optional and off by default.",
  },
  {
    id: "screen",
    words: ["الشاشه", "شاشه", "التحكم بالشاشه", "الفاره", "الماوس", "اضغط على", "انقر", "screen", "mouse", "click", "keyboard"],
    ar: "[[sc_toggle]] (تبويب [[set_tab_tools]]، مطفأ افتراضيًا): يرى ليمون الشاشة ويستخدم الفأرة ولوحة المفاتيح لإنهاء مهمة؛ يحتاج نموذجًا يرى الصور، ويسألك مرة لكل مهمة، ويتوقف بـ Ctrl+Alt+S أو بتحريك الفأرة.",
    en: "[[sc_toggle]] ([[set_tab_tools]] tab, off by default): Lemon looks at the screen and uses mouse and keyboard to finish a task; it needs a model that can see images, asks once per task, and stops with Ctrl+Alt+S or when you move the mouse.",
  },
  {
    id: "web",
    words: ["انترنت", "الانترنت", "النت", "ويب", "ابحث", "بحث", "اخبار", "ويكيبيديا", "مصادر", "اونلاين", "web", "internet", "search", "online", "news", "wikipedia", "sources"],
    ar: "[[web_section]] (تبويب [[set_tab_privacy]]): مفتاح [[web_toggle]]، مطفأ افتراضيًا، ويحتاج أن يكون [[kt_toggle]] مشغّلًا (تبويب [[set_tab_tools]]). يرسل نص البحث فقط (لا ملفاتك ولا محادثاتك) إلى مصادر رسمية مجانية (ويكيبيديا، ويكاموس، GitHub، Stack Overflow، أبحاث وكتب…)، ويمكنك إلغاء أي مصدر من القائمة تحته. كل بحث يظهر على بطاقة.",
    en: "[[web_section]] ([[set_tab_privacy]] tab): switch [[web_toggle]], off by default, needs [[kt_toggle]] on ([[set_tab_tools]] tab). Only the search text goes out (never your files or chats), to free official sources (Wikipedia, Wiktionary, GitHub, Stack Overflow, papers, books…); untick any source in the list below it. Every search shows on a card.",
  },
  {
    id: "draw",
    words: ["ارسم", "رسم", "الرسم", "صوره من وصف", "توليد صور", "draw", "drawing", "generate image", "image generation", "z-image", "picture of"],
    ar: "الرسم: زر [[ig_button]] بجانب مربع الكتابة (صف الصورة ثم أرسل)، أو اطلب من النموذج أن يرسم (يحتاج أدوات كيوي). يحتاج تنزيل نموذج الرسم مرة واحدة (Z-Image أو SD-Turbo حسب جهازك) ولا يعمل على الأجهزة الضعيفة؛ يتوقف نموذج المحادثة مؤقتًا أثناء الرسم.",
    en: "Drawing: the [[ig_button]] button next to the message box (describe the picture, then send), or ask the model to draw (needs Kiwi tools). The drawing model is downloaded once (Z-Image or SD-Turbo depending on the PC) and doesn't run on weak PCs; the chat model pauses while drawing.",
  },
  {
    id: "voice",
    words: ["صوت", "الصوت", "كلام", "تكلم", "اتكلم", "املاء", "ميكروفون", "مايك", "محادثه صوتيه", "اقرا", "بصوت", "voice", "speech", "talk", "dictation", "microphone", "mic", "read aloud", "whisper", "f9"],
    ar: "الصوت (تبويب [[set_tab_media]]): زر الميكروفون في مربع الكتابة للإملاء، وفي أي حقل نص Ctrl+Shift+Space أو F9؛ و[[voice_mode]] تتكلم ويردّ ليمون بصوته. [[voice_setModel]] «تلقائي حسب جهازك» افتراضيًا؛ يحتاج نموذج الكلام تنزيلًا مرة واحدة. [[voice_speak]] تحت كل رد يقرأ بأصوات ويندوز المثبّتة؛ للعربية أضف صوتًا عربيًا من إعدادات ويندوز (الوقت واللغة ← الكلام) مرة واحدة. [[voice_setAutoSend]] مطفأ افتراضيًا.",
    en: "Voice ([[set_tab_media]] tab): the microphone button in the message box dictates; in any text field Ctrl+Shift+Space or F9; [[voice_mode]]: you talk and Lemon answers aloud. [[voice_setModel]] is \"auto for this PC\" by default; the speech model is downloaded once. [[voice_speak]] under every reply reads with the Windows voices installed; for Arabic, add an Arabic voice once in Windows Settings (Time & language → Speech). [[voice_setAutoSend]] is off by default.",
  },
  {
    id: "assistants",
    words: ["مساعد", "مساعدين", "المساعدون", "معرفه", "قاعده معرفه", "مستندات", "ملفاتي الخاصه", "assistant", "assistants", "knowledge", "rag", "documents", "bge"],
    ar: "[[asst_section]] (في الشريط الجانبي): [[asst_new]] بتعليمات ومعرفة خاصة (ملفات وملاحظات) يجيب منها ويذكر المصادر؛ يحتاج «البحث الذكي» (نموذج bge-m3) لفهرسة المعرفة. يوجد «مساعد ويندوز» جاهز لمشاكل ويندوز الشائعة.",
    en: "[[asst_section]] (in the sidebar): [[asst_new]] with its own instructions and knowledge (files and notes) that it answers from with sources; indexing needs \"smart search\" (the bge-m3 model). A ready \"Windows helper\" answers common Windows problems.",
  },
  {
    id: "writing",
    words: ["تدقيق", "املائي", "نحوي", "ترجمه", "ترجم", "اعاده صياغه", "صياغه", "قوالب", "رساله رسميه", "proofread", "translate", "rephrase", "templates", "writing"],
    ar: "[[wr_button]] (زر بجانب مربع الكتابة): [[wr_proof]]، [[wr_translate]]، إعادة صياغة رسمية أو مبسّطة أو مختصرة، و[[wr_templates]]؛ تعمل على نص مربع الكتابة أو على نص تحدّده في المحادثة.",
    en: "[[wr_button]] (next to the message box): [[wr_proof]], [[wr_translate]], formal/simple/short rephrasing and [[wr_templates]]; on the message box text or on text you select in the chat.",
  },
  {
    id: "tasks",
    words: ["مهمه", "مهام", "المهام", "في الخلفيه", "task", "tasks", "background"],
    ar: "[[tk_title]] (زر في الشريط الجانبي): مهمة طويلة يعمل عليها ليمون في الخلفية بالأدوات والبطاقات نفسها، مع إيقاف مؤقت وسجل؛ تحتاج أدوات كيوي والتحكم بالملفات.",
    en: "[[tk_title]] (a sidebar button): a long job Lemon works on in the background with the same tools and cards, with pause and a log; needs Kiwi tools and file control.",
  },
  {
    id: "online",
    words: ["على الانترنت", "مكان المحادثه", "chatgpt", "gemini", "claude", "جهازي", "online mode", "on my device"],
    ar: "[[mode_label]] (أعلى الشريط الجانبي): [[mode_local]] (افتراضي، كل شيء على جهازك) أو [[mode_online]] لفتح مواقع ذكاء اصطناعي بحسابك داخل ليمون؛ ليمون لا يقرأ تلك الصفحات ولا يرسل لها محادثاتك.",
    en: "[[mode_label]] (top of the sidebar): [[mode_local]] (default, everything on this PC) or [[mode_online]] to open AI sites with your own account inside Lemon; Lemon never reads those pages or sends them your chats.",
  },
  {
    id: "advanced",
    words: ["سياق", "طول السياق", "ذاكره المحادثه", "ollama", "عنوان", "متقدم", "context", "num_ctx", "advanced", "ram"],
    ar: "تبويب [[set_tab_advanced]]: [[contextLength]] («تلقائي» افتراضيًا حسب ذاكرة جهازك؛ الأكبر يتذكّر أكثر ويستهلك ذاكرة أكثر)، و[[ollamaUrl]] (افتراضيًا http://127.0.0.1:11434، فقط لمن يستعمل Ollama).",
    en: "[[set_tab_advanced]] tab: [[contextLength]] (\"auto\" by default, from this PC's memory; bigger remembers more and uses more memory) and [[ollamaUrl]] (default http://127.0.0.1:11434, only for Ollama users).",
  },
  {
    id: "privacy",
    words: ["خصوصيه", "بياناتي", "محادثاتي", "اين تحفظ", "يرسل", "امان", "privacy", "data", "where", "offline", "بلا انترنت", "تحديث", "تحديثات", "update", "updates", "تصدير المحادثات"],
    ar: "الخصوصية: كل شيء يعمل على جهازك بلا إنترنت بعد تنزيل النماذج. لا يخرج شيء إلا: نص البحث عند تشغيل البحث في الإنترنت، تنزيل النماذج، وفحص [[upd_section]] ([[upd_auto]] في تبويب [[set_tab_privacy]]، مشغّل افتراضيًا). [[fr_export]] في تبويب [[set_tab_privacy]] يحفظ كل المحادثات في ملف.",
    en: "Privacy: everything runs on this PC, offline once models are downloaded. Only these go out: the search text when web search is on, model downloads, and the [[upd_section]] check ([[upd_auto]] in the [[set_tab_privacy]] tab, on by default). [[fr_export]] in the [[set_tab_privacy]] tab saves every chat to one file.",
  },
];
