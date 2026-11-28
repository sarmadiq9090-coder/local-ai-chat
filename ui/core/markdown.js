// markdown.js — small, escape-first Markdown → HTML renderer.
// All source text is HTML-escaped before any markup is added, so model/user
// output can never inject tags. Block elements get dir="auto" so Arabic and
// English paragraphs each pick their own direction; code blocks are forced LTR
// (CSS gives each line unicode-bidi: plaintext). Code blocks carry a header
// with the language and a copy button (handled by installCodeCopy()).

import { escapeHtml as esc, copyText } from "./dom.js";
import { t } from "./i18n.js";
import { icon } from "./icons.js";

const PH = "\u0000"; // placeholder delimiter for inline code spans, link tags, table cells

// ---------- simple LaTeX → plain text ----------
// Small models often answer math in LaTeX ("$3 \times 12 = 36$"), which shows as raw
// markup and garbles inside Arabic text. Simple inline math becomes plain Unicode text.
// `$…$` counts as math only by TeX/pandoc rules (no space just inside either `$`, no digit
// right after the closing one) and only with a TeX command or `=`, `^`, `_`, `{`, so
// prices such as "$5 and $10" or "$5-$10" stay as written.

const TEX_SYMBOLS = {
  times: "×", div: "÷", cdot: "·", pm: "±", mp: "∓", le: "≤", leq: "≤", ge: "≥", geq: "≥",
  ne: "≠", neq: "≠", approx: "≈", equiv: "≡", infty: "∞", pi: "π", alpha: "α", beta: "β",
  theta: "θ", lambda: "λ", mu: "μ", sigma: "σ", Delta: "Δ", to: "→", rightarrow: "→",
  Rightarrow: "⇒", leftarrow: "←", degree: "°", circ: "°", ldots: "…", cdots: "⋯", dots: "…",
  quad: " ", qquad: " ", "%": "%", "$": "$", "{": "{", "}": "}", ",": " ", ";": " ", ":": " ", "!": "",
};
const SUPERSCRIPT = { 0: "⁰", 1: "¹", 2: "²", 3: "³", 4: "⁴", 5: "⁵", 6: "⁶", 7: "⁷", 8: "⁸", 9: "⁹" };
const BRACED = "\\{([^{}]*)\\}"; // one {group} without nested braces
const wrap = x => (/^[\w.]+$/u.test(x.trim()) ? x.trim() : `(${x.trim()})`);

/** TeX commands → text: \frac{a}{b} → a/b, \sqrt{x} → √x, \text{…} → …, \times → ×. Pure. */
export function texCommands(s) {
  let prev;
  do { // innermost first, so \frac{\sqrt{2}}{2} works
    prev = s;
    s = s.replace(new RegExp(`\\\\[dt]?frac\\s*${BRACED}\\s*${BRACED}`, "g"), (_, a, b) => `${wrap(a)}/${wrap(b)}`)
      .replace(new RegExp(`\\\\sqrt\\s*${BRACED}`, "g"), (_, a) => `√${wrap(a)}`)
      .replace(new RegExp(`\\\\(?:text|mathrm|mathbf|mathit|textbf|operatorname|boxed)\\s*${BRACED}`, "g"), "$1");
  } while (s !== prev);
  return s
    .replace(/\\(?:left|right)\s*(?=[()[\]|.])/g, "").replace(/\\(?:left|right)\\?\./g, "")
    .replace(/\\([A-Za-z]+|[%${},;:!])/g, (all, name) => TEX_SYMBOLS[name] ?? all);
}

/** One math expression (the inside of $…$) → plain text. Pure. */
function texToText(m) {
  return texCommands(m)
    .replace(/\^(?:\{(\d+)\}|(\d))/g, (_, a, b) => [...(a || b)].map(d => SUPERSCRIPT[d]).join(""))
    .replace(/\^\{([^{}]*)\}/g, "^($1)")
    .replace(/_\{([^{}]*)\}/g, "_$1")
    .replace(/[{}]/g, "")
    .replace(/\s{2,}/g, " ")
    .trim();
}

const LOOKS_TEX = /\\[A-Za-z]|[=^_{]/;

/** Inline LaTeX in a line of text → plain text (see above). Pure. */
export function plainMath(s) {
  return String(s)
    .replace(/\$\$([^$]+)\$\$/g, (_, m) => texToText(m))
    .replace(/\\\((.+?)\\\)/g, (_, m) => texToText(m))
    .replace(/\\\[(.+?)\\\]/g, (_, m) => texToText(m))
    .replace(/\$(?=[^\s$])([^$\n]*?[^\s$\\])\$(?!\d)/g, (all, m) => (LOOKS_TEX.test(m) ? texToText(m) : all))
    .replace(/\\(?:[dt]?frac|sqrt|text|times|div|cdot|pm|le|leq|ge|geq|ne|neq|approx|infty|to|rightarrow|Rightarrow|ldots|cdots)(?![A-Za-z])[^$\n]*/g,
      m => texCommands(m));
}

/** A display-math fence line on its own ("$$", "\[", "\]"): dropped from paragraphs. */
const MATH_FENCE = /^\s*(\$\$|\\\[|\\\])\s*$/;

/**
 * Inline formatting: `code`, **bold**, *italic*, ~~strike~~, [link](http…).
 * Code spans and link tags are swapped for placeholders first, so `*`/`_` inside them
 * (e.g. a URL with __init__) are never treated as emphasis. Emphasis follows simplified
 * CommonMark flanking rules: no `*`/`__` opener inside a word or right after `(`/`,`,
 * none followed by a space, and no closer preceded by a space — so `f(*args, **kwargs)`
 * and `2*3*4` stay plain.
 */
export function renderInline(src) {
  const held = [];
  const hold = html => { held.push(html); return PH + (held.length - 1) + PH; };
  let s = String(src)
    .replace(/`([^`]+)`/g, (_, c) => hold(`<code>${esc(c)}</code>`))
    .replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, (_, text, url) =>
      hold(`<a href="${esc(url)}" target="_blank" rel="noopener noreferrer">`) + text + hold("</a>"));
  s = esc(plainMath(s))
    .replace(/\*\*(?=[^\s*])([^*]*[^\s*])\*\*/g, "<strong>$1</strong>")
    .replace(/(^|[^\p{L}\p{N}_])__(?=[^\s_])([^_]*[^\s_])__(?![\p{L}\p{N}_])/gu, "$1<strong>$2</strong>")
    .replace(/(^|[^\p{L}\p{N}_*(,])\*(?=[^\s*])([^*]*[^\s*])\*(?![\p{L}\p{N}_*])/gu, "$1<em>$2</em>")
    .replace(/~~([^~]+)~~/g, "<del>$1</del>");
  return s.replace(new RegExp(PH + "(\\d+)" + PH, "g"), (_, i) => held[+i]);
}

/** Languages the preview panel can run (see preview.js). */
export const RUNNABLE = new Set(["html", "htm", "xhtml", "svg", "js", "javascript"]);

/**
 * Syntax-highlight with the bundled highlight.js (ui/vendor, a classic script
 * exposing window.hljs). Its output is escaped HTML; fall back to plain escaping.
 */
const HL_ALIAS = { htm: "xml", xhtml: "xml", svg: "xml" }; // fence names highlight.js doesn't know

function highlight(lang, code) {
  const hljs = globalThis.hljs;
  const lower = (lang || "").toLowerCase();
  const name = HL_ALIAS[lower] || lower;
  try {
    if (hljs && name && hljs.getLanguage(name)) return hljs.highlight(code, { language: name, ignoreIllegals: true }).value;
  } catch { /* fall through */ }
  return esc(code);
}

function codeBlock(lang, code) {
  const name = (lang || "").toLowerCase();
  const run = RUNNABLE.has(name)
    ? `<button type="button" class="code-btn run-code" title="${esc(t("runPreview"))}">${icon("play", 14)}<span>${esc(t("run"))}</span></button>`
    : "";
  return `<div class="codebox" dir="ltr" data-lang="${esc(name)}"><div class="codebar"><span class="lang">${esc(lang || "code")}</span>` +
    `<span class="code-actions">${run}<button type="button" class="code-btn copy-code" title="${esc(t("copy"))}">${icon("copy", 14)}<span>${esc(t("copy"))}</span></button></span></div>` +
    `<pre><code class="hljs">${highlight(name, code)}</code></pre></div>`;
}

const RE = {
  fence: /^\s*(`{3,}|~{3,})\s*([\w+#.-]*)/,
  heading: /^(#{1,6})\s+(.*?)\s*#*\s*$/,
  hr: /^\s*([-*_])(\s*\1){2,}\s*$/,
  tableRow: /^\s*\|.*\|\s*$/,
  tableSep: /^\s*\|[\s:|-]+\|\s*$/,
  quote: /^\s*>/,
  listItem: /^\s*([-*+]|\d+[.)])\s+/,
  blank: /^\s*$/,
  blockStart: /^\s*(`{3,}|~{3,}|#{1,6}\s|>|([-*+]|\d+[.)])\s)/,
};

const STRONG = /([A-Za-z\u00C0-\u024F\u0370-\u03FF\u0400-\u04FF])|([\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC])/;

/**
 * Direction of a block from its first strong character ("rtl" | "ltr" | "auto").
 * Used for list/table/quote containers: the browser's dir="auto" would skip
 * children that carry their own dir attribute, so we decide it here.
 */
export function detectDir(text) {
  const plain = String(text).replace(/`[^`]*`/g, "").replace(/\]\([^)]*\)/g, "]");
  const m = plain.match(STRONG);
  return !m ? "auto" : m[2] ? "rtl" : "ltr";
}

/** Table row → cells. `|` inside inline code or escaped as `\|` does not split a cell. */
const splitRow = r => {
  const held = [];
  const s = r.trim()
    .replace(/`[^`]*`/g, m => { held.push(m); return PH + (held.length - 1) + PH; })
    .replace(/\\\|/g, () => { held.push("|"); return PH + (held.length - 1) + PH; });
  return s.replace(/^\||\|$/g, "").split("|")
    .map(c => c.trim().replace(new RegExp(PH + "(\\d+)" + PH, "g"), (_, i) => held[+i]));
};

const indentOf = line => line.match(/^[ \t]*/)[0].replace(/\t/g, "    ").length;

/** <ul>/<ol> for parsed list items (type and start number come from the first item's marker). */
function listHtml(items) {
  const first = items[0].line;
  const ordered = /^\s*\d/.test(first);
  const start = ordered ? parseInt(first, 10) : 1;
  // Direction from the items' text outside code spans, else (only code, e.g. file names) from the code.
  const texts = items.map(x => x.text).join(" ");
  const own = detectDir(texts);
  const dir = own !== "auto" ? own : detectDir(texts.replace(/`/g, ""));
  // An item with no letters outside code (e.g. "- `ملاحظات.txt`") would follow its code span's
  // isolate under `unicode-bidi: plaintext` and sit on the wrong side of its bullet: it takes the
  // list's direction, with a direction mark so the plaintext paragraph resolves the same way.
  const mark = dir === "rtl" ? "&rlm;" : dir === "ltr" ? "&lrm;" : "";
  const lis = items.map(x => {
    const bare = detectDir(x.text) === "auto";
    return `<li dir="${bare ? dir : "auto"}">${bare ? mark : ""}${renderInline(x.text)}${x.children?.length ? listHtml(x.children) : ""}</li>`;
  }).join("");
  return ordered
    ? `<ol dir="${dir}"${start > 1 ? ` start="${start}"` : ""}>${lis}</ol>`
    : `<ul dir="${dir}">${lis}</ul>`;
}

/** Render a Markdown string to safe HTML. Tolerates unterminated fences (streaming). */
export function renderMarkdown(src) {
  const lines = String(src ?? "").replace(/\r/g, "").replaceAll(PH, "").split("\n");
  let out = "";
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];

    const fence = l.match(RE.fence);
    if (fence) {
      const close = new RegExp("^\\s*" + fence[1][0] + "{" + fence[1].length + ",}\\s*$");
      const buf = [];
      i++;
      while (i < lines.length && !close.test(lines[i])) buf.push(lines[i++]);
      i++;
      out += codeBlock(fence[2], buf.join("\n"));
      continue;
    }
    if (RE.blank.test(l)) { i++; continue; }

    const h = l.match(RE.heading);
    if (h) { const n = h[1].length; out += `<h${n} dir="auto">${renderInline(h[2])}</h${n}>`; i++; continue; }

    if (RE.hr.test(l)) { out += "<hr>"; i++; continue; }

    if (RE.tableRow.test(l) && i + 1 < lines.length && RE.tableSep.test(lines[i + 1])) {
      let tbl = `<div class="table-wrap"><table dir="${detectDir(l)}"><thead><tr>` +
        splitRow(l).map(c => `<th>${renderInline(c)}</th>`).join("") + "</tr></thead><tbody>";
      i += 2;
      while (i < lines.length && RE.tableRow.test(lines[i])) {
        tbl += "<tr>" + splitRow(lines[i++]).map(c => `<td>${renderInline(c)}</td>`).join("") + "</tr>";
      }
      out += tbl + "</tbody></table></div>";
      continue;
    }

    if (RE.quote.test(l)) {
      const buf = [];
      while (i < lines.length && RE.quote.test(lines[i])) buf.push(lines[i++].replace(/^\s*>\s?/, ""));
      out += `<blockquote dir="${detectDir(buf.join(" "))}">${renderMarkdown(buf.join("\n"))}</blockquote>`;
      continue;
    }

    if (RE.listItem.test(l)) {
      // One level of nesting: items indented 2+ spaces deeper than the list's first item
      // become a sub-list of the previous item (deeper levels join that sub-list).
      const baseIndent = indentOf(l);
      const items = []; // { line, text, children: [{ line, text }] }
      while (i < lines.length && (RE.listItem.test(lines[i]) || (items.length && /^\s{2,}\S/.test(lines[i])))) {
        const line = lines[i++];
        const last = items[items.length - 1];
        if (!RE.listItem.test(line)) {
          const target = last.children.length ? last.children[last.children.length - 1] : last;
          target.text += " " + line.trim();
        } else if (last && indentOf(line) >= baseIndent + 2) {
          last.children.push({ line, text: line.replace(RE.listItem, "") });
        } else {
          items.push({ line, text: line.replace(RE.listItem, ""), children: [] });
        }
      }
      out += listHtml(items);
      continue;
    }

    const buf = [];
    while (i < lines.length && !RE.blank.test(lines[i]) && !RE.blockStart.test(lines[i])) buf.push(lines[i++]);
    if (!buf.length) buf.push(lines[i++]);
    const text = [];
    let inMath = false; // lines between "$$" / "\[" … "\]" fence lines are display math
    for (const x of buf) {
      if (MATH_FENCE.test(x)) inMath = !inMath;
      else text.push(inMath ? texToText(x) : x);
    }
    if (text.length) out += `<p dir="auto">${text.map(renderInline).join("<br>")}</p>`;
  }
  return out;
}

/** One delegated click handler for every code block's copy button. Call once. */
export function installCodeCopy(root = document) {
  root.addEventListener("click", async e => {
    const btn = e.target.closest?.(".copy-code");
    if (!btn) return;
    const code = btn.closest(".codebox")?.querySelector("code")?.textContent ?? "";
    const ok = await copyText(code);
    const label = btn.querySelector("span");
    if (!label) return;
    label.textContent = ok ? t("copied") : t("copyFailed");
    btn.classList.toggle("done", ok);
    setTimeout(() => { label.textContent = t("copy"); btn.classList.remove("done"); }, 1500);
  });
}
