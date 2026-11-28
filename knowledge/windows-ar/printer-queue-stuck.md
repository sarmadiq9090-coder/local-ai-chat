---
id: printer-queue-stuck
title: مهمة طباعة عالقة لا تتحرك
topic: printer
applies_to: [win11-24h2, win11-25h2, win10-22h2]
settings_uri: ms-settings:printers
aliases: [الطباعة معلقة, مهمة طباعة عالقة, قائمة الانتظار, ورقة لا تطبع, مسح قائمة الطباعة]
last_checked: 2026-11-28
unverified: false
checked_against: [https://support.microsoft.com/ar-sa/windows/fix-printer-connection-and-printing-problems-in-windows-fb830bff-7702-6349-33cd-9443fe987f73]
source: original
licence: MIT
---
# مهمة طباعة عالقة لا تتحرك

## الخطوات
1. افتح «الإعدادات» ثم «Bluetooth والأجهزة» ثم «الطابعات والماسحات الضوئية» واختر الطابعة ثم «فتح قائمة انتظار الطباعة».
2. من قائمة «الطابعة» اختر إلغاء كل المستندات (Cancel All Documents).
3. أطفئ الطابعة ثم شغّلها وجرّب طباعة صفحة واحدة.
## إذا لم تنجح
- اضغط زر «ابدأ» واكتب «الخدمات» (Services) وافتحها، ثم ابحث عن خدمة «التخزين المؤقت للطباعة» (Print Spooler) وانقر عليها بالزر الأيمن واختر «إعادة التشغيل».
> تنبيه: لا تغيّر خدمات أخرى من هذه النافذة.
