# Changelog / سجل التغييرات

All notable changes to this project. Format: [Keep a Changelog](https://keepachangelog.com/), versions: [SemVer](https://semver.org/).

## [Unreleased]

### العربية
- 🔊 **القراءة بصوت عالٍ بأصوات ويندوز:** لم يعد ليمون يعرض تنزيل الصوت العربي MMS، لأن ترخيصه (CC BY-NC 4.0) يمنع الاستخدام التجاري. تُقرأ الردود العربية بصوت ويندوز العربي، ويشرح ليمون كيف تضيفه مجانًا. من نزّل الصوت من قبل يبقى يعمل عنده كما هو.

### English
- 🔊 **Read-aloud uses the Windows voices:** Lemon no longer offers the MMS Arabic voice, whose licence (CC BY-NC 4.0) forbids commercial use. Arabic replies are read with a Windows Arabic voice, and Lemon explains how to add one for free. A copy that was already downloaded keeps working.

## [3.3.0] — 2026-11-29

### العربية
- 🍋 **ليمون يعرف نفسه:** اسأله «كيف أشغّل البحث في الإنترنت؟» أو «ما الإعدادات المطفأة عندي؟» فيجيبك بأسماء الأزرار والتبويبات الصحيحة وبحالة إعداداتك الآن («دليل ليمون»).
- 🧰 **«تجهيز ليمون»:** صفحة تعرض كل قدرات ليمون وما يناسب جهازك منها (النموذج المقترح، قارئ الصور، تحويل الكلام، الصوت العربي، الرسم، البحث الذكي، قراءة النص من الصور) مع الحجم والمساحة الفارغة، وزر «نزّل كل شيء» في الخلفية. تظهر في أول تشغيل، ومن قائمة النموذج والإعدادات، وتنبيه صغير حين ينقص شيء مهم.
- 🖼️ **صورة والنموذج لا يقرأ الصور:** شرح واضح وزر «نزّل قارئ الصور» أو التبديل إلى نموذج يقرأ الصور، أو «اقرأ النص من الصورة».
- 🔌 **أداة مطفأة:** إن طلبت شيئًا أداته مطفأة (البحث في الإنترنت، البرمجة، التحكم بالشاشة أو بالملفات، الذاكرة، الرسم) يخبرك ليمون ويظهر زر «شغّله».
- ⚙️ **إعدادات مرتّبة في تبويبات:** عام، المحادثة، الذكاء والنماذج، الأدوات، الصوت والصور، الخصوصية والإنترنت، متقدم، حول.
- 📦 **برنامج تثبيت لليمون** `Lemon-Setup-x64.exe`: يثبّته لحسابك بلا صلاحيات مدير، مع اختصار في قائمة ابدأ وإزالة من «التطبيقات»؛ تبقى المحادثات والموديلات بعد الإزالة.

### English
- 🍋 **Lemon explains itself:** questions about its features and settings get answers with the real button/tab names and the current settings.
- 🧰 **“Set up Lemon”:** every capability and what suits this PC, with sizes, free space and “Download everything” (background); on first run, from the model menu and Settings, plus a small notice when something important is missing.
- 🖼️ **An image the model can't read:** a clear explanation with “Download the image reader”, a switch to a model that reads images, or “Read the text from the image”.
- 🔌 **A tool that is off:** Lemon says so and shows a “Turn on” button.
- ⚙️ **Settings in tabs.** `GET /engine/catalog` also returns `models_free_bytes`.
- 📦 **Windows installer** (per-user, Start menu, uninstall keeps chats and models), published next to `local-ai-chat.exe`.

## [3.2.0] — 2026-11-29

### العربية
- 🧠 **نموذج رئيسي أقوى للأجهزة القوية: Qwen3.6 35B.** اخترناه بعد مقارنة عمياء لستة نماذج. جودته في العربية تساوي Gemma 26B، لكنه أسرع منه بنحو 45% في الرد، وأسرع بخمس مرات في قراءة النصوص الطويلة. ينجح في البرمجة، ويفهم الصور. يختاره ليمون تلقائيًا للأجهزة التي فيها 48 GB رام وكرت شاشة 8 GB، وتبقى الأجهزة الأخرى على ما يناسبها.
- 🎙️ **كتابة بالكلام أدق:** نموذج Qwen3-ASR يخطئ في العربية أقل من Whisper بنحو الثلث. يعمل على المعالج بجانب النموذج الرئيسي، ويبقى Whisper بديلًا.
- 🔎 **«اقرأ النص من صورة بدقة»:** خيار جديد في قائمة «+»، يستعمل نموذج Nuqta المتخصص بقراءة الصفحات العربية الممسوحة.

### English
- 🧠 **Qwen3.6 35B-A3B is the recommended main model** on PCs with 48 GB RAM or more and an 8 GB GPU, at up to 16k context. It ties Gemma 26B on Arabic quality and is faster.
- 🎙️ **Qwen3-ASR 1.7B for dictation:** about a third fewer Arabic errors than Whisper. It runs on the CPU, with Whisper as the fallback.
- 🔎 **Accurate text from an image** with Nuqta Arabic OCR 4B, from the «+» menu.

## [3.1.0] — 2026-11-29

### العربية
- 📓 **«دفتر ليمون»:** حين تطول المحادثة يلخّص ليمون أقدمها تلقائيًا وبهدوء، ويتذكّر ما مضى منها، بلا رسالة «امتلأت الذاكرة».
- ⚡ **ردود أسرع** على كروت الشاشة: قراءة الطلب أسرع بنحو 30%، وذاكرة أقل.
- 🥝 **أدوات كيوي أوسع**، وكلها بعد موافقتك ببطاقة:
  - إدارة الملفات وأوامر PowerShell؛
  - إنشاء مستندات Word وPDF؛
  - تشغيل الكود والتحكم بالشاشة؛
  - ذاكرة طويلة؛
  - بحث اختياري على الإنترنت عبر واجهات رسمية مجانية؛
  - مهام تعمل في الخلفية.
- 🎙️ **الصوت:** تكلّم بدل الكتابة، وراجِع النص قبل إرساله؛ ويقرأ ليمون الرد بصوت عربي يعمل على جهازك.
- 🎨 **«ارسم»:** وضع رسم تشغّله ثم تكتب ما تريد. على كروت الشاشة يستعمل نموذج Z-Image-Turbo بوجوه وأيادٍ سليمة.
- ⬇️ **التنزيلات تكمل في الخلفية** حتى لو أغلقت النافذة، وكل ميزة تعرض تنزيل ما تحتاجه بضغطة واحدة.
- ✏️ **المحادثة:**
  - زر «إيقاف»؛
  - إلغاء رسالة ما زالت تنتظر؛
  - تعديل رسالتك وإعادة إرسالها؛
  - نسخ رسائلك؛
  - حفظ الرد كملف Word أو PDF أو Markdown.
- 🎨 **المظهر والإعدادات:** 7 ألوان، وإعدادات مقسّمة ومشروحة بالعربي، وقيم افتراضية تناسب جهازك.
- 🧯 **إصلاحات:**
  - خطأ «exceeds the available context size» صار يُعالج تلقائيًا؛
  - إصلاح خطأ JSON عند إنشاء المستندات؛
  - إصلاح اتجاه القوائم التي فيها أسماء ملفات.

### English
- 📓 **Lemon's notebook:** long chats are compacted silently with recall, so they never hit a "context full" error.
- ⚡ **Faster on GPUs:** larger batches, and no RAM copy of the model when RAM allows it.
- 🥝 **Kiwi tools,** each behind an approval card:
  - files and PowerShell;
  - Word and PDF writing;
  - code run and screen control;
  - memory;
  - optional web search through official free APIs;
  - background tasks.
- 🎙️ **Voice:** dictation with review before sending, and on-device Arabic read-aloud.
- 🎨 **Draw mode («ارسم»)** with Z-Image-Turbo on GPUs.
- ⬇️ **Background downloads** that survive closed dialogs, with one-click offers for what each feature needs.
- ✏️ **Chat:**
  - stop, cancel and edit;
  - copy your own messages;
  - save a reply as Word, PDF or Markdown.
- 🎨 **Look and settings:** 7 themes, and grouped settings with explanations.

## [3.0.0] — 2026-11-28

### العربية
- 🍋 **محرك مدمج بلا Ollama:** يأتي Lemon بمحرك llama.cpp (Vulkan) يعمل على كرت الشاشة أو المعالج، ويبقى Ollama خيارًا لمن يريده. في النسخة المحمولة يُنزَّل المحرك (نحو 40 ميغابايت) من «الموديلات» عند أول تشغيل ويُتحقَّق من سلامته.
- 🧠 **نموذج جديد افتراضي: Gemma 4 E2B** — اختير بعد اختبار سبعة نماذج على 120 سؤالًا عربيًا: أفضل عربية بلا خلط لغات، ويجيب بالإنجليزية عن السؤال الإنجليزي. ونماذج أكبر في «الموديلات» حسب ذاكرة جهازك وكرت شاشته (مثل Gemma 4 26B-A4B للأجهزة القوية)، بتنزيل يمكن إيقافه واستئنافه.
- ⚡ **أسرع:** يُحمَّل النموذج في الخلفية بمجرد فتح البرنامج أو اختياره، فلا ينتظر أول رد؛ و«التفكير» يعمل فقط حين تفعّل «تفكير عميق» (ردود أسرع بنحو مرتين ونصف)؛ واستهلاك أقل للذاكرة.
- 🌐 **وضع «على الإنترنت»:** افتح ChatGPT وClaude وDeepSeek وCopilot داخل Lemon بحسابك أنت، ولكل موقع بيانات منفصلة يمكنك مسحها.
- 🥝 **أدوات كيوي (تجريبية):** يستطيع Lemon البحث في ملفاتك عبر «بحث سريع» وقراءة ملف تختاره وتلخيصه — بعد موافقتك على كل خطوة.
- 🪟 **«مساعد ويندوز»:** مساعد مدمج فيه نحو 120 مقالة عربية قصيرة عن مشاكل ويندوز 10/11 الشائعة، يجيب منها ويعرض زر «فتح هذا الإعداد».
- 🗣️ **اختيار اللغة عند أول تشغيل:** العربية أو English، ويمكن تغييرها لاحقًا من الإعدادات.
- ➗ **الرياضيات تظهر نصًا نظيفًا** (3 × 12) بدل رموز LaTeX، وأسماء النماذج مفهومة (Gemma 4 E2B بدل اسم الملف).
- 🚩 **زر «إبلاغ»** تحت كل رد، وقسم «حول» يوضّح الخصوصية واستعمال الذكاء الاصطناعي.
- 🧯 رسالة واضحة إن غاب مكوّن WebView2 من ويندوز 10، مع رابط تنزيله المجاني.
- 🛡️ إصلاحات أمان: تحديث مكتبتين خارجيتين (cookie وurl)، وروابط تُفتح بأمان، وحدود أدق لما يُسمح بفتحه.

### English
- 🍋 **Built-in engine, no Ollama needed:** Lemon ships llama.cpp (Vulkan) on the GPU or CPU; Ollama stays an option. The portable build downloads the engine (~40 MB) from "Models" on first run and verifies it.
- 🧠 **New default model, Gemma 4 E2B**, picked after testing seven models on 120 Arabic questions: best Arabic with no mixed scripts, and English answers to English questions. Bigger models in "Models" match your RAM and GPU (e.g. Gemma 4 26B-A4B on strong PCs), with resumable downloads.
- ⚡ **Faster:** the selected model loads in the background as soon as Lemon opens, so the first answer doesn't wait; thinking runs only with "Deep thinking" on (about 2.5× faster answers); lower memory use.
- 🌐 **Online mode:** ChatGPT, Claude, DeepSeek and Copilot inside Lemon with your own account, each with separate data you can clear.
- 🥝 **Kiwi tools (experimental):** Lemon can search your files through InstaFind and read and summarise a file you pick — after you approve each step.
- 🪟 **"Windows Helper":** a built-in assistant with ~120 short Arabic articles on common Windows 10/11 problems, with an "Open this setting" button.
- 🗣️ **Pick the language on first run:** Arabic or English; change it later in Settings.
- ➗ **Math shows as clean text** (3 × 12) instead of LaTeX, and models show friendly names.
- 🚩 **Report button** under every answer, and an About section on privacy and AI use.
- 🧯 A clear message when Windows 10 lacks the WebView2 Runtime, with the free download link.
- 🛡️ Security: updated cookie and url crates, safer link opening, tighter rules on what may be opened.

## [2.3.0] — 2026-11-18

> ملاحظة صريحة: هذا الإصدار مُختبَر آليًا في CI ولم يُجرَّب بعد على جهاز ويندوز حقيقي.
>
> Honest note: tested automatically in CI, not yet on a real Windows PC.

### العربية
- 📜 **الرخصة:** Lemon أصبح برنامجاً مملوكاً (مجانياً)؛ إشعارات الأطراف الثالثة دون تغيير.
- 🧯 **سجل الأعطال:** عند توقّف Lemon بشكل غير متوقع يُحفظ السبب في `crash.txt` داخل مجلد البيانات، ويظهر تنبيه في التشغيل التالي مع زر لفتح المجلد.
- 🌐 **لغة التشغيل الأول تتبع ويندوز:** عربية إن كانت لغة واجهة ويندوز عربية، وإلا فالإنجليزية. اختيارك المحفوظ يبقى هو الأساس دائمًا.
- ⬇️ **زر «تنزيل Ollama»** في شريط «Ollama غير شغّال» يفتح صفحة التنزيل الرسمية (ollama.com/download).
- 🔤 **الأرقام:** أرقام 123 افتراضيًا في الواجهة العربية مع خيار في الإعدادات لعرض ١٢٣، وحقول الأرقام تقبل الشكلين.
- 🆘 **الدعم:** قسم «الدعم» في الإعدادات فيه بريد support@fastkiwi.app وصفحة الدعم، و«تراخيص البرامج مفتوحة المصدر».
- 📜 **إشعارات الطرف الثالث:** ملف `THIRD-PARTY-NOTICES.txt` يُولَّد من `Cargo.lock` (`tools/make_notices.py`) ومضمّن في البرنامج، ويتحقق CI من أنه محدَّث وأن كل التراخيص مسموحة.
- 🪛 علامة «…» في نصوص الحقول الفارغة صارت في نهاية الجملة العربية لا في بدايتها.
- 🧩 **يعمل دون Visual C++ Runtime:** صار البرنامج يعمل على أي ويندوز 10/11 دون تثبيت حزمة Microsoft Visual C++ (كان الإصدار 2.2.0 لا يفتح على الأجهزة التي تخلو منها). ويتحقق CI من أن الملف لا يعتمد إلا على مكتبات ويندوز نفسها.
- 🔏 **تحديثات موقّعة:** صار المحدِّث قادرًا على التحقق من توقيع minisign لكل تحديث (`local-ai-chat.exe.minisig`) بمفاتيح مضمّنة في البرنامج، ويجب أن يطابق التوقيع رقم الإصدار نفسه. عند إضافة المفاتيح يُرفض أي تحديث بلا توقيع صالح، وتظهر رسالة واضحة مع رابط للتنزيل اليدوي. ما دامت قائمة المفاتيح فارغة يبقى السلوك كما هو (التحقق بـ sha256 فقط).
- 🛡️ **إصدار أكثر أمانًا على GitHub:** تثبيت كل الإجراءات (actions) على commit محدد، وصلاحيات قراءة فقط افتراضيًا، والتوقيع يجري في بيئة `release` بعد موافقة المالك، مع شهادة مصدر البناء (attestation)، وإنشاء الإصدار كمسودة لا تُنشر إلا بعد التأكد من وجود الملفات الثلاثة. أُضيف Dependabot. دليل المالك: `RELEASING.md`.
- 🚂 **إصدار بلا وسوم يدوية:** يكفي دمج طلب يرفع رقم الإصدار في `Cargo.toml`؛ يبني GitHub البرنامج وينتظر موافقة المالك ثم ينشئ الوسم والإصدار بنفسه. الدمج بلا تغيير في الرقم لا ينشر شيئًا.
- 🥝 **المزيد من FastKiwi:** قسم في الإعدادات يعرض برامج FastKiwi الأخرى بالعربية والإنجليزية مع رابط صفحة كل برنامج على fastkiwi.app، ورابط متجر Microsoft حين يكون البرنامج منشورًا فيه. القائمة نسخة مضمّنة في البرنامج (`tools/sync_apps.py`)، فلا يتصل بالإنترنت لعرضها، ولا يُنزّل أو يثبّت شيئًا.
- 🔕 **رسالة هادئة عند تعذّر الوصول إلى خادم التحديثات** (HTTP 403 أو 404 أو 429): «تعذّر الوصول إلى خادم التحديثات الآن. برنامجك يعمل كالمعتاد، وسنحاول مرة أخرى لاحقًا.» بدل «rate limit… try again later»، وتظهر فقط عند الضغط على «التحقق من التحديثات»؛ الفحص التلقائي يبقى صامتًا.

### English
- 📜 **Licence:** Lemon is now proprietary (free); third-party notices unchanged.
- 🧯 **Crash log:** panics are recorded to `crash.txt` in the data folder; the next start shows a one-line notice with an "Open folder" button.
- 🌐 **First run follows the Windows display language:** Arabic on Arabic Windows, English otherwise. A saved choice always wins.
- ⬇️ **"Get Ollama"** button in the "Ollama isn't running" banner, opening ollama.com/download.
- 🔤 **Digits:** Western 123 by default in the Arabic UI, with a setting for Arabic-Indic ١٢٣; number fields accept both.
- 🆘 **Support** section in Settings: support@fastkiwi.app, the support page and the open-source licences.
- 🔕 **Calm "update server can't be reached" message** for HTTP 403, 404 and 429: "The update server can't be reached right now. Your app keeps working; we'll try again later." instead of a rate-limit error, shown only after "Check for updates"; automatic checks stay silent.
- 📜 **Third-party notices:** `THIRD-PARTY-NOTICES.txt`, generated from `Cargo.lock` by `tools/make_notices.py`, embedded in the exe; CI checks it is current and every licence is on the allowlist.
- 🪛 Empty-field placeholders in the Arabic UI keep their "…" at the end of the sentence.
- 🧩 **Runs without the Visual C++ runtime:** the exe now links the C runtime statically, so it starts on Windows 10/11 PCs without the Visual C++ Redistributable (2.2.0 needed VCRUNTIME140.dll). CI fails if the exe imports any DLL that is not part of Windows (`tools/check_imports.py`).
- 🔏 **Signed updates:** the updater can verify a minisign signature (`local-ai-chat.exe.minisig`) by compiled-in keys, with the trusted comment bound to the exact version (`local-ai-chat vX.Y.Z`). Once keys are compiled in, unsigned or badly signed updates are refused with a clear message and a manual-download link. With the key list still empty, behavior is unchanged (sha256 only). Spec: `docs/specs/signing.md`.
- 🛡️ **Hardened release workflow:** SHA-pinned actions, read-only default token, no credentials persisted and no build cache. Signing runs in the owner-approved `release` Environment. Releases get a build-provenance attestation and are published only after a draft holding all three assets is checked. Also: Dependabot for actions and cargo, and a `workflow_dispatch` dry run.
- 🚂 **Release on version bump:** merging a PR that bumps the `Cargo.toml` version releases it (after owner approval); CI creates the `v<version>` tag itself, with notes from `CHANGELOG.md`. Merges with an unchanged version only run a quick version check.
- 🥝 **More from FastKiwi:** a Settings section listing the other FastKiwi apps (ar/en) with each app's fastkiwi.app page and, when its listing is live, a Microsoft Store link. The list is a copy of the site's apps.json compiled into the exe (`tools/sync_apps.py`): no internet request, nothing downloaded or installed.

### Security
- الخادم المحلي يرفض الطلبات القادمة من مواقع أخرى عبر ترويسة `Sec-Fetch-Site` (مثل `<img>` أو `<script>` من صفحة ويب)، ويضيف `Cross-Origin-Resource-Policy: same-origin` و`X-Content-Type-Options: nosniff` لكل الردود.
- The local server now rejects cross-site browser requests via `Sec-Fetch-Site` (e.g. an `<img>`/`<script>` GET from a web page, which carries no `Origin`), and adds `Cross-Origin-Resource-Policy: same-origin` and `X-Content-Type-Options: nosniff` to every response.

## [2.2.0] — 2026-10-30

### العربية
- 🍋 **الاسم الجديد: Lemon** مع أيقونة جديدة (ليمونة بالكود على خلفية داكنة).
- 🧠 **الفهم العميق للمساعدين:** ملخّص لكل ملف عند رفعه، سياق محيط بكل مقطع، إعادة صياغة أسئلة المتابعة، ذاكرة أكبر وتفكير قبل الإجابة. في اختبارنا ارتفعت الإجابات الصحيحة من 5/15 إلى 9/15 دون أي إجابة مختلَقة.
- 📚 **اختيار موديل الفهرسة من قائمة** مع حجمه ودعمه للعربية ومدى توافقه مع جهازك، وزر تنزيل.
- 👁️ «ماذا قرأ المساعد؟»: عرض النص المستخرج من كل ملف وملخّصه وتعديله، ولوحة اختبار للمساعد.
- 📝 قوالب تعليمات جاهزة (قانوني، معلّم، دعم فني، باحث، موارد بشرية، توثيق تقني).
- 📄 تحذير لملفات PDF الممسوحة ضوئيًا، وإصلاح الأرقام المفصولة في PDF العربية.

### English
- 🍋 **New name: Lemon**, with a new code-lemon icon.
- 🧠 **Deep understanding for assistants:** per-document digests, neighbouring-chunk context, follow-up query rewriting, larger context and thinking. In our eval correct answers rose from 5/15 to 9/15 with no hallucinations.
- 📚 **Embedding-model picker** with size, Arabic support, PC-compatibility verdict and download.
- 👁️ "What did it read?" (extracted text + editable digest) and an assistant test panel.
- 📝 Instruction templates (legal, tutor, support, research, HR, technical docs).
- 📄 Scanned-PDF warning; split digits in Arabic PDFs re-joined.

## [2.1.1] — 2026-10-30

Bug-fix release after a full end-to-end test on a real Windows PC (5 testers, then 3 regression testers).

### العربية
**أهم الإصلاحات**
- 🧠 **المساعدون:** الأسئلة بلغة غير لغة المعرفة (سؤال عربي عن ملف إنجليزي والعكس) صارت تعمل؛ تقطيع الملفات حسب العناوين والفقرات؛ عتبة التشابه أُعيد ضبطها بقياس فعلي.
- 📄 **ملفات PDF العربية** صارت تُقرأ بشكل صحيح (كانت الحروف معكوسة).
- 💬 أسئلة المتابعة القصيرة («وبدل السكن؟») تفهم سياق السؤال السابق.
- 🤖 التثبيت الجديد لم يعد يختار موديل الفهرسة كموديل للمحادثة.
- ▶️ **المعاينة:** الصفحات المكتوبة كملفات منفصلة (HTML + CSS + JS) صارت تعمل؛ Esc يغلق اللوحة حتى أثناء اللعب؛ عرض اللوحة لا يخرج عن النافذة.
- 🪟 فتح البرنامج مرة ثانية يعيد إظهار النافذة المصغّرة.
- 🔁 فتح آخر محادثة تلقائيًا عند تشغيل البرنامج.
- 🗣️ المساعد يرد بلغة سؤالك الأخير حتى لو بدأت المحادثة بلغة أخرى.
- ⚙️ عنوان Ollama غير الصالح لم يعد يمنع حفظ بقية الإعدادات، وحقل خاطئ واحد في ملف الإعدادات لا يمسح الباقي.

**تحسينات أخرى:** رسائل أخطاء واضحة بلغة الواجهة · حالة Ollama تتحدّث تلقائيًا عند عودته · رسائل التنزيل بالعربي · إلغاء الإعدادات يتراجع عن كل التغييرات · لوحة المفاتيح تبقى داخل النوافذ المنبثقة · لا وميض داكن مع الثيم الفاتح · ألوان أوضح في الثيم الفاتح · الملفات التالفة تظهر ويمكن حذفها مع نسخة احتياطية · قائمة المحادثات أسرع · ترويسات أمان إضافية · أيقونة كبيرة في شريط المهام · إصلاحات في تنسيق Markdown والمرفقات (ومنها ملفات عربية بترميز Windows-1256).

> بعد التحديث قد يطلب منك البرنامج **إعادة فهرسة** مساعديك مرة واحدة (بضغطة زر) بسبب طريقة التقطيع الجديدة.

### English
**Highlights**
- 🧠 **Assistants:** cross-lingual retrieval works (Arabic questions about English files and vice versa); structural chunking by headings/paragraphs; similarity threshold re-tuned on a measured eval.
- 📄 **Arabic PDFs** now extract readable text (presentation forms + reversed visual order fixed).
- 💬 Short follow-up questions use the previous turn for retrieval.
- 🤖 Fresh installs no longer pick the embedding model as the chat model.
- ▶️ **Preview:** pages split into separate HTML/CSS/JS blocks (`<link href>`/`<script src>`) now run; Esc closes the panel even while a game has focus; panel width is clamped to the window.
- 🪟 Launching the app again restores the minimized window.
- 🔁 The last open conversation reopens on start.
- 🗣️ Assistants reply in the language of your latest question, even in a mixed-language chat.
- ⚙️ A bad stored Ollama URL no longer blocks other settings saves; one invalid field in settings.json no longer resets the rest.

**Also:** localized, friendly error messages · Ollama status recovers automatically · localized model-pull statuses · settings Cancel reverts everything · modal focus trap + accessible labels · no dark flash with the light theme · better light-theme contrast · corrupt conversation/settings/assistant files are shown or backed up instead of lost · faster conversation list (cached metadata) · JSON errors everywhere · CSP/nosniff/frame-ancestors headers · big taskbar icon · Markdown and attachment fixes (incl. Windows-1256 Arabic text files) · picking several files at once attaches all of them · preview no longer injects unrelated code blocks · Arabic PDF «ه» fixed · `LOCALAI_DATA_DIR` for portable/isolated data.

> After updating, existing assistants show a one-time **Re-index** prompt because of the new chunker.

## [2.1.0] — 2026-10-30

First public release: Rust desktop app (WebView2), Arabic & English UI, custom assistants with a knowledge base (RAG), live HTML/JS/SVG preview, offline syntax highlighting, hardware-aware model suggestions, auto-update from GitHub Releases, local-server request guard.

[2.2.0]: https://github.com/sarmadiq9090-coder/local-ai-chat/compare/v2.1.1...v2.2.0
[2.1.1]: https://github.com/sarmadiq9090-coder/local-ai-chat/compare/v2.1.0...v2.1.1
[2.1.0]: https://github.com/sarmadiq9090-coder/local-ai-chat/releases/tag/v2.1.0
