//! `create_reminder`: after a confirmation card («إنشاء تذكير: …») writes one
//! RFC 5545 VEVENT to `Documents\Lemon\Reminders\<date>-<slug>.ics`, in the form
//! Remember Me's `fromICS` reads (`src/data/interchange.js` in the Remember Me
//! repo): UID, DTSTAMP (UTC), DTSTART as a floating local time (Remember Me
//! reads a time without a zone as local), DURATION:PT15M, SUMMARY and an RRULE
//! from the subset it understands. Lemon never writes into Remember Me's data;
//! the user imports the file (Remember Me ▸ استيراد ▸ choose the file).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Ctx, Done, ToolError};

/// A local calendar date and time (no zone).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl LocalTime {
    /// `2026-12-01T09:30` (what the model is told and writes back).
    pub fn iso(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }

    /// iCalendar form, `20261201T093000`.
    pub fn ics(&self) -> String {
        format!(
            "{:04}{:02}{:02}T{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// The PC's local time now.
    #[cfg(windows)]
    pub fn now() -> Self {
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: SYSTEMTIME is plain data; GetLocalTime fills it.
        let mut t = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut t) };
        Self {
            year: t.wYear,
            month: t.wMonth as u8,
            day: t.wDay as u8,
            hour: t.wHour as u8,
            minute: t.wMinute as u8,
            second: t.wSecond as u8,
        }
    }

    #[cfg(not(windows))]
    pub fn now() -> Self {
        utc_now()
    }
}

fn is_leap(y: u16) -> bool {
    (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400)
}

fn days_in_month(y: u16, m: u8) -> u8 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `YYYY-MM-DDTHH:MM` or `YYYY-MM-DDTHH:MM:SS` (a space instead of `T` is
/// accepted), a real calendar date.
pub fn parse_when(s: &str) -> Option<LocalTime> {
    let s = s.trim();
    let b = s.as_bytes();
    if !(b.len() == 16 || b.len() == 19) || !b.is_ascii() {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u16> {
        let part = &s[r];
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    if b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') || b[13] != b':' {
        return None;
    }
    let second = if b.len() == 19 {
        if b[16] != b':' {
            return None;
        }
        num(17..19)?
    } else {
        0
    };
    let t = LocalTime {
        year: num(0..4)?,
        month: num(5..7)? as u8,
        day: num(8..10)? as u8,
        hour: num(11..13)? as u8,
        minute: num(14..16)? as u8,
        second: second as u8,
    };
    let ok = (1970..=9999).contains(&t.year)
        && (1..=12).contains(&t.month)
        && t.day >= 1
        && t.day <= days_in_month(t.year, t.month)
        && t.hour < 24
        && t.minute < 60
        && t.second < 60;
    ok.then_some(t)
}

/// UTC now from the system clock (for DTSTAMP).
pub fn utc_now() -> LocalTime {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    from_unix(secs)
}

/// Seconds since 1970 (UTC) as a calendar time (Howard Hinnant's algorithm).
pub fn from_unix(secs: i64) -> LocalTime {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    LocalTime {
        year: year as u16,
        month: month as u8,
        day: day as u8,
        hour: (rem / 3600) as u8,
        minute: (rem % 3600 / 60) as u8,
        second: (rem % 60) as u8,
    }
}

/// The repeat values and their RRULE (the subset Remember Me's `fromICS` maps
/// back to the same repeat: daily, weekly, monthly, yearly).
pub fn rrule(repeat: &str) -> Option<&'static str> {
    match repeat {
        "daily" => Some("FREQ=DAILY"),
        "weekly" => Some("FREQ=WEEKLY"),
        "monthly" => Some("FREQ=MONTHLY"),
        "yearly" => Some("FREQ=YEARLY"),
        _ => None,
    }
}

/// TEXT escaping (RFC 5545 3.3.11), as Remember Me's `icsText`.
pub fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\\n")
        .replace(['\n', '\r'], "\\n")
}

/// Lines longer than 75 octets are folded with CRLF + space, never inside a
/// UTF-8 character (RFC 5545 3.1; same rule as Remember Me's `fold`).
pub fn fold(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in line.chars() {
        let limit = if out.is_empty() { 75 } else { 74 };
        if cur.len() + ch.len_utf8() > limit {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
    }
    out.push(cur);
    out.join("\r\n ")
}

/// The whole `.ics` file for one reminder.
pub fn ics(
    uid: &str,
    stamp_utc: &LocalTime,
    title: &str,
    when: &LocalTime,
    repeat: &str,
) -> String {
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//FastKiwi//Lemon//AR".into(),
        "CALSCALE:GREGORIAN".into(),
        "BEGIN:VEVENT".into(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{}Z", stamp_utc.ics()),
        format!("DTSTART:{}", when.ics()),
        "DURATION:PT15M".into(),
        format!("SUMMARY:{}", escape(title.trim())),
    ];
    if let Some(r) = rrule(repeat) {
        lines.push(format!("RRULE:{r}"));
    }
    lines.push("END:VEVENT".into());
    lines.push("END:VCALENDAR".into());
    lines
        .iter()
        .map(|l| fold(l))
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n"
}

/// A file-name part from the title: letters (Arabic too) and digits, `-` between words.
pub fn slug(title: &str) -> String {
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let s: String = words.join("-").chars().take(40).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "reminder".into() } else { s }
}

/// `Documents\Lemon\Reminders` (with `LOCALAI_DATA_DIR`: `<that folder>\Lemon\Reminders`).
pub fn reminders_dir() -> PathBuf {
    if let Some(root) = std::env::var_os(crate::config::DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(root).join("Lemon").join("Reminders");
    }
    dirs::document_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_default()
        .join("Lemon")
        .join("Reminders")
}

/// Writes `dir\<name>.ics`, or `<name>-2.ics`, `-3`… The file is created with
/// create-new, so two reminders with the same name never overwrite each other,
/// even when they are written at the same moment.
pub fn write_new(dir: &Path, name: &str, text: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    for n in 1u32.. {
        let file = if n == 1 {
            format!("{name}.ics")
        } else {
            format!("{name}-{n}.ics")
        };
        let path = dir.join(file);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(text).and_then(|()| f.sync_all()) {
                    drop(f);
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("the counter does not run out")
}

/// An ASCII control character other than tab (newline, NUL, escape, DEL…).
pub fn has_control_chars(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_control() && c != '\u{9}')
}

pub async fn run(ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    for field in ["title", "when", "repeat"] {
        if args
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(has_control_chars)
        {
            return Err(ToolError::new(
                "bad_arguments",
                format!("{field}: control characters are not allowed"),
            ));
        }
    }
    let title = args["title"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if title.is_empty() {
        return Err(ToolError::new("bad_arguments", "title: empty"));
    }
    let when_raw = args["when"].as_str().unwrap_or_default();
    let when = parse_when(when_raw).ok_or_else(|| {
        ToolError::new(
            "bad_arguments",
            "when: expected a real local date and time, YYYY-MM-DDTHH:MM",
        )
    })?;
    let repeat = args.get("repeat").and_then(Value::as_str).unwrap_or("none");
    // Remember Me skips a one-time item in the past on import, so refuse it here.
    if repeat == "none" && when < ctx.now {
        return Err(ToolError::new(
            "past_time",
            format!(
                "when: {} is in the past (now is {})",
                when.iso(),
                ctx.now.iso()
            ),
        ));
    }
    super::ask_user(
        ctx,
        json!({
            "name": "create_reminder",
            "title": title,
            "when": when.iso(),
            "repeat": repeat,
        }),
        "the user did not want this reminder",
    )
    .await?;
    let uid = format!("{}@lemon.fastkiwi.app", uuid::Uuid::new_v4());
    let text = ics(&uid, &utc_now(), &title, &when, repeat);
    let dir = ctx.reminders_dir.clone();
    let name = format!(
        "{:04}-{:02}-{:02}-{}",
        when.year,
        when.month,
        when.day,
        slug(&title)
    );
    let path = tokio::task::spawn_blocking(move || -> anyhow::Result<PathBuf> {
        std::fs::create_dir_all(&dir)?;
        Ok(write_new(&dir, &name, text.as_bytes())?)
    })
    .await
    .map_err(|e| ToolError::new("write_error", e.to_string()))?
    .map_err(|e| ToolError::new("write_error", format!("cannot write the file: {e:#}")))?;
    Ok(Done {
        content: json!({
            "created": path,
            "note": "The reminder file was saved. Tell the user to import it in Remember Me (Import, then choose the file); Lemon does not add it by itself.",
        })
        .to_string(),
        ui: json!({
            "path": path,
            "folder": ctx.reminders_dir,
            "title": title,
            "when": when.iso(),
            "repeat": repeat,
        }),
    })
}
