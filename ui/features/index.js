// features/index.js — the ONLY list of UI features. main.js loads them in this order.
//
// Each entry is a feature's default export: { name, init?(), start?(), onEscape?() }
//   init()     sync wiring (event listeners, static rendering). Runs once, in list order.
//   start()    async initial data load. All start() hooks run in parallel after every init().
//   onEscape() return true if it handled Esc. The Esc chain asks features in list
//              order and stops at the first true, so ORDER MATTERS here:
//              model menu → modal → stop generation → preview → mobile sidebar.
// A feature's strings are registered when its module is imported; its CSS is
// linked in index.html.
//
// To add a feature: import it and add it to the list (place it after the
// existing Esc handlers unless it needs Esc priority).

import { modalsFeature } from "../core/dom.js";
import models from "./models/models.js";
import chat from "./chat/chat.js";
import preview from "./preview/preview.js";
import sidebar from "./sidebar/sidebar.js";
import settings from "./settings/settings.js";
import status from "./status/status.js";
import exporter from "./exporter/exporter.js";
import code from "./code/code.js";
import assistants from "./assistants/assistants.js";
import update from "./update/update.js";
import crash from "./crash/crash.js";
import support from "./support/support.js";
import morefrom from "./morefrom/morefrom.js";
import mode from "./mode/mode.js";
import firstrun from "./firstrun/firstrun.js";
import online from "./online/online.js";
import tools from "./tools/tools.js";
import report from "./report/report.js";
import voice from "./voice/voice.js";
import writing from "./writing/writing.js";
import screen from "./screen/screen.js";
import memory from "./memory/memory.js";
import imagegen from "./imagegen/imagegen.js";
import codeRun from "./code-run/code-run.js";
import tasks from "./tasks/tasks.js";
import guide from "./guide/guide.js";
import setup from "./setup/setup.js";

export default [
  models,        // Esc 1: model dropdown
  modalsFeature, // Esc 2: top-most modal (core/dom.js)
  chat,          // Esc 3: stop generation
  preview,       // Esc 4: preview panel
  sidebar,       // Esc 5: mobile slide-over sidebar
  settings,
  status,
  exporter,
  code,
  assistants,
  update,
  crash,
  support,
  morefrom,
  mode,
  firstrun,
  online,
  tools,
  report,
  voice,         // Esc: stop voice chat (after chat's "stop generation")
  writing,
  screen,        // «التحكم بالشاشة»: settings switch (after tools), stop banner
  memory,        // «ذاكرة ليمون» + «البحث في الإنترنت» (after tools: uses registerToolUI)
  imagegen,      // «🎨 ارسم» (optional image generation; after tools: registers its tool view)
  codeRun,       // «البرمجة»: cards and results of the coding tools, settings switches
  tasks,         // «المهام»: background tasks (sidebar button, list, log)
  guide,         // «دليل ليمون»: Lemon explains itself; the "tool is off" bar
  setup,         // «تجهيز ليمون»: what this PC needs, download all; the no-image-reader dialog
];
