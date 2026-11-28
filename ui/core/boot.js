// boot.js — runs synchronously in <head> before first paint: applies the last UI
// language (no RTL flash for English users) and the last theme (no dark flash for
// light-theme users; "system" follows prefers-color-scheme; named themes also set data-palette). features/settings keeps
// localStorage "ui.theme" in sync. External file so the CSP needs no inline script.
// First run (no "ui.lang" yet): Arabic (the page's own lang/dir), so nothing changes here;
// settings.js later switches to English only when both Windows and the WebView languages are non-Arabic.
try {
  var bootLang = localStorage.getItem("ui.lang");
  if (bootLang === "en") { document.documentElement.lang = "en"; document.documentElement.dir = "ltr"; document.title = "Lemon"; }
} catch (e) {}
try {
  var bootTheme = localStorage.getItem("ui.theme");
  if (bootTheme === "system") bootTheme = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  // Named themes: dark/light base + data-palette (same table as settings.js THEMES).
  var bootBase = { lemon: "dark", navy: "dark", contrast: "dark", sage: "light" }[bootTheme];
  if (bootBase) { document.documentElement.setAttribute("data-palette", bootTheme); bootTheme = bootBase; }
  if (bootTheme === "light" || bootTheme === "dark") document.documentElement.setAttribute("data-theme", bootTheme);
} catch (e) {}
