// catalog.js — the curated model catalog of the bundled engine, read from
// GET /api/app/engine/catalog (pinned HF files, sizes, licences, the tier pick
// for this PC; see docs/API.md), plus pure helpers to show it.
// Also keeps rateModel(), the RAM/VRAM rating used by the assistants feature for
// Ollama embedding models (features/assistants/embed-catalog.js).

import * as api from "../../core/api.js";
import { t, getLanguage, localizeDigits } from "../../core/i18n.js";

let cached = null; // last catalog response

/** The catalog response ({ store_mode, entries, recommended, hardware, starter }); cached unless `force`. */
export async function loadCatalog(force = false) {
  if (!cached || force) cached = await api.getCatalog();
  return cached;
}

/** A catalog entry's description in the active UI language (Arabic fallback). */
export const describe = entry => entry?.desc?.[getLanguage()] ?? entry?.desc?.ar ?? "";

/** The recommended entry of a catalog response, or null. */
export const recommendedEntry = cat => cat?.entries?.find(e => e.id === cat?.recommended?.id) || null;

const DOWNLOAD_MBIT = 40; // the speed the time estimate assumes

/** Minutes to download `bytes` at DOWNLOAD_MBIT (at least 1). Pure. */
export const downloadMinutes = bytes => Math.max(1, Math.round(Number(bytes || 0) * 8 / (DOWNLOAD_MBIT * 1e6) / 60));

/** "about 12 min at 40 Mbit/s" in the UI language and digits. */
export const downloadTimeText = bytes => t("dlTime", { min: localizeDigits(downloadMinutes(bytes)), mbit: localizeDigits(DOWNLOAD_MBIT) });

/** Hardware parts from catalog.hardware: ["NVIDIA GeForce RTX 2070 (8 GB)", "64 GB RAM"] (show each in its own <bdi>). */
export function hardwareParts(hw) {
  if (!hw) return [];
  const gb = mib => localizeDigits(Math.round(mib / 1024));
  const gpu = hw.gpu ? `${hw.gpu} (${gb(hw.vram_mib)} GB)` : t("hwNoGpu");
  const ram = hw.ram_bytes ? t("hwRam", { ram: localizeDigits(Math.round(hw.ram_bytes / 1024 ** 3)) }) : "";
  return [gpu, ram].filter(Boolean);
}

// ---------- rateModel (assistants: Ollama embedding models) ----------

// Integrated GPUs share system RAM and don't speed up models much: ignore them.
const INTEGRATED = /intel\(r\) (uhd|hd|iris)|intel.*(uhd|hd) graphics|radeon\(tm\) graphics|^amd radeon graphics|radeon \d{3}m|microsoft basic|virtual|parsec|remote/i;
const MIN_VRAM = 2; // GB; below this a GPU can't hold any useful model

/** Largest VRAM (GB) among discrete GPUs in GET /api/app/system, or 0. Pure. */
export function usableVram(system) {
  return Math.max(0, ...(system?.gpus || [])
    .filter(g => g.vram_gb >= MIN_VRAM && !INTEGRATED.test(g.name))
    .map(g => g.vram_gb));
}

const CONTEXT_GB = 1.5;   // KV cache + runtime overhead for a normal context
const RAM_SHARE = 0.6;    // part of RAM we'd let a model use (OS + apps need the rest)

/**
 * Rate how well `model` ({ sizeGb, params, moe, activeParams? }) runs on `system`
 * (GET /api/app/system). Pure. Returns { level, label, short, reason } or null.
 * With a discrete GPU: best = fits on the card; good = MoE split card/RAM; slow =
 * dense split card/RAM; no = doesn't fit. Without one, by RAM only.
 */
export function rateModel(model, system) {
  if (!system) return null;
  const ram = Number(system.ram_gb) || 0;
  const vram = usableVram(system);
  const need = model.sizeGb + CONTEXT_GB;
  const fitsShared = model.sizeGb <= vram + RAM_SHARE * ram;
  // LTR isolates keep "8 GB" in order inside Arabic sentences.
  const ltr = x => `⁦${x}⁩`;
  const budget = vram + RAM_SHARE * ram;
  const vars = { vram: ltr(`${fmtGb(vram)} GB`), ram: ltr(`${fmtGb(ram)} GB`), need: ltr(`${fmtGb(need)} GB`),
    budget: ltr(`${fmtGb(budget)} GB`), active: ltr(model.activeParams || "") };
  const make = (level, reasonKey) => ({ level, label: t(`rate_${level}`), short: t(`rateShort_${level}`), reason: t(reasonKey, vars) });

  if (vram > 0) {
    if (need <= vram) return make("best", "rateReason_best");
    if (fitsShared) return model.moe ? make("good", "rateReason_good") : make("slow", "rateReason_slow");
    return make("no", "rateReason_no");
  }
  if (!fitsShared) return make("no", "rateReasonCpu_no");
  const small = model.moe || parseFloat(model.params) <= 4;
  return small ? make("good", "rateReasonCpu_good") : make("slow", "rateReasonCpu_slow");
}

/** 8 → "8", 63.8 → "64", 9.3 → "9.3" (GB, for messages). */
function fmtGb(x) {
  return localizeDigits(x >= 20 ? Math.round(x) : Math.round(x * 10) / 10);
}
