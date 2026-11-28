// node --test tests/ui — which models take Kiwi tool turns (ui/features/tools/gate.js).
import test from "node:test";
import assert from "node:assert/strict";
import { modelUsesTools, isToolsUnsupported } from "../../ui/features/tools/gate.js";

test("only models with the tools capability take tool turns", () => {
  assert.equal(modelUsesTools(["completion", "thinking", "tools"]), true);
  assert.equal(modelUsesTools(["completion", "tools", "vision"]), true);
  // catalog entry with tools: false
  assert.equal(modelUsesTools(["completion"]), false);
  assert.equal(modelUsesTools(["completion", "thinking"]), false);
  assert.equal(modelUsesTools(["embedding"]), false);
});

test("unknown capabilities are allowed (the engine's refusal falls back once)", () => {
  assert.equal(modelUsesTools(undefined), true);
  assert.equal(modelUsesTools([]), true);
});

test("the tools route's template refusal is recognised", () => {
  assert.equal(isToolsUnsupported({ code: "tools_unsupported", message: "x" }), true);
  assert.equal(isToolsUnsupported(new Error("tools_unsupported: 500 tools param requires --jinja flag")), true);
  assert.equal(isToolsUnsupported({ code: "engine_error", message: "engine: 500 oops" }), false);
  assert.equal(isToolsUnsupported(Object.assign(new Error("aborted"), { name: "AbortError" })), false);
  assert.equal(isToolsUnsupported(null), false);
});
