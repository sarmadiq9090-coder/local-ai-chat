---
id: error-dll-missing
title: رسالة «DLL مفقود» عند فتح برنامج
topic: error
applies_to: [win11-24h2, win11-25h2, win10-22h2]
aliases: [dll مفقود, missing dll, vcruntime, msvcp140, ملف dll, لا يمكن بدء البرنامج]
last_checked: 2026-11-28
unverified: true
source: original
licence: MIT
---
# رسالة «DLL مفقود» عند فتح برنامج

> تحذير: لا تحمّل ملف DLL من مواقع «تحميل DLL»؛ هي طريقة شائعة لنشر البرمجيات الخبيثة.
## الخطوات
1. إن ذكرت الرسالة VCRUNTIME أو MSVCP: ثبّت «Microsoft Visual C++ Redistributable» من موقع Microsoft الرسمي (النسخ x64 وx86).
2. أعد تثبيت البرنامج نفسه من موقعه الرسمي.
3. شغّل `sfc /scannow` إن كان الملف من ملفات Windows.
4. إن ظهرت الرسالة بعد حذف برنامج فأعد تثبيته.
## إذا لم تنجح
- افحص الجهاز من الفيروسات؛ قد يكون الملف قد حُذف بفعل برنامج خبيث.
