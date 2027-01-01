# API contract (backend ⇄ UI)

All endpoints are served by the Rust backend on the same origin as the UI (`http://127.0.0.1:<random port>`).
JSON in / JSON out unless noted. Errors: non-2xx status with body `{"error": "message"}` — including
request rejections under `/api/app` (malformed JSON → 400, wrong field types → 422, missing
`Content-Type` → 415, bad path/query → 400, body over 64 MB → 413, wrong method → 405, unknown
`/api/...` route → 404) and the request guard's 403 (foreign `Host`/`Origin`, or a `Sec-Fetch-Site`
other than `same-origin`/`none`). Some errors add a machine-readable `"code"` (and a technical `"detail"`) so the
UI can show a localized message: `ollama_unreachable` (502), `corrupt` (500), `invalid_ollama_url` (400), and the
local-engine codes listed under "Local engine".

## App endpoints (`/api/app/...`)

Implemented in `src/server/routes/<feature>.rs` (one file per feature, merged in `routes/mod.rs`).

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/status` | – | `{ "ollama": bool, "version": string \| null, "app_version": string, "data_dir": string }` |
| POST | `/api/app/ollama/start` | – | `{ "ok": bool }` — tries to launch Ollama, only for a local `ollama_url` (127.0.0.1 / localhost / ::1; a remote URL just reports whether it answers), waits up to ~20 s after spawning |
| GET | `/api/app/system` | – | `SystemInfo` — hardware summary for model suggestions; probed once, then cached |
| GET | `/api/app/settings` | – | `Settings`, plus `"language_unsaved": true` while settings.json stores no `language` (first-run default from the Windows display language; the UI then keeps the language an earlier run used, and any PUT stores it) |
| PUT | `/api/app/settings` | `Partial<Settings>` | `Settings` (saved) — given fields are merged into the current settings, missing ones keep their value (a full object replaces everything). Not an object → 400; wrong field type → 422; `ollama_url` not an absolute http(s) URL → 400 `{ "error", "code": "invalid_ollama_url" }` (empty → default URL) |
| GET | `/api/app/conversations` | – | `ConversationMeta[]`, newest `updated_at` first. A file that can't be parsed is still listed (`corrupt: true`, see type) so it can be deleted |
| GET | `/api/app/conversations/{id}` | – | `Conversation` (404 if missing; corrupt file → 500 `{ "error": string, "code": "corrupt", "detail": string /* parser message */ }`) |
| PUT | `/api/app/conversations/{id}` | `Conversation` | `{ "ok": true }` — create or replace |
| DELETE | `/api/app/conversations/{id}` | – | `{ "ok": true }` |
| POST | `/api/app/export` | `{ "filename": string, "content": string }` | `{ "path": string }` — saved to `Documents\LocalAiChat\` and revealed in Explorer; an existing file is never overwritten (`name (2).md`, `name (3).md`…) |

## Types

```ts
type Settings = {
  ollama_url: string;        // default "http://127.0.0.1:11434"
  system_prompt: string;     // default Arabic "answer in user's language" prompt
  temperature: number;       // 0..2, default 0.7
  num_ctx: number;           // context length 512..131072. While num_ctx_auto is on it is the value
                             // picked for this PC, re-picked on every load and save
  num_ctx_auto: boolean;     // «تلقائي» (default true): num_ctx by RAM: < 14 GiB 8192, < 28 GiB 16384,
                             // else 32768; without a discrete GPU at most 16384 (until the hardware
                             // probe has run, the GPU counts as none). A file from before this field is auto unless it stores a
                             // num_ctx other than the old default 8192; a PUT with num_ctx but no
                             // num_ctx_auto sets it false (that exact value is kept). With kiwi_tools
                             // on, never below 16384 from 14 GiB of RAM up (tool definitions ≈ 3,500 tokens)
  theme: "dark" | "light" | "system" | "lemon" | "navy" | "sage" | "contrast"; // default "dark";
                             // unknown → "dark". lemon/navy/contrast are dark-based, sage light-based
                             // (<html data-theme> = base, data-palette = name; ui/core/base.css)
  default_model: string | null;
  think: boolean;            // default false
  language: "ar" | "en";     // UI language (unknown → "ar"). With no saved choice (no settings.json,
                             // or one without `language`) it follows the Windows display language:
                             // "ar" for Arabic, otherwise "en". While system_prompt
                             // equals the other language's built-in default it is swapped to this
                             // language's default on save; a custom prompt is never changed.
  digits: "latn" | "arab";   // digits in the Arabic UI: "latn" 123 (default) or "arab" ١٢٣
                             // (unknown → "latn"). The English UI always shows 123.
  auto_update: boolean;      // check GitHub for a newer release on start + every 6 h, default true
  idle_unload_minutes: number; // stop the bundled engine after N minutes without a request, to free
                             // RAM/VRAM; default 10, 0 = never, at most 1440
  engine: "llama" | "ollama"; // local backend: the bundled engine (default) or the user's Ollama (unknown →
                             // "llama"). A settings file with a non-empty default_model but no `engine`
                             // (a 2.x user) loads as "ollama". Ollama is auto-started only for "ollama".
  mode: "local" | "online";  // sidebar switch «على جهازي | على الإنترنت» (unknown → "local")
  firstrun_done: boolean;    // the first-run dialog was closed (default false)
  kiwi_tools: boolean;       // «أدوات كيوي»: the model may call the Kiwi tools (default true; a stored
                             // value is kept, so older installs keep what they had)
  instafind_path: string;    // user-picked InstaFind bahth.exe ("" = none; another file name → "")
  kiwi_pc_tools: boolean;    // «التحكم بالملفات»: with kiwi_tools, also the PC, document and writing
                             // tools (default true; false on a fresh install under 14 GiB of RAM;
                             // looking needs no card, every change asks on one)
  kiwi_allowed_folders: string[]; // folders read_file reads without a card (≤ 20; drive roots and
                             // protected folders are dropped on save)
  kiwi_screen_tools: boolean; // «التحكم بالشاشة (تجريبي)»: with kiwi_tools, also the screen tools (default false)
  voice_model: string;       // speech-to-text model: "auto" (by hardware, default) or a speech
                             // catalog id (unknown → "auto"; GET /voice/status)
  voice_auto_send: boolean;  // voice chat sends the recognised text by itself after a 2 s chance
                             // to cancel (default false: it waits in the composer for review)
  kiwi_code_tools: boolean;  // «البرمجة»: with kiwi_pc_tools, also the coding tools (default false)
  kiwi_code_no_ask: boolean; // «تنفيذ بدون سؤال»: run_powershell/run_code without a card while nothing untrusted is in the chat (default false)
};
// GET and PUT also return `num_ctx_auto_value` (not stored): what «تلقائي» picks on this PC.
// settings.json that can't be parsed is renamed to `settings.json.corrupt-<unix seconds>` (and
// logged) before the defaults are used, so it is never silently overwritten.

// GPUs: NVIDIA VRAM from nvidia-smi; other adapters from WMI + the driver's registry
// qwMemorySize (null when unknown, e.g. integrated GPUs). ram_gb = total physical RAM.
type SystemInfo = {
  gpus: { name: string; vram_gb: number | null }[];
  ram_gb: number;
  cpu: string | null;        // e.g. "Intel(R) Core(TM) i9-10900 CPU @ 2.80GHz"
};

type ConversationMeta = {
  id: string; title: string; model: string | null; updated_at: number /* unix ms */;
  // Only present (true) for a conversation file that isn't valid JSON: then id = file name,
  // title = "", model = null, updated_at = the file's modified time (ms). GET → 500 code "corrupt";
  // DELETE works.
  corrupt?: true;
};

type Conversation = ConversationMeta & {
  created_at: number;        // unix ms
  messages: Message[];
};

type Message = {
  role: "user" | "assistant";
  content: string;
  thinking?: string;
  model?: string;            // assistant only
  stats?: string;            // e.g. "63.5 tokens/s"
  error?: string;
  attachments?: ({ name: string; content: string; truncated?: true } // user only: attached text (also from PDF/Word)
                | { name: string; kind: "image"; data: string /* data:image/jpeg;base64,… */ })[];
};
```

Unknown extra fields on `Conversation` / `Message` must be preserved by the backend (it stores them as-is),
so the UI can add new fields without backend changes.

## Custom assistants (RAG) — `/api/app/assistants/...`

Implemented in `src/server/routes/assistants.rs` on top of `src/assistants/` (spec: `docs/specs/assistants.md`).
Stored under `%APPDATA%\LocalAiChat\assistants\{id}\` (`assistant.json`, `docs/{doc_id}.txt`, `docs/{doc_id}.digest.md`, `index.json`).
Errors: unknown assistant/document → **404**; invalid id / empty name / bad upload → **400**;
embedding model not installed in Ollama → **424** `{ "error": string, "missing_model": string }`
(`/docs` and `/reindex` check this via Ollama's `/api/tags` *before* streaming; if Ollama can't be
asked, the stream reports it as an `{error, missing_model}` line instead);
stale knowledge index on `/search` → **409** `{ "error": string, "code": "reindex_required" }`
(built with another embed model or by an older chunker — call `/reindex`).
Limits (checked before anything is embedded): at most **5 MB of extracted text per document** and
**20,000 chunks per assistant**. An oversized note is rejected with **400** before streaming; an
oversized file (known only after extraction) or a full knowledge base ends that document's stream
with `{ error: "document too large: …" | "knowledge base too large: …", name }`.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/assistants` | – | `Assistant[]`, newest `updated_at` first (no index). A corrupt `assistant.json` is renamed to `assistant.json.corrupt-<unix ms>`, left out, and its id listed in the `X-Corrupt-Assistants` response header (comma-separated) |
| POST | `/api/app/assistants` | `NewAssistant` | `Assistant` |
| GET | `/api/app/assistants/{id}` | – | `Assistant & { index: IndexStatus }` |
| PUT | `/api/app/assistants/{id}` | `AssistantPatch` (only present fields change; `model: null` clears it) | `Assistant`. Changing `embed_model` makes the index stale → call `/reindex` |
| DELETE | `/api/app/assistants/{id}` | – | `{ "ok": true }` — removes all its documents and index (missing is fine) |
| POST | `/api/app/assistants/{id}/docs` | `multipart/form-data` with one or more file fields **or** JSON `{ name, text }` (a note). Query `model=` (optional): chat model for digests when the assistant has none | NDJSON stream (see below); per document a final `{ doc: DocMeta, digest_error?: string }` or `{ error, name, missing_model?, code? }` (`code`: `"no_text_scanned"` = a PDF without any text, probably images only; `"no_text"` = no text at all). In a multi-file upload, progress lines also carry `{ name, file, files }` (1-based position of the file being processed). For a deep-mode assistant each document is digested after indexing (`digesting` progress); a failed digest only adds `digest_error`. Closing the stream stops after the current step |
| GET | `/api/app/assistants/{id}/docs/{doc_id}` | – | `{ text, offset, total_chars, chunks, digest_chunks, pages: number \| null, warning: string \| null }` — extracted plain text (e.g. to edit a note). Query `offset=` / `limit=` (characters) return one page of a large document |
| DELETE | `/api/app/assistants/{id}/docs/{doc_id}` | – | `{ "ok": true }` (its chunks are removed) |
| GET | `/api/app/assistants/builtin/windows` | – | `{ id: "kiwi-windows", installed, up_to_date, articles, pack_hash }`: state of the built-in read-only «مساعد ويندوز» (Arabic Windows knowledge pack embedded in the exe) |
| POST | `/api/app/assistants/builtin/windows` | – | Enable it, or refresh it after an app update (the pack hash changed): NDJSON progress, final `{ assistant }` or `{ error, missing_model? }`; 424 first when the embedding model is missing. The assistant has `builtin: "windows-ar"`; its documents carry `settings_uri` (`ms-settings:<page>` only). Edits to its texts and documents answer 403; `model`/`num_ctx`/`think` and DELETE (= disable) are allowed |
| POST | `/api/app/assistants/{id}/reindex` | – | NDJSON stream; final `{ assistant: Assistant }` or `{ error, missing_model? }` |
| POST | `/api/app/assistants/{id}/search` | `{ query: string, k?: number }` (k default 5, max 50) | `{ results: SearchResult[] }`, best first — `[]` when nothing passes the score threshold (0.46) or is within 0.15 of the best score; **409** `reindex_required` on a stale index. Digest chunks are never returned |
| GET | `/api/app/assistants/templates` | – | `InstructionTemplate[]` (legal, tutor, support, research, hr, techdocs) |
| POST | `/api/app/assistants/{id}/context` | `ContextRequest` | `ContextResult` — retrieval for one chat turn (deep mode: query rewriting, digests, neighbour expansion, token budget; otherwise `/search`-like with k 5). **409** `reindex_required` on a stale index |
| POST | `/api/app/assistants/{id}/digest` | `{ doc_id?: string, force?: boolean, model?: string }` (default: every document without a good digest; `force` regenerates; `model` = chat model when the assistant has none) | NDJSON: `{ status: "digesting" \| "embedding" \| "saving", done, total }` lines, per document `{ doc: DocMeta }` or `{ error, name }`, final `{ assistant }`. 400 if no chat model can be chosen. Closing the stream cancels (the digest is then marked failed) |
| GET | `/api/app/assistants/{id}/docs/{doc_id}/digest` | – | `{ text: string, digest: DigestMeta \| null }`; 404 when the document has no digest |
| PUT | `/api/app/assistants/{id}/docs/{doc_id}/digest` | `{ text: string }` | `{ doc: DocMeta }` — saves an edited digest (`status: "edited"`) and re-embeds its chunks; empty text removes the digest |

File uploads accept `txt md csv json xml yml yaml toml html css js ts py rs go java c cpp h cs php rb sh ps1 sql ini log pdf`.
Unsupported files in a multi-file upload are skipped with an `{ error: "unsupported file type: …", name }`
line while the others are indexed; if no file is supported → 400 before streaming. Files in one upload
are indexed one after another.

NDJSON progress lines: `{ "status": "extracting" | "embedding" | "digesting" | "saving", "done": number, "total": number }`.
Final lines carry no `status`. HTTP status is 200 once streaming starts; failures arrive as `{error}` lines.

```ts
type Assistant = {
  id: string; name: string; icon: string /* emoji, default "🤖" */; description: string;
  instructions: string;
  model: string | null;      // preferred chat model; null = the app's current model
  strict: boolean;           // default true: answer only from the knowledge
  embed_model: string;       // default "bge-m3" ("x" and "x:latest" are the same model)
  deep: boolean;             // deep understanding (v2.2); new assistants: true, older files: false
  num_ctx?: number;          // answer context length 2048..131072; absent = auto (16384 in deep mode, else the app setting)
  think?: boolean;           // thinking for answers; absent = auto (on in deep mode, else the app setting)
  created_at: number; updated_at: number; // unix ms
  docs: DocMeta[];
};
type DocMeta = { id: string; name: string; kind: "file" | "note"; size: number /* bytes */; chunks: number; added_at: number;
                 warning?: "arabic_pdf_quality" /* Arabic PDF text had to be repaired and may be inaccurate */
                         | "scanned_pdf"        /* < 80 chars of text per page: probably scanned, needs OCR */;
                 pages?: number; chars?: number;  // PDFs / documents indexed since v2.2
                 digest?: DigestMeta };
type DigestMeta = { status: "ok" | "edited" | "failed" | "short" /* < 400 chars of text: no digest needed, no file or chunks */; model: string; chars: number; chunks: number /* digest chunks in the index */;
                    created_at: number; millis?: number /* generation time */; error?: string /* status "failed" */ };
type NewAssistant = { name: string; icon?: string; description?: string; instructions?: string;
                      model?: string; strict?: boolean; embed_model?: string;
                      deep?: boolean /* default true */; num_ctx?: number; think?: boolean };
type AssistantPatch = Partial<Omit<NewAssistant, "model" | "num_ctx" | "think">> &
                      { model?: string | null; num_ctx?: number | null; think?: boolean | null }; // null = automatic
type IndexStatus = { embed_model: string; dim: number; chunks: number; digest_chunks: number;
                     stale: boolean /* re-index needed: other embed model, older chunker (index.json "version" < 2) or chunk counts that don't match */ };
type SearchResult = { doc_id: string; doc_name: string; text: string; score: number };
type InstructionTemplate = { id: string; icon: string; name: { ar: string; en: string };
                             description: { ar: string; en: string }; instructions: { ar: string; en: string } };
type ContextRequest = {
  messages: { role: "user" | "assistant"; content: string }[]; // the conversation, ending with the question
  model?: string;            // chat model that will answer (used to rewrite the query)
  k?: number;                // max hits (deep default 10, else 5; max 50)
  rewrite?: boolean;         // false = never rewrite
};
type ContextResult = {
  query: string;             // the last user message
  rewritten: string | null;  // standalone query written by the model
  rewrite: "skipped" | "done" | "cached" | "failed";
  queries: string[];         // what was searched
  deep: boolean;
  num_ctx: number;           // effective options.num_ctx for the answer
  think: boolean;            // effective thinking switch (apply only if the model supports thinking)
  budget_tokens: number;     // knowledge budget (deep mode; 0 otherwise)
  used_tokens: number;
  passages: Passage[];       // in prompt order; [] → strict "not in knowledge"
  timings: { rewrite_ms: number; search_ms: number; total_ms: number };
};
type Passage = { doc_id: string; doc_name: string; kind: "passage" | "digest"; text: string; score: number;
                 chunks: number[] /* merged chunk positions */; hits: number[] /* which were search hits */;
                 expanded: boolean /* has neighbour chunks */; full_digest: boolean; tokens: number };
```

Conversation/message fields used by assistants (stored as unknown extra fields):
`Conversation.assistant_id?: string` (the chat belongs to an assistant) and
`Message.sources?: { n: number; doc_name: string; snippet: string; score: number; kind?: "digest" }[]` (assistant replies:
the numbered passages given to the model, `n` matches the `[n]` citations).

## Auto-update — `/api/app/update/...`

Implemented in `src/server/routes/update.rs` + `src/update.rs` (spec: `docs/specs/auto-update.md`).
Source: GitHub `releases/latest` of `sarmadiq9090-coder/local-ai-chat` (const `update::REPO`), assets
`local-ai-chat.exe` + `local-ai-chat.exe.sha256` (`<hex>  local-ai-chat.exe`). Dev/test override: env var
`LOCALAI_UPDATE_FEED=<url>` returning JSON shaped like a GitHub release. Asset and checksum URLs
(and redirects) must be `https://`; plain `http://` to `127.0.0.1` / `localhost` is accepted only
while that override is set. Downloads are capped at 200 MB (exe) and 1 KB (`.sha256`).
Signature (spec: `docs/specs/signing.md`): once `update::TRUSTED_PUBLIC_KEYS` is not empty (compile
time), the release must also have `local-ai-chat.exe.minisig` (≤ 4 KB), a minisign signature of the exe
by a trusted key with the trusted comment exactly `local-ai-chat v<version>`; otherwise the install is
refused. With an empty key list (current builds) only the sha256 is checked. Same rules with the override.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/update/check` | – | `UpdateCheck`. Query: `force=1` bypasses the 10-min cache; `local=1` skips the network (cached result or just `current`). Network problems never give a 5xx: `available: false` + `error`. GitHub refuses the check or has no release / repo (HTTP 403, 404, 429) → `available: false`, `error` + `code: "unreachable"` (the UI shows a neutral "can't be reached right now, we'll try again later" text, on a manual check only). |
| POST | `/api/app/update/ack` | – | `{ok: true}`. The UI showed the `just_updated` notice: forget it. `GET /update/check` only reads it (any caller may ask, none consumes it), so call this after displaying it. |
| POST | `/api/app/update/install` | – | NDJSON stream: `{ "status": "downloading", "downloaded": number, "total": number \| null }` … `{ "status": "verifying" }` … `{ "status": "restarting" }`, or a final `{ "error": string, "code"?: "signature" }` (no update, insecure URL, download failed or too large, checksum mismatch, signature missing/invalid → `code: "signature"`, swap failed — the current exe is left in place). After `restarting` the exe was swapped (old one → `local-ai-chat.old.exe`), the new exe was started with `--after-update` (plus `--serve <port>` in dev mode) and this process exits ~1 s later. |

```ts
type UpdateCheck = {
  current: string;            // this build, e.g. "2.1.0"
  latest?: string;            // latest release version without "v"
  available: boolean;         // latest > current (semver)
  notes?: string;             // release notes (Markdown)
  published_at?: string;      // ISO 8601
  error?: string;             // check failed (offline, rate limit, bad release)
  code?: "unreachable";       // with error: HTTP 403/404/429 from the update server
  just_updated?: string;      // after a restart into a new version (from --after-update); stays until POST /update/ack
};
```

**Store build** (`--features store`, `src/server/routes/update_store.rs`): `src/update.rs` is not compiled and
`/update/install` does not exist. `GET /update/check` returns `{ current, available: false, store: true, store_uri: string | null }`
(`store_uri` = `ms-windows-store://pdp/?productid=<id>` once `store::PRODUCT_ID` is set); the UI then shows
«التحديثات من Microsoft Store» with that link and makes no update check.

## Crash notice — `/api/app/crash...`

Implemented in `src/server/routes/crash.rs` + `src/crash_log.rs`. A panic hook (installed first thing in
`main`) appends an entry (UTC time, version, thread, message, location, backtrace) to
`<data dir>\crash.txt`, keeping the newest ~64 KB of whole entries. `crash.seen` beside it marks the
last time the UI showed the notice.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/crash` | – | `{ "new": bool, "path": string }` — `new`: `crash.txt` is newer than `crash.seen` (or exists without it) |
| POST | `/api/app/crash/seen` | – | `{ "ok": bool }` — touches `crash.seen` |
| POST | `/api/app/crash/open` | – | `{ "ok": bool }` — opens Explorer with `crash.txt` selected |

## Licence notices — `/api/app/notices`

Implemented in `src/server/routes/notices.rs`: `THIRD-PARTY-NOTICES.txt` (generated by
`tools/make_notices.py` from `Cargo.lock`; CI checks it is current) embedded in the exe.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/notices` | – | `text/plain; charset=utf-8` — the notices file |

## More from FastKiwi — `/api/app/more-from`

Implemented in `src/server/routes/more_from.rs` and `src/more_from.rs`: the other FastKiwi apps, from
a copy of the site's `data/apps.json` (schema 1) vendored in `ui/features/morefrom/data/` (source
commit in `SOURCE.txt`, refreshed by `python3 tools/sync_apps.py --site <site checkout>`) and compiled
into the exe. Nothing is fetched at runtime. Lemon itself is left out; an entry whose page isn't on
`https://fastkiwi.app/`, or with an unknown `status`, is dropped. Shown in Settings by `ui/features/morefrom`.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/more-from` | – | `MoreFromApp[]`, in apps.json order |

```ts
type MoreFromApp = {
  id: string;                         // apps.json id, e.g. "remember-me"
  coming_soon: boolean;               // status "coming-soon": page link only
  name: { ar: string; en: string };
  tagline: { ar: string; en: string };
  description: { ar: string; en: string };
  url: { ar: string; en: string };    // https://fastkiwi.app/... only
  store: string | null;               // "ms-windows-store://pdp/?productid=<12 chars>" only for a
                                      // released app whose Store listing is live
  icon: string | null;                // UI path of the vendored icon, "features/morefrom/data/img/<id>.svg|png"
};
```

The native window opens `https://` links in the default browser and, as its only custom scheme,
exactly `ms-windows-store://pdp/?productid=<id>` (`src/window.rs`).

## Local engine — `/api/app/engine/...`

Implemented in `src/server/routes/engine.rs` and `src/engine/` (Lemon 3.0). The bundled llama.cpp
`llama-server` (pinned in `engine/PIN.toml`, run from `<exe dir>\engine\`) or the user's Ollama, behind one
`Engine` trait. Routes that take `engine` (body field or `?engine=` query, `"llama" | "ollama"`) fall back to
the `engine` setting. Error codes (`{"error", "code"}`): `engine_missing` (engine files not next to the exe),
`engine_start` (the server did not start), `model_not_found` (404), `ollama_unreachable` (502), `engine_error`;
downloads: `disk_full`, `checksum`, `network`, `io`, `busy` (409: already downloading), `store_mode`,
`read_only` (deleting the starter model).

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/app/engine/status` | – | `{ engine: "llama" \| "ollama", store_mode: bool, llama: EngineStatus, ollama: EngineStatus, devices: Device[], ram: Ram \| null, engine_download: { size, partial, busy } \| null }` — `engine_download` is set while the portable build has no engine (see below) |
| POST | `/api/app/engine/install` | – | Portable build only (no route in the Store build). NDJSON: `{ status: "downloading", completed, total }` … `{ status: "verifying" }` … `{ status: "extracting" }` … `{ status: "success" }` or a final `{ error, code }` (download codes; `busy` 409). Closing the response pauses (the partial zip is resumed next time). On success the bundled engine becomes the `engine` setting |
| GET | `/api/app/engine/models` | `?engine=` | `{ engine, models: EngineModel[] }` — llama: GGUF files in `<exe dir>\models\starter\` (`source: "starter"`, read-only) and `%LOCALAPPDATA%\LocalAiChat\models\` (`"user"`); ollama: `/api/tags` |
| GET | `/api/app/engine/catalog` | – | `Catalog` — the pinned models (`src/engine/catalog.rs`) with install state and the pick for this PC |
| POST | `/api/app/engine/pull` | `{ engine: "ollama", model }` (Ollama tag; refused in Store mode) | NDJSON: Ollama's own `{ status, total?, completed? }` lines; closing the response stops the pull. Catalog models download in the background: `POST /downloads` (below) |
| GET | `/api/app/downloads` | – | `{ jobs: Job[] }` — background downloads of catalog models, oldest first. `Job = { id, name, state: "queued" \| "downloading" \| "verifying" \| "done" \| "failed" \| "canceled", done, total, speed, error?, code? }` (`done`/`total` bytes of the entry's files that were missing when the job started — e.g. only the vision file when the model is already there —, `speed` bytes/s, `code` a download code). Finished jobs stay listed until the same id starts again |
| POST | `/api/app/downloads` | `{ id }` (any catalog id: chat, embed, speech or the image model; the withdrawn read-aloud voice `mms-tts-ara` is no longer in the catalog, so it gets 404) | `{ job }` — queues the download (one runs at a time) or returns the job already queued/running. The server owns it: closing dialogs or the page does not stop it. Files: the model (and its `mmproj-` vision file) in the models folder; an image model's main id (`z-image-turbo`, `sd-turbo`) queues all of that model's files (Z-Image: model, text encoder, VAE), flat in `models\images\`; each resumable, size + SHA-256 checked. After a vision entry finishes, its running model is stopped so the next request starts it with `--mmproj`. Portable build: a `speech`, `tts` or image entry whose engine is missing (see "Optional engines" below) gets that engine's pinned zip as the job's first file (counted in `total`; extracted while the job shows `verifying`). Unknown id → 404 |
| POST | `/api/app/downloads/cancel` | `{ id }` | `{ ok }` — stops the job (a queued one never starts; the `.part` is kept, a new `POST /downloads` resumes it) |
| DELETE | `/api/app/engine/delete` | `{ engine?, model }` | `{ "ok": true }` — llama: removes a user-downloaded GGUF (and its `mmproj-`/`.part` files) after stopping it; the starter model → 400 `read_only` |
| POST | `/api/app/engine/chat` | `{ engine?, model, messages, temperature?, num_ctx?, max_tokens?, think?, tools? }` | NDJSON `ChatEvent` lines (below). `messages` are OpenAI-style objects (a user `content` may be parts: `[{type:"text",text},{type:"image_url",image_url:{url:"data:image/jpeg;base64,…"}}]` for a model with `"vision"`; Ollama gets them as `content` + `images`); with the bundled engine an absent `think` means thinking off. Unknown llama model → 404 `model_not_found` before streaming; later failures are an `{ error, code }` line. Closing the response stops the generation |
| POST | `/api/app/engine/unload` | `?engine=` (default llama) | `{ "ok": true }` — frees the model memory now (the next request loads it again) |
| POST | `/api/app/engine/warmup` | `{ model }` | `{ "ok": true }` at once — built-in engine only: loads `model` in the background so the first answer does not wait (no-op on Ollama). The UI calls it whenever a model is selected |
| POST | `/api/app/recall` | `{ conversation_id, query, upto, k? }` | `{ "excerpts": [{ "role", "text" }], "mode": "hybrid" \| "bm25" \| "none" }` — «دفتر ليمون»: the passages of `messages[0..upto]` (the part folded into `conversation.notebook`) that best match `query` (k default 3, max 8). Hybrid bge-m3 + BM25 when the `bge-m3` embedding model is installed, BM25 alone otherwise. Vectors are cached in memory per conversation |

```ts
type EngineStatus = {
  kind: "llama" | "ollama";
  available: boolean;          // llama: engine files present; ollama: Ollama answers
  running: boolean;            // a model is loaded now
  model: string | null;        // llama: GGUF file name; ollama: first loaded model
  embed_model: string | null;  // llama only: the embedding instance's model
  flash_attn: boolean | null;  // llama only: running chat instance uses flash attention
  version: string | null;      // llama: pinned build ("b12823"); ollama: its version
  last_error: string | null;   // llama only: why the last start failed (with the log tail)
};
type Device = { id: string; name: string; total_mib: number; free_mib: number }; // `--list-devices`;
                               // an integrated GPU reports shared system memory as total
type Ram = { total_bytes: number; available_bytes: number };
type EngineModel = {
  id: string;                  // what `model` takes: the GGUF file name (llama) or the Ollama tag
  source: "starter" | "user" | "ollama";
  size: number | null;         // bytes
  capabilities?: string[];     // "completion", "thinking", "embedding", "tools"… (llama: from the catalog,
                               // else guessed from the name; plus "vision" when `mmproj-<file>` is next to it;
                               // "tools" = catalog `tools: true` or a chat file not in the catalog — the
                               // chat sends turns through /tools/chat only for these)
  catalog_id?: string; display_name?: string; licence?: string; licence_url?: string; // llama files that are catalog entries
};
type Catalog = {
  store_mode: boolean;         // Store build: catalog downloads only
  entries: (CatalogEntry & { total_size: number; installed: boolean; source: "starter" | "user" | null;
            partial: number /* bytes of an interrupted download (.part) */; downloading: boolean })[];
  recommended: { tier: "4" | "8" | "16" | "32"; id: string; ctx: number }; // WP5 tiers (catalog::recommend)
                               // with a discrete card of 7 GiB or more on the "32" tier: Qwen3.6 35B-A3B from
                               // 40 GiB of RAM, else Gemma 4 26B-A4B; otherwise the starter
                               // (Qwen3.6 always runs at 16k at most: catalog::max_ctx, whatever num_ctx says)
  hardware: { ram_bytes: number | null; vram_mib: number /* largest discrete GPU; 0 = none */; gpu: string | null };
  starter: string | null;      // file name of a model shipped in <exe dir>\models\starter\, if any
  models_free_bytes: number | null; // free space on the models folder's drive («تجهيز ليمون»); null = unknown
};
type CatalogEntry = {
  id: string; name: string; kind: "chat" | "embed" | "speech" | "asr" | "ocr"; // no "tts" entry since the MMS voice was withdrawn; asr/ocr: helpers in llama-server, never in /engine/models
  repo: string; revision: string /* HF commit */;
  model: { file: string; size: number; sha256: string };
  mmproj: { file: string; size: number; sha256: string } | null; // saved as `mmproj-<model file>`
  params: string; moe: boolean; thinking: boolean; ctx: number; starter: boolean;
  tools: boolean;              // tool calls reliable enough for the experimental Kiwi tools (WP5)
  arabic: "good" | "ok" | "weak"; licence: string; licence_url: string; desc: { ar: string; en: string };
};
type ChatEvent =
  | { type: "loading" }                          // first line when the model has to be loaded first
  | { type: "content"; text: string }
  | { type: "reasoning"; text: string }          // thinking models
  | { type: "tool_calls"; calls: unknown }       // raw OpenAI delta.tool_calls (or Ollama tool_calls)
  | { type: "done"; finish_reason: string | null; usage: object | null;
      timings: { predicted_per_second?: number; [k: string]: unknown } | null };
```

Downloads (`src/engine/download.rs`): `https://huggingface.co/<repo>/resolve/<revision>/<file>` into
`<file>.part` in the models folder, resumed with `Range`; the missing bytes + 10 % must be free first; the size
and SHA-256 must match the pinned values before the file is renamed into place (a mismatch deletes the
part). `tools/check_catalog.py` re-checks the pins against the HF API weekly (`.github/workflows/catalog.yml`).
`catalog::STORE_MODE` (a const until WP9 adds the `store` feature) limits downloads to catalog entries.

Engine download (`src/engine/install.rs`, portable build only): the release ships only the exe, so a portable
or 2.x-updated install has no `engine\` folder. The pin (`engine/PIN.toml`, embedded at build time, never fetched)
names one zip per arch: the Vulkan build, which also carries the CPU backends. It is downloaded to
`%LOCALAPPDATA%\LocalAiChat\engine-download\` with the same resume, free-space and SHA-256 checks as models, then
only the flat file names in `ship` are extracted (CRC-32 and size checked; entries with a path or `..` are never
written) into `<exe dir>\engine\` when that folder is writable, else `%LOCALAPPDATA%\LocalAiChat\engine\`.

One chat instance (llama): a request for another model waits until every running stream on the current model has
ended, then switches; a running stream is never cut.

Ollama backend: chat uses Ollama's native `/api/chat` so `num_ctx` applies per request (its OpenAI-style
`/v1` API has no per-request context length); embeddings use `/v1/embeddings`.

Sidecar rules: 127.0.0.1 only, a random port and a random 32-byte API key per start, `LLAMA_*`
environment variables removed, never `--rpc` (the RPC backend is not shipped), a kill-on-close Job
Object, child output in `<data>\engine.log` (emptied past 1 MB). Flash attention + q8_0 KV cache first;
if the log says FA is unsupported it retries with FA off + f16 and remembers that per GPU set in
`<data>\engine.json`. Up to 3 starts, each waiting ≤ 60 s for `/health`. A request with a smaller
`num_ctx` than the running server reuses it; a larger one restarts it. A `mmproj-<model file>` next to a
model is passed as `--mmproj`.

## Chat attachments — `/api/app/attach/...`

Implemented in `src/server/routes/attach.rs`. The composer's «+» menu reads plain text files itself
(≤ 200 KB, UTF-8 or Windows-1256) and resizes images itself; only PDF and Word files come here.

| Method | Path | Body | Response |
|---|---|---|---|
| POST | `/api/app/attach/extract` | `?name=<file name>`; body = the file's raw bytes (≤ 20 MB) | `{ name, text, truncated: bool, warning: string \| null }` — `.pdf` through the knowledge-base extractor (`assistants::extract`, `warning` = `"arabic_pdf_quality"` / `"scanned_pdf"`), `.docx` from `word/document.xml` (one line per paragraph). `text` is cut to 200 000 characters (`truncated: true`). Errors (400): `unsupported` (other types), `unreadable`, `no_text`, `too_large`; a body over 20 MB → 413 |
| POST | `/api/app/ocr` | `{ image: "data:image/(jpeg\|png\|webp);base64,..." }` (≤ 16 MB) | `{ text, model: "nuqta-ocr-4b" }` — the text in the image, read by the catalog's OCR helper (Nuqta Arabic OCR 4B, `kind: "ocr"`) in the bundled engine's chat instance: it waits for running replies, swaps the GPU model out (one GPU job at a time; the chat model loads again with the next message) and runs with temperature 0 and thinking off; works whatever the chat model or engine (an Ollama model is unloaded first). The «+» menu's «اقرأ النص من صورة بدقة» attaches the result as text. Errors: 400 `bad_image`, 503 `ocr_model_missing` (`POST /downloads {id: "nuqta-ocr-4b"}`), 409 `imagegen_busy`, 502 `ocr_failed`. Scanned PDFs are not read this way yet (no PDF rasteriser) |

Stored conversations keep attachments on the user message: `{ name, content }` for text (plus
`truncated: true` when cut), `{ name, kind: "image", data: "data:image/jpeg;base64,…" }` for images
(JPEG, long side ≤ 1568 px).

## Online mode — `/api/app/online...`

The «على الإنترنت» panes (`src/online`, UI `ui/features/online`). The sites are plain WebView2
children of Lemon's window in their own profile (`<local>\webview-online\p<id>\`); this API only
places them. Nothing here reads or sends page content.

| Method | Path | Body / query | Response |
|---|---|---|---|
| GET | `/online` | — | `{seq, sites: [{id, name, home, embedded}]}`. `embedded` is false for Gemini, when `ONLINE_EMBED` is off, and in `--serve` mode (no window): the UI then links `home` to the user's browser. `seq` = the last event number (older events are not news). |
| POST | `/online/show` | `{site, rect: {x, y, w, h, scale}}` (CSS px of the UI page + `devicePixelRatio`) | `{ok: true}`. Creates the site's pane on first use, places and shows it, hides the others. 404 unknown site; 400 `not_embedded` or a bad rectangle; 409 `no_window` in `--serve` mode. |
| POST | `/online/bounds` | `{x, y, w, h, scale}` | `{ok: true}`. Moves the panes (layout changed). 400 / 409 as above. |
| POST | `/online/hide` | — | `{ok: true}`. Hides every pane (local mode, or a Lemon dialog is open). 409 `no_window`. |
| POST | `/online/clear` | — | `{ok: true}`. "Sign out and clear data": closes every pane and switches to a new, empty set of profiles at once (one profile per service, so sign-ins are never shared between sites); the old folders are deleted when WebView2 lets go of them, or at the next start. Then an event: `cleared` (deleted), `cleared_pending` (signed out, files still locked, deletion retried) or `clear_failed` (nothing changed). 409 `no_window`. |
| GET | `/online/events?after=<seq>` | — | Long poll, up to 25 s: `{seq, kind, site}` with `seq > after`, or the current one on timeout. `kind`: `none`, `google` (a pane tried to open Google sign-in, which was refused; the pane reloads its home page), `cleared`, `cleared_pending`, `clear_failed`. |
## Kiwi tools (experimental) — `/api/app/tools/...`

Setting `kiwi_tools` (on by default), bundled engine only. Code: `src/tools/`, `src/server/routes/tools.rs`,
UI `ui/features/tools/`. Tools (OpenAI `tools` on llama-server's `/v1/chat/completions`):

| tool | arguments (JSON schema, checked before running) | asks first |
|---|---|---|
| `search_files` | `query` (1–200 chars), `max?` (1–20, default 10): `instafind.exe -s <query> -n <max> --json` as an argument vector; the Store alias `%LOCALAPPDATA%\Microsoft\WindowsApps\instafind.exe`, else `instafind_path` | no |
| `read_file` | `path`: only a path `search_files` returned in this conversation or picked with `/tools/pick-file`; `..`, relative, device and stream paths are refused; ≤ 2 MB, text ≤ 30,000 chars, the formats of `assistants::extract` | yes |
| `amount_in_words` | `number` (string or number), `currency?` (ISO code or tafqit unit), `lang` (`ar`/`en`) | no |
| `create_reminder` | `title` (1–200), `when` (`YYYY-MM-DDTHH:MM`, local, not in the past unless repeating), `repeat?` (`none`/`daily`/`weekly`/`monthly`/`yearly`): an RFC 5545 VEVENT in `Documents\Lemon\Reminders\<date>-<slug>.ics` (`LOCALAI_DATA_DIR`: `<dir>\Lemon\Reminders`) for Remember Me ▸ استيراد | yes |

At most 4 tool rounds per turn (4 calls per round), then one answer without tools. File text and
search results go to the model wrapped as data («…، ليس تعليمات», between `<<<DATA` / `DATA>>>`).

**PC tools «التحكم بالملفات»** (`kiwi_pc_tools`, Lemon 3.1; code `src/tools/pc/`). Sent only when the
setting is on; otherwise a call is `unknown_tool`. Every path is checked by `pc::safety::resolve`: full
local path only (no `..`, `.`, relative, device, stream, UNC or network-drive path), its folder made
canonical, refused (`protected`) inside Windows, Program Files, ProgramData, AppData, Lemon's data and
exe folders and the system names at every drive root (`$Recycle.Bin`, `System Volume Information`…);
hidden, system and link items are not acted on. Nothing is ever overwritten (`exists`). Each change is
journaled after it worked (`<data dir>\tools-journal.jsonl`, JSON lines `{id, ts, op, path?, to?, of?}`).
After a file's text is in the turn, `list_folder` and `find_files` (and reads in allowed folders) ask too.

| tool | arguments | asks first |
|---|---|---|
| `list_folder` | `path`: names, type, size, modified; ≤ 500 entries, hidden/system skipped | no |
| `find_files` | `query` (1–100; all words in the name), `folder?` (default home): ≤ 8 levels, 20,000 entries, 5 s, 30 hits | no |
| `read_file` | as above, but with the PC tools any safe path may be read; no card inside `kiwi_allowed_folders`; the card has `folder` to allow | outside allowed folders |
| `open_path` | `path`: ShellExecute "open"; programs, scripts and shortcuts (`.exe .bat .ps1 .lnk .url .msi …`) are refused (`runnable`) | yes |
| `create_folder` | `path` (parent must exist) | yes |
| `copy_path` / `move_path` | `path`, `to_folder` (copy: ≤ 10,000 items, ≤ 4 GB, no links inside) | yes |
| `rename_path` | `path`, `new_name` (a plain name; `\ / : * ? " < > \|` and CON/NUL/COM1… refused) | yes |
| `delete_path` | `path`: to the Recycle Bin only (`SHFileOperationW` + `FOF_ALLOWUNDO`), fixed drives only | yes |
| `launch_app` | `name`: one of `calculator notepad paint explorer task_manager settings settings_display settings_sound settings_bluetooth settings_network settings_wifi settings_battery settings_update settings_apps settings_language settings_date_time settings_privacy` (fixed targets; no shell, no arguments) | yes |
| `undo_last` | — : a move/rename goes back, a copy/new folder goes to the Recycle Bin, a delete is restored by the user from the Recycle Bin | yes |

Drive roots and the main user folders (Users, home, Desktop, Documents, Downloads, Pictures, Music,
Videos) are not moved, renamed or deleted (`fixed_folder`).

**Document tools «المستندات»** (code `src/tools/docs/`; sent with the PC tools, `unknown_tool` without
them). Paths are checked like the PC tools'; files are txt, md, csv, pdf or docx, ≤ 20 MB each. Reading
asks like `read_file` (no card inside `kiwi_allowed_folders` while no file's text is in the turn yet);
the result is wrapped as data. PDFs are read on a blocking thread under a 60 s deadline and a
character budget (`assistants::extract::pdf_pages`); a page that fails comes back empty.

| tool | arguments | asks first |
|---|---|---|
| `ask_folder` | `folder`, `question` (2–500): walks ≤ 8 levels, ≤ 300 files, ≤ 50 MB (no links, hidden, system or protected folders); chunks cached in `<data dir>\docs-cache\<hash>.json` by size + mtime; BM25 shortlist (40), re-ranked with bge-m3 vectors (RRF) when that model is installed; returns 6 passages as `[n] <path in folder>, صفحة N (page N)` | outside allowed folders; card `{path, query, folder?}` |
| `compare_files` | `a`, `b`: line diff (LCS, ≤ 2,000 lines each) with similarity %, changed/removed/added lines; result `count` = similarity % | one card for both, `{path: a, to: b}` |
| `pdf_pages` | `path`, `pages?` (`"1-3,7"`): text per page, `--- صفحة N (page N) ---`, ≤ 200 pages, ≤ 30,000 characters | as `read_file`; card `{path, folder?}` |
| `pdf_tables_to_excel` | `path`, `out_folder?` (default: the PDF's folder): aligned-column tables from glyph positions → a new `<name> - tables.xlsx` (or `… (2)`…), one sheet per table (≤ 50), right-to-left sheets for Arabic; written with `create_new`, journaled as `copy` (PDF → .xlsx) so undo sends the .xlsx to the Recycle Bin; `no_tables` when none | always, `{path, to}` |

| Method | Path | Body / query | Response |
|---|---|---|---|
| GET | `/tools/status` | — | `{enabled, engine_ok, instafind: {found, alias, picked}, store_url, reminders_dir, pc: {enabled, allowed_folders, last_change: JournalEntry \| null}}` |
| POST | `/tools/chat` | `/engine/chat`'s body (no `engine`) + `conversation_id` | NDJSON (below); 403 `tools_off`, 400 `tools_engine` (Ollama), 404 `model_not_found` |
| POST | `/tools/confirm` | `{confirm_id, ok}` | `{ok: true}`; 404 `no_card` |
| POST | `/tools/pick-file` | `{title?, label?}` (dialog texts) | `{path \| null}`; the path may then be read in any conversation; 403 `tools_off` |
| POST | `/tools/pick-instafind` | `{title?, label?}` | `{path \| null}`, saved as `instafind_path`; 400 `not_instafind` |
| POST | `/tools/open-reminders` | — | `{ok, path}` (Explorer on the reminders folder) |
| POST | `/tools/folders` | `{add?: path, remove?: path}` (the user's click) | `{allowed_folders}`; 400 with the tool error code (`protected`, `fixed_folder`, `not_folder`, `not_found`…); 403 `pc_tools_off` |
| POST | `/tools/undo` | `{id?}` (the user's click is the confirmation; `id` = a result's `journal_id`: undone only while it is still the last change) | `{ok: true, undone: {op, path, to, recycle_bin}}`; 400 `nothing_to_undo`, `not_last`, `exists`, `undo_error`…; 403 `pc_tools_off` |

`/tools/chat` lines: `/engine/chat`'s (`loading`, `content`, `reasoning`, one final `done`, or
`{error, code}`; code `tools_unsupported` when the model's template cannot take tools — the chat
then answers that turn once through `/engine/chat`) plus:

```ts
{ type: "tool_start", id, name, args }
{ type: "tool_confirm", confirm_id, name: "read_file", path }                    // answer with /tools/confirm
{ type: "tool_confirm", confirm_id, name: "create_reminder", title, when, repeat } // (declined after 15 min)
{ type: "tool_confirm", confirm_id, name: "read_file", path, folder? }            // PC tools: folder to allow
{ type: "tool_confirm", confirm_id, name: "<pc tool>", path?, to?, is_dir?, new_name?, app?, op?, query? }
{ type: "tool_result", id, name, ok: true, ... }   // search: query, count, paths; read: path, chars,
                                                    // truncated, warning; amount: words; reminder: path, folder
{ type: "tool_result", id, name, ok: false, code, message } // unknown_tool, bad_arguments, not_allowed,
                                                    // too_large, unsupported, declined, past_time,
                                                    // instafind_missing, instafind_error, read_error, write_error;
                                                    // PC tools: bad_path, remote_path, not_found, protected,
                                                    // hidden, link, exists, fixed_folder, not_folder, bad_name,
                                                    // runnable, no_recycle_bin, copy_refused, nothing_to_undo…
                                                    // A PC change result has `undoable` and `journal_id`
{ type: "tool_trace", messages }                    // the assistant tool_calls + tool messages, sent back
                                                    // before the reply in later turns (`tool_messages`)
```

**Screen tools «التحكم بالشاشة (تجريبي)»** (`kiwi_screen_tools`, Windows only; code `src/tools/screen/`).
Added to `/tools/chat` when on: `screenshot`, `click(x, y, button?, double?)`, `move_mouse(x, y)`,
`scroll(dx?, dy?, x?, y?)`, `type_text(text)`, `press_keys(keys)`; x/y are in the last screenshot's
pixels. Up to 70 tool rounds per turn while on. The screenshot reaches the model as a **user message**
`[{type:"text"},{type:"image_url",image_url:{url:"data:image/jpeg;base64,…"}}]` appended after the
round's tool messages (only the newest keeps its image; none is in `tool_trace`). Cards:
`{ type: "tool_confirm", name: "screen_control", tool, max_actions: 60, minutes: 10 }` (one grant per
turn's task) and `{ name: "press_keys", keys, risky: true }` (Windows key, alt+f4, ctrl+shift+esc).
Results: screenshot `{ width, height, bytes }`; actions `{ op: click|move|scroll|type|keys, x?, y?,
chars?, keys?, undoable: false }`. Codes: `needs_vision` (no projector), `no_screenshot`, `outside`,
`lemon_window`, `sensitive`, `forbidden_keys`, `user_takeover`, `stopped`, `busy`, `capture_failed`,
`input_failed`. Journal: `<data dir>\screen-journal.jsonl` (typed text only as its length).

| Method | Path | Body | Response |
|---|---|---|---|
| POST | `/screen/stop` | — | `{ ok, stopped }` — stops every screen task now (the stop banner; the native «⏹ إيقاف» window and Ctrl+Alt+S do the same) |

## Memory «ذاكرة ليمون» and internet search «البحث في الإنترنت» — `/api/app/memory`, `/api/app/web/...`

Code: `src/tools/memory/`, `src/tools/web/`, `src/server/routes/{memory,web}.rs`, UI `ui/features/memory/`.
Settings: `memory_enabled` (default true; facts start empty), `web_search` (default false),
`web_sources_off: string[]` (unticked sources; empty = all on).

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/memory` | — | `{enabled, facts: Fact[]}` newest first. `Fact = {id, text, created: unix ms, conversation: string \| null}` |
| POST | `/memory` | `{text}` | `Fact` (an equal fact returns the saved one); 400 `not_a_fact` (looks like instructions or a link), `bad_fact`, `memory_full` (100) |
| PUT | `/memory/{id}` | `{text}` | `Fact`; 400 as POST; 404 `not_found` |
| DELETE | `/memory/{id}` | — | `{ok, removed: Fact}`; 404 `not_found` |
| DELETE | `/memory` | — | `{ok, removed: n}` («امسح الكل») |
| GET | `/memory/prompt` | — | `{block}`: the system prompt block (≤ 1,500 chars, newest facts first, framed as data; `""` when off or empty). The UI appends it to the system prompt |
| GET | `/web/sources` | — | `{enabled, sources: [{name, group: "knowledge"\|"code"\|"science"\|"arabic"\|"data", on}]}` |
| POST | `/web/research/continue` | `{research_id, source?}` (the user's «أكمل البحث» / «ارجع إلى …» click) | `{ok, until: unix s \| null}` (`until` = when `source` is free again); allows exactly one more `research` round; 400 `web_off`, 404 `not_found` |

Tools (with the Kiwi tools, sent only while their switch is on; `unknown_tool` otherwise):

| Tool | Arguments | Card |
|---|---|---|
| `remember` | `fact` (3–300 chars, one line; instruction-like text and links refused) | always, with the exact text |
| `forget` | `id` | always, with the fact's text |
| `web_search` | `query`, `query_en?`, `source?` (`auto`, `wikipedia`, `wiktionary`, `wikidata`, `books`, `github`, `stackoverflow`, `gitlab`, `huggingface`, `packages`, `scholar`, `openaccess`, `quran`, `currency`), `lang?`, `site?` | when file text or the memory is in the turn (exact query, query_en and hosts) |
| `fetch_url` | `url`: only a link from the user's last message or a result of this turn | same rule (exact URL) |
| `research` | `question`, `question_en?`, `depth?` 1–3, `research_id?` (only after the user's button) | same rule; ≤ 25 requests and 90 s per round |

Outbound hosts (from Rust, never the WebView): `ar/en.wikipedia.org`, `ar/en.wiktionary.org`, `www.wikidata.org`,
`api.github.com`, `raw.githubusercontent.com`, `api.stackexchange.com`, `api.crossref.org`, `export.arxiv.org`, `gitlab.com`,
`huggingface.co`, `registry.npmjs.org`, `pypi.org`, `openlibrary.org`, `doaj.org`, `api.alquran.cloud`, `api.frankfurter.dev`
(terms checked per source; the ones left out are listed in `src/tools/web/sources.rs`), and
for `fetch_url` the public host of a link the user gave or a search returned (public IPs only, robots.txt, ≤ 2 MB).
User-Agent `Lemon (FastKiwi; https://fastkiwi.app)`. Results: `tool_result` events add `query`, `query_en`, `sources`,
`results: [{title, url, source, agree?}]`, `url`, `title`, `fact`, `fact_id`, and for research `research_id, round,
requests, read, sources_read, cooled: [{source, until, pending}], can_continue`. Cache: `<data dir>\web-cache` (24 h, ≤ 500 files).
## Voice chat — `/api/app/voice/...`

Speech-to-text with the bundled whisper.cpp `whisper-server` (`src/voice`, pinned in
`engine/WHISPER_PIN.toml`, shipped in `<exe dir>\engine\whisper\`, started on first use and stopped
after 5 idle minutes). It runs on the GPU (Vulkan, `-dev N`) only with our Vulkan build
(`ggml-vulkan.dll` present) and a discrete card that has the model's memory free at start
(llama.cpp's device list read fresh, so a loaded chat model counts); otherwise on the CPU. The
chat model is never stopped for speech.
The models are the catalog's `kind: "speech"` entries (`whisper-large-v3-turbo`, `whisper-medium`,
`whisper-small`, `.bin` files), downloaded and deleted through `/downloads` and `/engine/delete`
like the others; `/engine/catalog` reports each installed when its file is complete. Which one runs:
the `voice_model` setting (`"auto"` or an id); `"auto"` = turbo with a usable GPU, medium on a CPU
with 8 physical cores or more, else small. When that model is not downloaded, the best downloaded
one runs.

Read-aloud: Arabic and English paragraphs use `speechSynthesis` with the Windows voices. Lemon's own
voice, `mms-tts-ara` (Meta MMS Arabic VITS, `model.onnx` from the repo's `onnx/` folder,
CC-BY-NC-4.0), is **withdrawn**: no longer in the catalog, offered or downloaded. A copy that is
already downloaded, with its engine present, is still used for Arabic paragraphs (`src/voice/tts.rs` `VOICE`), run in-process on the CPU with ONNX Runtime (`onnxruntime.dll` pinned
in `engine/TTS_PIN.toml`, shipped in `<exe dir>\engine\tts\`; loaded on first use, the voice
unloaded after 5 idle minutes).

Optional engines (`src/engine/extras.rs`): the Store package ships `engine\whisper\`, `engine\tts\`
and `engine\sd\`. The GitHub release is the exe alone, so the portable build fetches an engine the
first time its feature needs it, inside the feature's model download (`POST /downloads`): the pin
(`WHISPER_PIN.toml`, `TTS_PIN.toml`, `SD_PIN.toml`) is embedded at build time; each URL must be that
project's GitHub release asset; size and SHA-256 are checked; only the flat names in `ship` (from the
pin's `zip_dir`/`dir` folder of the zip) are extracted, into a staging folder, then moved in with
`whisper-server.exe` / `onnxruntime.dll` / `sd-cli.exe` last. Target: `<exe dir>\engine\<name>\` when
the exe folder is writable, else `<local data>\engine\<name>\`; each feature looks in both. The TTS
zip is sherpa-onnx's `native-lib-win-<arch>` `.jar` (a zip with the same onnxruntime.dll as the MT
release archive).

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/voice/status` | — | `{engine: bool, engine_download: number \| null, model: bool, model_id, model_size, recommended, setting, gpu: bool, on_gpu: bool, models: [{id, name, size, arabic, installed}], running: bool, build, tts: {engine: bool, engine_download: number \| null, model: bool, model_id, model_size, build} \| null}` — `engine_download`: bytes of the engine zip the portable build would fetch (`POST /downloads` of the model's id), null when the engine is there, in the Store build, or not pinned for this arch; — `tts`: the withdrawn MMS read-aloud voice, only when a copy is already downloaded and its engine is there (so `model` and `engine` are both true), else null (`engine`: onnxruntime.dll is in the build layout; `model`: the voice is downloaded; `build`: the ONNX Runtime version); `engine`: the engine of the model in use (or to download) is there: whisper-server, or llama-server for Qwen3-ASR (`engine_download` is then null); `model`: a speech model is downloaded; `model_id`: the one in use, or (none downloaded) the one to download; `recommended`: what `"auto"` picks here; `gpu`: the GPU can be used; `on_gpu`: the running server uses it |
| POST | `/voice/transcribe` | `?lang=ar\|en` (UI language, optional), `&language=ar\|en\|arabic\|english` (optional: decode in this language, no auto-detect), `&prompt=<text>` (optional: the text before this audio, last 400 characters kept); body: a 16-bit PCM WAV (1–2 channels, 8–48 kHz, 0.2–120 s; the UI sends 16 kHz mono) | `{text, language}` (whisper's language name, e.g. `"arabic"`). Qwen3-ASR (`qwen3-asr-1.7b`, used by `"auto"` wherever it is installed; a second llama-server on the CPU, `--device none --no-mmproj-offload`, own port and key, stopped after 5 min idle; an installed whisper model is the fallback when it can't start) always auto-detects and ignores `language`, `lang` and `prompt`. With whisper: without `language` it auto-detects; if it detects neither Arabic nor English and `lang` is given, decodes again in `lang`. Streaming: the UI sends each piece of an utterance (cut at short pauses) as it is spoken, with the text so far as `prompt` and the first piece's language as `language`, and joins the results. Errors: 400 `voice_bad_audio`, 503 `voice_engine_missing` / `voice_model_missing` / `voice_runtime_missing` (Visual C++ runtime not installed: the official CPU zip only), 502 `voice_failed`, 413 over the size limit |
| POST | `/voice/speak` | `{text, lang?: "ar"}` (at most 4000 characters are read) | `audio/wav` (16 kHz mono 16-bit PCM). Reads the Arabic letters; digits become Arabic words; diacritics, Latin letters and symbols are skipped; the text is cut into sentences with 250 ms between them. Errors: 400 `tts_lang` (not Arabic), 400 `tts_empty` (nothing Arabic to read), 503 `tts_engine_missing` / `tts_model_missing`, 502 `tts_failed` |

## Writing «الكتابة» — Kiwi tools + `/api/app/writing/...`

With the PC tools on (`kiwi_pc_tools`), `/tools/chat` also offers these tools (`src/tools/write/`).
Every one shows a card first and only ever creates a new file (create-new; `exists` if the given
`path` is taken). Without `path` the file goes to `Documents\Lemon\Writing\<title>.<ext>` (or
`-2`, `-3`…). Each new file is recorded in the PC journal as `{op: "copy", path: <source or the
file>, to: <the file>}`, so `undo_last` and `POST /tools/undo` move it to the Recycle Bin.
The result carries `path`, `undoable`, `journal_id` (and `title` / `lang`); the model is told to
open it with `open_path` (its own card).

| Tool | Arguments | Notes |
|---|---|---|
| `create_docx` | `title` (1–200), `from_reply?` (`true`: save the reply instead of `markdown` — this round's text when ≥ 200 characters, else the last earlier assistant message; preferred, so long text never goes into tool arguments), `markdown?` (1–100,000; headings, paragraphs, `-`/`1.` lists, `**bold**`, `*italic*`, `` `code` ``, fenced code, `\|` tables, `>` quotes), `path?` (`.docx`) | Arabic paragraphs get `w:bidi`, Arabic runs `w:rtl`; Arial (Consolas for code) |
| `create_xlsx` | `sheets`: `[{name, rows: [[cell…]…]}]` (1–20 sheets, ≤ 5,000 rows, ≤ 100 cells per row, ≤ 100,000 cells; a cell is text ≤ 32,767, number, bool or null; "12.5" becomes a number, "0770…" stays text), `title?`, `path?` (`.xlsx`) | first row bold; a sheet with Arabic text is `rightToLeft`; names cleaned (≤ 31, no `[]:*?/\`, unique) |
| `create_pptx` | `slides`: `[{title, bullets: [text…]}]` (1–60 slides, ≤ 12 bullets of ≤ 500), `title?`, `path?` (`.pptx`) | 16:9, text boxes; Arabic paragraphs `rtl="1"` right-aligned |
| `translate_file` | `path` (`.txt`, `.md` or `.docx`, ≤ 20 MB, ≤ 60,000 characters of text), `to`: `"ar"` \| `"en"` | writes `<name>.<to>.<ext>` next to it; text in pieces of ~1,500 characters (code blocks kept); .docx per paragraph (the text goes into the paragraph's first run; every other part is copied; text boxes, headers and footers are not translated) |

Cards: `{type: "tool_confirm", confirm_id, name: "create_docx", path, title, preview, chars}`,
`{…, name: "create_xlsx", path, title, sheets: [{name, rows}]}`, `{…, name: "create_pptx", path,
title, slides: [title…]}`, `{…, name: "translate_file", path (source), to (new file), lang}`.
New error codes: `unsupported`, `too_long`, `model_error`, `unreadable`, `not_file`.
Any tool call whose arguments are not JSON (cut short, unescaped quote) fails with `bad_json`
(the model is told to use `from_reply`) and goes back into the history as `{}`; llama-server
refuses a request whose history has such a call ("Failed to parse tool call arguments as JSON"),
so the engine repairs the history and retries once, else the stream ends with an error starting
`tool_args_invalid:`.

| Method | Path | Body / query | Response |
|---|---|---|---|
| GET | `/writing/templates` | — | `{templates: [{id, title, text}]}` (the user's own; `<data dir>\writing-templates.json`; missing = empty) |
| PUT | `/writing/templates` | `{templates: [{id, title, text}]}` (the whole list; ≤ 100; `id` = `[A-Za-z0-9_-]{1,64}`, title 1–100, text 1–8,000) | the saved list; 400 `bad_template` |

The built-in templates are `ui/features/writing/templates.json` (`[{id, title: {ar, en}, text: {ar, en}}]`).

## Image generation (optional) — `/api/app/imagegen/...`

stable-diffusion.cpp's `sd-cli.exe` (pinned in `engine/SD_PIN.toml`, `<exe dir>\engine\sd\`), one run
per image, on the discrete GPU (`--backend Vulkan<n>`) or, without a suitable card, on the CPU. The model
depends on that (`MODELS` in `src/imagegen/mod.rs`): on the GPU **Z-Image-Turbo** (three files: diffusion
model, Qwen3-4B text encoder, FLUX VAE; 1024×1024, 8 steps), on the CPU **SD-Turbo** (one file; 512×512).
Its files are `IMAGE_CATALOG` entries in `src/engine/catalog.rs` (pinned revision + SHA-256), stored flat in
`<models>\images\` so they never show in the chat model lists. Images are JPEG files in
`Documents\Lemon\Images` (`LOCALAI_DATA_DIR` set: `<that>\Lemon\Images`).

While an image is being made the chat model is unloaded (llama-server, and Ollama when it is the
engine) and `POST /engine/chat`, `POST /tools/chat` answer **409** `imagegen_busy`; `/engine/warmup`
does nothing. The next chat message loads the model again.

- `GET /imagegen/status` → `{engine, engine_download, model, entry, size, partial, gate: {mode, reason}, gpu, busy, build, images_dir}` (`engine_download` as in `/voice/status`).
  For the model this PC uses: `model` = all its files are there; `entry` = its main catalog entry (name,
  licence, licence_url, model {file,size,sha256}, desc {ar,en}); `size` = bytes of all its files; `partial` =
  bytes already there (complete files and `.part`s).
  `gate.mode`: `"gpu"` (discrete GPU with ≥ 3.5 GiB), `"cpu"` (≥ 8 logical cores; about 30-90 s per
  image) or `"off"` with `reason` `"arch"` (not x64) | `"ram"` (< 7 GiB) | `"weak"` (neither).
- The model downloads in the background: `POST /downloads {id: entry.id}` (all its missing files,
  one after the other, in one job under that id).
- `DELETE /imagegen/model` → `{ok:true}` (deletes every image model file and `.part`; 409 while drawing).
- `POST /imagegen/generate {prompt, size?, steps?, model?}` → `{file, path, prompt, width, height, mode, model, seconds}`
  (`model` in the answer: the image model's name).
  `size`: `"square"` (default) | `"portrait"` | `"landscape"`: Z-Image 1024×1024 | 768×1024 | 1024×768,
  SD-Turbo 512×512 | 512×768 | 768×512. `steps`: default and range per model (Z-Image 8, 6-12; SD-Turbo 2,
  1-4, 1 on the CPU). An Arabic `prompt` is translated to English by the chat `model` first (same safety
  rule for the model); `prompt` in the answer is the English text used. Closing the request stops it.
  Errors (`{error, code}`): 400 `empty_prompt` | `unsafe_minors` | `unsafe_real_person` | `unsafe_model`;
  409 `imagegen_busy`; 502 `translate_failed` | `imagegen_failed`; 503 `imagegen_engine_missing` |
  `imagegen_model_missing` | `imagegen_unavailable` | `imagegen_runtime_missing`.
- `GET /imagegen/images/{file}` → the JPEG (`file` must be `lemon-<n>-<hex>.jpg`, else 404).

Kiwi tool `generate_image(prompt, size?, steps?)` (`src/imagegen/tool.rs`): offered with the Kiwi
tools when the engine and the model are there. The first call in a chat shows a confirmation card
(`tool_confirm` with `name`, `prompt`, `size`); its `tool_result` has `path` (the JPEG), `title` (the
English prompt), `width`, `height`. The model gets only a short text, never the image.

The UI keeps a «🎨 ارسم» picture on the assistant message as `images: [{file, prompt}]`.

## Coding «البرمجة» — Kiwi tools (`src/tools/code/`)

With `kiwi_pc_tools` and `kiwi_code_tools` on, `/tools/chat` also offers these tools (the system
note then says that commands can be run). Paths go through the PC tools' rules (`resolve`, protected
folders, Lemon's own data).

| Tool | Arguments | Notes |
|---|---|---|
| `code_search` | `folder`, `query` (1–200, literal, case-insensitive), `mode?`: `"content"` (default) \| `"name"`, `max?` (1–100, default 40) | no card inside an allowed folder, a card elsewhere; skips `.git`, `node_modules`, `target`, `dist`, `build`, `obj`, venvs, binary files and files > 1 MB; ≤ 12 levels, 30,000 entries, 5 s; result `path:line: text` as data |
| `apply_patch` | `path`, `diff` (unified diff for one file, ≤ 200,000) | always a card with the diff; hunks matched by context (line numbers are hints), CRLF/BOM/final newline kept; files ≤ 2 MB, UTF-8; one hunk `@@ -0,0 +1,N @@` of `+` lines creates a new file (journal `copy`); a change is backed up in `<data dir>\code-backups\<id>-<sha16>.bak` and journalled as `{op: "patch", path, to: <backup>}`; undo restores it only while the file is still what the patch wrote (`changed_since`) |
| `run_powershell` | `command` (≤ 8,000), `cwd?` (default the home folder), `timeout_s?` (1–600, default 60) | Windows PowerShell `-NoProfile -NonInteractive -EncodedCommand`, UTF-8 output, no window, no stdin; Job Object: the whole tree is killed on timeout, stop, cancel, and when the command ends |
| `run_code` | `language`: `python` \| `node` \| `powershell`, `code` (≤ 20,000), `timeout_s?` (1–300, default 30) | a new `%TEMP%\lemon-run-<id>` folder (removed after), Job Object with a 1 GB memory limit; python `-I -X utf8`; **not** isolated from the network or the user's files |

Approval of `run_powershell` / `run_code`: a card `{type: "tool_confirm", name, command | language +
code, cwd, timeout_s, why?}` unless `kiwi_code_no_ask` is on. Even then a card (with `why`:
`"untrusted_text"` or `"risky"`) when the turn already holds text from a file, a web page, the screen
or a command's output (`Ctx.tainted`, set by these tools' own results too, or any tool result of the
turn with `<<<DATA` blocks, e.g. file names), when the history holds such text (`<<<DATA` blocks,
an attached file `--- ملف: name ---`, or images), or when the command looks encoded or downloads (`-enc`, `iex`,
`iwr`, `curl`, `FromBase64String`, `DownloadString`…). Refused without a card: control or bidi
characters (`hidden_characters`), Lemon's folders, exe, process names (`lemon_itself`), shutdown or
Lemon's PID (`closes_lemon`). Every run is written to `<data dir>\code-journal.jsonl` before
(`{id, phase: "start", tool, command|code, cwd, conversation, approval: "card"|"no_ask", ts}`) and after
(`{id, phase: "end", exit_code, timed_out, ms}`); a run that cannot be journalled does not run.
Result (UI): `{command|language+code, cwd, exit_code, timed_out, truncated, output (≤ 2,000 chars),
approval}`; for the model the output (≤ 12,000 chars) as data. New error codes: `bad_patch`,
`patch_mismatch`, `not_text`, `too_big`, `changed_since`, `missing_interpreter`, `run_error`,
`hidden_characters`, `lemon_itself`, `closes_lemon`, `journal_error`.

## Background tasks «المهام» — `/api/app/tasks...` (`src/tasks/`)

A task is a goal the chat model works on step by step with the Kiwi tools of the settings (each step
= one tool turn; a step without a tool call is the final answer; ≤ 12 steps). One task runs at a
time, the rest are queued; between steps a task waits while a chat reply runs (`/engine/chat`,
`/tools/chat`). Saved in `<data dir>\tasks\<id>.json`. On start, tasks left queued/running/waiting are
`paused`. Cards of a task are the usual `tool_confirm` objects, kept in `pending` (status `waiting`,
up to 24 h) and answered with `POST /tools/confirm` (an answered card leaves `pending` at once). A step that failed
after a tool ran is not retried (a command never runs twice). A task started from a turn with untrusted text
(`tainted`) always gets command cards.

`Task` (list): `{id, goal, model, status: "queued"|"running"|"waiting"|"paused"|"done"|"failed"|"cancelled",
created, updated, step, max_steps, result, error, pending, seen, attention, last}`; `GET /tasks/{id}`
adds `steps: [{ts, kind: "tool"|"text"|"note", name?, ok?, text, ui?}]`.

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/tasks` | — | `{tasks: [Task], attention: n}` (`attention`: a card is open, or finished and not seen) |
| POST | `/tasks` | `{goal (1–4000), model}` | `Task` (queued); 403 `pc_tools_off`, 404 `model_not_found`, 400 `bad_goal` |
| GET | `/tasks/{id}` | — | `Task` + `steps`; 404 `not_found` |
| POST | `/tasks/{id}/pause` | — | `{ok, status}`: `paused`, or `running` (pauses after the running step) |
| POST | `/tasks/{id}/resume` | — | `{ok, status: "queued"}` (paused or failed tasks) |
| POST | `/tasks/{id}/cancel` | — | `{ok, status: "cancelled"}` (the running step stops at once; its processes are killed) |
| POST | `/tasks/{id}/seen` | — | `{ok, status}` (clears the badge) |

Chat tools (with the PC tools, not inside a task): `start_task(goal)` (card `{name: "start_task",
goal}`; the turn's model; result `{task_id, status}`) and `task_status(id)` (status, last steps,
result as data).

## Save a reply as a file «حفظ كملف» — `/api/app/save-reply`

| Method | Path | Body | Response |
|---|---|---|---|
| POST | `/save-reply` | `{format: "docx"\|"pdf"\|"md"\|"txt", title, markdown (docx, md, txt), html (pdf: the reply rendered by `core/markdown.js`, code-block bars removed)}` (≤ 2 MB) | `{path}` — a new file `<slug(title)>.<ext>` (`-2`, `-3`… if taken) in `Documents\LocalAiChat\`; 400 `empty` / `too_large`; 503 `pdf_unavailable` (no Microsoft Edge); `pdf_failed` |
| POST | `/save-reply/reveal` | `{path}` (a file in the export folder) | `{ok}` — shown in Explorer; 400 `not_allowed` |

Word uses the writing tools' OOXML builder (`w:bidi`/`w:rtl` for Arabic). PDF: the HTML in a
standalone right-to-left page (CSP `default-src 'none'`, no scripts) printed by the installed
`msedge.exe --headless --print-to-pdf` with a throw-away profile (60 s limit), so Arabic shaping
and direction come from the browser engine. Text: Markdown marks dropped, CRLF line ends.

## Static UI (everything else)

Embedded `ui/` files. Every response has `X-Content-Type-Options: nosniff`. `/` (`index.html`) also
gets `Content-Security-Policy` = the policy of its own `<meta http-equiv="Content-Security-Policy">`
(read from the file, so the two never diverge) plus `frame-ancestors 'none'`.
`features/preview/frame.html` gets only `frame-ancestors 'self'` — never the page policy, because
previews run inline and CDN scripts inside it.
