// gate.js — pure helpers deciding whether a chat turn goes through the Kiwi tools route
// (POST /tools/chat) for a model. Used by tools.js (toolsFor); tested in tests/ui/tools_gate.test.mjs.

/**
 * Can a model with these capabilities (GET /engine/models; llama: the `tools` flag of its
 * catalog entry, or "tools" for a file not in the catalog) take tool turns? Unknown
 * capabilities (list not loaded yet) count as yes: the engine's refusal falls back once.
 */
export const modelUsesTools = caps => !Array.isArray(caps) || !caps.length || caps.includes("tools");

/** The tools route's error for a model whose chat template cannot take tools. */
export const isToolsUnsupported = e =>
  e?.code === "tools_unsupported" || /\btools_unsupported\b/.test(String(e?.message || ""));
