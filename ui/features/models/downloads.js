// downloads.js — background model downloads (owner feedback 2026-11-29: closing the dialog stopped them).
// The server owns every download (GET/POST /api/app/downloads, docs/API.md); this module only shows them:
//  * one poller for the whole app: once at start, then every second while a job is queued or running;
//    each poll emits "downloads" (the job list),
//  * when a job finishes: a toast, loadModels(), and "download-done" (the job) for features that wait,
//  * the small indicator «⬇️ 45%» inside the sidebar's «الموديلات» button (it opens the Models dialog),
//  * offerDownload(): the one small dialog a feature shows when it needs a model that is missing
//    (what it is, size, licence, «تنزيل الآن»); offerVisionFile(): the same for a model's vision file;
//    offerWithEngine(): a model plus its feature's missing engine (portable build, one job).
// Cross-feature deps: models.js (loadModels, pullErrorText, fmtSize), catalog.js (loadCatalog, describe).

import { state, on, emit } from "../../core/state.js";
import * as api from "../../core/api.js";
import { $, el, openModal, toast } from "../../core/dom.js";
import { t, localizeDigits } from "../../core/i18n.js";
import { loadModels, pullErrorText, fmtSize } from "./models.js";
import { loadCatalog, describe } from "./catalog.js";

let jobs = [];
let timer = null;
const seen = new Map(); // id -> last state seen by this page (toasts only for changes seen here)
let indicator = null;

const ACTIVE = new Set(["queued", "downloading", "verifying"]);
export const isActive = j => !!j && ACTIVE.has(j.state);
export const jobOf = id => jobs.find(j => j.id === id) || null;
/** Percent (0-100, whole) of a job. Pure. */
export const jobPct = j => (j?.total ? Math.min(100, Math.floor((j.done / j.total) * 100)) : 0);

function schedule(ms) { if (!timer) timer = setTimeout(poll, ms); }

async function update(list) {
  jobs = list;
  const ended = [];
  for (const j of jobs) {
    const before = seen.get(j.id);
    seen.set(j.id, j.state);
    if (before && ACTIVE.has(before) && !isActive(j)) ended.push(j);
  }
  renderIndicator();
  // The model list is fresh before anyone hears that a job ended (rows, the assistant editor).
  await Promise.all(ended.map(finished));
  emit("downloads", jobs);
  if (jobs.some(isActive)) schedule(1000);
}

async function poll() {
  timer = null;
  let list;
  try { list = (await api.listDownloads())?.jobs || []; } catch { schedule(3000); return; }
  await update(list);
}

async function finished(j) {
  if (j.state === "done") {
    toast(t("downloadDone", { name: j.name }), "success", 5000);
    await loadModels().catch(() => {});
    emit("download-done", j);
  } else if (j.state === "failed") {
    toast(t("downloadFailed", { error: pullErrorText({ code: j.code, message: j.error }) }), "error", 9000);
  }
}

/** Start (or join) the background download of catalog entry `id`. Returns the job, or null on error. */
export async function startDownload(id) {
  try {
    const { job } = await api.startDownload(id);
    await update([...jobs.filter(j => j.id !== job.id), job]);
    return job;
  } catch (e) {
    toast(t("downloadFailed", { error: pullErrorText(e) }), "error", 8000);
    return null;
  }
}

/** Stop job `id` (the part already downloaded is kept; «متابعة التنزيل» resumes it). */
export async function cancelDownload(id) {
  try { await api.cancelDownload(id); } catch { /* it ended meanwhile */ }
  clearTimeout(timer);
  timer = null;
  await poll();
}

function renderIndicator() {
  if (!indicator) return;
  const j = jobs.find(x => x.state === "downloading" || x.state === "verifying") || jobs.find(x => x.state === "queued");
  indicator.hidden = !j;
  if (!j) return;
  indicator.textContent = `⬇️ ${localizeDigits(String(jobPct(j)))}%`;
  indicator.title = t("dl_indicatorTitle", { name: j.name });
}

/** Progress text of an active job: "جارٍ التنزيل — 1.2 GB / 4.5 GB (27%) · 5 MB/ث". */
export function jobText(j) {
  if (j.state === "queued") return t("dl_queued");
  if (j.state === "verifying") return t("pull_verifying");
  const speed = j.speed ? ` · ${t("dl_speed", { speed: fmtSize(j.speed) })}` : "";
  return `${t("pull_downloading")} — ⁦${fmtSize(j.done)} / ${fmtSize(j.total)} (${localizeDigits(String(jobPct(j)))}%)${speed}⁩`;
}

let offerOpen = false;

/**
 * The one small dialog for a missing model: `entry` = {id, name, size, licence, licence_url, desc?};
 * `title`/`text` replace the defaults. «تنزيل الآن» starts the background download and closes it.
 */
export function offerDownload(entry, { title, text } = {}) {
  const j = jobOf(entry.id);
  if (isActive(j)) { toast(t("dl_already", { name: entry.name, pct: localizeDigits(String(jobPct(j))) })); return; }
  if (offerOpen) return;
  offerOpen = true;
  const size = `⁦${fmtSize(entry.size)}⁩`;
  const go = el("button", { class: "btn primary", type: "button" }, t("dl_now"));
  const m = openModal({
    title: title || t("dl_offerTitle", { name: entry.name }),
    className: "small",
    body: el("div", { class: "dl-offer" },
      el("p", { dir: "auto" }, text || t("dl_offerText", { name: entry.name, size })),
      entry.desc && el("p", { dir: "auto", class: "muted" }, describe(entry)),
      el("p", { class: "dl-offer-facts" },
        el("span", {}, `${t("suggestSize")}: `, el("bdi", {}, fmtSize(entry.size))),
        entry.licence_url && [" · ", el("a", { class: "licence-link", href: entry.licence_url, target: "_blank", rel: "noopener noreferrer" },
          `${t("licence")}: `, el("bdi", {}, entry.licence || ""))]),
      el("p", { dir: "auto", class: "muted small-note" }, t("dl_offerNote"))),
    actions: [el("button", { class: "btn", type: "button", onclick: () => m.close() }, t("cancel")), go],
    onClose: () => { offerOpen = false; },
  });
  go.addEventListener("click", async () => {
    go.disabled = true;
    const job = await startDownload(entry.id);
    m.close(true);
    if (job) toast(t("dl_started", { name: entry.name }), "info", 6000);
  });
}

/** Offer the catalog entry `id` (e.g. "bge-m3", a speech model). False when it is not in the catalog. */
export async function offerCatalog(id, opts) {
  let e;
  try { e = (await loadCatalog(true)).entries.find(x => x.id === id); } catch { e = null; }
  if (!e) return false;
  if (e.installed) return false;
  offerDownload({ ...e, size: e.total_size - (e.partial || 0) }, opts);
  return true;
}

/** Offer catalog entry `id` plus its feature's missing engine (`engineBytes`, portable build: the
 *  server puts the engine zip first in the same job). Also when the model itself is installed. */
export async function offerWithEngine(id, engineBytes, opts) {
  let e;
  try { e = (await loadCatalog(true)).entries.find(x => x.id === id); } catch { e = null; }
  if (!e) return false;
  const left = e.installed ? 0 : e.total_size - (e.partial || 0);
  offerDownload({ ...e, size: left + (engineBytes || 0) }, opts);
  return true;
}

/** Offer the vision file of chat model `model` (its catalog entry's mmproj). False when there is none. */
export async function offerVisionFile(model) {
  let e;
  try {
    e = (await loadCatalog(true)).entries.find(x => x.mmproj && x.model.file.toLowerCase() === String(model || "").toLowerCase());
  } catch { e = null; }
  if (!e) return false;
  offerDownload({ ...e, size: e.mmproj.size, desc: null }, {
    title: t("dl_visionTitle"),
    text: t("dl_visionText", { model: e.name, size: `⁦${fmtSize(e.mmproj.size)}⁩` }),
  });
  return true;
}

export function initDownloads() {
  indicator = el("span", { class: "dl-indicator", dir: "ltr", hidden: true });
  $("#openModels")?.append(indicator);
  // A screen tool (or another tool) needed the model's vision file: offer it right away.
  on("needs-vision", async () => {
    // No vision file in the catalog for it: features/setup explains and offers another model.
    if (!(await offerVisionFile(state.model))) emit("no-vision-file");
  });
  on("language", renderIndicator);
  poll();
}
