//! The workspace view of `@rumu`:
//!
//! - `@rumu:/workspaces` lists this branch's workspaces (the project's inline
//!   workspaces, any ad-hoc `cwd`, then `@scratch` and `@rumu`). Its action
//!   `workspace.use { path, ssh? }` switches the branch to an arbitrary local
//!   directory (or ssh host+path) as an ad-hoc working directory without
//!   creating a project.
//! - `@rumu:/workspaces/<name>` reads one workspace's entry and its
//!   `workspace.use` makes that named workspace (or `@scratch` / `@rumu`) the
//!   branch's default.
//!
//! A project's own workspaces live inline under `workspaces:` in its
//! `@rumu:/decks/<name>`.

use async_trait::async_trait;
use rumu_core::{RUMU_WORKSPACE, SCRATCH_WORKSPACE, ToolError, ToolResult};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::workspaces::entry_yaml;

use super::vfs::{ActionSpec, Approval, At, NoArgs, Node, Out};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UsePathArgs {
    /// Absolute local directory path (or `~/…`), or an absolute path on `ssh`
    path: String,
    /// Optional `[user@]host` for a remote directory over ssh
    ssh: Option<String>,
}

/// `/workspaces`: one line per workspace of this branch, plus `workspace.use`
/// to bind an ad-hoc working directory.
pub(super) struct WorkspacesDir;

#[async_trait]
impl Node for WorkspacesDir {
    fn about(&self) -> &'static str {
        "this branch's workspaces (the project's, ad-hoc `cwd`, `@scratch`, `@rumu`)"
    }

    fn doc(&self, _at: &At<'_>) -> &'static str {
        "Workspaces available on this branch: the project's workspaces, any ad-hoc working \
         directory (`cwd`), `@scratch`, and `@rumu`; `*` marks this branch's default. Run \
         `invoke` `workspace.cd` with `{ path, ssh? }` on `@rumu:/workspaces` to work in any \
         local or ssh directory without creating a project, or `workspace.use` on \
         `@rumu:/workspaces/<name>` to switch among named workspaces. A project's own workspaces \
         are edited via `workspaces:` in its `@rumu:/decks/<name>`."
    }

    async fn list(&self, at: &At<'_>) -> Out {
        Ok(at.p.listing(at.state).await.into())
    }

    fn holds_files(&self) -> bool {
        true
    }

    fn actions(&self) -> &'static [ActionSpec] {
        &[ActionSpec {
            name: "workspace.cd",
            about: "switch this branch to an ad-hoc local or ssh working directory (`cwd`)",
            args: rumu_core::tool_schema::<UsePathArgs>,
            approval: Approval::Never,
        }]
    }

    async fn invoke(&self, at: &At<'_>, spec: &ActionSpec, args: Value) -> Out {
        let UsePathArgs { path, ssh } = spec.parse(args)?;
        at.p.use_ad_hoc_workspace(at.state, &path, ssh, at.cx).await
    }
}

/// `/workspaces/<name>`: one workspace on this branch, or `@scratch` / `@rumu`.
pub(super) struct Entry;

#[async_trait]
impl Node for Entry {
    fn about(&self) -> &'static str {
        "one workspace on this branch"
    }

    async fn list(&self, at: &At<'_>) -> Out {
        let name = at.param("name");
        match name {
            RUMU_WORKSPACE => {
                Ok("# rumu's own data (cards, decks, sessions, tasks, …); no bash\n".into())
            }
            SCRATCH_WORKSPACE => {
                let root = at
                    .state
                    .workspaces
                    .iter()
                    .find(|w| w.name == name)
                    .map(|w| w.root.to_string())
                    .unwrap_or_default();
                Ok(format!(
                    "# this session's throwaway directory, removed with it\n\
                     root: {root}\n"
                )
                .into())
            }
            _ => Ok(entry_text(at.state, name)?.into()),
        }
    }

    fn actions(&self) -> &'static [ActionSpec] {
        &[ActionSpec {
            name: "workspace.use",
            about: "make it this branch's default workspace (forks inherit it)",
            args: rumu_core::tool_schema::<NoArgs>,
            approval: Approval::Never,
        }]
    }

    async fn invoke(&self, at: &At<'_>, spec: &ActionSpec, args: Value) -> Out {
        let NoArgs {} = spec.parse(args)?;
        at.p.use_workspace(at.state, at.param("name"), at.cx).await
    }
}

fn entry_text(state: &rumu_core::PathState, name: &str) -> ToolResult<String> {
    let Some(ws) = state.workspaces.iter().find(|w| w.name == name) else {
        return Err(ToolError::model(format!(
            "no workspace `{name}` on this branch; `list @rumu:/workspaces` shows what is available"
        )));
    };
    entry_yaml(ws).map_err(|e| ToolError::model(e.to_string()))
}
