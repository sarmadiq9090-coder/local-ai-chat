//! `compare_files(a, b)`: a line diff (longest common subsequence) of two
//! documents. Lines are compared with spaces collapsed; a removed line next to
//! an added one is shown as a change with its own similarity. Capped at
//! [`MAX_LINES`] lines per file and [`super::MAX_OUT_CHARS`] of output.

use serde_json::{Value, json};

use super::{Ctx, Done, Pc, ToolError, arg, ask_user, blocking, file_text, needs_card, open_file};
use crate::assistants::extract::{PDF_TIMEOUT, PdfLimits};
use crate::tools::wrap_data;

/// Lines of each file that are compared (the LCS table is lines × lines).
pub const MAX_LINES: usize = 2000;

/// One step of the diff.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Same,
    /// Line `a` of A became line `b` of B (they look alike by `pct` %).
    Changed {
        a: usize,
        b: usize,
        pct: u32,
    },
    Removed {
        a: usize,
    },
    Added {
        b: usize,
    },
}

#[derive(Debug)]
pub struct Diff {
    pub ops: Vec<Op>,
    /// Share of lines both files have, 0..=100.
    pub similarity: u32,
}

/// Lines with spaces collapsed, empty lines dropped.
pub fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect()
}

fn bigrams(s: &str) -> Vec<(char, char)> {
    let cs: Vec<char> = s.chars().flat_map(char::to_lowercase).collect();
    let mut v: Vec<(char, char)> = cs.windows(2).map(|w| (w[0], w[1])).collect();
    v.sort_unstable();
    v
}

/// How alike two lines are, 0..=100 (Dice coefficient of character pairs).
pub fn line_similarity(a: &str, b: &str) -> u32 {
    if a == b {
        return 100;
    }
    let (x, y) = (bigrams(a), bigrams(b));
    if x.is_empty() || y.is_empty() {
        return 0;
    }
    let (mut i, mut j, mut common) = (0, 0, 0usize);
    while i < x.len() && j < y.len() {
        match x[i].cmp(&y[j]) {
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    (200 * common / (x.len() + y.len())) as u32
}

/// The diff of two line lists (each at most [`MAX_LINES`]).
pub fn diff(a: &[String], b: &[String]) -> Diff {
    let (n, m) = (a.len(), b.len());
    // lcs[i][j] = LCS length of a[i..] and b[j..].
    let w = m + 1;
    let mut lcs = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * w + j] = if a[i] == b[j] {
                lcs[(i + 1) * w + j + 1] + 1
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }
    let mut raw = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            raw.push(Op::Same);
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i * w + j + 1] >= lcs[(i + 1) * w + j]) {
            raw.push(Op::Added { b: j });
            j += 1;
        } else {
            raw.push(Op::Removed { a: i });
            i += 1;
        }
    }
    // Pair the removed and added lines of one block into changes.
    let mut ops = Vec::with_capacity(raw.len());
    let mut k = 0;
    while k < raw.len() {
        if matches!(raw[k], Op::Same) {
            ops.push(raw[k].clone());
            k += 1;
            continue;
        }
        let start = k;
        while k < raw.len() && !matches!(raw[k], Op::Same) {
            k += 1;
        }
        let block = &raw[start..k];
        let removed: Vec<usize> = block
            .iter()
            .filter_map(|o| {
                if let Op::Removed { a } = o {
                    Some(*a)
                } else {
                    None
                }
            })
            .collect();
        let added: Vec<usize> = block
            .iter()
            .filter_map(|o| {
                if let Op::Added { b } = o {
                    Some(*b)
                } else {
                    None
                }
            })
            .collect();
        let pairs = removed.len().min(added.len());
        for p in 0..pairs {
            let pct = line_similarity(&a[removed[p]], &b[added[p]]);
            if pct >= 40 {
                ops.push(Op::Changed {
                    a: removed[p],
                    b: added[p],
                    pct,
                });
            } else {
                ops.push(Op::Removed { a: removed[p] });
                ops.push(Op::Added { b: added[p] });
            }
        }
        ops.extend(removed[pairs..].iter().map(|&a| Op::Removed { a }));
        ops.extend(added[pairs..].iter().map(|&b| Op::Added { b }));
    }
    let same = ops.iter().filter(|o| matches!(o, Op::Same)).count();
    let similarity = if n + m == 0 {
        100
    } else {
        (200 * same / (n + m)) as u32
    };
    Diff { ops, similarity }
}

/// The diff as text for the model: a summary line, then the changes with line
/// numbers (unchanged runs collapsed), at most `max` characters.
pub fn render(a: &[String], b: &[String], d: &Diff, max: usize) -> (String, bool) {
    let count = |f: fn(&Op) -> bool| d.ops.iter().filter(|o| f(o)).count();
    let mut out = format!(
        "Similarity: {}% (A: {} lines, B: {} lines; same {}, changed {}, only in A {}, only in B {})\n",
        d.similarity,
        a.len(),
        b.len(),
        count(|o| matches!(o, Op::Same)),
        count(|o| matches!(o, Op::Changed { .. })),
        count(|o| matches!(o, Op::Removed { .. })),
        count(|o| matches!(o, Op::Added { .. })),
    );
    let mut same_run = 0usize;
    let mut cut = false;
    let push = |out: &mut String, s: String| -> bool {
        if out.chars().count() + s.chars().count() > max {
            return false;
        }
        out.push_str(&s);
        true
    };
    for op in &d.ops {
        let line = match op {
            Op::Same => {
                same_run += 1;
                continue;
            }
            Op::Changed { a: i, b: j, pct } => format!(
                "~ A{} → B{} ({pct}% alike)\n  A: {}\n  B: {}\n",
                i + 1,
                j + 1,
                a[*i],
                b[*j]
            ),
            Op::Removed { a: i } => format!("- A{}: {}\n", i + 1, a[*i]),
            Op::Added { b: j } => format!("+ B{}: {}\n", j + 1, b[*j]),
        };
        let line = if same_run > 0 {
            format!("  ({same_run} same lines)\n{line}")
        } else {
            line
        };
        same_run = 0;
        if !push(&mut out, line) {
            cut = true;
            break;
        }
    }
    if !cut && same_run > 0 {
        push(&mut out, format!("  ({same_run} same lines)\n"));
    }
    if d.ops.iter().all(|o| matches!(o, Op::Same)) {
        out.push_str("The two files have the same text.\n");
    }
    (out, cut)
}

fn joined(t: &super::Text) -> String {
    t.parts
        .iter()
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn run(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let (ra, rb, rules) = (
        arg(args, "a").to_string(),
        arg(args, "b").to_string(),
        pc.rules.clone(),
    );
    let (fa, fb) = blocking(move || {
        Ok((
            open_file(&ra, &rules, super::EXTS)?,
            open_file(&rb, &rules, super::EXTS)?,
        ))
    })
    .await?;
    if fa.target.key == fb.target.key {
        return Err(ToolError::new("bad_arguments", "a and b are the same file"));
    }
    if needs_card(ctx, pc, &[&fa.target.key, &fb.target.key]) {
        ask_user(
            ctx,
            json!({ "name": "compare_files", "path": fa.shown(), "to": fb.shown() }),
            "the user did not allow reading these files",
        )
        .await?;
    }
    let (sa, sb, na, nb) = (fa.shown(), fb.shown(), fa.name(), fb.name());
    let (ba, bb) = blocking(move || Ok((fa.read()?, fb.read()?))).await?;
    let limits = PdfLimits {
        max_pages: super::MAX_PDF_PAGES,
        max_chars: 400_000,
        timeout: PDF_TIMEOUT,
        glyphs: false,
    };
    let ta = file_text(&na, ba, limits).await?;
    let tb = file_text(&nb, bb, limits).await?;
    super::mark_tainted(ctx);
    let (mut la, mut lb) = (lines(&joined(&ta)), lines(&joined(&tb)));
    let long = la.len() > MAX_LINES || lb.len() > MAX_LINES || ta.cut || tb.cut;
    la.truncate(MAX_LINES);
    lb.truncate(MAX_LINES);
    let (d, la, lb) = blocking(move || Ok((diff(&la, &lb), la, lb))).await?;
    let (mut body, cut) = render(&la, &lb, &d, super::MAX_OUT_CHARS);
    body.insert_str(0, &format!("A = {na}\nB = {nb}\n"));
    if long {
        body.push_str(&format!(
            "\n[only the first {MAX_LINES} lines of each file were compared]"
        ));
    }
    if cut {
        body.push_str("\n[the list of differences was cut at its limit]");
    }
    Ok(Done {
        content: wrap_data("مقارنة نص ملفين", "A comparison of two files", &body),
        ui: json!({ "path": sa, "to": sb, "count": d.similarity, "truncated": cut || long }),
    })
}
