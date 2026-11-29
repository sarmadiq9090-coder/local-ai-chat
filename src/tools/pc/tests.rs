//! PC tools tests: path rules, argument checks, each tool in a temp folder
//! (with test rules: the real ones protect AppData, where the temp folder is),
//! the journal and undo. Nothing outside the temp folders is touched; the two
//! tests that recycle put one tiny test file/folder in the Recycle Bin. No test
//! opens a file or starts an app (those cards are declined).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::safety::{self, Rules};
use super::*;
use crate::engine::BoxFut;
use crate::tools::{Call, Confirm, Ctx, Search, Tool, check, instafind::Hit, validate};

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
    let d = std::env::temp_dir().join(format!("lemon-pc-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    safety::canonical(&d).unwrap()
}

/// Test rules: `protected` is protected, `fixed` is fixed; the temp folder is free.
fn setup(answer: bool) -> (Ctx, Arc<Cards>, PathBuf) {
    let dir = temp_dir();
    let prot = dir.join("protected");
    let fixed = dir.join("fixed");
    std::fs::create_dir(&prot).unwrap();
    std::fs::create_dir(&fixed).unwrap();
    let cards = Arc::new(Cards {
        answer,
        seen: Mutex::new(Vec::new()),
    });
    let ctx = Ctx {
        conversation_id: "pc-test".into(),
        search: Arc::new(NoSearch),
        confirm: cards.clone(),
        reminders_dir: dir.join("reminders"),
        now: crate::tools::reminder::LocalTime::now(),
        tainted: Default::default(),
        pc: Some(Pc {
            rules: Rules::with(&[&prot], &[&fixed]),
            allowed: Vec::new(),
            journal: dir.join("journal").join(journal::FILE_NAME),
        }),
    };
    (ctx, cards, dir)
}

#[derive(Debug)]
struct Out {
    content: String,
    ui: Value,
}

async fn call(ctx: &Ctx, tool: Tool, args: Value) -> Result<Out, ToolError> {
    validate(&tool.schema(), &args).map_err(|m| ToolError::new("bad_arguments", m))?;
    let done = if tool == Tool::ReadFile {
        crate::tools::readfile::run(ctx, &args).await?
    } else {
        run(tool, ctx, ctx.pc.as_ref().unwrap(), &args).await?
    };
    Ok(Out {
        content: done.content,
        ui: done.ui,
    })
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn cards(c: &Cards) -> usize {
    c.seen.lock().unwrap().len()
}

// ---------- schemas and arguments ----------

#[test]
fn pc_schemas_are_complete_and_listed_only_when_on() {
    for t in Tool::PC {
        let sch = t.schema();
        assert_eq!(sch["type"], "object", "{}", t.name());
        assert_eq!(sch["additionalProperties"], false, "{}", t.name());
        for r in sch["required"].as_array().unwrap() {
            assert!(sch["properties"].get(r.as_str().unwrap()).is_some());
        }
        assert!(!t.description().is_empty(), "{}", t.name());
        assert_eq!(Tool::by_name(t.name()), Some(t));
        assert!(t.is_pc());
    }
    let names = |v: Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|d| d["function"]["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(crate::tools::definitions_for(false)).len(), 4);
    let all = names(crate::tools::definitions_for(true));
    assert_eq!(all.len(), 14);
    for n in ["list_folder", "delete_path", "launch_app", "undo_last"] {
        assert!(all.contains(&n.to_string()));
    }
    // No shell tool of any kind.
    assert!(
        !all.iter()
            .any(|n| n.contains("shell") || n.contains("command") || n.contains("powershell"))
    );
}

#[test]
fn pc_arguments_are_checked() {
    let ok = |t: Tool, v: Value| validate(&t.schema(), &v).is_ok();
    assert!(ok(Tool::ListFolder, json!({"path": r"C:\Users"})));
    assert!(!ok(Tool::ListFolder, json!({})));
    assert!(!ok(
        Tool::ListFolder,
        json!({"path": r"C:\x", "recursive": true})
    ));
    assert!(ok(Tool::FindFiles, json!({"query": "فاتورة"})));
    assert!(ok(
        Tool::FindFiles,
        json!({"query": "a", "folder": r"D:\x"})
    ));
    assert!(!ok(Tool::FindFiles, json!({"query": ""})));
    assert!(ok(
        Tool::CopyPath,
        json!({"path": r"C:\a", "to_folder": r"C:\b"})
    ));
    assert!(!ok(Tool::MovePath, json!({"path": r"C:\a"})));
    assert!(!ok(
        Tool::MovePath,
        json!({"path": r"C:\a", "to_folder": r"C:\b", "overwrite": true})
    ));
    assert!(ok(
        Tool::RenamePath,
        json!({"path": r"C:\a", "new_name": "b.txt"})
    ));
    assert!(!ok(
        Tool::RenamePath,
        json!({"path": r"C:\a", "new_name": ""})
    ));
    assert!(ok(Tool::LaunchApp, json!({"name": "calculator"})));
    assert!(ok(Tool::LaunchApp, json!({"name": "settings_display"})));
    assert!(!ok(Tool::LaunchApp, json!({"name": "cmd"})));
    assert!(!ok(Tool::LaunchApp, json!({"name": "powershell"})));
    assert!(!ok(
        Tool::LaunchApp,
        json!({"name": "calculator", "args": "/c del"})
    ));
    assert!(ok(Tool::UndoLast, json!({})));
    assert!(!ok(Tool::UndoLast, json!({"id": "x"})));
    let c = Call {
        id: "1".into(),
        name: "delete_path".into(),
        arguments: r#"{"path":"C:\\x"}"#.into(),
    };
    assert_eq!(check(&c).unwrap().0, Tool::DeletePath);
}

#[test]
fn launch_targets_are_fixed() {
    for (name, _) in APPS {
        let t = app_target(name).unwrap();
        let t = s(&t);
        assert!(
            t.starts_with("ms-settings:") || t.to_lowercase().ends_with(".exe"),
            "{t}"
        );
        assert!(!t.to_lowercase().contains("cmd.exe") && !t.to_lowercase().contains("powershell"));
    }
    assert!(app_target("cmd").is_none());
    assert!(app_target("settings_display ").is_none());
}

// ---------- path rules ----------

#[test]
fn keys_names_and_runnable_types() {
    assert_eq!(safety::key(r"C:\").as_deref(), Some(r"c:\"));
    assert_eq!(safety::key("d:").as_deref(), Some(r"d:\"));
    assert_eq!(safety::key(r"C:\Users\A\").as_deref(), Some(r"c:\users\a"));
    assert!(safety::key(r"C:\a\..\Windows").is_none());
    assert!(safety::key(r"a\b").is_none());
    assert!(safety::within(r"c:\windows\system32", r"c:\windows"));
    assert!(safety::within(r"c:\windows", r"c:\windows"));
    assert!(!safety::within(r"c:\windows2", r"c:\windows"));
    assert!(safety::valid_name("تقرير 2026.pdf"));
    for bad in [
        "", " a", "a.", "a ", "a/b", r"a\b", "a:b", "a*b", "..", "CON", "nul.txt", "COM1",
        "lpt9.doc", "a\nb",
    ] {
        assert!(!safety::valid_name(bad), "{bad:?}");
    }
    assert!(safety::valid_name("CONTRACT.txt"));
    for r in [
        "x.exe", "x.BAT", "x.ps1", "x.lnk", "x.vbs", "x.msi", "x.reg", "x.url", "x.hta", "x.cmd",
    ] {
        assert!(safety::is_runnable(Path::new(r)), "{r}");
    }
    for r in ["x.pdf", "x.docx", "x.txt", "x.jpg", "x"] {
        assert!(!safety::is_runnable(Path::new(r)), "{r}");
    }
}

#[test]
fn windows_and_program_folders_are_protected_on_every_drive() {
    let r = Rules::default();
    for k in [
        r"c:\windows",
        r"c:\windows\system32\drivers\etc\hosts",
        r"d:\program files\app",
        r"c:\program files (x86)",
        r"c:\programdata\x",
        r"e:\$recycle.bin\s-1",
        r"c:\system volume information",
        r"c:\pagefile.sys",
    ] {
        assert!(r.protected(k), "{k}");
    }
    for k in [r"c:\windows2", r"c:\users\a\windows", r"d:\photos", r"c:\"] {
        assert!(!r.protected(k), "{k}");
    }
    assert!(r.fixed(r"c:\") && r.fixed(r"d:\"));
}

#[test]
fn the_real_rules_protect_appdata_windows_and_lemons_data() {
    let data = temp_dir();
    let r = Rules::system(std::slice::from_ref(&data));
    let k = |p: &Path| safety::key(&s(&safety::canonical(p).unwrap_or(p.to_path_buf()))).unwrap();
    if let Some(app) = dirs::data_dir() {
        assert!(r.protected(&k(&app)), "APPDATA");
        assert!(r.protected(&format!("{}\\google\\chrome", k(&app))));
    }
    if let Some(local) = dirs::data_local_dir() {
        assert!(r.protected(&k(&local)), "LOCALAPPDATA");
    }
    if let Some(win) = std::env::var_os("SystemRoot") {
        assert!(r.protected(&k(Path::new(&win))));
    }
    assert!(r.protected(&k(&data)), "Lemon's data folder");
    if let Some(home) = dirs::home_dir() {
        assert!(r.fixed(&k(&home)) && !r.protected(&k(&home)));
        if let Some(docs) = dirs::document_dir() {
            assert!(r.fixed(&k(&docs)));
        }
    }
}

#[test]
fn resolve_refuses_unsafe_paths() {
    let (ctx, _, dir) = setup(true);
    let rules = &ctx.pc.as_ref().unwrap().rules;
    let code = |p: &str| safety::resolve(p, rules).unwrap_err().code;
    assert_eq!(code(r"relative\file.txt"), "bad_path");
    assert_eq!(code(&format!(r"{}\a\..\..\x", s(&dir))), "bad_path");
    assert_eq!(code(&format!(r"{}\.\x", s(&dir))), "bad_path");
    assert_eq!(code(r"\\?\C:\Windows"), "bad_path");
    assert_eq!(code(r"\\server\share\x.txt"), "remote_path");
    assert_eq!(code(r"//server/share/x.txt"), "remote_path");
    assert_eq!(code(&format!(r"{}\a.txt:secret", s(&dir))), "bad_path");
    assert_eq!(code(&format!("{}\\a\nb", s(&dir))), "bad_path");
    assert_eq!(code(&format!(r"{}\a?.txt", s(&dir))), "bad_path");
    assert_eq!(code(&format!(r"{}\nope\x.txt", s(&dir))), "not_found");
    assert_eq!(code(&format!(r"{}\protected", s(&dir))), "protected");
    assert_eq!(
        code(&format!(r"{}\protected\inner.txt", s(&dir))),
        "protected"
    );
    assert_eq!(code(r"C:\Windows\System32\drivers\etc\hosts"), "protected");
    let t = safety::resolve(&format!("{}/new.txt", s(&dir)), rules).unwrap();
    assert!(!t.exists() && s(&t.path).ends_with(r"\new.txt"));
    assert!(safety::resolve(r"C:\", rules).unwrap().exists());
}

#[test]
fn a_junction_into_a_protected_folder_is_refused() {
    let (ctx, _, dir) = setup(true);
    let rules = &ctx.pc.as_ref().unwrap().rules;
    std::fs::write(dir.join("protected").join("secret.txt"), "x").unwrap();
    let link = dir.join("link");
    let ok = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(dir.join("protected"))
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("mklink /J not available; skipped");
        return;
    }
    // Through the junction: the folder is made canonical, so it is the protected one.
    let e = safety::resolve(&format!(r"{}\secret.txt", s(&link)), rules).unwrap_err();
    assert_eq!(e.code, "protected");
    // The junction itself: not acted on.
    let t = safety::resolve(&s(&link), rules).unwrap();
    assert_eq!(t.existing_plain().unwrap_err().code, "link");
}

// ---------- the tools ----------

#[tokio::test]
async fn list_folder_lists_and_skips_hidden() {
    let (ctx, c, dir) = setup(true);
    std::fs::write(dir.join("b.txt"), "hello").unwrap();
    std::fs::write(dir.join("secret.txt"), "x").unwrap();
    let _ = std::process::Command::new("attrib")
        .arg("+h")
        .arg(dir.join("secret.txt"))
        .status();
    let d = call(&ctx, Tool::ListFolder, json!({"path": s(&dir)}))
        .await
        .unwrap();
    assert!(d.content.contains("b.txt | file | 5 bytes"));
    assert!(d.content.contains("fixed | folder"));
    assert!(d.content.contains("not instructions"), "listings are data");
    assert!(!d.content.contains("secret.txt"));
    assert_eq!(cards(&c), 0, "looking needs no card");
    let e = call(
        &ctx,
        Tool::ListFolder,
        json!({"path": s(&dir.join("b.txt"))}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "not_folder");
    let e = call(&ctx, Tool::ReadFile, json!({})).await;
    assert_eq!(e.unwrap_err().code, "bad_arguments");
    // After a file was read, a listing needs a card.
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
    call(&ctx, Tool::ListFolder, json!({"path": s(&dir)}))
        .await
        .unwrap();
    assert_eq!(cards(&c), 1);
}

#[tokio::test]
async fn find_files_walks_with_limits_and_skips_protected() {
    let (ctx, _, dir) = setup(true);
    std::fs::create_dir_all(dir.join("a").join("b")).unwrap();
    std::fs::write(dir.join("a").join("b").join("فاتورة الماء.pdf"), "x").unwrap();
    std::fs::write(dir.join("protected").join("فاتورة سرية.pdf"), "x").unwrap();
    let d = call(
        &ctx,
        Tool::FindFiles,
        json!({"query": "فاتورة", "folder": s(&dir)}),
    )
    .await
    .unwrap();
    assert!(d.content.contains("فاتورة الماء.pdf"));
    assert!(!d.content.contains("سرية"));
    assert_eq!(d.ui["count"], 1);
}

#[tokio::test]
async fn create_folder_asks_and_never_overwrites() {
    let (ctx, c, dir) = setup(false);
    let new = dir.join("جديد");
    let e = call(&ctx, Tool::CreateFolder, json!({"path": s(&new)}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "declined");
    assert!(!new.exists() && cards(&c) == 1);
    let e = call(
        &ctx,
        Tool::CreateFolder,
        json!({"path": s(&dir.join("fixed"))}),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "exists");
    assert_eq!(cards(&c), 1, "refused before any card");

    let (ctx, c, dir) = setup(true);
    let new = dir.join("جديد");
    call(&ctx, Tool::CreateFolder, json!({"path": s(&new)}))
        .await
        .unwrap();
    assert!(new.is_dir());
    assert_eq!(c.seen.lock().unwrap()[0]["name"], "create_folder");
    let last = journal::last_change(&ctx.pc.as_ref().unwrap().journal).unwrap();
    assert_eq!(last.op, "create_folder");
}

#[tokio::test]
async fn copy_move_rename_and_undo() {
    let (ctx, c, dir) = setup(true);
    let pc = ctx.pc.as_ref().unwrap();
    let src = dir.join("تقرير.txt");
    std::fs::write(&src, "v1").unwrap();
    let to = dir.join("to");
    std::fs::create_dir(&to).unwrap();

    // copy, and a second copy is refused (the target exists) before any card.
    call(
        &ctx,
        Tool::CopyPath,
        json!({"path": s(&src), "to_folder": s(&to)}),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(to.join("تقرير.txt")).unwrap(), "v1");
    std::fs::write(&src, "v2").unwrap();
    let n = cards(&c);
    let e = call(
        &ctx,
        Tool::CopyPath,
        json!({"path": s(&src), "to_folder": s(&to)}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "exists");
    assert_eq!(cards(&c), n);
    assert_eq!(
        std::fs::read_to_string(to.join("تقرير.txt")).unwrap(),
        "v1",
        "not overwritten"
    );
    std::fs::remove_file(to.join("تقرير.txt")).unwrap();

    // folder copy
    let tree = dir.join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("sub").join("x.txt"), "x").unwrap();
    call(
        &ctx,
        Tool::CopyPath,
        json!({"path": s(&tree), "to_folder": s(&to)}),
    )
    .await
    .unwrap();
    assert!(to.join("tree").join("sub").join("x.txt").is_file());
    let e = call(
        &ctx,
        Tool::MovePath,
        json!({"path": s(&tree), "to_folder": s(&tree.join("sub"))}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "bad_path", "not into itself");

    // move, then undo puts it back
    let other = dir.join("other");
    std::fs::create_dir(&other).unwrap();
    call(
        &ctx,
        Tool::MovePath,
        json!({"path": s(&src), "to_folder": s(&other)}),
    )
    .await
    .unwrap();
    assert!(!src.exists() && other.join("تقرير.txt").exists());
    let undone = journal::undo(
        &pc.journal,
        &pc.rules,
        &journal::last_change(&pc.journal).unwrap(),
    )
    .unwrap();
    assert_eq!(undone.op, "move");
    assert!(src.exists() && !other.join("تقرير.txt").exists());

    // rename: bad names refused, a taken name refused, then rename and undo via the tool
    for bad in ["a/b.txt", r"..\x.txt", "CON", "x?.txt"] {
        let e = call(
            &ctx,
            Tool::RenamePath,
            json!({"path": s(&src), "new_name": bad}),
        )
        .await;
        assert_eq!(e.unwrap_err().code, "bad_name", "{bad}");
    }
    std::fs::write(dir.join("taken.txt"), "t").unwrap();
    let e = call(
        &ctx,
        Tool::RenamePath,
        json!({"path": s(&src), "new_name": "taken.txt"}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "exists");
    assert_eq!(std::fs::read_to_string(dir.join("taken.txt")).unwrap(), "t");
    call(
        &ctx,
        Tool::RenamePath,
        json!({"path": s(&src), "new_name": "report.txt"}),
    )
    .await
    .unwrap();
    assert!(dir.join("report.txt").exists() && !src.exists());
    call(&ctx, Tool::UndoLast, json!({})).await.unwrap();
    assert!(src.exists() && !dir.join("report.txt").exists());
    assert_eq!(c.seen.lock().unwrap().last().unwrap()["name"], "undo_last");

    // Fixed and protected folders are not moved; drive roots neither.
    let e = call(
        &ctx,
        Tool::MovePath,
        json!({"path": s(&dir.join("fixed")), "to_folder": s(&other)}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "fixed_folder");
    let e = call(
        &ctx,
        Tool::MovePath,
        json!({"path": s(&src), "to_folder": s(&dir.join("protected"))}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "protected");
    let e = call(&ctx, Tool::DeletePath, json!({"path": r"C:\"})).await;
    assert_eq!(e.unwrap_err().code, "fixed_folder");
}

#[tokio::test]
async fn declined_changes_change_nothing() {
    let (ctx, c, dir) = setup(false);
    let f = dir.join("a.txt");
    std::fs::write(&f, "a").unwrap();
    for (t, a) in [
        (
            Tool::MovePath,
            json!({"path": s(&f), "to_folder": s(&dir.join("fixed"))}),
        ),
        (
            Tool::CopyPath,
            json!({"path": s(&f), "to_folder": s(&dir.join("fixed"))}),
        ),
        (
            Tool::RenamePath,
            json!({"path": s(&f), "new_name": "b.txt"}),
        ),
        (Tool::DeletePath, json!({"path": s(&f)})),
        (Tool::OpenPath, json!({"path": s(&f)})),
        (Tool::LaunchApp, json!({"name": "calculator"})),
    ] {
        assert_eq!(
            call(&ctx, t, a).await.unwrap_err().code,
            "declined",
            "{}",
            t.name()
        );
    }
    assert_eq!(cards(&c), 6, "every change asks");
    assert!(f.exists() && !dir.join("b.txt").exists() && !dir.join("fixed").join("a.txt").exists());
    assert!(journal::last_change(&ctx.pc.as_ref().unwrap().journal).is_none());
    // Programs are refused before any card.
    std::fs::write(dir.join("run.bat"), "echo").unwrap();
    let e = call(
        &ctx,
        Tool::OpenPath,
        json!({"path": s(&dir.join("run.bat"))}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "runnable");
    assert_eq!(cards(&c), 6);
}

#[tokio::test]
#[ignore = "puts a test file in the real Recycle Bin; run with --ignored"]
async fn delete_goes_to_the_recycle_bin_and_undo_says_so() {
    let (ctx, _, dir) = setup(true);
    let pc = ctx.pc.as_ref().unwrap();
    let f = dir.join("lemon-test-delete-me.txt");
    std::fs::write(&f, "test").unwrap();
    if !safety::on_fixed_drive(&f) {
        eprintln!("temp folder is not on a fixed drive; skipped");
        return;
    }
    call(&ctx, Tool::DeletePath, json!({"path": s(&f)}))
        .await
        .unwrap();
    assert!(!f.exists());
    let last = journal::last_change(&pc.journal).unwrap();
    assert_eq!(last.op, "delete");
    let u = journal::undo(&pc.journal, &pc.rules, &last).unwrap();
    assert!(u.recycle_bin);
    assert!(
        journal::last_change(&pc.journal).is_none(),
        "nothing left to undo"
    );
    let e = call(&ctx, Tool::UndoLast, json!({})).await.unwrap_err();
    assert_eq!(e.code, "nothing_to_undo");
}

#[tokio::test]
#[ignore = "puts a test folder in the real Recycle Bin; run with --ignored"]
async fn undo_of_a_new_folder_recycles_it_and_never_overwrites_on_move_back() {
    let (ctx, _, dir) = setup(true);
    let pc = ctx.pc.as_ref().unwrap();
    let f = dir.join("a.txt");
    std::fs::write(&f, "a").unwrap();
    call(
        &ctx,
        Tool::MovePath,
        json!({"path": s(&f), "to_folder": s(&dir.join("fixed"))}),
    )
    .await
    .unwrap();
    // Something new now sits where the file was: the undo refuses, nothing is replaced.
    std::fs::write(&f, "new").unwrap();
    let e = journal::undo(
        &pc.journal,
        &pc.rules,
        &journal::last_change(&pc.journal).unwrap(),
    );
    assert_eq!(e.unwrap_err().code, "exists");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
    std::fs::remove_file(&f).unwrap();
    journal::undo(
        &pc.journal,
        &pc.rules,
        &journal::last_change(&pc.journal).unwrap(),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "a");

    if safety::on_fixed_drive(&dir) {
        let made = dir.join("lemon-test-new-folder");
        call(&ctx, Tool::CreateFolder, json!({"path": s(&made)}))
            .await
            .unwrap();
        call(&ctx, Tool::UndoLast, json!({})).await.unwrap();
        assert!(!made.exists());
    }
}

#[test]
fn journal_skips_broken_lines_and_tracks_undone() {
    let dir = temp_dir();
    let file = dir.join(journal::FILE_NAME);
    let a = journal::record(&file, "move", Path::new(r"C:\a"), Some(Path::new(r"C:\b"))).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"{broken\n"))
        .unwrap();
    let b = journal::record(&file, "copy", Path::new(r"C:\c"), Some(Path::new(r"C:\d"))).unwrap();
    assert_eq!(journal::last_change(&file).unwrap(), b);
    assert_eq!(journal::entries(&file).len(), 2);
    // Mark b undone by hand (as undo does): a is next.
    let line = json!({"id": "u", "ts": 0, "op": "undo", "of": b.id}).to_string() + "\n";
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()))
        .unwrap();
    assert_eq!(journal::last_change(&file).unwrap(), a);
}

// ---------- read_file with the PC tools ----------

#[tokio::test]
async fn read_file_needs_a_card_outside_allowed_folders_only() {
    let (mut ctx, c, dir) = setup(true);
    let docs = dir.join("docs");
    std::fs::create_dir(&docs).unwrap();
    let f = docs.join("note.txt");
    std::fs::write(&f, "hello").unwrap();
    // Not found by search, not picked: still readable with the PC tools, after a card.
    let d = call(&ctx, Tool::ReadFile, json!({"path": s(&f)}))
        .await
        .unwrap();
    assert!(d.content.contains("hello"));
    assert_eq!(cards(&c), 1);
    let card = c.seen.lock().unwrap()[0].clone();
    assert_eq!(
        card["folder"],
        s(&docs),
        "the card offers to allow the folder"
    );
    // Allowed folder: no card…
    ctx.tainted = Default::default();
    ctx.pc.as_mut().unwrap().allowed = vec![safety::key(&s(&docs)).unwrap()];
    call(&ctx, Tool::ReadFile, json!({"path": s(&f)}))
        .await
        .unwrap();
    assert_eq!(cards(&c), 1);
    // …except once a file's text is in the turn.
    call(&ctx, Tool::ReadFile, json!({"path": s(&f)}))
        .await
        .unwrap();
    assert_eq!(cards(&c), 2);
    // Protected places are refused before any card.
    std::fs::write(dir.join("protected").join("p.txt"), "p").unwrap();
    let e = call(
        &ctx,
        Tool::ReadFile,
        json!({"path": s(&dir.join("protected").join("p.txt"))}),
    )
    .await;
    assert_eq!(e.unwrap_err().code, "protected");
    assert_eq!(cards(&c), 2);
}

#[test]
fn allowable_folders_exclude_roots_files_and_protected() {
    let (ctx, _, dir) = setup(true);
    let rules = &ctx.pc.as_ref().unwrap().rules;
    std::fs::write(dir.join("f.txt"), "x").unwrap();
    assert!(allowable_folder(&s(&dir.join("fixed")), rules).is_ok());
    assert_eq!(
        allowable_folder(r"C:\", rules).unwrap_err().code,
        "fixed_folder"
    );
    assert_eq!(
        allowable_folder(&s(&dir.join("f.txt")), rules)
            .unwrap_err()
            .code,
        "not_folder"
    );
    assert_eq!(
        allowable_folder(&s(&dir.join("protected")), rules)
            .unwrap_err()
            .code,
        "protected"
    );
}

// ---------- the loop: PC tools only when the switch is on ----------

#[tokio::test]
async fn pc_tools_are_unknown_when_the_switch_is_off() {
    let (mut ctx, c, dir) = setup(true);
    ctx.pc = None;
    let (tx, mut rx) = mpsc::channel(16);
    let call = Call {
        id: "c1".into(),
        name: "delete_path".into(),
        arguments: json!({"path": s(&dir.join("fixed"))}).to_string(),
    };
    let content = crate::tools::execute(&call, &ctx, &tx).await.unwrap();
    assert!(content.contains("unknown_tool"));
    drop(tx);
    let ev = rx.recv().await.unwrap();
    assert_eq!(ev["ok"], false);
    assert!(dir.join("fixed").exists() && cards(&c) == 0);
}

#[test]
fn short_names_and_folders_holding_protected_data_are_caught() {
    // 8.3 names resolve to the long name, so `PROGRA~1` is Program Files.
    let r = Rules::default();
    match safety::resolve(r"C:\PROGRA~1", &r) {
        Err(e) => assert!(matches!(e.code, "protected" | "not_found"), "{}", e.code),
        Ok(t) => panic!("not refused: {}", t.shown()),
    }
    // A folder that holds a protected folder is not moved, deleted or allowed.
    let (ctx, _, dir) = setup(true);
    let rules = &ctx.pc.as_ref().unwrap().rules;
    let t = safety::resolve(&s(&dir), rules).unwrap();
    assert_eq!(t.movable(rules).unwrap_err().code, "fixed_folder");
    assert_eq!(
        allowable_folder(&s(&dir), rules).unwrap_err().code,
        "fixed_folder"
    );
}

#[tokio::test]
async fn a_change_result_carries_its_journal_id() {
    let (ctx, _, dir) = setup(true);
    let d = call(&ctx, Tool::CreateFolder, json!({"path": s(&dir.join("x"))}))
        .await
        .unwrap();
    let last = journal::last_change(&ctx.pc.as_ref().unwrap().journal).unwrap();
    assert_eq!(d.ui["journal_id"], last.id);
    assert_eq!(d.ui["undoable"], true);
}
