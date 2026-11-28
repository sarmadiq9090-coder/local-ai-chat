---
id: update-error-codes
title: رموز أخطاء Windows Update الشائعة وما تعنيه
topic: error
applies_to: [win11-24h2, win11-25h2, win10-22h2]
settings_uri: ms-settings:windowsupdate
aliases: [0x80070005, 0x800f0922, 0x80073712, 0x800f081f, 0x80070002, رمز خطأ التحديث, خطأ التحديث]
last_checked: 2026-11-28
unverified: false
checked_against: [https://learn.microsoft.com/en-us/troubleshoot/windows-client/installing-updates-features-roles/common-windows-update-errors, https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--0-499-, https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--12000-15999-, https://learn.microsoft.com/en-us/answers/a/1423930]
source: original
licence: MIT
---
# رموز أخطاء Windows Update الشائعة وما تعنيه

1. 0x80070005: «الوصول مرفوض»؛ تحديث Windows لا يملك صلاحية على ملف أو مفتاح في السجل، وكثيراً ما يكون السبب برنامج حماية أو تغيير في الصلاحيات.
2. 0x80070002: «تعذّر العثور على الملف»؛ غالباً ملفات تحديث نزلت ناقصة.
3. 0x80073712: مخزن مكونات Windows تالف؛ يُصلح بأمر DISM.
4. 0x800f081f و 0x800f0831: تلف في مخزن المكونات أو ملفات مصدر مفقودة؛ يُصلح بأمر DISM ثم SFC.
5. 0x800f0922: فشل تثبيت التحديث؛ من أشيع أسبابه على الأجهزة المنزلية عدم الوصول إلى خوادم التحديث (مثلاً بسبب VPN) أو امتلاء قسم النظام المحجوز الصغير.
6. 0x80070422: خدمة Windows Update متوقفة أو معطّلة.
## الخطوات
1. أعد تشغيل الحاسوب وجرّب التحديث ثانية.
2. أطفئ VPN، وتأكد من وجود مساحة فارغة كافية، وافصل الأجهزة الخارجية غير الضرورية.
3. شغّل مستكشف أخطاء Windows Update (انظر «التحديث عالق أو يفشل»).
4. للرموز 0x80073712 و 0x800f081f و 0x800f0831 شغّل إصلاح ملفات النظام (انظر «إصلاح ملفات النظام التالفة»).
5. للرمز 0x80070422 اكتب `services.msc` في «تشغيل» وتأكد أن خدمة «Windows Update» ليست «معطّلة» ثم شغّلها.
## إذا لم تنجح
- ابحث عن الرمز نفسه في موقع دعم Microsoft الرسمي لقراءة التفاصيل.
- الأسباب المذكورة هي الأشيع وليست كل الاحتمالات.
