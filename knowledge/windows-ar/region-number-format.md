---
id: region-number-format
title: الأرقام العربية (هندية) أو الغربية
topic: region
applies_to: [win11-24h2, win11-25h2, win10-22h2]
settings_uri: ms-settings:regionformatting
aliases: [الارقام العربية, ارقام هندية, تحويل الارقام, تنسيق الارقام, ٠١٢, digits]
last_checked: 2026-11-28
unverified: false
checked_against: [https://learn.microsoft.com/en-us/globalization/locale/number-formatting, https://learn.microsoft.com/en-us/windows/win32/intl/locale-idigitsubstitution]
source: original
licence: MIT
---
# الأرقام العربية (هندية) أو الغربية

## الخطوات
1. صفحة «التنسيق الإقليمي» في الإعدادات لا تحتوي خيار شكل الأرقام، لذلك افتح «لوحة التحكم» ثم «الساعة والمنطقة» ثم «المنطقة» (أو اضغط Windows مع R واكتب `intl.cpl`).
2. في تبويب «التنسيقات» اضغط «إعدادات إضافية» ثم تبويب «الأرقام».
3. خيار «الأرقام القياسية» (Standard digits) يحدد شكل الأرقام الأساسي، وخيار «استخدام الأرقام الأصلية» (Use native digits) له ثلاث قيم: «حسب السياق» (Context) و«أبداً» (Never) و«وطني» (National). اختر «وطني» لعرض الأرقام بشكل لغة المنطقة (٠١٢) أو «أبداً» للأرقام الغربية (012)، ثم «موافق».
4. كثير من البرامج تتبع إعداداتها الخاصة؛ في Word مثلاً يوجد خيار شكل الأرقام ضمن خيارات اللغة والعرض.
## إذا لم تنجح
- هذا الإعداد يغيّر طريقة العرض فقط، أما ما تكتبه فيعتمد على لوحة المفاتيح والبرنامج؛ إن احتجت أرقاماً ثابتة في نص فاكتبها بالشكل الذي تريده مباشرة.
