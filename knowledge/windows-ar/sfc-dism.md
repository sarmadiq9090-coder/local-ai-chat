---
id: sfc-dism
title: إصلاح ملفات النظام التالفة (SFC و DISM)
topic: error
applies_to: [win11-24h2, win11-25h2, win10-22h2]
aliases: [sfc scannow, dism, اصلاح ملفات النظام, ملفات ويندوز تالفة, ويندوز بطيء ويعلق]
last_checked: 2026-11-28
unverified: true
source: original
licence: MIT
checked_against: MicrosoftDocs/windowsserverdocs sfc.md (CC-BY-4.0), sfc syntax only; DISM not covered
---
# إصلاح ملفات النظام التالفة (SFC و DISM)

> تحذير: يُستعمل هنا سطر الأوامر. نفّذ الأوامر كما هي ولا تغيّر فيها شيئاً. تحتاج حساب مدير.
## الخطوات
1. ابحث في قائمة ابدأ عن «cmd» وانقر عليه بالزر الأيمن واختر «تشغيل كمسؤول» (أو افتح «Terminal (مسؤول)»).
2. اكتب `sfc /scannow` ثم Enter وانتظر حتى يكتمل الفحص (قد يأخذ دقائق).
3. إن ذكر أنه وجد ملفات تالفة ولم يستطع إصلاحها فاكتب: `DISM /Online /Cleanup-Image /RestoreHealth` ثم Enter وانتظر.
4. أعد تشغيل الحاسوب ثم أعد `sfc /scannow` مرة أخرى.
## إذا لم تنجح
- جرّب «استعادة النظام» أو «إعادة تعيين هذا الكمبيوتر» (احفظ ملفاتك أولاً).
