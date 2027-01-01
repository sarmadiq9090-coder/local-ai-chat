# 🍋 Lemon — Local AI Chat

[العربية](README.md) · **English**

**Lemon** is a Windows desktop app for chatting with AI models that run
**entirely on your own PC**. It brings its own engine
([llama.cpp](https://github.com/ggml-org/llama.cpp)), so it needs no Ollama,
account or subscription, and it works offline once the engine and a model are
downloaded. The interface is Arabic-first (right-to-left) with a full English
translation. No telemetry, accounts or ads.

Under the hood it is a Rust program: an [axum](https://github.com/tokio-rs/axum)
server on `127.0.0.1` serves an embedded HTML/JS UI to a native
[tao](https://github.com/tauri-apps/tao) + [wry](https://github.com/tauri-apps/wry)
(WebView2) window and runs `llama-server` in the background on the same loopback address.

Current version: **3.3.0**. What changed in each release: [CHANGELOG.md](CHANGELOG.md).

[![CI](https://github.com/sarmadiq9090-coder/local-ai-chat/actions/workflows/ci.yml/badge.svg)](https://github.com/sarmadiq9090-coder/local-ai-chat/actions/workflows/ci.yml)

## Features

### Chat and models
- Streaming answers with stop, copy, regenerate and edit-and-resend, and
  "Deep thinking" for models that support it.
- **Built-in engine:** llama.cpp (Vulkan) on the GPU or the CPU, listening on
  `127.0.0.1` only and closed with Lemon. Ollama remains an option.
- **A curated model catalog tested on Arabic.** Every file is pinned by SHA-256,
  and downloads run in the background and resume after a break.
  - **Gemma 4 E2B** is the default model.
  - Also: Gemma 4 E4B, Gemma 4 26B-A4B, Qwen3.5 (0.8B to 9B) and Qwen3.6 35B-A3B.
  - Lemon suggests what fits your PC: Gemma 4 26B-A4B with 32 GB RAM and an 8 GB
    GPU, Qwen3.6 35B-A3B with an 8 GB GPU and about 48 GB RAM.
- **"Set up Lemon":** one page that lists every capability and what suits this PC,
  with sizes, free disk space and "Download everything".
- **Lemon's notebook:** long chats are summarised quietly and recalled, so they never
  hit a "context full" error.
- **Images:** attach a picture for a model that reads images, or use "Read the text
  from an image accurately" (Nuqta, for scanned Arabic pages).
- **Lemon explains itself:** questions about its features and settings get answers
  with the real button and tab names.

### Assistants and your knowledge
- **Custom assistants with a knowledge base (RAG):** give an assistant your files
  (PDF, text, code) and notes; it answers from them and shows its sources.
  - Hybrid search: meaning (BGE-M3 embeddings) plus exact words (BM25), with
    Arabic normalisation (hamza forms, diacritics, digits).
  - **Deep understanding:** the chat model reads each document once and writes a
    structured digest, for better answers to broad questions and comparisons.
  - Instruction templates, a "what did it read?" view and a test panel.
  - Scanned PDFs (images without text) can't be read: upload a copy with text.
- **Windows Helper:** a built-in assistant with about 120 short Arabic articles on
  common Windows 10/11 problems, with an "Open this setting" button.

### Kiwi tools (with your approval)
Every tool that changes something asks first on a card, and each group can be
turned off in Settings.
- Search your files (through InstaFind), and read and summarise a file you pick.
- Manage files: create, copy, move and rename. Deletion goes to the Recycle Bin
  only, and changes can be undone.
- Write Word and PDF documents. Ask about a whole folder, compare two files, and
  turn PDF tables into Excel.
- Amounts in words (tafqit), and `.ics` reminders for Remember Me.
- Long-term memory, and tasks that run in the background.
- Off until you turn them on:
  - **Coding:** run code and PowerShell commands, with a card for each run.
  - **Web search:** only through free official APIs, such as Wikipedia, GitHub,
    Stack Overflow, open-access papers and the Quran.
  - **Screen control** (experimental).

### Voice, drawing and writing
- **Dictation:** speak instead of typing and review the text before sending.
  It uses Qwen3-ASR on the CPU, with Whisper as the fallback.
- **Read aloud** uses the Windows voices installed on your PC. For Arabic, add an
  Arabic voice once in Windows Settings (Time & language → Speech); Lemon shows the steps.
- **Draw mode:** pictures from a prompt, with Z-Image-Turbo on GPUs and SD-Turbo on the CPU.
- **Writing tool:** proofreading, Arabic ↔ English translation, formal, simpler
  or shorter rewrites, and ready templates.
- **Live preview** of HTML/JS/SVG (small games, pages), with captured errors and an
  "ask for a fix" button. Syntax highlighting works offline.

### Also
- **Online mode:** ChatGPT, Claude, DeepSeek and Copilot in tabs inside Lemon, with
  your own account. Each site has separate data that you can clear. Gemini opens in
  your browser.
- Save a reply as Word, PDF or Markdown. Search and rename conversations.
- 7 colour themes, Arabic or English, and Western (123) or Arabic-Indic (١٢٣) digits.
- **Auto-update** from GitHub Releases with one click, verified with SHA-256
  (can be turned off in Settings).
- The local server only accepts requests from the app itself (a Host/Origin check
  against other websites and DNS rebinding).

## Screenshots

These are from an earlier version; the 3.x interface has more buttons.

| English | العربية |
|---|---|
| ![English UI](docs/screenshots/home-en.png) | ![Arabic UI](docs/screenshots/home-ar.png) |

![Live preview: a tiny canvas game running next to its code](docs/screenshots/preview-en.png)

## Requirements

- **Windows 10 or 11** (64-bit).
- **Microsoft Edge WebView2 Runtime.** It is preinstalled on Windows 11 and on
  up-to-date Windows 10. If it is missing, Lemon shows the link to the free
  [Evergreen runtime](https://developer.microsoft.com/microsoft-edge/webview2/).
- **Recommended:** a GPU with Vulkan support and 8 GB of VRAM. Small models also
  run on the CPU alone, more slowly. "Set up Lemon" tells you what fits your PC.
- An internet connection once, to download the engine (about 40 MB) and a model.

## Install

1. Download the installer `Lemon-Setup-x64.exe` from the
   [latest release](https://github.com/sarmadiq9090-coder/local-ai-chat/releases/latest)
   and run it.
   - It installs for your account only (no admin prompt) into
     `%LOCALAPPDATA%\Programs\Lemon`, and adds Lemon to the Start menu.
   - Uninstall it from Settings → Apps. Uninstalling keeps your chats and settings
     (`%APPDATA%\LocalAiChat`) and downloaded models (`%LOCALAPPDATA%\LocalAiChat`).
2. Prefer a portable copy? Download `local-ai-chat.exe` instead. You can check it
   against `local-ai-chat.exe.sha256`, then run it from any folder:
   ```powershell
   (Get-FileHash .\local-ai-chat.exe -Algorithm SHA256).Hash
   ```
3. On first run you pick the language, then the welcome dialog opens: download the
   Lemon engine (about 40 MB) there, then the model "Set up Lemon" suggests for your PC.

> Windows SmartScreen may warn about an app that isn't signed with a certificate.
> Choose "More info → Run anyway", or build it yourself from source.

## Build from source

Prerequisites:

- [Rust](https://rustup.rs/) stable with the **MSVC** toolchain
  (`x86_64-pc-windows-msvc`, the rustup default on Windows).
- **Visual Studio Build Tools** with the "Desktop development with C++"
  workload (MSVC linker + Windows SDK).

```powershell
git clone https://github.com/sarmadiq9090-coder/local-ai-chat.git
cd local-ai-chat
cargo build --release
# -> target\release\local-ai-chat.exe
```

The UI in `ui/` is embedded into the exe at build time. The engine and the models
are not part of the build: the app downloads them when needed, each pinned by
size and SHA-256 (`engine/*.toml`, `src/engine/catalog.rs`).

### Development mode

Run only the server, without the native window, and open the UI in any browser
(with its dev tools):

```powershell
cargo build
target\debug\local-ai-chat.exe --serve 8790
# then open http://127.0.0.1:8790/
```

In debug builds the UI files are read from disk, so after editing files in
`ui/` a browser refresh is enough.

```powershell
cargo test             # unit tests
cargo fmt              # formatting
cargo clippy           # lints
```

## Where your data lives

| What | Location |
|---|---|
| Conversations | `%APPDATA%\LocalAiChat\conversations\` (one JSON file each) |
| Settings | `%APPDATA%\LocalAiChat\settings.json` |
| Assistants + knowledge | `%APPDATA%\LocalAiChat\assistants\` |
| Downloaded models | `%LOCALAPPDATA%\LocalAiChat\models\` |
| WebView2 profile / cache | `%LOCALAPPDATA%\LocalAiChat\webview\` |
| Exports | `Documents\LocalAiChat\` |
| Crash log (why the app last closed unexpectedly; attach it to bug reports) | `%APPDATA%\LocalAiChat\crash.txt` |

To reset the app, close it and delete the `LocalAiChat` folders above (this also
removes the downloaded models).

**Portable / separate data:** set the environment variable `LOCALAI_DATA_DIR` to a
folder and the app keeps everything there instead (settings, conversations,
assistants, models, WebView2 profile, and exports in `<folder>\exports`).

## Privacy

- Chats with the built-in engine run locally. Your prompts, files and
  conversations stay on your computer.
- The app's server and its engine listen on `127.0.0.1` only, so they are not
  reachable from your network.
- **No telemetry, analytics, accounts or ads.**
- Lemon only goes online for things you ask for:
  - downloading the engine and the optional voice and drawing engines (from their
    projects' GitHub releases) and models (from Hugging Face), each checked against a pinned SHA-256;
  - the update check against this repository's GitHub Releases, on start and every
    6 hours (can be turned off in Settings);
  - web search, when you turn it on;
  - the sites you open in online mode.

## Project structure

See [CLAUDE.md](CLAUDE.md) for the architecture, the feature-folder layout
(`src/server/routes/<feature>.rs`, `ui/features/<feature>/`) and conventions,
[docs/API.md](docs/API.md) for the backend ⇄ UI API contract, and
[ROADMAP.md](ROADMAP.md) (Arabic, with an English summary) for the plan.

## Contributing

Contributions, bug reports and translations are welcome. Please read
[CONTRIBUTING.md](CONTRIBUTING.md) first. Security issues: see
[SECURITY.md](SECURITY.md).

## License

Free to use on your own devices; proprietary software, see [LICENSE](LICENSE). © 2026 FastKiwi (Sarmad). Versions up to 2.2.0 (released before 2026-11-09) remain available under the MIT licence they were published with.

The Lemon name and icon are trademarks of FastKiwi (Sarmad): see [TRADEMARKS.md](TRADEMARKS.md).

Third-party components and their licenses are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). AI models are not part of this
project: each model has its own licence, which Lemon shows before you download
it and which you accept when you do.
