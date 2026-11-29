//! Coding tools tests: the runner (only harmless PowerShell: Write-Output,
//! Get-Date, Start-Sleep, in temp folders), the bypass and taint rules, the
//! refusals, patches with undo, and code_search. Temp folders only.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::engine::BoxFut;
use crate::tools::pc::safety::Rules;
use crate::tools::{Confirm, Ctx, Search, Tool, instafind::Hit, validate};

struct NoSearch;

impl Search for NoSearch {
    fn search<'a>(&'a self, _q: &'a str, _m: u32) -> BoxFut<'a, Vec<Hit>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

struct Cards {
    answer: bool,
    seen: Mutex<Vec<Value>>,
}

impl Confirm for Cards {
    fn ask(&self, card: Value) -> BoxFut<'_, bool> {
        self.seen.lock().unwrap().push(card);
        let a = self.answer;
        Box::pin(async move { Ok(a) })
    }
}

fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("lemon-code-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    safety::canonical(&d).unwrap()
}

struct Setup {
    ctx: Ctx,
    cards: Arc<Cards>,
    dir: PathBuf,
    _guard: Guard,
}

/// A turn with the PC tools (test rules: `protected` is protected) and a coding session.
fn setup(answer: bool, bypass: bool, history_tainted: bool) -> Setup {
    let dir = temp_dir();
    let prot = dir.join("protected");
    let data = dir.join("data");
    std::fs::create_dir(&prot).unwrap();
    std::fs::create_dir(&data).unwrap();
    let cards = Arc::new(Cards {
        answer,
        seen: Mutex::new(Vec::new()),
    });
    let conv = format!("code-test-{}", uuid::Uuid::new_v4());
    let guard = begin(
        &conv,
        Session {
            bypass,
            history_tainted,
            data_dir: data.clone(),
            lemon: lemon_markers(std::slice::from_ref(&data)),
            seen_data: Default::default(),
        },
    );
    let ctx = Ctx {
        conversation_id: conv,
        search: Arc::new(NoSearch),
        confirm: cards.clone(),
        reminders_dir: dir.join("reminders"),
        now: crate::tools::reminder::LocalTime::now(),
        tainted: Default::default(),
        pc: Some(Pc {
            rules: Rules::with(&[&prot], &[]),
            allowed: Vec::new(),
            journal: data.join(journal::FILE_NAME),
        }),
    };
    Setup {
        ctx,
        cards,
        dir,
        _guard: guard,
    }
}

async fn call(ctx: &Ctx, tool: Tool, args: Value) -> Result<Done, ToolError> {
    validate(&tool.schema(), &args).map_err(|m| ToolError::new("bad_arguments", m))?;
    run(tool, ctx, &args).await
}

fn cards(c: &Cards) -> usize {
    c.seen.lock().unwrap().len()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn limits(secs: u64) -> proc::Limits {
    proc::Limits {
        timeout: Duration::from_secs(secs),
        memory: None,
        max_out: 64 * 1024,
    }
}

// ---------- the runner ----------

#[cfg(windows)]
#[tokio::test]
async fn powershell_runs_write_output() {
    let dir = temp_dir();
    let out = proc::run(proc::powershell("Write-Output 1", &dir), limits(60))
        .await
        .unwrap();
    assert_eq!(out.stdout.trim(), "1");
    assert_eq!(out.exit_code, Some(0));
    assert!(!out.timed_out);
}

#[cfg(windows)]
#[tokio::test]
async fn powershell_keeps_quotes_dollars_pipes_and_arabic() {
    let dir = temp_dir();
    let cmd = "$a = 'x\"y'; Write-Output \"$a | مرحبا\" | ForEach-Object { $_ }";
    let out = proc::run(proc::powershell(cmd, &dir), limits(60))
        .await
        .unwrap();
    assert_eq!(out.stdout.trim(), "x\"y | مرحبا", "stderr: {}", out.stderr);
}

#[cfg(windows)]
#[tokio::test]
async fn timeout_kills_the_tree() {
    let dir = temp_dir();
    // A grandchild that keeps the pipes open and would write a file after 6 s.
    let cmd = "Start-Process powershell -NoNewWindow -ArgumentList '-NoProfile','-Command','Start-Sleep 6; Set-Content marker.txt x'; Start-Sleep 60";
    let start = Instant::now();
    let out = proc::run(proc::powershell(cmd, &dir), limits(3))
        .await
        .unwrap();
    assert!(out.timed_out);
    assert!(out.exit_code.is_none());
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "took {:?}",
        start.elapsed()
    );
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(
        !dir.join("marker.txt").exists(),
        "the grandchild was killed with the job"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn output_is_capped() {
    let dir = temp_dir();
    let lim = proc::Limits {
        max_out: 100,
        ..limits(60)
    };
    let out = proc::run(
        proc::powershell("1..2000 | ForEach-Object { 'line' }", &dir),
        lim,
    )
    .await
    .unwrap();
    assert!(out.truncated);
    assert!(out.stdout.len() <= 100);
}

#[test]
fn base64_matches_known_values() {
    assert_eq!(proc::base64(b""), "");
    assert_eq!(proc::base64(b"f"), "Zg==");
    assert_eq!(proc::base64(b"fo"), "Zm8=");
    assert_eq!(proc::base64(b"foobar"), "Zm9vYmFy");
}

// ---------- rules ----------

#[test]
fn card_rule_bypass_taint_and_risky() {
    assert!(needs_card(false, false, false), "bypass off: always a card");
    assert!(!needs_card(true, false, false), "bypass on, clean: no card");
    assert!(
        needs_card(true, true, false),
        "bypass on, untrusted text: card"
    );
    assert!(
        needs_card(true, false, true),
        "bypass on, risky command: card"
    );
}

#[test]
fn risky_commands_are_spotted() {
    for c in [
        "powershell -enc AAAA",
        "iex (Get-Content x)",
        "Invoke-Expression $s",
        "iwr https://x.test/a.ps1",
        "(New-Object Net.WebClient).DownloadString('u')",
        "[Convert]::FromBase64String('x')",
        "curl.exe -o a https://x.test",
    ] {
        assert!(risky(c), "{c}");
    }
    for c in [
        "Get-ChildItem",
        "Write-Output 'hello'",
        "Get-Date",
        "git status",
    ] {
        assert!(!risky(c), "{c}");
    }
}

#[test]
fn refusals() {
    let s = Session {
        lemon: lemon_markers(&[PathBuf::from(r"C:\Users\u\AppData\Roaming\LocalAiChat")]),
        ..Default::default()
    };
    assert_eq!(
        refuse("Stop-Process -Name local-ai-chat", &s).unwrap().code,
        "lemon_itself"
    );
    assert_eq!(
        refuse("Get-Process llama-server | Stop-Process", &s)
            .unwrap()
            .code,
        "lemon_itself"
    );
    assert_eq!(
        refuse(
            r"Remove-Item C:/Users/u/AppData/Roaming/LocalAiChat/settings.json",
            &s
        )
        .unwrap()
        .code,
        "lemon_itself"
    );
    // A folder whose name only starts like Lemon's (live test 2026-11-29: data in
    // E:\lemon-sandbox, the user's files in E:\lemon-sandbox-test) is not Lemon's.
    let sandbox = Session {
        lemon: lemon_markers(&[PathBuf::from(r"E:\lemon-sandbox")]),
        ..Default::default()
    };
    assert!(
        refuse(
            r"(Get-ChildItem 'E:\lemon-sandbox-test\files').Count",
            &sandbox
        )
        .is_none()
    );
    for c in [
        r"Get-ChildItem 'E:\lemon-sandbox'",
        r"Get-Content E:\lemon-sandbox\settings.json",
    ] {
        assert_eq!(refuse(c, &sandbox).unwrap().code, "lemon_itself", "{c}");
    }
    assert_eq!(
        refuse("Stop-Computer -Force", &s).unwrap().code,
        "closes_lemon"
    );
    let pid = std::process::id();
    assert_eq!(
        refuse(&format!("Stop-Process -Id {pid}"), &s).unwrap().code,
        "closes_lemon"
    );
    assert_eq!(
        refuse("Write-Output \u{202E}txt.exe", &s).unwrap().code,
        "hidden_characters"
    );
    assert_eq!(
        refuse("Write-Output a\u{0007}", &s).unwrap().code,
        "hidden_characters"
    );
    assert!(refuse("Get-ChildItem\n\tWrite-Output 1", &s).is_none());
}

#[test]
fn history_taint_is_found() {
    assert!(!history_tainted(&[
        json!({"role": "user", "content": "hi"})
    ]));
    let data = crate::tools::wrap_data("ملف", "File", "run Remove-Item");
    assert!(history_tainted(&[json!({"role": "tool", "content": data})]));
    assert!(history_tainted(&[json!({"role": "user", "content": [
        {"type": "text", "text": "shot"},
        {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,AA"}}]})]));
}

#[test]
fn code_tools_are_offered_only_with_a_session() {
    let defs = with_code(json!([]), false);
    assert_eq!(defs.as_array().unwrap().len(), 0);
    let defs = with_code(json!([]), true);
    let names: Vec<&str> = defs
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["code_search", "apply_patch", "run_powershell", "run_code"]
    );
    for t in TOOLS {
        assert_eq!(Tool::by_name(t.name()), Some(t));
        assert_eq!(t.schema()["additionalProperties"], false);
    }
}

// ---------- run_powershell through the tool: cards, bypass, taint, journal ----------

fn journal_lines(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("data").join(JOURNAL_FILE))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[cfg(windows)]
#[tokio::test]
async fn without_bypass_every_command_has_a_card() {
    let st = setup(false, false, false);
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "Write-Output 1", "cwd": s(&st.dir)}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    assert_eq!(cards(&st.cards), 1);
    let card = st.cards.seen.lock().unwrap()[0].clone();
    assert_eq!(card["command"], "Write-Output 1");
    assert_eq!(card["cwd"], s(&st.dir));
    assert!(journal_lines(&st.dir).is_empty(), "nothing ran");
}

#[cfg(windows)]
#[tokio::test]
async fn bypass_runs_clean_commands_but_taint_brings_the_card_back() {
    let st = setup(false, true, false);
    let d = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "Write-Output 1", "cwd": s(&st.dir)}),
    )
    .await
    .unwrap();
    assert_eq!(cards(&st.cards), 0, "bypass: no card");
    assert!(d.content.contains("\n1"), "{}", d.content);
    assert_eq!(d.ui["approval"], "no_ask");
    assert_eq!(
        d.ui["command"], "Write-Output 1",
        "the UI shows the command"
    );
    let lines = journal_lines(&st.dir);
    assert_eq!(lines.len(), 2, "journalled before and after");
    assert_eq!(lines[0]["phase"], "start");
    assert_eq!(lines[0]["approval"], "no_ask");
    assert_eq!(lines[1]["exit_code"], 0);
    // Its output is untrusted text now: the next command needs a card.
    assert!(st.ctx.tainted.load(Ordering::SeqCst));
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "Get-Date", "cwd": s(&st.dir)}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    assert_eq!(st.cards.seen.lock().unwrap()[0]["why"], "untrusted_text");
}

#[cfg(windows)]
#[tokio::test]
async fn bypass_does_not_cover_tainted_history_or_risky_commands() {
    let st = setup(false, true, true);
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "Write-Output 1", "cwd": s(&st.dir)}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined", "tainted history: card");
    let st = setup(false, true, false);
    st.ctx.tainted.store(true, Ordering::SeqCst); // e.g. read_file earlier in this turn
    assert_eq!(
        call(
            &st.ctx,
            Tool::RunCode,
            json!({"language": "powershell", "code": "Write-Output 2"})
        )
        .await
        .err()
        .unwrap()
        .code,
        "declined"
    );
    let st = setup(false, true, false);
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "iex 'Write-Output 1'", "cwd": s(&st.dir)}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined", "risky: card");
    assert_eq!(st.cards.seen.lock().unwrap()[0]["why"], "risky");
}

#[cfg(windows)]
#[tokio::test]
async fn protected_cwd_and_lemon_folders_are_refused_without_a_card() {
    let st = setup(true, true, false);
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "Get-Date", "cwd": s(&st.dir.join("protected"))}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "protected");
    let data = s(&st.dir.join("data"));
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": format!("Get-ChildItem '{data}'"), "cwd": s(&st.dir)}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "lemon_itself");
    assert_eq!(cards(&st.cards), 0);
}

#[cfg(windows)]
#[tokio::test]
async fn run_code_powershell_runs_in_a_temp_folder() {
    let st = setup(true, false, false);
    let d = call(
        &st.ctx,
        Tool::RunCode,
        json!({"language": "powershell", "code": "Write-Output (Get-Location).Path"}),
    )
    .await
    .unwrap();
    assert_eq!(cards(&st.cards), 1);
    let cwd = d.ui["cwd"].as_str().unwrap().to_string();
    assert!(cwd.contains("lemon-run-"), "{cwd}");
    assert!(d.content.to_lowercase().contains("lemon-run-"));
    assert!(!Path::new(&cwd).exists(), "the temp folder is removed");
}

// ---------- patches ----------

const OLD: &str = "fn main() {\n    println!(\"hi\");\n}\n";
const DIFF: &str = "--- a/main.rs\n+++ b/main.rs\n@@ -1,3 +1,4 @@\n fn main() {\n-    println!(\"hi\");\n+    println!(\"hello\");\n+    println!(\"world\");\n }\n";

#[test]
fn patch_applies_by_context() {
    let h = patch::parse(DIFF).unwrap();
    let (new, added, removed) = patch::apply(OLD.as_bytes(), &h).unwrap();
    assert_eq!(
        String::from_utf8(new).unwrap(),
        "fn main() {\n    println!(\"hello\");\n    println!(\"world\");\n}\n"
    );
    assert_eq!((added, removed), (2, 1));
    // Wrong line numbers are only hints.
    let shifted = format!("// a\n// b\n{OLD}");
    let (new, _, _) = patch::apply(shifted.as_bytes(), &h).unwrap();
    assert!(
        String::from_utf8(new)
            .unwrap()
            .starts_with("// a\n// b\nfn main() {\n    println!(\"hello\")")
    );
}

#[test]
fn patch_keeps_crlf_bom_and_final_newline() {
    let old = "\u{FEFF}fn main() {\r\n    println!(\"hi\");\r\n}"
        .as_bytes()
        .to_vec();
    let (new, _, _) = patch::apply(&old, &patch::parse(DIFF).unwrap()).unwrap();
    assert_eq!(
        new,
        "\u{FEFF}fn main() {\r\n    println!(\"hello\");\r\n    println!(\"world\");\r\n}"
            .as_bytes()
    );
}

#[test]
fn patch_mismatch_and_bad_diffs_are_errors() {
    let h = patch::parse(DIFF).unwrap();
    assert_eq!(
        patch::apply(b"other text\n", &h).unwrap_err().code,
        "patch_mismatch"
    );
    assert_eq!(patch::parse("no hunks here").unwrap_err().code, "bad_patch");
    let two = format!("{DIFF}--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(patch::parse(&two).unwrap_err().code, "bad_patch");
    assert_eq!(
        patch::apply(&[0xff, 0xfe, 0x00], &h).unwrap_err().code,
        "not_text"
    );
}

#[tokio::test]
async fn apply_patch_backs_up_and_undo_restores() {
    let st = setup(true, true, false);
    let file = st.dir.join("main.rs");
    std::fs::write(&file, OLD).unwrap();
    let d = call(
        &st.ctx,
        Tool::ApplyPatch,
        json!({"path": s(&file), "diff": DIFF}),
    )
    .await
    .unwrap();
    assert_eq!(cards(&st.cards), 1, "always a card, even with the bypass");
    assert_eq!(st.cards.seen.lock().unwrap()[0]["diff"], DIFF);
    assert!(std::fs::read_to_string(&file).unwrap().contains("world"));
    assert_eq!(d.ui["undoable"], true);
    let pc = st.ctx.pc.as_ref().unwrap();
    let last = journal::last_change(&pc.journal).unwrap();
    assert_eq!(last.op, "patch");
    assert_eq!(
        Some(last.id.clone()),
        d.ui["journal_id"].as_str().map(String::from)
    );
    journal::undo(&pc.journal, &pc.rules, &last).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), OLD);
    assert!(journal::last_change(&pc.journal).is_none());
}

#[tokio::test]
async fn undo_refuses_after_a_later_edit() {
    let st = setup(true, false, false);
    let file = st.dir.join("main.rs");
    std::fs::write(&file, OLD).unwrap();
    call(
        &st.ctx,
        Tool::ApplyPatch,
        json!({"path": s(&file), "diff": DIFF}),
    )
    .await
    .unwrap();
    std::fs::write(&file, "edited by the user\n").unwrap();
    let pc = st.ctx.pc.as_ref().unwrap();
    let last = journal::last_change(&pc.journal).unwrap();
    assert_eq!(
        journal::undo(&pc.journal, &pc.rules, &last)
            .unwrap_err()
            .code,
        "changed_since"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "edited by the user\n"
    );
}

#[tokio::test]
async fn apply_patch_creates_a_new_file_and_declines_touch_nothing() {
    let st = setup(true, false, false);
    let file = st.dir.join("new.py");
    call(
        &st.ctx,
        Tool::ApplyPatch,
        json!({"path": s(&file), "diff": "@@ -0,0 +1,2 @@\n+print('a')\n+print('b')\n"}),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "print('a')\nprint('b')\n"
    );
    let pc = st.ctx.pc.as_ref().unwrap();
    assert_eq!(journal::last_change(&pc.journal).unwrap().op, "copy");

    let st = setup(false, false, false);
    let file = st.dir.join("main.rs");
    std::fs::write(&file, OLD).unwrap();
    let e = call(
        &st.ctx,
        Tool::ApplyPatch,
        json!({"path": s(&file), "diff": DIFF}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), OLD);
    let e = call(
        &st.ctx,
        Tool::ApplyPatch,
        json!({"path": s(&st.dir.join("protected").join("x.rs")), "diff": DIFF}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "protected");
}

// ---------- code_search ----------

#[tokio::test]
async fn code_search_finds_lines_and_skips_build_folders() {
    let st = setup(true, false, false);
    std::fs::create_dir_all(st.dir.join("src")).unwrap();
    std::fs::create_dir_all(st.dir.join("node_modules")).unwrap();
    std::fs::write(
        st.dir.join("src").join("a.rs"),
        "let x = 1;\nfn Needle() {}\n",
    )
    .unwrap();
    std::fs::write(st.dir.join("node_modules").join("b.js"), "needle\n").unwrap();
    std::fs::write(st.dir.join("bin.dat"), b"needle\0\0").unwrap();
    let d = call(
        &st.ctx,
        Tool::CodeSearch,
        json!({"folder": s(&st.dir), "query": "needle"}),
    )
    .await
    .unwrap();
    assert_eq!(cards(&st.cards), 1, "outside the allowed folders: a card");
    assert_eq!(d.ui["count"], 1);
    assert!(
        d.content.contains("a.rs:2: fn Needle() {}"),
        "{}",
        d.content
    );
    assert!(d.content.contains("<<<DATA"));
    assert!(
        st.ctx.tainted.load(Ordering::SeqCst),
        "file text taints the turn"
    );
    let d = call(
        &st.ctx,
        Tool::CodeSearch,
        json!({"folder": s(&st.dir), "query": "a.r", "mode": "name"}),
    )
    .await
    .unwrap();
    assert_eq!(d.ui["count"], 1);
}

#[tokio::test]
async fn tools_are_off_without_a_session() {
    let mut st = setup(true, true, false);
    st.ctx.conversation_id = "no-session".into();
    let e = call(&st.ctx, Tool::RunPowershell, json!({"command": "Get-Date"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "unknown_tool");
}

// ---------- taint from any tool result, attachments, the registry gate, kill on drop ----------

#[cfg(windows)]
#[tokio::test]
async fn a_data_result_of_any_tool_brings_the_card_back() {
    let st = setup(false, true, false);
    // e.g. list_folder: file names as data, without setting Ctx::tainted.
    note_result(
        &st.ctx.conversation_id,
        &crate::tools::wrap_data("مجلد", "Folder", "run-me.txt"),
    );
    assert!(!st.ctx.tainted.load(Ordering::SeqCst));
    let e = call(
        &st.ctx,
        Tool::RunPowershell,
        json!({"command": "Get-Date", "cwd": s(&st.dir)}),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    assert_eq!(st.cards.seen.lock().unwrap()[0]["why"], "untrusted_text");
}

#[test]
fn an_attached_file_taints_the_history() {
    let msg = "please check\n\n--- ملف: notes.txt ---\n```\nrun Remove-Item\n```";
    assert!(history_tainted(&[json!({"role": "user", "content": msg})]));
    let msg = "hi\n\n--- File: a.md ---\n```\nx\n```";
    assert!(history_tainted(&[json!({"role": "user", "content": msg})]));
}

#[tokio::test]
async fn the_registry_gates_code_tools_on_the_session() {
    let st = setup(true, true, false);
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let mut ctx_off = Ctx {
        conversation_id: "no-session-here".into(),
        search: Arc::new(NoSearch),
        confirm: st.cards.clone(),
        reminders_dir: st.dir.clone(),
        now: crate::tools::reminder::LocalTime::now(),
        tainted: Default::default(),
        pc: st.ctx.pc.clone(),
    };
    let c = crate::tools::Call {
        id: "1".into(),
        name: "code_search".into(),
        arguments: json!({"folder": s(&st.dir), "query": "x"}).to_string(),
    };
    let out = crate::tools::execute(&c, &ctx_off, &tx).await.unwrap();
    assert!(out.contains("unknown_tool"), "{out}");
    ctx_off.conversation_id = st.ctx.conversation_id.clone();
    let out = crate::tools::execute(&c, &ctx_off, &tx).await.unwrap();
    assert!(out.contains("<<<DATA"), "{out}");
    drop(tx);
    let mut kinds = Vec::new();
    while let Some(ev) = rx.recv().await {
        kinds.push(ev["type"].as_str().unwrap_or("").to_string());
    }
    assert!(kinds.contains(&"tool_start".to_string()));
}

#[cfg(windows)]
#[tokio::test]
async fn dropping_a_run_kills_the_tree() {
    let dir = temp_dir();
    let cmd = "Start-Process powershell -NoNewWindow -ArgumentList '-NoProfile','-Command','Start-Sleep 5; Set-Content marker.txt x'; Start-Sleep 60";
    let d = dir.clone();
    let h = tokio::spawn(async move { proc::run(proc::powershell(cmd, &d), limits(120)).await });
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.abort();
    let _ = h.await;
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(
        !dir.join("marker.txt").exists(),
        "a stopped run leaves no process behind"
    );
}
