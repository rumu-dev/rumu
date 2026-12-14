//! `@rumu:/models`: the models a sub-agent may run on, one line each: the
//! aliases first, then each provider's enabled models.

use async_trait::async_trait;
use rumu_core::{ModelInfo, RUMU_WORKSPACE as WS, ToolError, ToolOutput};

use super::tools::slice_lines;
use super::vfs::{self, At, Out};

/// Models an unpaged `list /models` shows; `read` with `offset` / `limit`
/// pages the rest.
const LIST_MODELS: usize = 60;

pub(super) struct Models;

#[async_trait]
impl vfs::Node for Models {
    fn about(&self) -> &'static str {
        "the models a sub-agent can run on"
    }

    fn doc(&self, _at: &At<'_>) -> &'static str {
        "The models `agent` and `session.create` take as `model`: the user's aliases \
         (`rumu/<name>`, each standing for a provider's model at an effort) first, then every \
         provider's enabled models (`provider/model-id`). Columns: the context window (`?` \
         when unknown), USD per million input / output tokens, and the efforts it takes (`-` \
         when it does not reason). The user enables models and names aliases in Settings."
    }

    async fn list(&self, at: &At<'_>) -> Out {
        let mut lines = model_lines(&at.cx.models());
        if lines.len() <= 1 {
            return Ok("no models are enabled".into());
        }
        // The header is not a model.
        let more = lines.len().saturating_sub(LIST_MODELS + 1);
        if more > 0 {
            lines.truncate(LIST_MODELS + 1);
            lines.push(format!(
                "… {more} more: `read {WS}:{}` with `offset: {}` pages them",
                at.abs,
                LIST_MODELS + 2
            ));
        }
        Ok(lines.join("\n").into())
    }

    /// Unpaged, the listing; with `offset` / `limit`, the lines of every
    /// model.
    async fn read(&self, at: &At<'_>, offset: Option<u64>, limit: Option<u64>) -> Out {
        if offset.is_none() && limit.is_none() {
            return self.listing(at).await;
        }
        slice_lines(model_lines(&at.cx.models()).join("\n"), offset, limit)
            .map(ToolOutput::ok)
            .map_err(ToolError::model)
    }
}

/// A header, then one line per model in fixed columns; an alias ends with
/// what it stands for.
fn model_lines(models: &[ModelInfo]) -> Vec<String> {
    let w = models
        .iter()
        .map(|m| m.model_ref.chars().count())
        .max()
        .unwrap_or(0)
        .max("model".len());
    let pad = |s: &str, n: usize| format!("{s}{}", " ".repeat(n.saturating_sub(s.chars().count())));
    let mut out = vec![format!(
        "{}  {:>7}  {}  efforts",
        pad("model", w),
        "context",
        pad("$/M in/out", 12)
    )];
    for m in models {
        let context = m.context.map_or_else(|| "?".to_owned(), tokens);
        let cost = m.cost.map_or_else(
            || "-".to_owned(),
            |c| format!("{}/{}", usd(c.input), usd(c.output)),
        );
        let efforts = match m.efforts.as_slice() {
            [] => "-".to_owned(),
            e => e.iter().map(|e| e.as_str()).collect::<Vec<_>>().join(","),
        };
        let target = m
            .target
            .as_ref()
            .map_or_else(String::new, |t| match t.effort {
                Some(e) => format!("  = {} at {}", t.model, e.as_str()),
                None => format!("  = {}", t.model),
            });
        out.push(format!(
            "{}  {context:>7}  {}  {efforts}{target}",
            pad(&m.model_ref, w),
            pad(&cost, 12)
        ));
    }
    out
}

/// `200K`, `1M`, `1.05M`.
fn tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{}M", (n as f64 / 10_000.0).round() / 100.0)
    } else {
        format!("{}K", (n as f64 / 1000.0).round())
    }
}

/// `3`, `0.25`.
fn usd(n: f64) -> String {
    format!("{}", (n * 100.0).round() / 100.0)
}
