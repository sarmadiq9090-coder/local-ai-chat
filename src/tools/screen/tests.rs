//! Screen tools tests with a fake desktop: coordinate scaling, the key parser,
//! grant expiry and count, refusals (Lemon's window, password fields, card
//! numbers), takeover, stop, and the screenshot reaching the model as a user
//! message. The real-desktop smoke tests are `#[ignore]`d:
//!
//! ```text
//! cargo test tools::screen::tests::real -- --ignored --nocapture --test-threads 1
//! ```

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::keys::{self, Mod};
use super::*;
use crate::engine::{
    BoxFut, ChatEvent, ChatRequest, ChatStream, Engine, EngineKind, EngineStatus, ModelInfo,
};
use crate::tools::{Confirm, Ctx, Search, instafind::Hit, reminder::LocalTime, run_turn};

// ---------- pure rules ----------

#[test]
fn scale_fits_and_maps_back() {
    let s = Scale::fit(3840, 2160, MAX_SIDE);
    assert_eq!((s.shot_w, s.shot_h), (1568, 882));
    assert!((s.factor() - 1568.0 / 3840.0).abs() < 1e-9);
    assert_eq!(s.to_screen(0, 0).unwrap(), (1, 1));
    assert_eq!(s.to_screen(784, 441).unwrap(), (1921, 1081));
    assert_eq!(s.to_screen(1567, 881).unwrap(), (3838, 2158));
    assert!(s.to_screen(1568, 0).is_err());
    assert!(s.to_screen(0, 882).is_err());
    assert!(s.to_screen(-1, 5).is_err());
    // A small screen is not scaled up; points map 1:1.
    let s = Scale::fit(1280, 720, MAX_SIDE);
    assert_eq!((s.shot_w, s.shot_h), (1280, 720));
    assert_eq!(s.to_screen(100, 200).unwrap(), (100, 200));
    // Portrait.
    let s = Scale::fit(1440, 2560, MAX_SIDE);
    assert_eq!((s.shot_w, s.shot_h), (882, 1568));
}

#[test]
fn key_combos_parse() {
    let c = keys::parse("Ctrl+S").unwrap();
    assert_eq!(c.mods, [Mod::Ctrl]);
    assert_eq!(c.key.as_ref().unwrap().0, u16::from(b'S'));
    assert_eq!(c.text(), "ctrl+s");
    let c = keys::parse("shift + ctrl + n").unwrap();
    assert_eq!(c.mods, [Mod::Ctrl, Mod::Shift]);
    assert_eq!(keys::parse("enter").unwrap().key.unwrap().0, 0x0D);
    assert_eq!(keys::parse("f5").unwrap().key.unwrap().0, 0x74);
    assert_eq!(keys::parse("F24").unwrap().key.unwrap().0, 0x87);
    assert_eq!(keys::parse("win").unwrap().key, None);
    assert_eq!(keys::parse("alt+tab").unwrap().text(), "alt+tab");
    for bad in [
        "",
        "ctrl+",
        "ctrl+ctrl+s",
        "a+b",
        "f25",
        "hyper+x",
        "ctrl++",
    ] {
        assert!(keys::parse(bad).is_err(), "{bad}");
    }
    let risky = |s: &str| keys::parse(s).unwrap().risky();
    assert!(risky("win+r"));
    assert!(risky("win"));
    assert!(risky("alt+f4"));
    assert!(risky("ctrl+shift+esc"));
    assert!(!risky("ctrl+s"));
    assert!(!risky("alt+tab"));
    assert!(keys::parse("ctrl+alt+delete").unwrap().forbidden());
    assert!(!keys::parse("ctrl+delete").unwrap().forbidden());
    assert!(keys::is_extended(0x25) && !keys::is_extended(0x41));
}

#[test]
fn grant_expires_by_count_and_time() {
    let t0 = Instant::now();
    let mut g = Grant::new(t0);
    assert!(g.valid_at(t0));
    g.actions = MAX_ACTIONS - 1;
    assert!(g.valid_at(t0));
    g.actions = MAX_ACTIONS;
    assert!(!g.valid_at(t0));
    let g = Grant::new(t0);
    assert!(g.valid_at(t0 + GRANT_TIME - Duration::from_secs(1)));
    assert!(!g.valid_at(t0 + GRANT_TIME));
}

#[test]
fn sensitive_fields_and_card_numbers() {
    let f = |pw: bool, name: &str| {
        sensitive_field(&Field {
            is_password: pw,
            name: name.into(),
        })
    };
    assert!(f(true, ""));
    assert!(f(false, "Password"));
    assert!(f(false, "Enter PIN"));
    assert!(f(false, "One-time code"));
    assert!(f(false, "رمز التحقق"));
    assert!(f(false, "كلمة المرور"));
    assert!(!f(false, "Search"));
    assert!(!f(false, "Shipping address"));
    assert!(!f(false, "Spinner"));
    assert!(has_card_number("4111 1111 1111 1111"));
    assert!(has_card_number("card: 4111-1111-1111-1111 exp"));
    assert!(has_card_number("5500005555555559"));
    assert!(!has_card_number("4111 1111 1111 1112"));
    assert!(!has_card_number("call 0770 123 4567"));
    assert!(!has_card_number("hello 2026"));
}

#[test]
fn takeover_needs_a_real_move() {
    assert!(!took_over(None, Some((5, 5))));
    assert!(!took_over(Some((100, 100)), Some((120, 110))));
    assert!(took_over(Some((100, 100)), Some((200, 100))));
}

#[test]
fn base64_matches_known_values() {
    assert_eq!(b64(b""), "");
    assert_eq!(b64(b"f"), "Zg==");
    assert_eq!(b64(b"fo"), "Zm8=");
    assert_eq!(b64(b"foobar"), "Zm9vYmFy");
}

#[test]
fn old_screenshots_are_dropped() {
    let shot = |n: u32| {
        let mut m = json!({ "role": "user", "content": [
            { "type": "text", "text": format!("{SHOT_LABEL} {n}") },
            { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,AA" } }
        ]});
        m["n"] = json!(n);
        m
    };
    let mut msgs = vec![
        json!({"role": "user", "content": "hi"}),
        shot(1),
        shot(2),
        shot(3),
    ];
    forget_old_images(&mut msgs, 1);
    assert!(msgs[1]["content"].is_string());
    assert!(msgs[2]["content"].is_string());
    assert_eq!(msgs[3]["content"][1]["type"], "image_url");
    assert_eq!(msgs[0]["content"], "hi");
}

#[test]
fn schemas_use_only_checked_keywords() {
    for t in TOOLS {
        let s = t.schema();
        assert_eq!(s["type"], "object");
        assert_eq!(s["additionalProperties"], false);
        for (_, p) in s["properties"].as_object().unwrap() {
            for k in p.as_object().unwrap().keys() {
                assert!(crate::tools::SCHEMA_KEYWORDS.contains(&k.as_str()), "{k}");
            }
        }
        assert_eq!(Tool::by_name(t.name()), Some(t));
    }
}

// ---------- the fake desktop ----------

#[derive(Default)]
struct Fake {
    lemon_rect: (i32, i32, i32, i32),
    lemon_front: AtomicBool,
    field: Mutex<Option<Field>>,
    cursor: Mutex<(i32, i32)>,
    log: Mutex<Vec<String>>,
    overlay: Mutex<Vec<bool>>,
    /// Tab moves the focus into a password field.
    tab_to_password: AtomicBool,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            lemon_rect: (1000, 0, 1920, 1080),
            ..Default::default()
        })
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl Desktop for Fake {
    fn capture(&self, max_side: u32) -> Result<Shot, String> {
        Ok(Shot {
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9],
            scale: Scale::fit(3840, 2160, max_side),
        })
    }
    fn is_lemon_at(&self, x: i32, y: i32) -> bool {
        let (l, t, r, b) = self.lemon_rect;
        x >= l && x < r && y >= t && y < b
    }
    fn foreground_is_lemon(&self) -> bool {
        self.lemon_front.load(Ordering::SeqCst)
    }
    fn focused_field(&self) -> Option<Field> {
        self.field.lock().unwrap().clone()
    }
    fn cursor(&self) -> Option<(i32, i32)> {
        Some(*self.cursor.lock().unwrap())
    }
    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        *self.cursor.lock().unwrap() = (x, y);
        self.log.lock().unwrap().push(format!("move {x} {y}"));
        Ok(())
    }
    fn click(&self, b: Button, double: bool) -> Result<(), String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("click {b:?} {double}"));
        Ok(())
    }
    fn wheel(&self, dx: i32, dy: i32) -> Result<(), String> {
        self.log.lock().unwrap().push(format!("wheel {dx} {dy}"));
        Ok(())
    }
    fn combo(&self, c: &keys::Combo) -> Result<(), String> {
        self.log.lock().unwrap().push(format!("keys {}", c.text()));
        Ok(())
    }
    fn type_char(&self, c: char) -> Result<(), String> {
        self.log.lock().unwrap().push(format!("char {c}"));
        if c == '\t' && self.tab_to_password.load(Ordering::SeqCst) {
            *self.field.lock().unwrap() = Some(Field {
                is_password: true,
                name: String::new(),
            });
        }
        Ok(())
    }
    fn overlay(&self, show: bool) {
        self.overlay.lock().unwrap().push(show);
    }
}

struct NoSearch;

impl Search for NoSearch {
    fn search<'a>(&'a self, _q: &'a str, _m: u32) -> BoxFut<'a, Vec<Hit>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Answers cards from a list (then `default`), keeping them.
struct Cards {
    answers: Mutex<VecDeque<bool>>,
    default: bool,
    seen: Mutex<Vec<Value>>,
    /// Like a real user: answering moves the mouse into Lemon and brings it to the front.
    user: Mutex<Option<Arc<Fake>>>,
}

impl Confirm for Cards {
    fn ask(&self, card: Value) -> BoxFut<'_, bool> {
        if let Some(f) = self.user.lock().unwrap().as_ref() {
            *f.cursor.lock().unwrap() = (1500, 900);
            f.lemon_front.store(true, Ordering::SeqCst);
        }
        self.seen.lock().unwrap().push(card);
        let a = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(self.default);
        Box::pin(async move { Ok(a) })
    }
}

fn cards(default: bool) -> Arc<Cards> {
    Arc::new(Cards {
        answers: Mutex::new(VecDeque::new()),
        default,
        seen: Mutex::new(Vec::new()),
        user: Mutex::new(None),
    })
}

fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("lemon-screen-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ctx(cards: Arc<Cards>) -> Ctx {
    Ctx {
        conversation_id: format!("screen-{}", uuid::Uuid::new_v4()),
        search: Arc::new(NoSearch),
        confirm: cards,
        reminders_dir: temp_dir(),
        now: LocalTime::now(),
        tainted: Default::default(),
        pc: None,
    }
}

async fn call(ctx: &Ctx, tool: Tool, args: Value) -> Result<Done, ToolError> {
    run(tool, ctx, &args).await
}

// ---------- the task ----------

#[tokio::test]
async fn one_grant_card_then_actions_run_and_are_journaled() {
    let fake = Fake::new();
    let cards = cards(true);
    let c = ctx(cards.clone());
    let dir = temp_dir();
    let _g = begin(&c.conversation_id, true, fake.clone(), &dir);
    // No screenshot yet: no coordinates.
    let e = call(&c, Tool::Click, json!({"x": 10, "y": 10}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "no_screenshot");
    let shot = call(&c, Tool::Screenshot, json!({})).await.unwrap();
    let v: Value = serde_json::from_str(&shot.content).unwrap();
    assert_eq!(v["image"]["width"], 1568);
    assert_eq!(v["screen"]["width"], 3840);
    assert!(c.tainted.load(Ordering::SeqCst));
    call(&c, Tool::Click, json!({"x": 100, "y": 200, "double": true}))
        .await
        .unwrap();
    call(&c, Tool::TypeText, json!({"text": "hi\n"}))
        .await
        .unwrap();
    call(&c, Tool::PressKeys, json!({"keys": "ctrl+s"}))
        .await
        .unwrap();
    call(&c, Tool::Scroll, json!({"dy": 3})).await.unwrap();
    // One card for the whole task.
    let seen = cards.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["name"], "screen_control");
    assert_eq!(*fake.overlay.lock().unwrap(), [true]);
    let log = fake.log();
    assert_eq!(log[0], "move 246 491"); // (100.5, 200.5) * 3840/1568
    assert_eq!(log[1], "click Left true");
    assert_eq!(&log[2..5], ["char h", "char i", "char \n"]);
    assert_eq!(log[5], "keys ctrl+s");
    assert_eq!(log[6], "wheel 0 3");
    let journal = std::fs::read_to_string(dir.join(JOURNAL_FILE)).unwrap();
    assert_eq!(journal.lines().count(), 5);
    assert!(journal.contains(r#""op":"type""#) && journal.contains(r#""chars":3"#));
    assert!(!journal.contains("hi"), "typed text is not journaled");
}

#[tokio::test]
async fn refuses_lemon_window_passwords_and_cards() {
    let fake = Fake::new();
    let c = ctx(cards(true));
    let _g = begin(&c.conversation_id, true, fake.clone(), &temp_dir());
    call(&c, Tool::Screenshot, json!({})).await.unwrap();
    // x 500 of 1568 → 1224 px: inside Lemon's rect (1000..1920).
    for (tool, args) in [
        (Tool::Click, json!({"x": 500, "y": 100})),
        (Tool::MoveMouse, json!({"x": 500, "y": 100})),
        (Tool::Scroll, json!({"x": 500, "y": 100, "dy": 1})),
    ] {
        let e = call(&c, tool, args).await.err().unwrap();
        assert_eq!(e.code, "lemon_window", "{}", tool.name());
    }
    // Scroll where the pointer is: refused when the pointer is on Lemon.
    *fake.cursor.lock().unwrap() = (1500, 500);
    // (also the user "moved" the mouse there, so reset Lemon's last position first)
    let task = task(&c.conversation_id).unwrap();
    task.st().last_cursor = Some((1500, 500));
    let e = call(&c, Tool::Scroll, json!({"dy": 1}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "lemon_window");
    // Keys and typing while Lemon is in front (its cards could be answered).
    fake.lemon_front.store(true, Ordering::SeqCst);
    for (tool, args) in [
        (Tool::TypeText, json!({"text": "x"})),
        (Tool::PressKeys, json!({"keys": "enter"})),
    ] {
        assert_eq!(
            call(&c, tool, args).await.err().unwrap().code,
            "lemon_window"
        );
    }
    fake.lemon_front.store(false, Ordering::SeqCst);
    // Password field.
    *fake.field.lock().unwrap() = Some(Field {
        is_password: true,
        name: String::new(),
    });
    let e = call(&c, Tool::TypeText, json!({"text": "secret"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "sensitive");
    *fake.field.lock().unwrap() = Some(Field {
        is_password: false,
        name: "Verification code".into(),
    });
    assert_eq!(
        call(&c, Tool::TypeText, json!({"text": "123456"}))
            .await
            .err()
            .unwrap()
            .code,
        "sensitive"
    );
    // Tab moves the focus into a password box: typing stops right there.
    *fake.field.lock().unwrap() = None;
    fake.tab_to_password.store(true, Ordering::SeqCst);
    let e = call(&c, Tool::TypeText, json!({"text": "user\tsecret"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "sensitive");
    let typed: String = fake
        .log()
        .iter()
        .filter_map(|l| l.strip_prefix("char "))
        .collect();
    assert_eq!(typed, "user\t");
    fake.log.lock().unwrap().clear();
    *fake.field.lock().unwrap() = None;
    let e = call(&c, Tool::TypeText, json!({"text": "4111 1111 1111 1111"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "sensitive");
    assert_eq!(
        call(&c, Tool::PressKeys, json!({"keys": "ctrl+alt+delete"}))
            .await
            .err()
            .unwrap()
            .code,
        "forbidden_keys"
    );
    assert!(
        fake.log()
            .iter()
            .all(|l| !l.starts_with("click") && !l.starts_with("char") && !l.starts_with("keys"))
    );
}

#[tokio::test]
async fn risky_keys_get_their_own_card() {
    let fake = Fake::new();
    let cards = cards(true);
    cards.answers.lock().unwrap().extend([true, false]); // grant yes, win+r no
    *cards.user.lock().unwrap() = Some(fake.clone());
    let c = ctx(cards.clone());
    let _g = begin(&c.conversation_id, true, fake.clone(), &temp_dir());
    let e = call(&c, Tool::PressKeys, json!({"keys": "win+r"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "declined");
    // Approved: sent although the user's answer moved the mouse and Lemon is in front.
    call(&c, Tool::PressKeys, json!({"keys": "win+r"}))
        .await
        .unwrap();
    let seen = cards.seen.lock().unwrap().clone();
    assert_eq!(seen.iter().filter(|c| c["name"] == "press_keys").count(), 2);
    assert_eq!(
        seen.iter()
            .filter(|c| c["name"] == "screen_control")
            .count(),
        1
    );
    assert_eq!(fake.log(), ["keys win+r"]);
    // alt+f4 with Lemon in front would close Lemon: refused even after its card.
    let e = call(&c, Tool::PressKeys, json!({"keys": "alt+f4"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "lemon_window");
    // Ordinary keys stay refused while Lemon is in front.
    let e = call(&c, Tool::PressKeys, json!({"keys": "enter"}))
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "lemon_window");
    assert_eq!(fake.log(), ["keys win+r"]);
}

#[tokio::test]
async fn declined_grant_stops_the_turn_and_grant_runs_out() {
    let fake = Fake::new();
    let cards = cards(false);
    let c = ctx(cards.clone());
    let _g = begin(&c.conversation_id, true, fake.clone(), &temp_dir());
    assert_eq!(
        call(&c, Tool::Screenshot, json!({}))
            .await
            .err()
            .unwrap()
            .code,
        "declined"
    );
    assert_eq!(
        call(&c, Tool::Screenshot, json!({}))
            .await
            .err()
            .unwrap()
            .code,
        "declined"
    );
    assert_eq!(cards.seen.lock().unwrap().len(), 1, "asked once");

    // A grant used up asks again.
    let cards = self::cards(true);
    let c = ctx(cards.clone());
    let _g = begin(&c.conversation_id, true, fake.clone(), &temp_dir());
    for _ in 0..MAX_ACTIONS {
        call(&c, Tool::PressKeys, json!({"keys": "a"}))
            .await
            .unwrap();
    }
    assert_eq!(cards.seen.lock().unwrap().len(), 1);
    call(&c, Tool::PressKeys, json!({"keys": "a"}))
        .await
        .unwrap();
    assert_eq!(
        cards.seen.lock().unwrap().len(),
        2,
        "a new card after {MAX_ACTIONS} actions"
    );
}

#[tokio::test]
async fn needs_vision_takeover_and_stop() {
    let fake = Fake::new();
    let c = ctx(cards(true));
    let g = begin(&c.conversation_id, false, fake.clone(), &temp_dir());
    assert_eq!(
        call(&c, Tool::Screenshot, json!({}))
            .await
            .err()
            .unwrap()
            .code,
        "needs_vision"
    );
    drop(g);
    assert!(!active(&c.conversation_id));
    assert_eq!(
        call(&c, Tool::Screenshot, json!({}))
            .await
            .err()
            .unwrap()
            .code,
        "unknown_tool"
    );

    // The user moves the mouse: stop.
    let c = ctx(cards(true));
    let _g = begin(&c.conversation_id, true, fake.clone(), &temp_dir());
    call(&c, Tool::PressKeys, json!({"keys": "a"}))
        .await
        .unwrap();
    *fake.cursor.lock().unwrap() = (300, 300);
    assert_eq!(
        call(&c, Tool::PressKeys, json!({"keys": "a"}))
            .await
            .err()
            .unwrap()
            .code,
        "user_takeover"
    );
    assert!(stopped(&c.conversation_id));
    assert_eq!(
        call(&c, Tool::PressKeys, json!({"keys": "a"}))
            .await
            .err()
            .unwrap()
            .code,
        "stopped"
    );

    // The stop button.
    let c = ctx(cards(true));
    let _g = begin(&c.conversation_id, true, fake.clone(), &temp_dir());
    *fake.cursor.lock().unwrap() = (0, 0);
    call(&c, Tool::PressKeys, json!({"keys": "a"}))
        .await
        .unwrap();
    // (stop_all would also stop the other tests' tasks running in parallel)
    task(&c.conversation_id).unwrap().stop();
    assert_eq!(
        call(&c, Tool::TypeText, json!({"text": "x"}))
            .await
            .err()
            .unwrap()
            .code,
        "stopped"
    );
    assert_eq!(fake.overlay.lock().unwrap().last(), Some(&false));
}

// ---------- the loop: the image reaches the model ----------

struct Script {
    rounds: Mutex<VecDeque<Vec<ChatEvent>>>,
    seen: Mutex<Vec<ChatRequest>>,
}

impl Engine for Script {
    fn kind(&self) -> EngineKind {
        EngineKind::Llama
    }
    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn ensure_running<'a>(&'a self, _m: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn chat_stream(&self, req: ChatRequest) -> BoxFut<'_, ChatStream> {
        self.seen.lock().unwrap().push(req);
        let evs = self.rounds.lock().unwrap().pop_front().unwrap_or_else(|| {
            vec![
                ChatEvent::Content {
                    text: "done".into(),
                },
                done(),
            ]
        });
        Box::pin(async move { Ok(stream::iter(evs.into_iter().map(Ok)).boxed()) })
    }
    fn embed<'a>(&'a self, _m: &'a str, _i: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async { Ok(EngineStatus::default()) })
    }
}

fn done() -> ChatEvent {
    ChatEvent::Done {
        finish_reason: None,
        usage: None,
        timings: None,
    }
}

fn tool_call(id: &str, name: &str, args: &str) -> Vec<ChatEvent> {
    vec![
        ChatEvent::ToolCalls {
            calls: json!([{ "index": 0, "id": id, "function": { "name": name, "arguments": args } }]),
        },
        done(),
    ]
}

#[tokio::test]
async fn screenshot_goes_to_the_model_as_a_user_image_message() {
    let fake = Fake::new();
    let c = ctx(cards(true));
    let _g = begin(&c.conversation_id, true, fake, &temp_dir());
    let engine = Arc::new(Script {
        rounds: Mutex::new(VecDeque::from([
            tool_call("a", "screenshot", "{}"),
            tool_call("b", "screenshot", "{}"),
        ])),
        seen: Mutex::new(Vec::new()),
    });
    let (tx, mut rx) = mpsc::channel(256);
    let req = ChatRequest {
        model: "m.gguf".into(),
        messages: vec![json!({"role": "user", "content": "open notepad"})],
        ..Default::default()
    };
    run_turn(engine.clone(), req, &c, &tx).await.unwrap();
    drop(tx);
    let mut trace = Value::Null;
    while let Some(v) = rx.recv().await {
        if v["type"] == "tool_trace" {
            trace = v["messages"].clone();
        }
    }
    let seen = engine.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    // The screen tools are offered.
    let names: Vec<String> = seen[0]
        .tools
        .as_ref()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["function"]["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.iter().any(|n| n == "screenshot") && names.iter().any(|n| n == "press_keys"));
    // Round 2: assistant, tool, then the image as a user message.
    let m = &seen[1].messages;
    let n = m.len();
    assert_eq!(m[n - 2]["role"], "tool");
    assert_eq!(m[n - 1]["role"], "user");
    assert_eq!(m[n - 1]["content"][1]["type"], "image_url");
    assert!(
        m[n - 1]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,")
    );
    // The user's request is repeated (it survives when old turns are dropped to fit).
    assert!(
        m[n - 1]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("«open notepad»")
    );
    // Round 3: only the newest screenshot keeps its image.
    let m = &seen[2].messages;
    let images = m
        .iter()
        .filter(|x| x["content"][1]["type"] == "image_url")
        .count();
    assert_eq!(images, 1);
    assert_eq!(m.last().unwrap()["content"][1]["type"], "image_url");
    // The saved trace holds no image.
    assert!(!trace.to_string().contains("base64"));
}

#[tokio::test]
async fn screen_tools_are_unknown_without_the_switch() {
    let c = ctx(cards(true));
    let engine = Arc::new(Script {
        rounds: Mutex::new(VecDeque::from([tool_call(
            "a",
            "click",
            r#"{"x":1,"y":1}"#,
        )])),
        seen: Mutex::new(Vec::new()),
    });
    let (tx, mut rx) = mpsc::channel(256);
    let req = ChatRequest {
        model: "m".into(),
        messages: vec![json!({"role":"user","content":"x"})],
        ..Default::default()
    };
    run_turn(engine.clone(), req, &c, &tx).await.unwrap();
    drop(tx);
    let mut codes = Vec::new();
    while let Some(v) = rx.recv().await {
        if v["type"] == "tool_result" {
            codes.push(v["code"].clone());
        }
    }
    assert_eq!(codes, [json!("unknown_tool")]);
    let names = engine.seen.lock().unwrap()[0]
        .tools
        .as_ref()
        .unwrap()
        .to_string();
    assert!(!names.contains("screenshot"));
}

// ---------- real desktop (ignored) ----------

/// Captures the real primary screen to a temp JPEG, checks it, deletes it.
#[cfg(windows)]
#[test]
#[ignore]
fn real_screenshot_to_temp_file() {
    let shot = super::win::Win.capture(MAX_SIDE).expect("capture");
    let s = shot.scale;
    println!(
        "screen {}x{} → shot {}x{}, {} bytes",
        s.screen_w,
        s.screen_h,
        s.shot_w,
        s.shot_h,
        shot.jpeg.len()
    );
    assert!(s.shot_w.max(s.shot_h) <= MAX_SIDE);
    assert_eq!(&shot.jpeg[..2], &[0xFF, 0xD8], "JPEG start");
    assert_eq!(&shot.jpeg[shot.jpeg.len() - 2..], &[0xFF, 0xD9], "JPEG end");
    assert!(shot.jpeg.len() > 10_000);
    let f = std::env::temp_dir().join(format!("lemon-shot-{}.jpg", uuid::Uuid::new_v4()));
    std::fs::write(&f, &shot.jpeg).unwrap();
    let len = std::fs::metadata(&f).unwrap().len();
    std::fs::remove_file(&f).unwrap();
    assert_eq!(len as usize, shot.jpeg.len());
    // The cursor and a point check work too (no input is sent).
    let d = super::win::Win;
    assert!(d.cursor().is_some());
    let _ = d.is_lemon_at(0, 0);
    let _ = d.focused_field();
}

/// The stop window opens and closes (no input is sent).
#[cfg(windows)]
#[test]
#[ignore]
fn real_overlay_opens_and_closes() {
    super::overlay::set(true);
    let t = Instant::now();
    while !super::overlay::is_open() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(super::overlay::is_open());
    // Our own window counts as Lemon's for the click refusal.
    std::thread::sleep(Duration::from_millis(300));
    super::overlay::set(false);
    let t = Instant::now();
    while super::overlay::is_open() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!super::overlay::is_open());
}
