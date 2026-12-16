use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use typed_path::{PathType, Utf8TypedPathBuf};

use crate::{SCRATCH_WORKSPACE, SessionId};

/// The path style of a local workspace: the compile platform's.
#[cfg(windows)]
const PLATFORM_PATH_TYPE: PathType = PathType::Windows;
#[cfg(not(windows))]
const PLATFORM_PATH_TYPE: PathType = PathType::Unix;

/// A workspace: one project (a directory of files) the model can read/write
/// files in and run commands in.
///
/// Workspaces are registered in [`Workspaces`] and mounted by projects.
/// Files are addressed as `<name>:<path>`
/// (see [`crate::addr`]); the implicit `@rumu` workspace holds rumu's own
/// data and is never a preset (its `@` is not a valid preset-name character).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(from = "RawWorkspace", into = "RawWorkspace")]
#[ts(export)]
pub struct Workspace {
    pub name: String,
    /// `[user@]host` when this workspace lives on a remote ssh host; `None`
    /// for local.
    #[ts(optional)]
    pub ssh: Option<String>,
    /// The workspace root: an absolute directory path on its machine, in the
    /// workspace's [path style](Workspace::path_type). Tool `path`s are
    /// relative to it (absolute paths on the machine are also allowed).
    #[ts(type = "string")]
    pub root: Utf8TypedPathBuf,
    /// Read-only workspaces refuse writes and disable `bash`.
    pub read_only: bool,
}

/// The wire form of [`Workspace`]: `root` is a plain string and its path
/// style comes from the `ssh` field.
#[derive(Serialize, Deserialize)]
struct RawWorkspace {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh: Option<String>,
    root: String,
    #[serde(default)]
    read_only: bool,
}

impl From<RawWorkspace> for Workspace {
    fn from(raw: RawWorkspace) -> Self {
        Self::new(raw.name, raw.ssh, raw.root, raw.read_only)
    }
}

impl From<Workspace> for RawWorkspace {
    fn from(ws: Workspace) -> Self {
        Self {
            name: ws.name,
            ssh: ws.ssh,
            root: ws.root.as_str().to_owned(),
            read_only: ws.read_only,
        }
    }
}

impl Workspace {
    /// Build a workspace, parsing `root` in the workspace's path style: ssh
    /// workspaces are POSIX (Unix), local ones use the compile platform's.
    pub fn new(name: String, ssh: Option<String>, root: String, read_only: bool) -> Self {
        let path_type = if ssh.is_some() {
            PathType::Unix
        } else {
            PLATFORM_PATH_TYPE
        };
        let root = match path_type {
            PathType::Unix => Utf8TypedPathBuf::from_unix(root),
            PathType::Windows => Utf8TypedPathBuf::from_windows(root),
        };
        Self {
            name,
            ssh,
            root,
            read_only,
        }
    }

    /// The path style of this workspace: ssh targets are POSIX, local roots
    /// carry the compile platform's style (unless a test built one directly
    /// with another style).
    pub fn path_type(&self) -> PathType {
        if self.ssh.is_some() {
            PathType::Unix
        } else if self.root.is_windows() {
            PathType::Windows
        } else {
            PathType::Unix
        }
    }

    /// Is this workspace on the machine rumu runs on?
    pub fn is_local(&self) -> bool {
        self.ssh.is_none()
    }

    /// The compact listing label: `local`, or `ssh:<host>`.
    pub fn label(&self) -> String {
        match &self.ssh {
            None => "local".to_owned(),
            Some(host) => format!("ssh:{host}"),
        }
    }
}

/// Each project's mounted workspaces: project deck id → workspaces, in
/// order (the first is the project's default). Names are unique within a
/// project.
pub type ProjectWorkspaces = BTreeMap<String, Vec<Workspace>>;

/// Every project's inline workspaces (`RUMU_HOME/projects.yaml`, written
/// only by rumu). Cheap to clone; every handle sees the same map, so edits
/// apply to running sessions.
///
/// It also knows where sessions' scratch directories live (see
/// [`crate::SCRATCH_WORKSPACE`]): `RUMU_HOME/scratch` once loaded, a
/// directory under the system temp dir until then.
#[derive(Clone)]
pub struct Workspaces {
    inner: Arc<RwLock<ProjectWorkspaces>>,
    listeners: Arc<RwLock<Vec<Listener>>>,
    scratch: PathBuf,
}

impl Default for Workspaces {
    fn default() -> Self {
        Self::new(ProjectWorkspaces::new())
    }
}

type Listener = Box<dyn Fn() + Send + Sync>;

impl std::fmt::Debug for Workspaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.read().unwrap().fmt(f)
    }
}

impl Workspaces {
    pub fn new(projects: ProjectWorkspaces) -> Self {
        Self {
            inner: Arc::new(RwLock::new(projects)),
            listeners: Arc::default(),
            scratch: std::env::temp_dir().join("rumu-scratch"),
        }
    }

    /// Keep sessions' scratch directories under `dir`.
    pub fn with_scratch(mut self, dir: PathBuf) -> Self {
        self.scratch = dir;
        self
    }

    /// The scratch workspace of `session`. Nothing is created here: the
    /// directory appears on first use.
    pub fn scratch(&self, session: &SessionId) -> Workspace {
        let root = self.scratch.join(session.to_string());
        Workspace::new(
            SCRATCH_WORKSPACE.to_owned(),
            None,
            root.to_string_lossy().into_owned(),
            false,
        )
    }

    /// Every project's inline workspaces.
    pub fn projects(&self) -> ProjectWorkspaces {
        self.inner.read().unwrap().clone()
    }

    /// The workspaces `project` mounts, in its order.
    pub fn project(&self, project: &str) -> Vec<Workspace> {
        self.inner
            .read()
            .unwrap()
            .get(project)
            .cloned()
            .unwrap_or_default()
    }

    /// Every workspace configured across all projects (in project/order).
    pub fn all_workspaces(&self) -> Vec<Workspace> {
        self.inner
            .read()
            .unwrap()
            .values()
            .flat_map(|list| list.iter().cloned())
            .collect()
    }

    /// The unique project whose workspace root is the longest prefix of
    /// `(path, ssh)` among projects accepted by `allowed`. `None` when none
    /// matches or two projects tie on the longest root.
    pub fn find_project_by_path(
        &self,
        path: &str,
        ssh: Option<&str>,
        allowed: impl Fn(&str) -> bool,
    ) -> Option<String> {
        let target = path.trim_end_matches(['/', '\\']);
        let inner = self.inner.read().unwrap();
        let mut best_len: usize = 0;
        let mut best: Option<String> = None;
        let mut tied = false;
        for (project_id, list) in inner.iter() {
            if !allowed(project_id) {
                continue;
            }
            for ws in list {
                if ws.ssh.as_deref() != ssh {
                    continue;
                }
                let root = ws.root.as_str().trim_end_matches(['/', '\\']);
                if root.is_empty() {
                    continue;
                }
                let matches = target == root
                    || target
                        .strip_prefix(root)
                        .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'));
                if !matches {
                    continue;
                }
                let len = root.len();
                if len > best_len {
                    best_len = len;
                    best = Some(project_id.clone());
                    tied = false;
                } else if len == best_len && best.as_deref() != Some(project_id.as_str()) {
                    tied = true;
                }
            }
        }
        if tied { None } else { best }
    }

    /// Call `f` after every change.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        self.listeners.write().unwrap().push(Box::new(f));
    }

    /// Replace the project workspace map through `change`, under the write
    /// lock; nothing changes when it fails.
    pub fn update_projects<E>(
        &self,
        change: impl FnOnce(&mut ProjectWorkspaces) -> Result<(), E>,
    ) -> Result<(), E> {
        {
            let mut guard = self.inner.write().unwrap();
            let mut next = guard.clone();
            change(&mut next)?;
            *guard = next;
        }
        for listener in self.listeners.read().unwrap().iter() {
            listener();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_style_follows_ssh_and_the_wire_form_is_a_plain_string() {
        let ssh = Workspace::new(
            "app".into(),
            Some("deploy@prod".into()),
            "/srv/app".into(),
            true,
        );
        assert!(ssh.root.is_unix(), "ssh roots are POSIX");

        let json = serde_json::to_value(&ssh).unwrap();
        assert_eq!(json["root"], "/srv/app");
        assert_eq!(serde_json::from_value::<Workspace>(json).unwrap(), ssh);

        // A local root is parsed in the compile platform's style.
        let local = Workspace::new("proj".into(), None, r"C:\Users\me\proj".into(), false);
        #[cfg(windows)]
        assert!(local.root.is_windows());
        #[cfg(not(windows))]
        assert!(local.root.is_unix());
    }
}
