//! `amount_in_words`: the vendored tafqit crate (InstaConvert `crates/tafqit`,
//! see `vendor/fk-tafqit/SOURCE`), in-process, no confirmation.

use ::tafqit::{Error, Lang, Opts, Unit};
use serde_json::{Value, json};

use super::{Done, ToolError};

/// Words for `number` (digits as text) in `currency` (ISO code or tafqit unit id; none = plain number).
pub fn words(number: &str, currency: Option<&str>, lang: Lang) -> Result<String, ToolError> {
    let unit = match currency.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => {
            Unit::find(c)
                .ok_or_else(|| ToolError::new("bad_arguments", format!("unknown currency `{c}`")))?
                .id
        }
        None => "none",
    };
    ::tafqit::tafqit(
        number,
        unit,
        &Opts {
            lang,
            ..Default::default()
        },
    )
    .map_err(|e| {
        let why = match e {
            Error::Invalid => "not a number (use digits, e.g. 1500.75; no negative numbers)",
            Error::TooLarge => "the number is too large (at most 15 digits before the point)",
            Error::TooManyDecimals => "too many decimals",
            Error::FractionNotSupported => "this unit has no fractions",
            Error::UnknownUnit => "unknown currency",
            Error::NoLanguageForms => "this currency has no words in that language",
        };
        ToolError::new("bad_arguments", why)
    })
}

pub fn run(args: &Value) -> Result<Done, ToolError> {
    let number = match &args["number"] {
        Value::String(s) => s.clone(),
        n => n.to_string(),
    };
    let lang = if args["lang"] == "en" {
        Lang::En
    } else {
        Lang::Ar
    };
    let currency = args.get("currency").and_then(Value::as_str);
    let text = words(&number, currency, lang)?;
    Ok(Done {
        content: json!({ "words": text }).to_string(),
        ui: json!({ "number": number, "currency": currency, "words": text }),
    })
}
