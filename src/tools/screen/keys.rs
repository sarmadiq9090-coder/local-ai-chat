//! `press_keys` combos: "ctrl+s", "alt+tab", "enter", "win" — modifiers then at
//! most one key, joined by `+`. Pure (Windows virtual-key codes, no input sent),
//! so the parser and the safety rules are unit-tested.

/// A modifier key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mod {
    Ctrl,
    Shift,
    Alt,
    Win,
}

impl Mod {
    pub fn vk(self) -> u16 {
        match self {
            Mod::Ctrl => 0x11,  // VK_CONTROL
            Mod::Shift => 0x10, // VK_SHIFT
            Mod::Alt => 0x12,   // VK_MENU
            Mod::Win => 0x5B,   // VK_LWIN
        }
    }
}

/// One combo: modifiers (sorted, no repeats) and the key (`None` = modifiers only, e.g. "win").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub mods: Vec<Mod>,
    /// (virtual-key code, the name as written in [`KEYS`] or the letter/digit).
    pub key: Option<(u16, String)>,
}

/// Named keys → virtual-key code.
const KEYS: &[(&str, u16)] = &[
    ("enter", 0x0D),
    ("return", 0x0D),
    ("esc", 0x1B),
    ("escape", 0x1B),
    ("tab", 0x09),
    ("space", 0x20),
    ("backspace", 0x08),
    ("delete", 0x2E),
    ("del", 0x2E),
    ("insert", 0x2D),
    ("home", 0x24),
    ("end", 0x23),
    ("pageup", 0x21),
    ("pgup", 0x21),
    ("pagedown", 0x22),
    ("pgdn", 0x22),
    ("up", 0x26),
    ("down", 0x28),
    ("left", 0x25),
    ("right", 0x27),
    ("menu", 0x5D), // the context-menu key
];

/// Keys whose code is "extended" for `SendInput` (KEYEVENTF_EXTENDEDKEY).
pub fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5D)
}

fn modifier(s: &str) -> Option<Mod> {
    Some(match s {
        "ctrl" | "control" => Mod::Ctrl,
        "shift" => Mod::Shift,
        "alt" => Mod::Alt,
        "win" | "windows" | "super" | "meta" => Mod::Win,
        _ => return None,
    })
}

fn key(s: &str) -> Option<u16> {
    if let Some(&(_, vk)) = KEYS.iter().find(|(n, _)| *n == s) {
        return Some(vk);
    }
    let b = s.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) {
        return Some(u16::from(b[0].to_ascii_uppercase()));
    }
    let n: u16 = s.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&n).then_some(0x70 + n - 1) // VK_F1..VK_F24
}

/// Parses one combo ("Ctrl+Shift+S" = "ctrl+shift+s"). The error says what is wrong.
pub fn parse(s: &str) -> Result<Combo, String> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err("no keys".into());
    }
    let mut mods = Vec::new();
    let mut key_part: Option<(u16, String)> = None;
    for part in s.split('+').map(str::trim) {
        if part.is_empty() {
            return Err(format!(
                "`{s}`: empty part (the plus key itself is not supported)"
            ));
        }
        if key_part.is_some() {
            return Err(format!("`{s}`: only one key after the modifiers"));
        }
        if let Some(m) = modifier(part) {
            if mods.contains(&m) {
                return Err(format!("`{s}`: `{part}` twice"));
            }
            mods.push(m);
        } else if let Some(vk) = key(part) {
            key_part = Some((vk, part.to_string()));
        } else {
            return Err(format!(
                "`{part}` is not a key; use letters, digits, f1..f24, enter, esc, tab, space, \
                 backspace, delete, home, end, pageup, pagedown, up, down, left, right"
            ));
        }
    }
    mods.sort();
    Ok(Combo {
        mods,
        key: key_part,
    })
}

impl Combo {
    fn has(&self, m: Mod) -> bool {
        self.mods.contains(&m)
    }

    fn key_name(&self) -> Option<&str> {
        self.key.as_ref().map(|(_, n)| n.as_str())
    }

    /// The canonical text, e.g. "ctrl+shift+s".
    pub fn text(&self) -> String {
        let mut parts: Vec<&str> = self
            .mods
            .iter()
            .map(|m| match m {
                Mod::Ctrl => "ctrl",
                Mod::Shift => "shift",
                Mod::Alt => "alt",
                Mod::Win => "win",
            })
            .collect();
        if let Some(k) = self.key_name() {
            parts.push(k);
        }
        parts.join("+")
    }

    /// Never sent: the secure attention sequence (Windows ignores it anyway).
    pub fn forbidden(&self) -> bool {
        self.has(Mod::Ctrl)
            && self.has(Mod::Alt)
            && self.key.as_ref().is_some_and(|(vk, _)| *vk == 0x2E)
    }

    /// Acts on the whole desktop whatever window is in front (the Windows key,
    /// ctrl+shift+esc), so it may go after its card while Lemon is in front.
    pub fn global(&self) -> bool {
        let k = self.key.as_ref().map(|(vk, _)| *vk);
        self.has(Mod::Win) || (self.has(Mod::Ctrl) && self.has(Mod::Shift) && k == Some(0x1B))
    }

    /// Needs its own card even under a grant: anything with the Windows key (Run,
    /// Start, lock, ...), alt+f4 (closes the app in front) and ctrl+shift+esc
    /// (Task Manager).
    pub fn risky(&self) -> bool {
        let k = self.key.as_ref().map(|(vk, _)| *vk);
        self.has(Mod::Win)
            || (self.has(Mod::Alt) && k == Some(0x73))
            || (self.has(Mod::Ctrl) && self.has(Mod::Shift) && k == Some(0x1B))
    }
}
