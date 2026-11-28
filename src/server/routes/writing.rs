//! «الكتابة»: the user's own prompt templates (the built-in ones are in
//! `ui/features/writing/templates.json`), kept in `<data dir>\writing-templates.json`.
//! See `docs/API.md`.

use axum::{Json, Router, extract::State, routing::get};
use serde::{Deserialize, Serialize};

use crate::config::write_atomic;
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

pub const FILE_NAME: &str = "writing-templates.json";
pub const MAX_TEMPLATES: usize = 100;
pub const MAX_TITLE: usize = 100;
pub const MAX_TEXT: usize = 8000;

pub fn router() -> Router<AppState> {
    Router::new().route("/writing/templates", get(list).put(save))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Template {
    pub id: String,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Templates {
    pub templates: Vec<Template>,
}

/// The saved list; a missing or broken file is an empty list.
pub fn load(file: &std::path::Path) -> Templates {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The list checked: at most [`MAX_TEMPLATES`], each with an id, a title and a text within limits.
pub fn checked(t: Templates) -> Result<Templates, String> {
    if t.templates.len() > MAX_TEMPLATES {
        return Err(format!("at most {MAX_TEMPLATES} templates"));
    }
    for x in &t.templates {
        let id_ok = !x.id.is_empty()
            && x.id.len() <= 64
            && x.id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !id_ok {
            return Err("bad template id".into());
        }
        if x.title.trim().is_empty() || x.title.chars().count() > MAX_TITLE {
            return Err(format!("a title must have 1 to {MAX_TITLE} characters"));
        }
        if x.text.trim().is_empty() || x.text.chars().count() > MAX_TEXT {
            return Err(format!("a text must have 1 to {MAX_TEXT} characters"));
        }
    }
    Ok(t)
}

async fn list(State(s): State<AppState>) -> Json<Templates> {
    Json(load(&s.paths.data_dir.join(FILE_NAME)))
}

async fn save(State(s): State<AppState>, Json(t): Json<Templates>) -> ApiResult<Json<Templates>> {
    let t = checked(t).map_err(|e| ApiError::bad_request(e).with_code("bad_template"))?;
    write_atomic(
        &s.paths.data_dir.join(FILE_NAME),
        &serde_json::to_vec_pretty(&t).map_err(anyhow::Error::from)?,
    )?;
    Ok(Json(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(id: &str, title: &str, text: &str) -> Templates {
        Templates {
            templates: vec![Template {
                id: id.into(),
                title: title.into(),
                text: text.into(),
            }],
        }
    }

    #[test]
    fn templates_are_checked() {
        assert!(checked(one("u-1", "رسالة", "نص")).is_ok());
        assert!(checked(one("", "a", "b")).is_err());
        assert!(checked(one("a b", "a", "b")).is_err());
        assert!(checked(one("a", " ", "b")).is_err());
        assert!(checked(one("a", "t", &"x".repeat(MAX_TEXT + 1))).is_err());
        let many = Templates {
            templates: vec![one("a", "t", "x").templates[0].clone(); MAX_TEMPLATES + 1],
        };
        assert!(checked(many).is_err());
    }

    #[test]
    fn a_missing_or_broken_file_is_empty() {
        let d = std::env::temp_dir().join(format!("lemon-writing-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(load(&d.join(FILE_NAME)).templates.is_empty());
        std::fs::write(d.join(FILE_NAME), b"{oops").unwrap();
        assert!(load(&d.join(FILE_NAME)).templates.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
