//! «مساعد ويندوز»: the built-in, read-only Arabic Windows knowledge pack.
//!
//! The articles live in `knowledge/windows-ar/*.md` (front-matter Markdown,
//! original text; see `knowledge/windows-ar/ATTRIBUTION.txt`) and are embedded
//! into the executable, so the pack is updated with the app. Nothing is
//! indexed at build time: the user enables the assistant, and
//! [`AssistantStore::ensure_windows_pack`] writes the articles as documents of
//! the assistant [`ASSISTANT_ID`] and embeds them with the user's own
//! embedding model (vectors are tied to the embedder, so they are never
//! shipped). When the app update changes the pack, [`pack_hash`] differs from
//! the one stored in the assistant and the next `ensure` re-seeds it.
//!
//! The assistant is read-only: [`is_builtin`] assistants refuse edits to their
//! texts and documents ([`ReadOnly`]); the user can still pick its model and
//! remove it (which just disables it).
//!
//! "Open this setting" buttons: an article may name a `settings_uri`. Only
//! `ms-settings:<page>` links are ever accepted, see [`is_ms_settings_uri`];
//! `src/window.rs` applies the same check before anything leaves the app.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use rust_embed::Embed;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Assistant, AssistantStore, Backend, DocKind, DocMeta, Progress, now_ms, write_atomic};

/// Id of the built-in assistant (a valid assistant id, so it is also its directory name).
pub const ASSISTANT_ID: &str = "kiwi-windows";
/// Value of the `builtin` field of the assistant (names the pack).
pub const BUILTIN: &str = "windows-ar";
/// Bump when the way articles are turned into documents changes.
const FORMAT_VERSION: u32 = 1;

#[derive(Embed)]
#[folder = "knowledge/windows-ar/"]
struct Pack;

/// A read-only built-in assistant was asked to change. Answer 403.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnly(pub &'static str);

impl std::fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "this built-in assistant is read-only ({})", self.0)
    }
}

impl std::error::Error for ReadOnly {}

/// One article of the pack.
#[derive(Debug, Clone, PartialEq)]
pub struct Article {
    pub id: String,
    pub title: String,
    pub topic: String,
    pub applies_to: Vec<String>,
    pub settings_uri: Option<String>,
    pub aliases: Vec<String>,
    pub last_checked: String,
    /// Not yet checked by hand on Windows: a reviewer must verify it.
    pub unverified: bool,
    /// Pages the facts were checked against (required once verified).
    pub checked_against: Vec<String>,
    /// Markdown after the front matter (starts with the `# title` line).
    pub body: String,
}

/// `true` for exactly `ms-settings:<page>` with a lower-case page name
/// (`a-z`, `0-9`, `-`, at most 64 characters): no other scheme, no query,
/// path, fragment, comma, space or upper-case spelling.
pub fn is_ms_settings_uri(uri: &str) -> bool {
    let Some(page) = uri.strip_prefix("ms-settings:") else {
        return false;
    };
    !page.is_empty()
        && page.len() <= 64
        && !page.starts_with('-')
        && !page.ends_with('-')
        && page
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Parse one `---` front matter + body file. Values are plain `key: value`
/// lines; lists are `[a, b, c]`.
pub fn parse_article(raw: &str) -> anyhow::Result<Article> {
    let raw = raw.replace("\r\n", "\n");
    let rest = raw
        .strip_prefix("---\n")
        .context("missing front matter (---)")?;
    let (fm, body) = rest
        .split_once("\n---\n")
        .context("front matter is not closed (---)")?;
    let mut map: BTreeMap<&str, &str> = BTreeMap::new();
    for line in fm.lines().filter(|l| !l.trim().is_empty()) {
        let (k, v) = line
            .split_once(':')
            .with_context(|| format!("bad front matter line: {line}"))?;
        map.insert(k.trim(), v.trim());
    }
    let get = |k: &str| map.get(k).copied().filter(|v| !v.is_empty());
    let list = |k: &str| -> Vec<String> {
        get(k)
            .map(|v| {
                v.trim_start_matches('[')
                    .trim_end_matches(']')
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let id = get("id").context("missing id")?.to_string();
    if !AssistantStore::valid_id(&id) {
        bail!("invalid article id {id:?}");
    }
    let settings_uri = get("settings_uri").map(str::to_string);
    if let Some(u) = &settings_uri
        && !is_ms_settings_uri(u)
    {
        bail!("{id}: settings_uri {u:?} is not an ms-settings: link");
    }
    Ok(Article {
        title: get("title").context("missing title")?.to_string(),
        topic: get("topic").unwrap_or("general").to_string(),
        applies_to: list("applies_to"),
        settings_uri,
        aliases: list("aliases"),
        last_checked: get("last_checked")
            .context("missing last_checked")?
            .to_string(),
        unverified: get("unverified") == Some("true"),
        checked_against: list("checked_against"),
        body: body.trim().to_string(),
        id,
    })
}

/// Raw (line-ending normalised) text of every embedded article, by file name.
fn raw_files() -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Pack::iter()
        .filter(|n| n.ends_with(".md"))
        .filter_map(|name| {
            let f = Pack::get(&name)?;
            let text = String::from_utf8_lossy(&f.data).replace("\r\n", "\n");
            Some((name.to_string(), text))
        })
        .collect();
    files.sort();
    files
}

/// All articles of the embedded pack, sorted by id. A file that does not
/// parse is skipped (a test makes sure none does).
pub fn articles() -> Vec<Article> {
    let mut v: Vec<Article> = raw_files()
        .iter()
        .filter_map(|(name, raw)| match parse_article(raw) {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("windows pack: skipping {name}: {e:#}");
                None
            }
        })
        .collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

/// Fingerprint of the pack and of how it is turned into documents.
pub fn pack_hash() -> String {
    let mut h = Sha256::new();
    h.update(FORMAT_VERSION.to_le_bytes());
    for (name, raw) in raw_files() {
        h.update(name.as_bytes());
        h.update([0]);
        h.update(raw.as_bytes());
        h.update([0]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The text indexed for an article: the title as the only heading (so every
/// chunk of a long article repeats it), the body's `##` sub-headings turned
/// into bold lines (so the chunker does not cut the article into
/// heading-less pieces), then the alternative names people use for the problem.
pub fn index_text(a: &Article) -> String {
    let mut out = String::new();
    for line in a.body.lines() {
        let line = line.trim_end();
        if let Some(h) = line.strip_prefix("## ") {
            out.push_str(&format!("**{}**\n", h.trim()));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !a.aliases.is_empty() {
        out.push_str(&format!("\nيُعرف أيضاً: {}\n", a.aliases.join("، ")));
    }
    out
}

/// Is this a built-in (read-only) assistant?
pub fn is_builtin(a: &Assistant) -> bool {
    a.extra.get("builtin").and_then(Value::as_str).is_some()
}

/// What the UI needs to offer the assistant: `{id, installed, up_to_date,
/// articles, pack_hash}`.
pub fn status_json(installed: Option<&Assistant>) -> Value {
    let hash = pack_hash();
    let up_to_date = installed
        .and_then(|a| a.extra.get("pack_hash"))
        .and_then(Value::as_str)
        == Some(hash.as_str());
    json!({
        "id": ASSISTANT_ID,
        "installed": installed.is_some(),
        "up_to_date": installed.is_some() && up_to_date,
        "articles": articles().len(),
        "pack_hash": hash,
    })
}

const INSTRUCTIONS: &str = "أنت «مساعد ويندوز». تجيب بالعربية الفصحى المبسّطة وبخطوات قصيرة مرقّمة عن مشاكل Windows 10 و11 الشائعة، اعتماداً على المقالات المرفقة فقط. اذكر اسم المقالة التي أخذت منها. إن كانت الخطوة خطرة (أوامر أو سجل النظام) فكرّر التحذير الوارد في المقالة. لا تطلب كلمات مرور أو رموز تحقق أو مفاتيح استرداد من المستخدم أبداً.";

impl AssistantStore {
    /// Create or refresh the built-in Windows assistant: write every article
    /// as a document and (re)build the index with the assistant's embedding
    /// model. Does nothing when the stored pack hash is current and the index
    /// is intact. The user's choice of chat model is kept.
    pub async fn ensure_windows_pack(
        &self,
        be: &Backend,
        mut progress: impl FnMut(Progress) + Send,
    ) -> anyhow::Result<Assistant> {
        let lock = self.lock_for(ASSISTANT_ID);
        let _guard = lock.lock().await;
        let hash = pack_hash();
        let existing = self.get(ASSISTANT_ID)?;
        if let Some(a) = &existing
            && a.extra.get("pack_hash").and_then(Value::as_str) == Some(hash.as_str())
        {
            let idx = self.load_index(ASSISTANT_ID).await?;
            if !idx.chunks.is_empty() && !super::is_stale(a, &idx) {
                return Ok(a.clone());
            }
        }
        let pack = articles();
        if pack.is_empty() {
            bail!("the Windows knowledge pack is empty");
        }
        let now = now_ms();
        let mut a = existing.unwrap_or_else(|| Assistant {
            id: ASSISTANT_ID.to_string(),
            created_at: now,
            ..Default::default()
        });
        a.name = "مساعد ويندوز".into();
        a.icon = "🪟".into();
        a.description = "أجوبة عن مشاكل Windows 10 و11 الشائعة (Wi-Fi، الصوت، الطابعة، التحديثات…). مقالات مكتوبة لهذا التطبيق، للقراءة فقط.".into();
        a.instructions = INSTRUCTIONS.into();
        a.strict = true;
        a.deep = false;
        a.extra.insert("builtin".into(), json!(BUILTIN));
        // Stored only once the index is built, so a failed seed (engine down,
        // model missing) is reported as not up to date and tried again.
        a.extra.remove("pack_hash");

        // Replace the documents wholesale (an older pack may have other ids).
        let docs_dir = self.dir_of(ASSISTANT_ID).join("docs");
        let _ = std::fs::remove_dir_all(&docs_dir);
        std::fs::create_dir_all(&docs_dir)?;
        a.docs.clear();
        for art in &pack {
            let text = index_text(art);
            write_atomic(&self.doc_file(ASSISTANT_ID, &art.id), text.as_bytes())?;
            let mut doc = DocMeta {
                id: art.id.clone(),
                name: art.title.clone(),
                kind: DocKind::File,
                size: text.len() as u64,
                added_at: now,
                chars: Some(text.chars().count()),
                ..Default::default()
            };
            doc.extra.insert("topic".into(), json!(art.topic));
            doc.extra
                .insert("last_checked".into(), json!(art.last_checked));
            doc.extra.insert("unverified".into(), json!(art.unverified));
            if let Some(u) = &art.settings_uri {
                doc.extra.insert("settings_uri".into(), json!(u));
            }
            a.docs.push(doc);
        }
        a.updated_at = now;
        self.write(&a)?;
        self.reindex_locked(be, &mut a, &mut progress).await?;
        a.extra.insert("pack_hash".into(), json!(hash));
        self.write(&a)?;
        Ok(a)
    }
}

/// Used by the unit tests: the document text of every article, by id.
#[cfg(test)]
pub(super) fn chunks_of(a: &Article) -> Vec<String> {
    super::chunk::chunk(&index_text(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistants::bm25::{Bm25, query_terms};

    const DOCUMENTED: &str = include_str!("../../tests/fixtures/ms-settings-documented.txt");

    #[test]
    fn every_article_parses_and_is_well_formed() {
        let files = raw_files();
        let arts = articles();
        assert_eq!(files.len(), arts.len(), "an article failed to parse");
        assert!((80..=130).contains(&arts.len()), "{} articles", arts.len());
        let documented: Vec<&str> = DOCUMENTED.lines().map(str::trim).collect();
        let mut ids = std::collections::HashSet::new();
        for (a, (name, _)) in arts.iter().zip({
            let mut f = files.clone();
            f.sort_by_key(|(n, _)| n.clone());
            f
        }) {
            let _ = name;
            assert!(ids.insert(a.id.clone()), "duplicate id {}", a.id);
            assert!(!a.title.is_empty() && !a.applies_to.is_empty(), "{}", a.id);
            assert!(
                a.body.starts_with("# "),
                "{} must start with the title",
                a.id
            );
            assert!(a.body.contains("## الخطوات"), "{} has no steps", a.id);
            assert!(a.body.contains("## إذا لم"), "{}: no fallback step", a.id);
            assert_eq!(a.last_checked.len(), 10, "{}", a.id);
            assert!(
                a.unverified || !a.checked_against.is_empty(),
                "{}: verified but no checked_against",
                a.id
            );
            for u in &a.checked_against {
                assert!(u.starts_with("https://"), "{}: bad source {u}", a.id);
            }
            assert!(a.body.chars().count() < 2500, "{} is too long", a.id);
            if let Some(u) = &a.settings_uri {
                assert!(
                    documented.contains(&u.as_str()),
                    "{}: {u} is not documented",
                    a.id
                );
            }
        }
        let total: usize = files.iter().map(|(_, t)| t.len()).sum();
        assert!(total < 400_000, "pack is {total} bytes");
    }

    #[test]
    fn file_names_match_ids() {
        for (name, raw) in raw_files() {
            let a = parse_article(&raw).unwrap();
            assert_eq!(name, format!("{}.md", a.id));
        }
    }

    /// The UI's check (assistants.js) must be the same rule (BH-10).
    #[test]
    fn the_ui_uses_the_same_ms_settings_rule() {
        let js = include_str!("../../ui/features/assistants/assistants.js");
        assert!(
            js.contains(r#"const MS_SETTINGS = /^ms-settings:(?!-)[a-z0-9-]{1,64}(?<!-)$/;"#),
            "assistants.js MS_SETTINGS differs from is_ms_settings_uri"
        );
        // Cases where the old UI pattern disagreed with this function.
        assert!(is_ms_settings_uri("ms-settings:a--b"));
        assert!(is_ms_settings_uri(&format!(
            "ms-settings:{}",
            "a".repeat(64)
        )));
    }

    #[test]
    fn ms_settings_validator_is_strict() {
        for ok in [
            "ms-settings:network-wifi",
            "ms-settings:display",
            "ms-settings:easeofaccess-colorfilter-bluelightlink",
        ] {
            assert!(is_ms_settings_uri(ok), "{ok}");
        }
        for bad in [
            "",
            "ms-settings:",
            "MS-SETTINGS:display",
            "ms-settings:Display",
            "ms-settings://display",
            "ms-settings:display?x=1",
            "ms-settings:display/../x",
            "ms-settings:display,/select",
            "ms-settings:display ",
            " ms-settings:display",
            "ms-settings:display\n",
            "ms-settings:-display",
            "ms-settings:a:b",
            "ms-windows-store://pdp/?productid=9NGB1F7T7JGN",
            "https://example.com/",
            "http://ms-settings:display",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "cmd:ms-settings:display",
            "ms-settings:display%0a",
            "ms-settings:ا",
        ] {
            assert!(!is_ms_settings_uri(bad), "{bad:?}");
        }
        assert!(!is_ms_settings_uri(&format!(
            "ms-settings:{}",
            "a".repeat(65)
        )));
        // A pack file with a foreign link is refused at parse time.
        let bad = "---\nid: x\ntitle: t\nsettings_uri: https://evil.example/\nlast_checked: 2026-11-28\n---\n# t\n";
        assert!(parse_article(bad).is_err());
    }

    #[test]
    fn external_target_accepts_only_ms_settings_from_this_scheme() {
        assert_eq!(
            crate::window::external_target("ms-settings:network-wifi").as_deref(),
            Some("ms-settings:network-wifi")
        );
        assert_eq!(crate::window::external_target("ms-settings:x?y=1"), None);
        assert_eq!(crate::window::external_target("ms-settings:"), None);
    }

    #[test]
    fn index_text_keeps_one_heading_and_aliases() {
        for a in articles() {
            let text = index_text(&a);
            assert_eq!(
                text.lines().filter(|l| l.starts_with('#')).count(),
                1,
                "{}",
                a.id
            );
            assert!(!text.contains("\n## "), "{}", a.id);
            let chunks = chunks_of(&a);
            assert!(
                !chunks.is_empty() && chunks.len() <= 4,
                "{}: {} chunks",
                a.id,
                chunks.len()
            );
            for c in &chunks {
                assert!(
                    c.starts_with(&format!("# {}", a.title)),
                    "{}: a chunk lost the title",
                    a.id
                );
            }
            if !a.aliases.is_empty() {
                assert!(text.contains("يُعرف أيضاً"), "{}", a.id);
            }
        }
    }

    /// Lexical half of the retrieval (BM25 over the real chunks, InstaFind
    /// normaliser) on sample questions; the semantic half only adds recall.
    #[test]
    fn sample_questions_find_their_article() {
        let arts = articles();
        let mut owner = Vec::new();
        let mut texts = Vec::new();
        for (i, a) in arts.iter().enumerate() {
            for c in chunks_of(a) {
                owner.push(i);
                texts.push(c);
            }
        }
        let bm = Bm25::new(texts.iter().map(String::as_str));
        let rank = |q: &str| -> Vec<&str> {
            let lex = bm.score(&query_terms(q));
            let mut best = vec![0.0f32; arts.len()];
            for (c, s) in lex.bm25.iter().enumerate() {
                best[owner[c]] = best[owner[c]].max(*s);
            }
            let mut idx: Vec<usize> = (0..arts.len()).collect();
            idx.sort_by(|&a, &b| best[b].total_cmp(&best[a]));
            idx.into_iter().map(|i| arts[i].id.as_str()).collect()
        };
        let cases = [
            ("كيف اتصل بشبكة الواي فاي", "wifi-connect"),
            ("الحاسوب متصل بالشبكة لكن لا يوجد انترنت", "wifi-no-internet"),
            (
                "نسيت كلمة سر الويندوز ولا أقدر أدخل",
                "account-forgot-password",
            ),
            ("الطابعة تظهر غير متصلة", "printer-offline"),
            ("المايك لا يعمل في زوم", "microphone-not-working"),
            ("اريد التقاط صورة للشاشة", "screenshot-basic"),
            ("كيف اظهر امتداد الملفات", "explorer-file-extensions"),
            ("تفعيل الإضاءة الليلية لراحة العين", "night-light"),
            ("الحاسوب بطيء جدا", "pc-slow"),
            ("كيف أضيف لوحة مفاتيح عربية", "keyboard-add-arabic"),
            (
                "تبديل اللغة بين العربي والانجليزي",
                "keyboard-switch-language",
            ),
            ("اظهار التاريخ الهجري", "region-hijri-calendar"),
            ("الفلاشة لا تظهر", "usb-not-detected"),
            ("استعادة ملف حذفته بالغلط", "recycle-bin"),
            ("الشاشة الزرقاء", "error-bsod"),
            ("طلب مفتاح استرداد بت لوكر", "bitlocker-recovery-key"),
            ("ايقاف برامج بدء التشغيل", "startup-apps"),
            ("البلوتوث لا يجد الاجهزة", "bluetooth-not-working"),
            ("مساحة القرص ممتلئة", "storage-free-space"),
            ("الدخول الى الوضع الامن", "safe-mode-enter"),
            // hamza / ta marbuta / alef-maqsura / tashkeel variants
            ("إيقاف التحديث مؤقتاً", "update-pause"),
            ("ايقاف التحديث مؤقتا", "update-pause"),
            ("كَيْفَ أُغَيِّرُ المُتَصَفِّحَ الافْتِرَاضِيَّ", "default-browser"),
            ("المتصفح الإفتراضي", "default-browser"),
            ("سطوع الشاشه", "display-brightness"),
        ];
        let mut misses = Vec::new();
        for (q, want) in cases {
            let r = rank(q);
            if !r[..3].contains(&want) {
                misses.push(format!("{q} -> wanted {want}, got {:?}", &r[..3]));
            }
        }
        assert!(misses.is_empty(), "{}", misses.join("\n"));
    }
}
