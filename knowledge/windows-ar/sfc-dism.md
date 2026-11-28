---
id: sfc-dism
title: إصلاح ملفات النظام التالفة (SFC و DISM)
topic: error
applies_to: [win11-24h2, win11-25h2, win10-22h2]
aliases: [sfc scannow, dism, اصلاح ملفات النظام, ملفات ويندوز تالفة, ويندوز بطيء ويعلق]
last_checked: 2026-11-28
unverified: false
checked_against: [https://support.microsoft.com/en-us/topic/use-the-system-file-checker-tool-to-repair-missing-or-corrupted-system-files-79aa86cb-ca52-166a-92a3-966e85d4094e, https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/repair-a-windows-image, https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/sfc]
source: original
licence: MIT
---
# إصلاح ملفات النظام التالفة (SFC و DISM)

> تحذير: يُستعمل هنا سطر الأوامر. نفّذ الأوامر كما هي ولا تغيّر فيها شيئاً. تحتاج حساب مسؤول.
## الخطوات
1. ابحث في قائمة «ابدأ» عن «cmd» وانقر عليه بالزر الأيمن واختر «تشغيل كمسؤول» (أو افتح «Terminal (مسؤول)»).
2. اكتب أولاً `DISM /Online /Cleanup-Image /RestoreHealth` ثم Enter وانتظر حتى ينتهي؛ يصلح مخزن مكونات Windows ويأخذ الملفات السليمة من Windows Update، لذا يُفضَّل أن يكون الإنترنت متصلاً.
3. بعده اكتب `sfc /scannow` ثم Enter وانتظر حتى يكتمل الفحص (قد يأخذ دقائق).
4. إن قال إنه لم يجد أي انتهاكات للتكامل فملفات النظام سليمة، وإن قال إنه وجد ملفات تالفة وأصلحها فأعد تشغيل الحاسوب.
## إذا لم تنجح
- إن قال إنه لم يستطع إصلاح بعض الملفات فأعد تشغيل الحاسوب وكرّر الأمرين مرة أخرى، أو شغّل `sfc /scannow` من «الوضع الآمن».
- إن بقيت المشكلة جرّب «استعادة النظام» أو «إعادة تعيين هذا الكمبيوتر» (احفظ ملفاتك أولاً).
