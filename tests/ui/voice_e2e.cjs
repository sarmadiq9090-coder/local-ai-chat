// End-to-end check of dictation (ui/features/voice) in a real browser with a fake microphone.
// Not part of `node --test tests/ui` (needs a running Lemon, a speech model and Playwright):
//
//   LEMON_URL=http://127.0.0.1:8797            a `--serve` copy with LOCALAI_DATA_DIR=<test folder>,
//                                              LEMON_WHISPER_DIR=<engine> and a speech model downloaded
//   LEMON_FAKE_WAV=<16 kHz mono WAV>           someone saying "Weekend trip", then 3-4 s of silence
//   LEMON_PLAYWRIGHT=<...>/node_modules/playwright-core   (npm i playwright-core in a temp folder)
//   node tests/ui/voice_e2e.cjs
//
// Checks: the mic in the sidebar search fills it and filters the list; F9 into the focused search;
// Ctrl+Shift+Space into the composer; F9 into a textarea inside the Settings dialog, where Esc
// cancels the recording and leaves the dialog open; the Settings speech model picker; no console
// errors. It creates two test conversations and deletes them at the end.
const { chromium } = require(process.env.LEMON_PLAYWRIGHT || "playwright-core");
const BASE = process.env.LEMON_URL || "http://127.0.0.1:8797";
const WAV = process.env.LEMON_FAKE_WAV;
if (!WAV) { console.error("set LEMON_FAKE_WAV"); process.exit(2); }

const results = [];
const check = (name, ok, extra = "") => { results.push(`${ok ? "PASS" : "FAIL"} ${name} ${extra}`); };
const api = (path, init) => fetch(BASE + "/api/app" + path, init);

async function put(id, title) {
  const now = Date.now();
  const r = await api(`/conversations/${id}`, {
    method: "PUT", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ id, title, model: null, created_at: now, updated_at: now, messages: [] }),
  });
  if (!r.ok) throw new Error(`PUT ${id}: ${r.status}`);
}

(async () => {
  await api("/settings", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ firstrun_done: true }) });
  await put("e2e-trip", "Weekend trip ideas");
  await put("e2e-notes", "Meeting notes");
  const browser = await chromium.launch({
    channel: "msedge", headless: true,
    args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", `--use-file-for-fake-audio-capture=${WAV}`],
  });
  // bypassCSP: Playwright's waitForFunction evaluates strings, which Lemon's CSP forbids.
  const page = await (await browser.newContext({ bypassCSP: true })).newPage();
  const errors = [];
  page.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", e => errors.push(String(e)));
  await page.goto(BASE + "/");
  await page.waitForSelector("#search");
  await page.waitForFunction(() => document.querySelectorAll("#convs .conv").length >= 2);
  const convs = () => page.$$eval("#convs .conv .conv-title", n => n.map(x => x.textContent));
  const filled = sel => page.waitForFunction(s => document.querySelector(s).value.length > 0, sel, { timeout: 90000 });
  const idle = () => page.waitForFunction(() => !document.querySelector(".voice-rec, .voice-busy"));
  const clearSearch = async () => { await page.fill("#search", ""); await page.dispatchEvent("#search", "input"); };

  check("field mic exists", !!(await page.$(".search .voice-field-mic")));
  const t0 = Date.now();
  await page.click(".search .voice-field-mic");
  await filled("#search");
  let v = await page.inputValue("#search");
  let list = await convs();
  check("mic -> search text", /weekend trip/i.test(v), `${JSON.stringify(v)} ${((Date.now() - t0) / 1000).toFixed(1)}s`);
  check("search filtered the list", list.length === 1 && /Weekend/.test(list[0]), JSON.stringify(list));

  await clearSearch();
  await idle();
  await page.focus("#search");
  await page.keyboard.press("F9");
  await filled("#search");
  v = await page.inputValue("#search");
  list = await convs();
  check("F9 -> search text", /weekend trip/i.test(v), JSON.stringify(v));
  check("F9 filtered the list", list.length === 1, JSON.stringify(list));

  await idle();
  await page.focus("#input");
  await page.keyboard.press("Control+Shift+Space");
  await filled("#input");
  check("Ctrl+Shift+Space -> composer", /weekend trip/i.test(await page.inputValue("#input")), JSON.stringify(await page.inputValue("#input")));

  // A text box inside a dialog: Esc while recording cancels it and keeps the dialog open.
  await idle();
  await clearSearch();
  await page.click("#openSettings");
  await page.waitForSelector("#voiceModel");
  const opts = await page.$$eval("#voiceModel option", o => o.map(x => x.value));
  check("settings picker", opts.join(",") === "auto,whisper-large-v3-turbo,whisper-medium,whisper-small", opts.join(","));
  const area = ".modal textarea";
  await page.fill(area, "");
  await page.focus(area);
  await page.keyboard.press("F9");
  await page.waitForSelector(".voice-mic.voice-rec", { timeout: 10000 }); // no own mic: the composer's shows it
  await page.keyboard.press("Escape");
  await page.waitForTimeout(6000);
  check("Esc cancels, dialog stays open", (await page.inputValue(area)) === "" && !!(await page.$("#voiceModel")) && !(await page.$(".voice-rec")));
  await page.focus(area);
  await page.keyboard.press("F9");
  await filled(area);
  check("F9 -> textarea in a dialog", /weekend trip/i.test(await page.inputValue(area)), JSON.stringify(await page.inputValue(area)));
  await page.keyboard.press("Escape"); // closes the dialog (Cancel: the draft is dropped)

  check("no console errors", errors.length === 0, JSON.stringify(errors));
  await browser.close();
  console.log(results.join("\n"));
  await api("/conversations/e2e-trip", { method: "DELETE" });
  await api("/conversations/e2e-notes", { method: "DELETE" });
  process.exit(results.some(r => r.startsWith("FAIL")) ? 1 : 0);
})().catch(e => { console.log(results.join("\n")); console.error(e); process.exit(1); });
