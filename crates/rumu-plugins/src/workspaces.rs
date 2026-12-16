//! `RUMU_HOME/projects.yaml`: each project's inline workspaces, written only
//! by rumu (the web UI and the model's `@rumu:/decks/<project>` writes).
//!
//! Each entry is `<deck id>: [{ name, root, ssh?, read_only? }, …]` in order,
//! the first being the project's default. Names are unique within a project,
//! not globally.
//!
//! Backward compatibility: older homes stored a global `workspaces.yaml` and
//! listed workspace names under each project in `projects.yaml`. On load, any
//! legacy string-name list is expanded from `workspaces.yaml` and written back
//! in the inline format (leaving `workspaces.yaml` untouched on disk).

use std::collections::BTreeMap;
use std::path::Path;

use rumu_cards::{Deck, DeckIcon, Decks};
use rumu_core::{
    IoError, ProjectWorkspaces, RUMU_WORKSPACE, Workspace, Workspaces, valid_workspace_name,
};
use serde::{Deserialize, Deserializer, Serialize, de};

use crate::decks::{ProjectChange, create_project};
use crate::{Error, Result};

/// Legacy global registry filename, read only when migrating old `projects.yaml`.
pub const WORKSPACES_FILE: &str = "workspaces.yaml";
pub const PROJECTS_FILE: &str = "projects.yaml";
/// Sessions' scratch directories, one per session id.
pub const SCRATCH_DIR: &str = "scratch";

/// One project workspace as given by the web UI, ACP, or `@rumu:/decks/<name>`.
/// Accepts either a local path string shorthand or `{ name?, root, ssh?, read_only? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

impl From<Workspace> for WorkspaceInput {
    fn from(w: Workspace) -> Self {
        Self {
            name: Some(w.name),
            root: w.root.as_str().to_owned(),
            ssh: w.ssh,
            read_only: w.read_only,
        }
    }
}

impl<'de> Deserialize<'de> for WorkspaceInput {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Map {
            #[serde(default)]
            name: Option<String>,
            root: String,
            #[serde(default)]
            ssh: Option<String>,
            #[serde(default)]
            read_only: bool,
        }
        let v = serde_json::Value::deserialize(d)?;
        match v {
            serde_json::Value::String(root) => Ok(Self {
                name: None,
                root,
                ssh: None,
                read_only: false,
            }),
            serde_json::Value::Object(_) => {
                let m = Map::deserialize(v).map_err(de::Error::custom)?;
                Ok(Self {
                    name: m.name,
                    root: m.root,
                    ssh: m.ssh,
                    read_only: m.read_only,
                })
            }
            _ => Err(de::Error::custom(
                "a workspace is a root path string or a `{name?, root, ssh?, read_only?}` map",
            )),
        }
    }
}

/// Legacy `workspaces.yaml` entry (only read during one-time migration).
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum LegacyRegistryEntry {
    Path(String),
    Map {
        root: String,
        #[serde(default)]
        ssh: Option<String>,
        #[serde(default)]
        read_only: bool,
    },
}

/// One element of a project's list in `projects.yaml`: either a legacy
/// workspace name string or an inline `{name, root, ssh?, read_only?}` object.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StoredProjectEntry {
    LegacyName(String),
    Inline(WorkspaceInput),
}

/// Load every project's inline workspaces from `RUMU_HOME/projects.yaml`.
/// Missing files load as empty. Any legacy name-list entries referencing
/// `workspaces.yaml` are expanded inline and saved back to `projects.yaml`.
pub fn load_workspaces(home: &Path) -> Result<Workspaces> {
    let path = home.join(PROJECTS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(
                Workspaces::new(ProjectWorkspaces::new()).with_scratch(home.join(SCRATCH_DIR))
            );
        }
        Err(source) => return Err(IoError::at("reading", &path)(source).into()),
    };
    let raw: Option<BTreeMap<String, Vec<StoredProjectEntry>>> = rumu_cards::yaml::from_str(&text)
        .map_err(|source| Error::Yaml {
            path: path.clone(),
            source: Box::new(source),
        })?;
    let raw = raw.unwrap_or_default();
    let has_legacy = raw
        .values()
        .flatten()
        .any(|e| matches!(e, StoredProjectEntry::LegacyName(_)));
    let legacy_map = if has_legacy {
        load_legacy_registry(home)?
    } else {
        BTreeMap::new()
    };

    let mut projects = ProjectWorkspaces::new();
    for (project_id, items) in raw {
        let mut inputs = Vec::new();
        for item in items {
            match item {
                StoredProjectEntry::LegacyName(name) => {
                    if let Some(ws) = legacy_map.get(&name) {
                        inputs.push(WorkspaceInput::from(ws.clone()));
                    }
                }
                StoredProjectEntry::Inline(inp) => inputs.push(inp),
            }
        }
        let resolved = resolve_project_workspaces(inputs)?;
        if !resolved.is_empty() {
            projects.insert(project_id, resolved);
        }
    }
    if has_legacy {
        save_projects(home, &projects)?;
    }
    Ok(Workspaces::new(projects).with_scratch(home.join(SCRATCH_DIR)))
}

fn load_legacy_registry(home: &Path) -> Result<BTreeMap<String, Workspace>> {
    let path = home.join(WORKSPACES_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(source) => return Err(IoError::at("reading", &path)(source).into()),
    };
    let entries: Option<BTreeMap<String, LegacyRegistryEntry>> = rumu_cards::yaml::from_str(&text)
        .map_err(|source| Error::Yaml {
            path,
            source: Box::new(source),
        })?;
    let mut out = BTreeMap::new();
    for (name, entry) in entries.unwrap_or_default() {
        let (root, ssh, read_only) = match entry {
            LegacyRegistryEntry::Path(root) => (root, None, false),
            LegacyRegistryEntry::Map {
                root,
                ssh,
                read_only,
            } => (root, ssh, read_only),
        };
        if let Ok(ws) = check(
            name.clone(),
            WorkspaceInput {
                name: Some(name.clone()),
                root,
                ssh,
                read_only,
            },
        ) {
            out.insert(name, ws);
        }
    }
    Ok(out)
}

/// Validate and resolve a project's workspace inputs into inline [`Workspace`]s:
/// missing names derive from the directory basename (deduplicated within the
/// project), local `~` expands, ssh roots must be absolute, and names are
/// unique within the project.
pub fn resolve_project_workspaces(inputs: Vec<WorkspaceInput>) -> Result<Vec<Workspace>> {
    let mut out: Vec<Workspace> = Vec::with_capacity(inputs.len());
    for inp in inputs {
        let explicit = inp
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let name = match explicit {
            Some(name) => {
                if out.iter().any(|w| w.name == name) {
                    return Err(Error::WorkspaceConfig {
                        name,
                        message: "listed twice in this project".into(),
                    });
                }
                name
            }
            None => {
                let base = cwd_workspace_name(inp.root.trim());
                (1..)
                    .map(|i| {
                        if i == 1 {
                            base.clone()
                        } else {
                            format!("{base}-{i}")
                        }
                    })
                    .find(|n| out.iter().all(|w| &w.name != n))
                    .expect("some suffix is free")
            }
        };
        out.push(check(name, inp)?);
    }
    Ok(out)
}

/// Replace the inline workspaces `project` mounts, in order, and save.
/// An empty list drops the project's entry.
pub fn set_project_workspaces(
    home: &Path,
    registry: &Workspaces,
    project: &str,
    inputs: Vec<WorkspaceInput>,
) -> Result<()> {
    let resolved = resolve_project_workspaces(inputs)?;
    registry.update_projects(|projects| {
        if resolved.is_empty() {
            projects.remove(project);
        } else {
            projects.insert(project.to_owned(), resolved);
        }
        save_projects(home, projects)
    })
}

/// Forget the workspaces of `project` (its deck was deleted), and save.
pub fn drop_project(home: &Path, registry: &Workspaces, project: &str) -> Result<()> {
    if !registry.projects().contains_key(project) {
        return Ok(());
    }
    registry.update_projects(|projects| {
        projects.remove(project);
        save_projects(home, projects)
    })
}

/// Validate an ad-hoc working directory (`workspace.use { path, ssh? }`):
/// expands local `~`, requires an existing local directory or absolute ssh path.
pub fn check_ad_hoc(path: &str, ssh: Option<String>) -> Result<(String, Option<String>)> {
    let root = path.trim();
    if root.is_empty() {
        return Err(Error::WorkspaceConfig {
            name: "cwd".into(),
            message: "path must be non-empty".into(),
        });
    }
    let Some(ssh) = ssh.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
        let expanded = expand_tilde(root);
        let p = Path::new(&expanded);
        if !p.is_absolute() {
            return Err(Error::WorkspaceConfig {
                name: "cwd".into(),
                message: format!("path `{root}` must be absolute (or start with `~`)"),
            });
        }
        if !p.is_dir() {
            return Err(Error::WorkspaceConfig {
                name: "cwd".into(),
                message: format!("`{expanded}` is not an existing directory"),
            });
        }
        let clean: std::path::PathBuf = p.components().collect();
        return Ok((clean.to_string_lossy().into_owned(), None));
    };
    if ssh.chars().any(char::is_whitespace) {
        return Err(Error::WorkspaceConfig {
            name: "cwd".into(),
            message: format!("ssh host must contain no whitespace (got `{ssh}`)"),
        });
    }
    if !root.starts_with('/') {
        return Err(Error::WorkspaceConfig {
            name: "cwd".into(),
            message: format!("ssh path must be absolute (got `{root}`)"),
        });
    }
    Ok((root.to_owned(), Some(ssh)))
}

/// Write `projects.yaml` whole (through a temp file, so a crash never leaves
/// half of it).
fn save_projects(home: &Path, projects: &ProjectWorkspaces) -> Result<()> {
    let path = home.join(PROJECTS_FILE);
    let stored: BTreeMap<&str, Vec<WorkspaceInput>> = projects
        .iter()
        .map(|(id, list)| {
            (
                id.as_str(),
                list.iter().cloned().map(WorkspaceInput::from).collect(),
            )
        })
        .collect();
    let text = serde_saphyr::to_string(&stored).map_err(|e| Error::Config {
        path: path.clone(),
        message: format!("serializing: {e}"),
    })?;
    write_whole(home, PROJECTS_FILE, &text)
}

fn write_whole(home: &Path, file: &str, text: &str) -> Result<()> {
    let path = home.join(file);
    let tmp = home.join(format!("{file}.tmp"));
    std::fs::write(&tmp, text).map_err(IoError::at("writing", &tmp))?;
    std::fs::rename(&tmp, &path).map_err(IoError::at("renaming", &tmp))?;
    Ok(())
}

/// One project deck as the web sidebar sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// The one-line summary from its charter (`about.md`).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The workspaces it mounts, in order (the first is its default).
    pub workspaces: Vec<Workspace>,
    /// Its seal, when set.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<DeckIcon>,
    /// Hidden from agents unless this session has it mounted.
    pub private: bool,
    /// The MCP servers its sessions use besides their assistant's.
    pub mcp: rumu_core::McpUse,
    /// The rules enabling skills for its sessions besides their assistant's.
    pub skills: Vec<String>,
}

/// Every project deck, by name.
pub fn projects(decks: &Decks, registry: &Workspaces) -> Vec<Project> {
    let mut list: Vec<Project> = decks
        .projects()
        .iter()
        .map(|d| project_of(d, registry))
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

/// The wire form of one project deck.
pub fn project_of(deck: &Deck, registry: &Workspaces) -> Project {
    Project {
        id: deck.id().to_owned(),
        name: deck.meta.name.clone(),
        description: deck.summary(),
        workspaces: registry.project(deck.id()),
        icon: deck.meta.icon.clone(),
        private: deck.private(),
        mcp: deck.meta.mcp.clone(),
        skills: deck.meta.skills.clone(),
    }
}

/// A fresh home's first project: the current directory in a project deck of
/// its name. Skipped when the directory is the user's home (that is where
/// rumu starts by default, not a project) or a deck of that name already
/// exists.
pub fn seed_project(home: &Path, decks: &Decks, registry: &Workspaces) -> Result<()> {
    let Ok(cwd) = std::env::current_dir() else {
        return Ok(());
    };
    let user_home = std::env::home_dir();
    if user_home.is_some_and(|h| h == cwd) {
        return Ok(());
    }
    let root = cwd.to_string_lossy().into_owned();
    let name = cwd_workspace_name(&root);
    if !rumu_cards::deck::valid_deck_name(&name) || decks.name_taken(&name, None) {
        return Ok(());
    }
    create_project(
        home,
        decks,
        registry,
        ProjectChange {
            name: Some(name.clone()),
            workspaces: Some(vec![WorkspaceInput {
                name: Some(name),
                root,
                ssh: None,
                read_only: false,
            }]),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// One workspace entry's canonical YAML text, as `@rumu:/workspaces/<name>`
/// reads it.
pub(crate) fn entry_yaml(ws: &Workspace) -> Result<String> {
    let entry = WorkspaceInput {
        name: None,
        root: ws.root.as_str().to_owned(),
        ssh: ws.ssh.clone(),
        read_only: ws.read_only,
    };
    serde_saphyr::to_string(&entry).map_err(|e| Error::WorkspaceConfig {
        name: ws.name.clone(),
        message: format!("serializing: {e}"),
    })
}

/// Validate one workspace entry. `~` in local roots expands to `$HOME`; an
/// empty `ssh` is local.
fn check(name: String, entry: WorkspaceInput) -> Result<Workspace> {
    let fail = |message: String| Error::WorkspaceConfig {
        name: name.clone(),
        message,
    };
    if !valid_workspace_name(&name) {
        return Err(fail(format!(
            "invalid workspace name (rule: `[a-z][a-z0-9.-]*`, length >= 2; the common URI \
             schemes are reserved; `{RUMU_WORKSPACE}` is reserved for rumu's own data)"
        )));
    }
    let root = entry.root.trim();
    if root.is_empty() {
        return Err(fail("workspace root must be non-empty".into()));
    }
    let Some(ssh) = entry.ssh.filter(|s| !s.is_empty()) else {
        return Ok(Workspace::new(
            name.clone(),
            None,
            expand_tilde(root),
            entry.read_only,
        ));
    };
    if ssh.chars().any(char::is_whitespace) {
        return Err(fail(format!(
            "ssh host must contain no whitespace (got `{ssh}`)"
        )));
    }
    if !root.starts_with('/') {
        return Err(fail(format!(
            "ssh `root` must be an absolute path (got `{root}`)"
        )));
    }
    Ok(Workspace::new(
        name.clone(),
        Some(ssh),
        root.to_owned(),
        entry.read_only,
    ))
}

/// A workspace name for the directory `root`: its basename, lowercased with
/// other characters folded to `-`; an unusable basename becomes `ws`.
pub fn cwd_workspace_name(root: &str) -> String {
    let base = Path::new(root)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name: String = base
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if valid_workspace_name(&name) {
        name
    } else {
        "ws".to_owned()
    }
}

pub(crate) fn expand_tilde(s: &str) -> String {
    let home = std::env::home_dir().unwrap_or_default();
    match s.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(std::path::is_separator) => {
            format!("{}{rest}", home.display())
        }
        _ => s.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_projects_roundtrip_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        let registry = load_workspaces(dir.path()).unwrap();
        assert!(registry.projects().is_empty());

        set_project_workspaces(
            dir.path(),
            &registry,
            "p1",
            vec![
                WorkspaceInput {
                    name: None,
                    root: "~/code/proj".into(),
                    ssh: None,
                    read_only: false,
                },
                WorkspaceInput {
                    name: Some("prod".into()),
                    root: "/srv/app".into(),
                    ssh: Some("deploy@prod".into()),
                    read_only: true,
                },
            ],
        )
        .unwrap();

        let reloaded = load_workspaces(dir.path()).unwrap();
        let list = reloaded.project("p1");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "proj");
        assert!(list[0].root.as_str().ends_with("/code/proj"));
        assert_eq!(list[1].name, "prod");
        assert_eq!(list[1].ssh.as_deref(), Some("deploy@prod"));
        assert!(list[1].read_only);

        // Duplicate names within the same project are refused, while another
        // project may freely reuse the same name.
        assert!(
            set_project_workspaces(
                dir.path(),
                &registry,
                "p1",
                vec![
                    WorkspaceInput {
                        name: Some("app".into()),
                        root: "/a".into(),
                        ssh: None,
                        read_only: false,
                    },
                    WorkspaceInput {
                        name: Some("app".into()),
                        root: "/b".into(),
                        ssh: None,
                        read_only: false,
                    },
                ],
            )
            .is_err()
        );
        set_project_workspaces(
            dir.path(),
            &registry,
            "p2",
            vec![WorkspaceInput {
                name: Some("proj".into()),
                root: "/other/proj".into(),
                ssh: None,
                read_only: false,
            }],
        )
        .unwrap();
        assert_eq!(registry.project("p2")[0].name, "proj");
    }

    #[test]
    fn migrates_legacy_workspaces_yaml_into_inline_projects_yaml() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(WORKSPACES_FILE),
            "app:\n  ssh: deploy@prod\n  root: /srv/app\n  read_only: true\nproj: /tmp/proj\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(PROJECTS_FILE),
            "p1:\n  - proj\n  - app\n  - ghost\n",
        )
        .unwrap();
        let registry = load_workspaces(dir.path()).unwrap();
        let list = registry.project("p1");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "proj");
        assert_eq!(list[0].root.as_str(), "/tmp/proj");
        assert_eq!(list[1].name, "app");
        assert_eq!(list[1].ssh.as_deref(), Some("deploy@prod"));
        assert!(list[1].read_only);

        // `projects.yaml` was rewritten inline; removing `workspaces.yaml`
        // no longer affects reload.
        std::fs::remove_file(dir.path().join(WORKSPACES_FILE)).unwrap();
        let again = load_workspaces(dir.path()).unwrap();
        assert_eq!(again.project("p1"), list);
    }
}
