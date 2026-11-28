//! Embeddings through the [`Engine`] trait (bundled llama-server or Ollama).
//!
//! The assistant stores a logical model name (`"bge-m3"`); [`resolve_model`]
//! maps it to what the active backend calls it (an Ollama tag, or a `.gguf`
//! file name such as `bge-m3-Q8_0.gguf`). Vectors are normalised to unit
//! length here, so stored vectors compare with a plain dot product. A model
//! the backend doesn't have is reported as a typed [`ModelMissing`] error
//! (wrapped in `anyhow`) so callers can offer a download.

use std::sync::Arc;

use crate::engine::{Engine, EngineKind, ModelInfo, catalog};

/// Inputs per embedding request.
pub const BATCH_SIZE: usize = 32;

/// The active backend: the engine assistants embed and chat with.
#[derive(Clone)]
pub struct Backend(pub Arc<dyn Engine>);

impl Backend {
    pub fn kind(&self) -> EngineKind {
        self.0.kind()
    }
}

/// The embedding model isn't installed.
/// Detect with `err.downcast_ref::<ModelMissing>()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelMissing(pub String);

impl std::fmt::Display for ModelMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "embedding model '{}' is not installed", self.0)
    }
}

impl std::error::Error for ModelMissing {}

/// The model id the backend uses for the assistant's embedding model `name`.
/// Ollama: the tag (`"bge-m3"` also matches `"bge-m3:latest"`). Bundled
/// engine: the file with that exact name, `<name>.gguf`, the catalog file of
/// the catalog entry `name`, or an embedding model file starting with `name`
/// (`bge-m3` finds `bge-m3-Q8_0.gguf`).
pub fn resolve_model(kind: EngineKind, models: &[ModelInfo], name: &str) -> Option<String> {
    let name = name.trim();
    let find = |want: &str| {
        models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(want))
            .map(|m| m.id.clone())
    };
    match kind {
        EngineKind::Ollama => find(name).or_else(|| find(&format!("{name}:latest"))),
        EngineKind::Llama => {
            let base = name.strip_suffix(".gguf").unwrap_or(name);
            find(name)
                .or_else(|| find(&format!("{base}.gguf")))
                .or_else(|| catalog::by_id(base).and_then(|e| find(e.model.file)))
                .or_else(|| {
                    let base = base.to_ascii_lowercase();
                    models
                        .iter()
                        .filter(|m| {
                            m.capabilities
                                .as_ref()
                                .is_some_and(|c| c.iter().any(|x| x == "embedding"))
                        })
                        .map(|m| m.id.clone())
                        .find(|id| id.to_ascii_lowercase().starts_with(&base))
                })
        }
    }
}

/// Whether the backend has the embedding model `name`. `None` if it can't be
/// asked (Ollama unreachable).
pub async fn is_installed(be: &Backend, name: &str) -> Option<bool> {
    let models = be.0.models().await.ok()?;
    Some(resolve_model(be.kind(), &models, name).is_some())
}

/// Embed `inputs` in one request; returns one unit-length vector per input.
pub async fn embed(be: &Backend, model: &str, inputs: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let models = be.0.models().await?;
    let Some(id) = resolve_model(be.kind(), &models, model) else {
        return Err(ModelMissing(model.to_string()).into());
    };
    let mut out = be.0.embed(&id, inputs.to_vec()).await?;
    let dim = out.first().map_or(0, Vec::len);
    anyhow::ensure!(
        dim > 0 && out.iter().all(|v| v.len() == dim),
        "embedding returned vectors of inconsistent size"
    );
    out.iter_mut().for_each(|v| normalize(v));
    Ok(out)
}

/// [`embed`] in batches of [`BATCH_SIZE`].
pub async fn embed_batched(
    be: &Backend,
    model: &str,
    inputs: &[String],
) -> anyhow::Result<Vec<Vec<f32>>> {
    let mut out = Vec::with_capacity(inputs.len());
    for batch in inputs.chunks(BATCH_SIZE) {
        out.extend(embed(be, model, batch).await?);
    }
    Ok(out)
}

/// Scale `v` to unit length (no-op for the zero vector).
pub fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::ModelSource;

    fn m(id: &str, caps: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            source: ModelSource::User,
            size: None,
            capabilities: Some(caps.iter().map(|s| s.to_string()).collect()),
            path: None,
        }
    }

    #[test]
    fn normalize_unit_length() {
        let mut v = vec![3.0, 4.0];
        normalize(&mut v);
        assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
        let mut z = vec![0.0; 3];
        normalize(&mut z);
        assert_eq!(z, vec![0.0; 3]);
    }

    #[test]
    fn model_missing_message() {
        let e: anyhow::Error = ModelMissing("bge-m3".into()).into();
        assert_eq!(e.to_string(), "embedding model 'bge-m3' is not installed");
        assert!(e.downcast_ref::<ModelMissing>().is_some());
    }

    #[test]
    fn resolves_logical_names_per_backend() {
        let ollama = [m("bge-m3:latest", &["embedding"]), m("qwen3:8b", &[])];
        assert_eq!(
            resolve_model(EngineKind::Ollama, &ollama, "bge-m3").as_deref(),
            Some("bge-m3:latest")
        );
        assert_eq!(resolve_model(EngineKind::Ollama, &ollama, "nomic"), None);
        let llama = [
            m("Qwen3.5-4B-Q4_K_M.gguf", &["completion"]),
            m("bge-m3-Q8_0.gguf", &["embedding"]),
        ];
        for n in ["bge-m3", "bge-m3-Q8_0.gguf", "BGE-M3"] {
            assert_eq!(
                resolve_model(EngineKind::Llama, &llama, n).as_deref(),
                Some("bge-m3-Q8_0.gguf"),
                "{n}"
            );
        }
        // A chat model is never taken for an embedding model by prefix.
        assert_eq!(resolve_model(EngineKind::Llama, &llama, "Qwen3.5"), None);
        let only_f16 = [m("bge-m3.gguf", &["embedding"])];
        assert_eq!(
            resolve_model(EngineKind::Llama, &only_f16, "bge-m3").as_deref(),
            Some("bge-m3.gguf")
        );
    }
}
