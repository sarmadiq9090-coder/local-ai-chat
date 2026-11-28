---
id: battery-drains-fast
title: البطارية تنفد بسرعة
topic: power
applies_to: [win11-24h2, win11-25h2, win10-22h2]
settings_uri: ms-settings:batterysaver-usagedetails
aliases: [البطارية تنفد بسرعة, بطارية اللابتوب ضعيفة, تقرير البطارية, battery report, صحة البطارية]
last_checked: 2026-11-28
unverified: false
checked_against: [https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/powercfg-command-line-options, https://support.microsoft.com/ar-sa/windows/power-settings-in-windows-11-0d6a2b6b-2e87-4611-9980-ac9ea2175734]
source: original
licence: MIT
---
# البطارية تنفد بسرعة

## الخطوات
1. افتح «الإعدادات» ثم «النظام» ثم «الطاقة والبطارية» ثم «استخدام البطارية» وانظر أي التطبيقات تستهلك أكثر (في Windows 10: «النظام» ثم «البطارية» ثم رابط معرفة التطبيقات التي تؤثر في عمر البطارية).
2. أغلق أو احذف ما لا تحتاجه، واخفض السطوع.
3. عطّل برامج بدء التشغيل وتطبيقات الخلفية الكثيرة.
4. شغّل «موفّر الطاقة» من الصفحة نفسها.
## لمعرفة صحة البطارية (للمتقدم)
> تحذير: يستعمل هذا سطر الأوامر؛ الأمر التالي يقرأ فقط ولا يغيّر شيئاً.
- افتح «Terminal» أو «cmd» واكتب `powercfg /batteryreport` ثم Enter. يحفظ الأمر تقريراً باسم battery-report.html في المجلد الذي فتحت فيه سطر الأوامر ويكتب لك مساره؛ افتحه في المتصفح وقارن DESIGN CAPACITY (السعة التصميمية) بـ FULL CHARGE CAPACITY (سعة الشحن الكاملة).
## إذا لم تنجح
- إن كانت سعة الشحن الكاملة أقل بكثير من التصميمية فالبطارية متهالكة وتحتاج استبدالاً.
