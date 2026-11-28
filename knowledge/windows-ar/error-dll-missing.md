---
id: error-dll-missing
title: رسالة «DLL مفقود» عند فتح برنامج
topic: error
applies_to: [win11-24h2, win11-25h2, win10-22h2]
aliases: [dll مفقود, missing dll, vcruntime, msvcp140, ملف dll, لا يمكن بدء البرنامج]
last_checked: 2026-11-28
unverified: false
checked_against: [https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist]
source: original
licence: MIT
---
# رسالة «DLL مفقود» عند فتح برنامج

> تحذير: لا تحمّل ملف DLL من مواقع «تحميل DLL»؛ هي طريقة شائعة لنشر البرمجيات الخبيثة.
## الخطوات
1. إن ذكرت الرسالة ملفاً مثل VCRUNTIME140.dll أو MSVCP140.dll فالبرنامج يحتاج «Microsoft Visual C++ Redistributable». نزّله من صفحة Microsoft الرسمية بنفس معمارية البرنامج: برنامج 32 بت يحتاج نسخة x86 حتى على Windows 64 بت، لذا ثبّت x64 وx86 معاً إن لم تعرف.
2. أعد تثبيت البرنامج نفسه من موقعه الرسمي؛ كثير من البرامج تثبّت ما تحتاجه معها، ويمكنك سؤال الشركة المطوّرة عن النسخة المطلوبة.
3. إن كان الملف من ملفات Windows نفسه فشغّل إصلاح ملفات النظام (انظر «إصلاح ملفات النظام التالفة»).
## إذا لم تنجح
- افحص الجهاز من الفيروسات؛ قد يكون برنامج الحماية حذف الملف لأنه مصاب، أو حذفه برنامج خبيث.
