//! The Kiwi tool `generate_image(prompt, size?, steps?)`: offered only when image
//! generation is ready on this PC ([`ready`]). The first call in a chat asks the user
//! (the chat model is stopped while drawing); later calls in that chat don't.
//! The image goes to the UI as a file (`path`), never to the model: the model gets a
//! short text.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};

use crate::tools::{Ctx, Done, ToolError, write::Llm};

pub const NAME: &str = "generate_image";

pub const DESCRIPTION: &str = "Draw a picture with the local image model and show it in the chat. \
Use it only when the user asks for a picture, drawing or image. `prompt` is a short English \
description of the picture (subject, style, setting). Never draw sexual or nude content \
involving a child or minor, or a sexual or nude image of a real, identifiable person: refuse \
such requests instead of calling the tool. The chat model is paused while drawing.";

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "prompt": { "type": "string", "minLength": 2, "maxLength": 1000,
                        "description": "English description of the picture" },
            "size": { "type": "string", "enum": ["square", "portrait", "landscape"] },
            "steps": { "type": "integer", "minimum": 1, "maximum": 12,
                       "description": "leave it out: the image model's own default is best" }
        },
        "required": ["prompt"],
        "additionalProperties": false
    })
}

/// The engine and an image model are there: offer the tool (a model that doesn't fit this
/// PC's mode answers `imagegen_model_missing` when called).
pub fn ready() -> bool {
    let Some(s) = super::APP.get() else {
        return false;
    };
    super::engine_dir().join(super::CLI_EXE).is_file()
        && super::MODELS
            .iter()
            .any(|m| super::model_files(&s.paths, m).is_some())
}

/// `defs` (the OpenAI `tools` array) plus this tool when [`ready`].
pub fn with_tool(mut defs: Value) -> Value {
    if ready()
        && let Value::Array(list) = &mut defs
    {
        list.push(json!({
            "type": "function",
            "function": { "name": NAME, "description": DESCRIPTION, "parameters": schema() }
        }));
    }
    defs
}

/// Chats whose user allowed image generation (asked once per chat).
static ALLOWED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub async fn run(ctx: &Ctx, llm: Option<&Llm>, args: &Value) -> Result<Done, ToolError> {
    let err = |e: super::ImageError| ToolError::new(e.code, e.message);
    let raw = args["prompt"].as_str().unwrap_or("");
    let size = args["size"].as_str();
    let steps = args["steps"].as_u64().map(|n| n as u32);
    // Translate first (the chat model is still loaded), and screen the text.
    let prompt = match llm {
        Some(l) => super::english_prompt(l.engine.as_ref(), &l.model, raw).await,
        None if super::has_arabic(raw) => Err(super::ImageError::new(
            "translate_failed",
            "write the description in English",
        )),
        None => super::english_prompt_plain(raw),
    }
    .map_err(err)?;
    let asked = ALLOWED.lock().unwrap().contains(&ctx.conversation_id);
    if !asked {
        crate::tools::ask_user(
            ctx,
            json!({ "name": NAME, "prompt": prompt, "size": size.unwrap_or("square") }),
            "the user declined image generation",
        )
        .await?;
        ALLOWED.lock().unwrap().insert(ctx.conversation_id.clone());
    }
    let img = super::generate(&prompt, size, steps).await.map_err(err)?;
    Ok(Done {
        content: format!(
            "The picture was made ({}x{}) and is shown to the user in the chat. Do not describe \
             a file path or a link; just tell the user it is ready.",
            img.width, img.height
        ),
        ui: json!({ "path": img.path, "title": img.prompt, "width": img.width, "height": img.height }),
    })
}
