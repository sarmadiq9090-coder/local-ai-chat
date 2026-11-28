---
id: bitlocker-device-encryption
title: تشفير الجهاز (BitLocker) لحماية ملفاتك
topic: security
applies_to: [win11-24h2, win11-25h2, win10-22h2]
settings_uri: ms-settings:deviceencryption
aliases: [تشفير الجهاز, تفعيل bitlocker, تشفير الحاسوب, device encryption]
last_checked: 2026-11-28
unverified: false
checked_against: [https://support.microsoft.com/en-us/windows/device-encryption-in-windows-cf7e2b6f-3e70-4882-9532-18633605b7df, https://support.microsoft.com/ar-sa/windows/device-encryption-in-windows-cf7e2b6f-3e70-4882-9532-18633605b7df]
source: original
licence: MIT
---
# تشفير الجهاز (BitLocker) لحماية ملفاتك

## الخطوات
1. سجّل الدخول بحساب مسؤول، ثم افتح «الإعدادات» ثم «الخصوصية والأمان» ثم «تشفير الجهاز». في Windows 10 تجده في «التحديث والأمان» ثم «تشفير الجهاز».
2. شغّل المفتاح. حين تكون مسجّلاً بحساب Microsoft أو حساب عمل أو مدرسة يُربط مفتاح الاسترداد بهذا الحساب، وكثير من الأجهزة تشغّل التشفير تلقائياً عند أول تسجيل دخول بهذه الحسابات.
3. «تشفير الجهاز» متاح أيضاً في Windows Home على الأجهزة المؤهلة، أما «تشفير محركات الأقراص BitLocker» الكامل بخياراته فهو في إصدارات Pro وEnterprise وEducation.
## إذا لم تنجح
- إن لم يظهر الخيار فإما أن جهازك لا يدعمه أو أنك تستخدم حساباً عادياً. للتأكد افتح «معلومات النظام» كمسؤول وابحث في «ملخص النظام» عن سطر دعم تشفير الجهاز (Device Encryption Support)؛ يذكر السبب، مثل عدم توفر TPM أو تعطيل التمهيد الآمن.
- التشفير يحمي ملفاتك إن سُرق الجهاز، لكن فقدان مفتاح الاسترداد قد يعني فقدان الملفات، فاحفظه في مكان آمن.
