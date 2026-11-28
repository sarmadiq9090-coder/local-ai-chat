---
id: dns-flush
title: مسح ذاكرة DNS (للمستخدم المتقدم)
topic: network
applies_to: [win11-24h2, win11-25h2, win10-22h2]
aliases: [مسح الدي ان اس, ipconfig, تفريغ ذاكرة الدومين, الموقع لا يفتح والباقي يفتح]
last_checked: 2026-11-28
unverified: false
checked_against: [https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/ipconfig]
source: original
licence: MIT
---
# مسح ذاكرة DNS (للمستخدم المتقدم)

تفيد حين تفتح بعض المواقع ببطء أو لا تفتح بينما غيرها يعمل.
> تحذير: هذه الخطوة تستعمل سطر الأوامر. نفّذ الأمر المذكور فقط ولا تنسخ أوامر من مصادر لا تعرفها.
## الخطوات
1. انقر بزر الفأرة الأيمن على زر «ابدأ» واختر «Terminal» أو «Windows PowerShell» أو ابحث عن «cmd» وافتحه.
2. اكتب `ipconfig /flushdns` ثم Enter.
3. ستظهر رسالة نجاح. جرّب الموقع من جديد.
## إذا لم تنجح
- أعد تشغيل الراوتر.
- جرّب متصفحاً آخر لمعرفة هل المشكلة في المتصفح.
