//! The curated model catalog for the bundled engine (Lemon 3.0, WP2).
//!
//! Every entry is pinned: Hugging Face repo, commit (revision), file name,
//! byte size and the SHA-256 from the repo's LFS metadata. A download is
//! accepted only when its size and SHA-256 match ([`super::download`]).
//! `tools/check_catalog.py` re-reads the HF metadata weekly (read-only) and
//! fails when an entry no longer matches.
//!
//! Model ids at run time are the bare `.gguf` file names, so an installed
//! file is matched to its entry by name ([`by_file`]).
//!
//! The starter flag, the Arabic ratings, the `tools` flags and the tiers come
//! from the Arabic evaluation (WP5, `tests/eval/`, results in
//! `tests/eval/results/2026-11-28/SUMMARY.md`).

use serde::Serialize;

/// Store build: models come from this catalog only (no free-form names or
/// URLs, also not for Ollama pulls). On in the `store` feature build (WP9).
pub const STORE_MODE: bool = cfg!(feature = "store");

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CatalogFile {
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    /// Embedding model for assistants (RAG).
    Embed,
    /// Speech-to-text model for voice chat (whisper.cpp `.bin`, run by `crate::voice`).
    Speech,
    /// Speech-to-text model run by a second, CPU-only llama-server (`crate::voice`);
    /// its `mmproj` is the audio encoder. Preferred over [`Kind::Speech`] when installed.
    Asr,
    /// Text-from-image helper (`POST /ocr`), loaded into the chat instance on demand.
    Ocr,
    /// Text-to-speech voice for read-aloud (VITS `.onnx`, run by `crate::voice::tts`).
    Tts,
    /// Image model (stable-diffusion.cpp, run by `crate::imagegen`); only in
    /// [`IMAGE_CATALOG`], downloaded to `models\images\` so chat lists never see it.
    Image,
}

#[derive(Clone, Copy, Debug, Serialize)]
/// UI text; Arabic text wraps "8 GB" in LTR isolates (U+2066…U+2069) so it
/// keeps its order inside the Arabic sentence.
pub struct Text {
    pub ar: &'static str,
    pub en: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CatalogEntry {
    /// Stable catalog id (`POST /downloads {id}`).
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub repo: &'static str,
    /// HF commit the file is pinned to.
    pub revision: &'static str,
    pub model: CatalogFile,
    /// Vision projector (`--mmproj`), downloaded as `mmproj-<model file>`.
    /// Set where the chat can send images (the «+» menu's Image item).
    pub mmproj: Option<CatalogFile>,
    pub params: &'static str,
    pub moe: bool,
    /// Supports a thinking switch (`chat_template_kwargs.enable_thinking`).
    pub thinking: bool,
    /// Recommended context length for this model's tier.
    pub ctx: u32,
    /// Shipped in the Store package (`<exe dir>\models\starter\`); picked by WP5.
    pub starter: bool,
    /// Tool calls reliable enough for the experimental Kiwi tools (WP8): at least
    /// 90 % right tool with right arguments in WP5, and no claimed actions without a call.
    pub tools: bool,
    /// Our Arabic rating for the UI ("good" | "ok" | "weak"), from WP5's mean score
    /// (good >= 2.6, ok >= 2.2, weak below; 0-3 scale).
    pub arabic: &'static str,
    pub licence: &'static str,
    pub licence_url: &'static str,
    pub desc: Text,
}

impl CatalogEntry {
    /// `https://huggingface.co/<repo>/resolve/<revision>/<file>`.
    /// Text-to-speech voices live in the repo's [`TTS_DIR`] folder.
    pub fn url(&self, file: &str) -> String {
        let dir = if self.kind == Kind::Tts { TTS_DIR } else { "" };
        format!(
            "https://huggingface.co/{}/resolve/{}/{dir}{}",
            self.repo, self.revision, file
        )
    }

    /// Local name of the vision projector next to the model.
    pub fn mmproj_name(&self) -> String {
        mmproj_name(self.model.file)
    }

    /// Bytes to download (model + projector).
    pub fn total_size(&self) -> u64 {
        self.model.size + self.mmproj.map_or(0, |m| m.size)
    }
}

/// Folder of the [`Kind::Tts`] files in their HF repo (Transformers.js layout).
pub const TTS_DIR: &str = "onnx/";

/// `mmproj-<model file>`: the projector for `model_file` (skipped by model listings).
pub fn mmproj_name(model_file: &str) -> String {
    format!("mmproj-{model_file}")
}

const APACHE: &str = "Apache-2.0";
const QWEN_LICENCE: &str = "https://huggingface.co/Qwen/Qwen3.5-4B/blob/main/LICENSE";
const QWEN36_LICENCE: &str = "https://huggingface.co/Qwen/Qwen3.6-35B-A3B/blob/main/LICENSE";
const GEMMA_LICENCE: &str = "https://ai.google.dev/gemma/docs/gemma_4_license";
const MIT_BGE: &str = "https://huggingface.co/BAAI/bge-m3/blob/main/LICENSE";
const MIT_WHISPER: &str = "https://github.com/openai/whisper/blob/main/LICENSE";
const CC_BY_NC: &str = "https://creativecommons.org/licenses/by-nc/4.0/";

/// Pinned entries, checked against the HF API on 2026-11-28 (Qwen3.6, Qwen3-ASR and Nuqta on 2026-11-29).
pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "qwen3.5-0.8b",
        name: "Qwen3.5 0.8B",
        kind: Kind::Chat,
        repo: "unsloth/Qwen3.5-0.8B-GGUF",
        revision: "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0",
        model: CatalogFile {
            file: "Qwen3.5-0.8B-Q4_K_M.gguf",
            size: 532_517_120,
            sha256: "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
        },
        mmproj: None,
        params: "0.8B",
        moe: false,
        thinking: true,
        ctx: 8192,
        starter: false,
        tools: false,
        arabic: "weak",
        licence: APACHE,
        licence_url: QWEN_LICENCE,
        desc: Text {
            ar: "أصغر نموذج وأسرعه، للأجهزة الضعيفة جدًا والأسئلة القصيرة؛ عربيته محدودة.",
            en: "The smallest and fastest model, for very weak computers and short questions; limited Arabic.",
        },
    },
    CatalogEntry {
        id: "qwen3.5-2b",
        name: "Qwen3.5 2B",
        kind: Kind::Chat,
        repo: "unsloth/Qwen3.5-2B-GGUF",
        revision: "f6d5376be1edb4d416d56da11e5397a961aca8ae",
        model: CatalogFile {
            file: "Qwen3.5-2B-Q4_K_M.gguf",
            size: 1_280_835_840,
            sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
        },
        mmproj: None,
        params: "2B",
        moe: false,
        thinking: true,
        ctx: 8192,
        starter: false,
        tools: false,
        arabic: "weak",
        licence: APACHE,
        licence_url: QWEN_LICENCE,
        desc: Text {
            ar: "صغير جدًا وسريع، للأجهزة الضعيفة جدًا؛ عربيته محدودة وقد يخلط لغات أخرى في الرد.",
            en: "Very small and fast, for very weak computers; limited Arabic and may mix in other languages.",
        },
    },
    CatalogEntry {
        id: "qwen3.5-4b",
        name: "Qwen3.5 4B",
        kind: Kind::Chat,
        repo: "unsloth/Qwen3.5-4B-GGUF",
        revision: "e87f176479d0855a907a41277aca2f8ee7a09523",
        model: CatalogFile {
            file: "Qwen3.5-4B-Q4_K_M.gguf",
            size: 2_740_937_888,
            sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
        },
        mmproj: None,
        params: "4B",
        moe: false,
        thinking: true,
        ctx: 8192,
        starter: false,
        tools: true,
        arabic: "ok",
        licence: APACHE,
        licence_url: QWEN_LICENCE,
        desc: Text {
            ar: "نموذج متوسط يدعم وضع التفكير ويجيد الإجابة من المستندات؛ أبطأ على المعالج من Gemma 4 E2B.",
            en: "A mid-size model with thinking mode, good at answering from documents; slower on the CPU than Gemma 4 E2B.",
        },
    },
    CatalogEntry {
        id: "qwen3.5-9b",
        name: "Qwen3.5 9B",
        kind: Kind::Chat,
        repo: "unsloth/Qwen3.5-9B-GGUF",
        revision: "3885219b6810b007914f3a7950a8d1b469d598a5",
        model: CatalogFile {
            file: "Qwen3.5-9B-Q4_K_M.gguf",
            size: 5_680_522_464,
            sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
        },
        mmproj: None,
        params: "9B",
        moe: false,
        thinking: true,
        ctx: 16384,
        starter: false,
        tools: false,
        arabic: "good",
        licence: APACHE,
        licence_url: QWEN_LICENCE,
        desc: Text {
            ar: "نموذج أكبر بوضع تفكير ودقة جيدة، يناسب كرت شاشة \u{2066}8 GB\u{2069}؛ بطيء على المعالج وحده.",
            en: "A larger model with thinking mode and good accuracy, for an 8 GB graphics card; slow on the CPU alone.",
        },
    },
    CatalogEntry {
        id: "gemma-4-e2b",
        name: "Gemma 4 E2B",
        kind: Kind::Chat,
        repo: "unsloth/gemma-4-E2B-it-GGUF",
        revision: "0314792d7f1f7e229411f620751375812bb9faf2",
        model: CatalogFile {
            file: "gemma-4-E2B-it-Q4_K_M.gguf",
            size: 3_106_738_272,
            sha256: "740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8",
        },
        mmproj: None,
        params: "2B (E2B)",
        moe: false,
        thinking: false,
        ctx: 8192,
        starter: true,
        tools: true,
        arabic: "good",
        licence: APACHE,
        licence_url: GEMMA_LICENCE,
        // Only the Store package ships it (`<exe dir>\models\starter\`); the portable build downloads it.
        desc: if STORE_MODE {
            Text {
                ar: "النموذج المرفق مع Lemon: عربيته جيدة وسريع على أي جهاز، ويعمل بلا إنترنت من أول تشغيل.",
                en: "The model that comes with Lemon: good Arabic and fast on any computer; works offline from the first start.",
            }
        } else {
            Text {
                ar: "نموذج صغير وخفيف: عربيته جيدة وسريع على أي جهاز. بداية مناسبة لمعظم الأجهزة.",
                en: "A small, light model: good Arabic and fast on any computer. A good first pick for most PCs.",
            }
        },
    },
    CatalogEntry {
        id: "gemma-4-e4b",
        name: "Gemma 4 E4B",
        kind: Kind::Chat,
        repo: "unsloth/gemma-4-E4B-it-GGUF",
        revision: "bfc15c382204943c3a8fff0c750b94ae2364d7a3",
        model: CatalogFile {
            file: "gemma-4-E4B-it-Q4_K_M.gguf",
            size: 4_977_171_584,
            sha256: "85a896a047553e842f25297ee5b031d64ff30147d9c4af17b1e4b394cd1fab87",
        },
        mmproj: None,
        params: "4B (E4B)",
        moe: false,
        thinking: false,
        ctx: 16384,
        starter: false,
        tools: false,
        arabic: "good",
        licence: APACHE,
        licence_url: GEMMA_LICENCE,
        desc: Text {
            ar: "أكبر من النموذج المرفق ومعرفته أوسع قليلًا، والأفضل مع كرت شاشة؛ بطيء على المعالج وحده.",
            en: "Larger than the bundled model with slightly wider knowledge, best with a graphics card; slow on the CPU alone.",
        },
    },
    CatalogEntry {
        id: "gemma-4-26b-a4b",
        name: "Gemma 4 26B-A4B",
        kind: Kind::Chat,
        repo: "unsloth/gemma-4-26B-A4B-it-GGUF",
        revision: "c099eb48e663fd284577b04978a94ffccb261841",
        model: CatalogFile {
            file: "gemma-4-26B-A4B-it-UD-Q4_K_M.gguf",
            size: 16_947_541_728,
            sha256: "f2c28b3dc4776931ac6f879e11f203dec637ea0f14267a86ec8f6165f63f293f",
        },
        // Vision projector (images in chat); checked against the HF API on 2026-11-28.
        mmproj: Some(CatalogFile {
            file: "mmproj-F16.gguf",
            size: 1_193_058_784,
            sha256: "418a6d8723067cd712235facbbc5cba6c8fbbd413fc1292d2aace5a027d5a42f",
        }),
        params: "26B",
        moe: true,
        thinking: false,
        ctx: 32768,
        starter: false,
        tools: true,
        arabic: "good",
        licence: APACHE,
        licence_url: GEMMA_LICENCE,
        desc: Text {
            ar: "جودة نموذج كبير بسرعة نموذج صغير (MoE)، لجهاز بذاكرة \u{2066}32 GB\u{2069} أو أكثر؛ ممتاز في العربية، والأفضل في الترجمة إلى العربية.",
            en: "Big-model quality at small-model speed (MoE), for a computer with 32 GB or more; excellent Arabic, and the best at translating into Arabic.",
        },
    },
    // The main model for strong PCs (`recommend`): the blind comparison of 2026-11-29 (brain
    // projects/lemon/eval/2026-11-29/REPORT.md; RTX 2070 8 GB, 64 GB RAM): Arabic quality ties
    // Gemma 4 26B (91 vs 93 Claude judge, 90 vs 90 GPT judge), 22.1 vs 15.4 tok/s generation,
    // 976 vs 188 tok/s prompt reading, code 15/15, tool JSON 10/10; peak RAM 24.2 GB and
    // VRAM 6.6 GB at 16k. Honours `enable_thinking=false`. Gemma stays the better EN→AR translator.
    CatalogEntry {
        id: "qwen3.6-35b-a3b",
        name: "Qwen3.6 35B-A3B",
        kind: Kind::Chat,
        repo: "unsloth/Qwen3.6-35B-A3B-GGUF",
        revision: "a483e9e6cbd595906af30beda3187c2663a1118c",
        model: CatalogFile {
            file: "Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf",
            size: 22_360_456_160,
            sha256: "707a55a8a4397ecde44de0c499d3e68c1ad1d240d1da65826b4949d1043f4450",
        },
        mmproj: Some(CatalogFile {
            file: "mmproj-F16.gguf",
            size: 899_283_680,
            sha256: "8971ee4f331ff0a4c609374f32984b3d4e6dc086c0aa35f1d637fad1829e887f",
        }),
        params: "35B",
        moe: true,
        thinking: true,
        ctx: 16384,
        starter: false,
        tools: true,
        arabic: "good",
        licence: APACHE,
        licence_url: QWEN36_LICENCE,
        desc: Text {
            ar: "الأقوى والأسرع للأجهزة القوية (ذاكرة \u{2066}48 GB\u{2069} أو أكثر وكرت شاشة \u{2066}8 GB\u{2069}): عربية ممتازة، وبرمجة قوية، ويقرأ الصور.",
            en: "The strongest and fastest for powerful PCs (48 GB of RAM or more and an 8 GB graphics card): excellent Arabic, strong coding, and it reads images.",
        },
    },
    CatalogEntry {
        id: "bge-m3",
        name: "BGE-M3",
        kind: Kind::Embed,
        repo: "gpustack/bge-m3-GGUF",
        revision: "2d48f1737679ad900d5c26c5aad5410e9c70fdca",
        model: CatalogFile {
            file: "bge-m3-Q8_0.gguf",
            size: 634_553_760,
            sha256: "950f4a8e5e19477a6d3c26d2f162233c20002c601f75e4b002e3239997821167",
        },
        mmproj: None,
        params: "568M",
        moe: false,
        thinking: false,
        ctx: 8192,
        starter: false,
        tools: false,
        arabic: "good",
        licence: "MIT",
        licence_url: MIT_BGE,
        desc: Text {
            ar: "نموذج فهرسة للمساعدين (البحث في مستنداتك)، ممتاز في العربية. لا يصلح للمحادثة.",
            en: "An indexing model for assistants (searching your documents), excellent in Arabic. Not for chat.",
        },
    },
    // Speech to text in llama-server (`crate::voice`, a second instance on the CPU:
    // `--device none --no-mmproj-offload`, so it sits beside a GPU chat model). The
    // 2026-11-29 comparison (synthetic Arabic voice, 5 clips): 33.3 % WER on the CPU vs
    // whisper medium 48.7 %, turbo 51.3 %, small 56.4 %; 1.9 s per clip on an i9-10900; English tie.
    // Apache-2.0 (model card of Qwen/Qwen3-ASR-1.7B; the repos ship no LICENSE file).
    CatalogEntry {
        id: "qwen3-asr-1.7b",
        name: "Qwen3-ASR 1.7B",
        kind: Kind::Asr,
        repo: "ggml-org/Qwen3-ASR-1.7B-GGUF",
        revision: "3b2c29585c2180452ccb14d3b6b58127f352400d",
        model: CatalogFile {
            file: "Qwen3-ASR-1.7B-Q8_0.gguf",
            size: 2_165_035_232,
            sha256: "cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d",
        },
        // The audio encoder (`--mmproj`).
        mmproj: Some(CatalogFile {
            file: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
            size: 355_709_376,
            sha256: "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883",
        }),
        params: "1.7B",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "good",
        licence: APACHE,
        licence_url: "https://huggingface.co/Qwen/Qwen3-ASR-1.7B",
        desc: Text {
            ar: "أدق نموذج لتحويل الكلام العربي إلى نص (أخطاؤه أقل بنحو الثلث من Whisper). يعمل على المعالج بجانب نموذج المحادثة، بلا إنترنت. لا يصلح للمحادثة.",
            en: "The most accurate Arabic speech-to-text model (about a third fewer errors than Whisper). Runs on the CPU next to the chat model, offline. Not for chat.",
        },
    },
    CatalogEntry {
        id: "whisper-large-v3-turbo",
        name: "Whisper large-v3 turbo",
        kind: Kind::Speech,
        repo: "ggerganov/whisper.cpp",
        revision: "5359861c739e955e79d9a303bcbc70fb988958b1",
        model: CatalogFile {
            file: "ggml-large-v3-turbo-q5_0.bin",
            size: 574_041_195,
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        },
        mmproj: None,
        params: "809M",
        moe: false,
        thinking: false,
        // Not a chat context: whisper decodes 30 s windows.
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "ok",
        licence: "MIT",
        licence_url: MIT_WHISPER,
        desc: Text {
            ar: "نموذج تحويل الكلام إلى نص للمحادثة الصوتية (يعمل على المعالج، بلا إنترنت). لا يصلح للمحادثة.",
            en: "A speech-to-text model for voice chat (runs on the CPU, offline). Not for chat.",
        },
    },
    // Smaller speech tiers for PCs without a usable GPU (`crate::voice::auto_tier`).
    // Measured on an i9-10900 CPU, 8 threads, 14.6 s of English: turbo 16 s,
    // medium 7.8 s, small 1.9 s.
    CatalogEntry {
        id: "whisper-medium",
        name: "Whisper medium",
        kind: Kind::Speech,
        repo: "ggerganov/whisper.cpp",
        revision: "5359861c739e955e79d9a303bcbc70fb988958b1",
        model: CatalogFile {
            file: "ggml-medium-q5_0.bin",
            size: 539_212_467,
            sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
        },
        mmproj: None,
        params: "769M",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "ok",
        licence: "MIT",
        licence_url: MIT_WHISPER,
        desc: Text {
            ar: "تحويل الكلام إلى نص، أسرع بمرتين من «turbo» على المعالج؛ دقة العربية أقل قليلًا. لا يصلح للمحادثة.",
            en: "Speech to text, twice as fast as turbo on the CPU; Arabic accuracy is a little lower. Not for chat.",
        },
    },
    CatalogEntry {
        id: "whisper-small",
        name: "Whisper small",
        kind: Kind::Speech,
        repo: "ggerganov/whisper.cpp",
        revision: "5359861c739e955e79d9a303bcbc70fb988958b1",
        model: CatalogFile {
            file: "ggml-small-q8_0.bin",
            size: 264_464_607,
            sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
        },
        mmproj: None,
        params: "244M",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "weak",
        licence: "MIT",
        licence_url: MIT_WHISPER,
        desc: Text {
            ar: "تحويل الكلام إلى نص للأجهزة الضعيفة: سريع جدًا، لكن دقة العربية أقل بوضوح. لا يصلح للمحادثة.",
            en: "Speech to text for slower PCs: very fast, but Arabic accuracy is clearly lower. Not for chat.",
        },
    },
    // Reading text in hard images and scans (`POST /ocr`, run in the chat instance, so it
    // swaps the GPU model out and back: about 29 s load + 12 s reload). The 2026-11-29
    // comparison: hard scans 2.5 % CER vs Qwen3.6 vision 4.1 % (39 % fewer errors), 1.6 s
    // per image; standard images tie. Fine-tuned from Qwen3.5-4B, Apache-2.0 (repo LICENSE).
    CatalogEntry {
        id: "nuqta-ocr-4b",
        name: "Nuqta Arabic OCR 4B",
        kind: Kind::Ocr,
        repo: "SalahALHaismawi/Nuqta-Arabic-OCR-4B-GGUF",
        revision: "f4fdd78f8bfce76caac5f9e9b6f12d5b0bede140",
        model: CatalogFile {
            file: "nuqta-ocr-4b-Q4_K_M.gguf",
            size: 2_899_676_000,
            sha256: "f404e54dbedd6984058b512c5401fa3288b3debf14f4213cd1bc2ce31e961e5e",
        },
        mmproj: Some(CatalogFile {
            file: "nuqta-ocr-4b-mmproj-f16.gguf",
            size: 672_423_072,
            sha256: "69499fb23498321a16c6467084e55cf9a294d69b49809c8b962df5db4ab11026",
        }),
        params: "4B",
        moe: false,
        thinking: false,
        ctx: 8192,
        starter: false,
        tools: false,
        arabic: "good",
        licence: APACHE,
        licence_url: "https://huggingface.co/SalahALHaismawi/Nuqta-Arabic-OCR-4B-GGUF/blob/main/LICENSE",
        desc: Text {
            ar: "يقرأ النص العربي من الصور والصفحات الممسوحة بدقة عالية (أخطاؤه أقل من نموذج المحادثة في الصور الصعبة). يُستعمل عند الطلب فقط، ولا يصلح للمحادثة.",
            en: "Reads Arabic text from images and scanned pages very accurately (fewer errors than the chat model on hard images). Used only on request; not for chat.",
        },
    },
    // Read-aloud voice (`crate::voice::tts`): Meta's MMS Arabic VITS voice (reads plain,
    // undiacritized Arabic letters; 16 kHz), the ONNX export from Xenova (Transformers.js).
    // CC-BY-NC-4.0: allowed because Lemon is free (owner decision D-087).
    CatalogEntry {
        id: "mms-tts-ara",
        name: "Arabic voice (MMS)",
        kind: Kind::Tts,
        repo: "Xenova/mms-tts-ara",
        revision: "e9dd80f91dcc6fb96b590806bb15421ec6d381c4",
        model: CatalogFile {
            file: "model.onnx",
            size: 114_259_574,
            sha256: "2013fb0953a5689568b2abc1c2596ec1711c938d5ddbeabc73e2a41fc8efa08e",
        },
        mmproj: None,
        params: "36M",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "ok",
        licence: "CC-BY-NC-4.0",
        licence_url: CC_BY_NC,
        desc: Text {
            ar: "صوت عربي لقراءة الردود بصوت عالٍ (يعمل على المعالج، بلا إنترنت). لا يصلح للمحادثة.",
            en: "An Arabic voice that reads replies aloud (runs on the CPU, offline). Not for chat.",
        },
    },
];

/// Image models (`crate::imagegen`), kept out of [`CATALOG`] so the chat model
/// lists and downloads never show them. Checked against the HF API on 2026-11-29.
pub const IMAGE_CATALOG: &[CatalogEntry] = &[
    // Z-Image-Turbo (Tongyi-MAI, Apache-2.0): the GPU model, three files that sd-cli loads
    // together (src/imagegen MODELS). Measured 2026-11-29 on an RTX 2070 8 GB: 1024×1024,
    // 8 steps, about 24 s per image, peak VRAM 6.6 GB (31 s when held to 4 GB).
    CatalogEntry {
        id: "z-image-turbo",
        name: "Z-Image-Turbo",
        kind: Kind::Image,
        repo: "leejet/Z-Image-Turbo-GGUF",
        revision: "c61c0e422dc8b541b7548cf33a4ef8302b0f8085",
        model: CatalogFile {
            file: "z_image_turbo-Q4_K.gguf",
            size: 3_864_250_304,
            sha256: "14b375ab4f226bc5378f68f37e899ef3c2242b8541e61e2bc1aff40976086fbd",
        },
        mmproj: None,
        params: "6B",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        // Fed the English translation (Arabic descriptions are translated first).
        arabic: "weak",
        licence: "Apache-2.0",
        licence_url: "https://www.apache.org/licenses/LICENSE-2.0",
        desc: Text {
            ar: "نموذج رسم عالي الجودة (\u{2066}1024×1024\u{2069}): وجوه وأيدٍ سليمة، صورة في نحو نصف دقيقة مع كرت شاشة. يفهم الوصف بالإنجليزية، ويُترجَم الوصف العربي تلقائيًا.",
            en: "A high-quality image model (1024×1024): clean faces and hands, an image in about half a minute with a graphics card. It reads English; Arabic descriptions are translated first.",
        },
    },
    CatalogEntry {
        id: "z-image-text-encoder",
        name: "Qwen3-4B-Instruct-2507",
        kind: Kind::Image,
        repo: "unsloth/Qwen3-4B-Instruct-2507-GGUF",
        revision: "a06e946bb6b655725eafa393f4a9745d460374c9",
        model: CatalogFile {
            file: "Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
            size: 2_497_281_120,
            sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
        },
        mmproj: None,
        params: "4B",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "weak",
        licence: "Apache-2.0",
        licence_url: "https://www.apache.org/licenses/LICENSE-2.0",
        desc: Text {
            ar: "قارئ الوصف لنموذج Z-Image-Turbo.",
            en: "The description reader of Z-Image-Turbo.",
        },
    },
    CatalogEntry {
        id: "z-image-vae",
        name: "FLUX.1 VAE",
        kind: Kind::Image,
        repo: "Comfy-Org/z_image_turbo",
        revision: "6fc90a3b1b653e935a0d175e260736de25b84df5",
        model: CatalogFile {
            file: "split_files/vae/ae.safetensors",
            size: 335_304_388,
            sha256: "afc8e28272cd15db3919bacdb6918ce9c1ed22e96cb12c4d5ed0fba823529e38",
        },
        mmproj: None,
        params: "84M",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        arabic: "weak",
        licence: "Apache-2.0",
        licence_url: "https://www.apache.org/licenses/LICENSE-2.0",
        desc: Text {
            ar: "مفكّك الصورة لنموذج Z-Image-Turbo.",
            en: "The image decoder of Z-Image-Turbo.",
        },
    },
    // SD-Turbo: the small model for drawing on the CPU (no suitable graphics card).
    CatalogEntry {
        id: "sd-turbo",
        name: "SD-Turbo",
        kind: Kind::Image,
        repo: "Green-Sky/SD-Turbo-GGUF",
        revision: "19a31586d02d64a73b4419bc193b3ecfaf38e1f0",
        model: CatalogFile {
            file: "sd_turbo-f16-q8_0.gguf",
            size: 2_023_745_376,
            sha256: "d50be7655f0a554cf8041c145d88b210bd5f3c545423119dee62ae08cae51580",
        },
        mmproj: None,
        params: "865M",
        moe: false,
        thinking: false,
        ctx: 0,
        starter: false,
        tools: false,
        // Its text encoder reads English only: Arabic descriptions are translated first.
        arabic: "weak",
        licence: "Stability AI Community License",
        licence_url: "https://huggingface.co/stabilityai/sd-turbo/blob/main/LICENSE.md",
        desc: Text {
            ar: "نموذج رسم صغير وسريع (\u{2066}512×512\u{2069}): صورة في ثوانٍ مع كرت شاشة. يفهم الوصف بالإنجليزية، ويُترجَم الوصف العربي تلقائيًا.",
            en: "A small, fast image model (512×512): an image in seconds with a graphics card. It reads English; Arabic descriptions are translated first.",
        },
    },
];

pub fn by_id(id: &str) -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|e| e.id == id)
}

/// The entry an installed file belongs to (model ids are file names).
pub fn by_file(file: &str) -> Option<&'static CatalogEntry> {
    CATALOG
        .iter()
        .find(|e| e.model.file.eq_ignore_ascii_case(file))
}

/// Models whose context is capped at their catalog `ctx`, whatever the setting.
/// Qwen3.6 35B-A3B on an RTX 2070 8 GB (2026-11-29, Lemon's flags, `-ngl auto`): a 7.4k-token
/// prompt runs at 16k, but at 32k (what «تلقائي» picks with 28 GiB+ and a card) the prompt
/// fails with `ErrorOutOfDeviceMemory` after 2k tokens.
const CTX_CAPPED: &[&str] = &["qwen3.6-35b-a3b"];

/// The largest context `file` may run with, if it is limited ([`CTX_CAPPED`]).
pub fn max_ctx(file: &str) -> Option<u32> {
    by_file(file)
        .filter(|e| CTX_CAPPED.contains(&e.id))
        .map(|e| e.ctx)
}

/// The starter model (picked by WP5; WP9 bundles it).
pub fn starter() -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|e| e.starter)
}

// ---------- tiers ----------

/// Integrated GPUs (shared memory, reported by `--list-devices` as a large
/// total) and software adapters: never count them as VRAM.
pub fn is_integrated(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let intel_igpu = n.contains("intel")
        && (n.contains("uhd") || n.contains(" hd graphics") || n.contains("iris"))
        // Meteor/Lunar Lake: "Intel(R) Arc(TM) Graphics" without a model number.
        || n.contains("intel") && n.trim_end().ends_with("arc(tm) graphics");
    let amd_igpu = n.contains("radeon(tm) graphics")
        || n.trim_end() == "amd radeon graphics"
        || (n.contains("radeon")
            && n.split_whitespace().any(|w| {
                w.len() == 4 && w.ends_with('m') && w[..3].chars().all(|c| c.is_ascii_digit())
            }));
    let software = [
        "microsoft basic",
        "llvmpipe",
        "swiftshader",
        "virtual",
        "parsec",
        "remote",
    ]
    .iter()
    .any(|s| n.contains(s));
    intel_igpu || amd_igpu || software || n.contains("qualcomm") || n.contains("adreno")
}

/// Memory of the largest discrete GPU in MiB (0 when there is none).
pub fn discrete_vram_mib(devices: &[super::devices::Device]) -> u64 {
    devices
        .iter()
        .filter(|d| !is_integrated(&d.name))
        .map(|d| d.total_mib)
        .max()
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Recommendation {
    /// "4" | "8" | "16" | "32": the RAM tier in GB.
    pub tier: &'static str,
    pub id: &'static str,
    pub ctx: u32,
}

/// Tier defaults measured by WP5 (`tests/eval/results/2026-11-28/SUMMARY.md`,
/// RTX 2070 8 GB, i9-10900; CPU runs with 4 threads):
/// - Gemma 4 E2B, the bundled starter, on every tier: the best mean score of
///   the models that run well on the CPU (2.8 of 3, no Chinese/English drift,
///   about 15 tok/s on 4 threads). Qwen3.5 4B/9B and Gemma 4 E4B scored no
///   higher and run 2-3x slower on the CPU (4-8 tok/s).
/// - The big MoE models need 28 GiB of RAM or more AND a discrete card of
///   [`BIG_MOE_VRAM_MIB`] or more (`-ngl auto` fits them, the experts stay on the CPU;
///   both used 6.6 GB of an 8 GB card). On the CPU alone Gemma 26B makes 6 tok/s and
///   needs over 2 min for a 2k-token prompt, so not without a card.
///   - Qwen3.6 35B-A3B from [`QWEN36_RAM_GIB`] (the 2026-11-29 comparison: the same Arabic
///     quality as Gemma 26B, 44 % faster generation, 5x faster prompt reading, 15/15 code).
///     Its peak RAM is 24.2 GB, 5 GB more than Gemma's 19.2 GB; keeping the spare Gemma
///     has on a 32 GB PC (about 10 GiB) needs about 33 GiB, so 32 GB PCs keep Gemma.
///   - Gemma 4 26B-A4B at 32k below that (a 32 GB PC): the best WP5 score (2.9, tool
///     calls 100 %) at about 18 tok/s.
pub fn recommend(ram_bytes: u64, vram_mib: u64) -> Recommendation {
    const GIB: u64 = 1024 * 1024 * 1024;
    let tier = match ram_bytes {
        r if r < 7 * GIB => "4",
        r if r < 14 * GIB => "8",
        r if r < 28 * GIB => "16",
        _ => "32",
    };
    let id = if tier != "32" || vram_mib < BIG_MOE_VRAM_MIB {
        STARTER_ID
    } else if ram_bytes >= QWEN36_RAM_GIB * GIB {
        QWEN36_ID
    } else {
        GEMMA26_ID
    };
    let ctx = by_id(id).map_or(8192, |e| e.ctx);
    Recommendation { tier, id, ctx }
}

/// Smallest discrete card (MiB) for the big MoE models (8 GB cards report 8176-8220).
const BIG_MOE_VRAM_MIB: u64 = 7 * 1024;
/// RAM (GiB) from which Qwen3.6 35B-A3B is the pick (a 48 GB PC reports about 47.8).
const QWEN36_RAM_GIB: u64 = 40;
const QWEN36_ID: &str = "qwen3.6-35b-a3b";
const GEMMA26_ID: &str = "gemma-4-26b-a4b";

/// Catalog id of the bundled starter model.
const STARTER_ID: &str = "gemma-4-e2b";

#[cfg(test)]
mod tests {
    use super::super::devices::Device;
    use super::*;

    #[test]
    fn entries_are_pinned_and_unique() {
        let mut ids = std::collections::HashSet::new();
        let mut files = std::collections::HashSet::new();
        for e in CATALOG {
            assert!(ids.insert(e.id), "duplicate id {}", e.id);
            assert!(files.insert(e.model.file.to_ascii_lowercase()));
            assert_eq!(e.revision.len(), 40, "{}: revision is a commit", e.id);
            for f in std::iter::once(&e.model).chain(e.mmproj.as_ref()) {
                assert_eq!(f.sha256.len(), 64, "{}", f.file);
                assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()));
                assert!(f.size > 0);
                let ext = match e.kind {
                    Kind::Speech => ".bin",
                    Kind::Tts => ".onnx",
                    _ => ".gguf",
                };
                assert!(f.file.ends_with(ext) && !f.file.contains(['/', '\\']));
            }
            assert!(e.licence_url.starts_with("https://"));
            assert!(!e.desc.ar.is_empty() && !e.desc.en.is_empty());
        }
        assert_eq!(CATALOG.iter().filter(|e| e.starter).count(), 1);
        assert_eq!(starter().unwrap().kind, Kind::Chat);
        let e = by_id("qwen3.5-4b").unwrap();
        assert_eq!(
            e.url(e.model.file),
            "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf"
        );
        assert_eq!(by_file("qwen3.5-4b-q4_k_m.GGUF").unwrap().id, "qwen3.5-4b");
        assert_eq!(e.mmproj_name(), "mmproj-Qwen3.5-4B-Q4_K_M.gguf");
        // Speech tiers, best first (voice chat falls back in this order).
        let speech: Vec<_> = CATALOG
            .iter()
            .filter(|e| e.kind == Kind::Speech)
            .map(|e| e.id)
            .collect();
        assert_eq!(
            speech,
            ["whisper-large-v3-turbo", "whisper-medium", "whisper-small"]
        );
        assert_eq!(
            by_file("ggml-large-v3-turbo-q5_0.bin").unwrap().kind,
            Kind::Speech
        );
        // The helpers run in llama-server: their projector is required.
        for id in ["qwen3-asr-1.7b", "nuqta-ocr-4b"] {
            let e = by_id(id).unwrap();
            assert!(matches!(e.kind, Kind::Asr | Kind::Ocr) && e.mmproj.is_some());
        }
        assert_eq!(
            by_id("qwen3-asr-1.7b").unwrap().mmproj_name(),
            "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf"
        );
        // The read-aloud voice, from its repo's onnx/ folder.
        let tts = by_id("mms-tts-ara").unwrap();
        assert_eq!(tts.kind, Kind::Tts);
        assert_eq!(
            tts.url(tts.model.file),
            "https://huggingface.co/Xenova/mms-tts-ara/resolve/e9dd80f91dcc6fb96b590806bb15421ec6d381c4/onnx/model.onnx"
        );
    }

    #[test]
    fn every_recommendation_is_in_the_catalog() {
        const GIB: u64 = 1024 * 1024 * 1024;
        for ram in [4, 8, 16, 32, 64] {
            for vram in [0, 4096, 8192, 24576] {
                let r = recommend(ram * GIB, vram);
                assert_eq!(by_id(r.id).unwrap().kind, Kind::Chat);
            }
        }
        // Windows reports a little less than the installed RAM.
        assert_eq!(recommend(15_900_000_000, 0).tier, "16");
        assert_eq!(recommend(8 * GIB - 300_000_000, 0).tier, "8");
        assert_eq!(recommend(4 * GIB, 0).tier, "4");
        // The starter everywhere, except 32 GB with a real graphics card.
        for (ram, vram) in [
            (4, 0),
            (8, 0),
            (8, 8220),
            (16, 0),
            (16, 8220),
            (64, 0),
            (64, 6144),
        ] {
            assert_eq!(
                recommend(ram * GIB, vram).id,
                STARTER_ID,
                "{ram} GB, {vram} MiB"
            );
        }
        // A 32 GB PC with an 8 GB card: Gemma 26B at 32k.
        assert_eq!(recommend(32 * GIB - 400_000_000, 8220).id, GEMMA26_ID);
        assert_eq!(recommend(32 * GIB - 400_000_000, 8176).ctx, 32768);
        assert_eq!(recommend(40 * GIB - 1, 8220).id, GEMMA26_ID);
        // 48 GB or more with an 8 GB card: Qwen3.6 at 16k.
        assert_eq!(recommend(48 * GIB - 400_000_000, 8176).id, QWEN36_ID);
        assert_eq!(recommend(64 * GIB, 8220).tier, "32");
        assert_eq!(recommend(64 * GIB, 8220).ctx, 16384);
        assert_eq!(recommend(64 * GIB, 24576).id, QWEN36_ID);
        let q = by_id(QWEN36_ID).unwrap();
        assert_eq!(max_ctx(q.model.file), Some(16384));
        assert_eq!(max_ctx("gemma-4-26B-A4B-it-UD-Q4_K_M.gguf"), None);
        assert_eq!(max_ctx("unknown.gguf"), None);
        assert!(q.tools && q.thinking && q.moe && q.mmproj.is_some());
        assert_eq!(q.mmproj_name(), "mmproj-Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf");
        assert_eq!(recommend(16 * GIB, 0).ctx, 8192);
        assert_eq!(starter().unwrap().id, STARTER_ID);
    }

    #[test]
    fn integrated_gpus_are_not_vram() {
        let dev = |name: &str, mib| Device {
            id: "Vulkan0".into(),
            name: name.into(),
            total_mib: mib,
            free_mib: mib,
        };
        // This PC: the iGPU reports half the RAM as its total.
        let d = [
            dev("Intel(R) UHD Graphics 630", 32667),
            dev("NVIDIA GeForce RTX 2070", 8220),
        ];
        assert_eq!(discrete_vram_mib(&d), 8220);
        assert_eq!(discrete_vram_mib(&d[..1]), 0);
        assert_eq!(discrete_vram_mib(&[]), 0);
        for igpu in [
            "Intel(R) Iris(R) Xe Graphics",
            "Intel(R) HD Graphics 620",
            "Intel(R) Arc(TM) Graphics",
            "AMD Radeon(TM) Graphics",
            "AMD Radeon 780M Graphics",
            "Microsoft Basic Render Driver",
            "llvmpipe (LLVM 15.0.7, 256 bits)",
            "Qualcomm(R) Adreno(TM) X1-85 GPU",
        ] {
            assert!(is_integrated(igpu), "{igpu}");
        }
        for card in [
            "NVIDIA GeForce RTX 2070",
            "Intel(R) Arc(TM) A770 Graphics",
            "AMD Radeon RX 7800 XT",
            "AMD Radeon RX 6600M",
        ] {
            assert!(!is_integrated(card), "{card}");
        }
    }
}
