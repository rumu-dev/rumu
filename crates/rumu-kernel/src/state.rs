//! `state = f(path)`: deriving [`PathState`] by folding the root→head path,
//! then merging in the project's inline workspaces.

use rumu_core::{
    CardMount, CardUnmount, ModelReset, ModelUse, Node, NodeBody, PathState, ProjectDeclined,
    RUMU_WORKSPACE, SCRATCH_WORKSPACE, SessionId, SessionRoot, Workspace, WorkspaceSet,
    WorkspaceUse, Workspaces,
};

/// Fold nodes (root → head, in order) into the derived path state.
///
/// This is the pure node-derived half: it yields the mount table (and with
/// it the project), the raw last `workspace.use` marker (including any
/// ad-hoc `cwd`) and a sub-agent's restriction. `workspaces` and `mounted`
/// stay empty; the kernel fills them from the project's inline list with
/// [`merge_workspaces`].
pub fn derive_state(nodes: &[Node]) -> PathState {
    let mut st = PathState::default();
    for n in nodes {
        fold_node(&mut st, &n.body);
    }
    st
}

/// Merge the node-derived state with the project's inline workspaces:
/// the project's workspaces plus any branch-level ad-hoc `cwd` (narrowed by
/// a sub-agent's `restrict`, which may also name absolute local roots), then
/// the session's `@scratch`. The default resolves marker → the project's
/// first → `@scratch`.
pub fn merge_workspaces(
    mut st: PathState,
    registry: &Workspaces,
    session: &SessionId,
) -> PathState {
    let project_ws = st
        .project()
        .map(|p| registry.project(p))
        .unwrap_or_default();
    let project_names: Vec<String> = project_ws.iter().map(|w| w.name.clone()).collect();
    let mut list = project_ws;
    if let Some(ad_hoc) = st.ad_hoc_workspace.clone() {
        list.retain(|w| w.name != ad_hoc.name);
        list.push(ad_hoc);
    }
    if let Some(allowed) = &st.restrict {
        let mut filtered: Vec<Workspace> = list
            .into_iter()
            .filter(|w| allowed.iter().any(|a| a == &w.name || a == w.root.as_str()))
            .collect();
        // Absolute paths in `restrict` that are not already in the project's
        // workspaces become ad-hoc entries (future sandbox roots).
        for entry in allowed {
            if !is_abs_path(entry) || filtered.iter().any(|w| w.root.as_str() == entry) {
                continue;
            }
            let name = unique_scope_name(entry, &filtered);
            filtered.push(Workspace::new(name, None, entry.clone(), false));
        }
        list = filtered;
    }
    list.push(registry.scratch(session));
    st.workspaces = list;
    st.mounted = project_names
        .into_iter()
        .filter(|n| st.workspaces.iter().any(|w| &w.name == n))
        .collect();
    let available =
        |name: &str| name == RUMU_WORKSPACE || st.workspaces.iter().any(|w| w.name == name);
    st.default_workspace = st
        .default_workspace
        .filter(|n| available(n))
        .or_else(|| st.mounted.first().cloned())
        .or_else(|| Some(SCRATCH_WORKSPACE.to_owned()));
    st
}

fn is_abs_path(s: &str) -> bool {
    s.starts_with('/')
        || (s.len() >= 3
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.as_bytes()[1] == b':'
            && matches!(s.as_bytes()[2], b'\\' | b'/'))
}

fn unique_scope_name(root: &str, existing: &[Workspace]) -> String {
    let base = std::path::Path::new(root)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let clean: String = base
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
    let base = if rumu_core::valid_workspace_name(&clean) {
        clean
    } else {
        "dir".to_owned()
    };
    (1..)
        .map(|i| {
            if i == 1 {
                base.clone()
            } else {
                format!("{base}-{i}")
            }
        })
        .find(|n| existing.iter().all(|w| &w.name != n))
        .expect("some suffix is free")
}

/// Is `body` a mount or unmount marker (which may change its branch's
/// project)?
pub fn mounts_changed(body: &NodeBody) -> bool {
    let NodeBody::Note { content, .. } = body else {
        return false;
    };
    content.decode::<CardMount>().is_some() || content.decode::<CardUnmount>().is_some()
}

/// Mount `mount` (replacing what is at its point). A path is in one project
/// at most: a project mount while it has one is a plain mount (only one
/// short-lived version wrote such paths, and the session listed the first).
fn mount(st: &mut PathState, mut mount: CardMount) {
    st.mounts.retain(|m| m.at != mount.at);
    mount.project &= st.project_mount().is_none();
    st.mounts.push(mount);
}

fn fold_node(st: &mut PathState, body: &NodeBody) {
    let NodeBody::Note { content, .. } = body else {
        return;
    };
    let project = st.project_mount().cloned();
    fold_marker(st, content);
    // Entering, switching or leaving a project drops the `workspace.use`
    // before it: the new project's own default applies.
    if st.project_mount() != project.as_ref() {
        st.default_workspace = None;
        st.ad_hoc_workspace = None;
    }
}

fn fold_marker(st: &mut PathState, content: &rumu_core::Content) {
    if let Some(model) = content.decode::<ModelUse>() {
        st.model = Some(model);
    } else if content.decode::<ModelReset>().is_some() {
        st.model = None;
    } else if let Some(use_) = content.decode::<WorkspaceUse>() {
        if let Some(root) = use_.root {
            st.ad_hoc_workspace = Some(Workspace::new(use_.name.clone(), use_.ssh, root, false));
        } else {
            st.ad_hoc_workspace = None;
        }
        st.default_workspace = Some(use_.name);
    } else if let Some(set) = content.decode::<WorkspaceSet>() {
        st.restrict = Some(set.names);
    } else if content.decode::<ProjectDeclined>().is_some() {
        st.auto_project_disabled = true;
    } else if let Some(root) = content.decode::<SessionRoot>() {
        st.assistant = root.assistant.clone();
        // The session's own deck is always at `/cards/self`.
        st.mounts = vec![CardMount::new(root.assistant, "/cards/self", false)];
        for m in root.mounts.into_iter().filter(|m| m.at != "/cards/self") {
            mount(st, m);
        }
    } else if let Some(m) = content.decode::<CardMount>() {
        mount(st, m);
    } else if let Some(unmount) = content.decode::<CardUnmount>() {
        st.mounts.retain(|m| m.at != unmount.at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumu_core::{NodeId, Workspace};

    fn node(body: NodeBody) -> Node {
        Node {
            id: NodeId::new(),
            parent: None,
            session: rumu_core::SessionId::new(),
            at: 0,
            dur_ms: None,
            body,
        }
    }

    fn ws(name: &str, root: &str) -> Workspace {
        Workspace {
            name: name.into(),
            ssh: None,
            root: root.into(),
            read_only: false,
        }
    }

    #[test]
    fn notes_and_workspace_use() {
        // Unknown marker tags are ignored.
        let nodes = vec![
            node(NodeBody::Note {
                source: "system".into(),
                content: rumu_core::Content {
                    text: String::new(),
                    attachments: Vec::new(),
                    data: Some(rumu_core::Tagged {
                        tag: "tag".into(),
                        v: 1,
                        data: serde_json::json!({"name": "infra"}),
                    }),
                },
            }),
            node(NodeBody::Note {
                source: "system".into(),
                content: rumu_core::Content {
                    text: String::new(),
                    attachments: Vec::new(),
                    data: Some(rumu_core::Tagged {
                        tag: "checkpoint".into(),
                        v: 1,
                        data: serde_json::json!({"label": "cp"}),
                    }),
                },
            }),
            node(NodeBody::Note {
                source: "memory".into(),
                content: rumu_core::Content::text("t"),
            }),
            // The latest `workspace.use` marker is the default.
            node(NodeBody::Note {
                source: "system".into(),
                content: rumu_core::Content::marker(&WorkspaceUse::named("a")),
            }),
            node(NodeBody::Note {
                source: "system".into(),
                content: rumu_core::Content::marker(&WorkspaceUse::named("b")),
            }),
        ];

        let st = derive_state(&nodes);
        assert_eq!(st.default_workspace.as_deref(), Some("b"));
    }

    fn set(names: &[&str]) -> Node {
        node(NodeBody::Note {
            source: "system".into(),
            content: rumu_core::Content::marker(&WorkspaceSet {
                names: names.iter().map(|n| (*n).to_owned()).collect(),
            }),
        })
    }

    fn use_(name: &str) -> Node {
        node(NodeBody::Note {
            source: "system".into(),
            content: rumu_core::Content::marker(&WorkspaceUse::named(name)),
        })
    }

    fn use_dir(root: &str) -> Node {
        node(NodeBody::Note {
            source: "system".into(),
            content: rumu_core::Content::marker(&WorkspaceUse::ad_hoc(root, None)),
        })
    }

    fn marker<T: rumu_core::Structured>(t: &T) -> Node {
        node(NodeBody::Note {
            source: "system".into(),
            content: rumu_core::Content::marker(t),
        })
    }

    fn root(mounts: Vec<CardMount>) -> Node {
        marker(&SessionRoot {
            assistant: "x".into(),
            mounts,
        })
    }

    fn project(deck: &str) -> CardMount {
        CardMount::new(deck, format!("/cards/{deck}"), true)
    }

    fn names(st: &PathState) -> Vec<&str> {
        st.workspaces.iter().map(|w| w.name.as_str()).collect()
    }

    fn registry() -> Workspaces {
        let mut projects = rumu_core::ProjectWorkspaces::new();
        projects.insert("p".into(), vec![ws("b", "/b"), ws("a", "/a")]);
        Workspaces::new(projects)
    }

    #[test]
    fn project_workspaces_and_ad_hoc_cwd() {
        let registry = registry();

        // No project: only `@scratch` is present and is the default.
        let merged = merge_workspaces(derive_state(&[root(vec![])]), &registry, &SessionId::new());
        assert_eq!(names(&merged), ["@scratch"]);
        assert!(merged.mounted.is_empty() && merged.project().is_none());
        assert_eq!(merged.default_workspace.as_deref(), Some("@scratch"));

        // Ad-hoc working directory on a projectless session becomes `cwd` and default.
        let merged = merge_workspaces(
            derive_state(&[root(vec![]), use_dir("/tmp/work")]),
            &registry,
            &SessionId::new(),
        );
        assert_eq!(names(&merged), ["cwd", "@scratch"]);
        assert_eq!(merged.default_workspace.as_deref(), Some("cwd"));
        assert_eq!(merged.workspaces[0].root.as_str(), "/tmp/work");

        // A project from the root mounts its inline workspaces in order;
        // the first is the default.
        let merged = merge_workspaces(
            derive_state(&[root(vec![project("p")])]),
            &registry,
            &SessionId::new(),
        );
        assert_eq!(merged.project(), Some("p"));
        assert_eq!(merged.mounted, ["b", "a"]);
        assert_eq!(names(&merged), ["b", "a", "@scratch"]);
        assert_eq!(merged.default_workspace.as_deref(), Some("b"));

        // A marker default wins when it is addressable.
        let merged = merge_workspaces(
            derive_state(&[root(vec![project("p")]), use_("a")]),
            &registry,
            &SessionId::new(),
        );
        assert_eq!(merged.default_workspace.as_deref(), Some("a"));

        // Entering or leaving a project drops the `workspace.use` (and ad-hoc
        // cwd) before it; one after it stays.
        let st =
            |nodes: &[Node]| merge_workspaces(derive_state(nodes), &registry, &SessionId::new());
        let entered = st(&[root(vec![]), use_dir("/tmp/work"), marker(&project("p"))]);
        assert_eq!(entered.default_workspace.as_deref(), Some("b"));
        assert_eq!(names(&entered), ["b", "a", "@scratch"]);
        let left = st(&[
            root(vec![project("p")]),
            use_("a"),
            marker(&CardUnmount {
                at: "/cards/p".into(),
            }),
        ]);
        assert_eq!(left.default_workspace.as_deref(), Some(SCRATCH_WORKSPACE));
        let borrowed = CardMount::new("q", "/cards/q", false);
        let kept = st(&[root(vec![project("p")]), use_("a"), marker(&borrowed)]);
        assert_eq!(kept.default_workspace.as_deref(), Some("a"));
    }

    #[test]
    fn a_path_is_in_one_project_at_most() {
        // An old journal's project, at the point it then had.
        let old: CardMount =
            serde_json::from_value(serde_json::json!({"deck": "p", "at": "/cards/project"}))
                .unwrap();
        assert_eq!(derive_state(&[root(vec![old])]).project(), Some("p"));
        // Another project deck mounted plainly leaves the project as it is.
        let borrowed = CardMount::new("q", "/cards/q", false);
        let st = derive_state(&[root(vec![project("p")]), marker(&borrowed)]);
        assert_eq!(st.project(), Some("p"));
        assert_eq!(st.mounts.len(), 3);
        // A path stored with two projects keeps the first; the later one
        // stays mounted as any deck.
        let st = derive_state(&[
            root(vec![project("p"), project("q")]),
            marker(&project("r")),
        ]);
        assert_eq!(st.project(), Some("p"));
        assert_eq!(st.mounts.iter().filter(|m| m.project).count(), 1);
        assert_eq!(st.mounts.len(), 4);
        // Remounting the project's point replaces it.
        let st = derive_state(&[
            root(vec![project("p")]),
            marker(&CardMount::new("q", "/cards/p", true)),
        ]);
        assert_eq!(st.project(), Some("q"));
    }

    #[test]
    fn a_restriction_narrows_what_the_branch_addresses() {
        let registry = registry();
        let merged = merge_workspaces(
            derive_state(&[root(vec![project("p")]), use_("b"), set(&["a", "ghost"])]),
            &registry,
            &SessionId::new(),
        );
        assert_eq!(names(&merged), ["a", "@scratch"]);
        assert_eq!(merged.mounted, ["a"]);
        // `b` is out of reach now, so the default falls back to the first
        // mounted one.
        assert_eq!(merged.default_workspace.as_deref(), Some("a"));
        // `@rumu` stays a valid default; `@scratch` is still addressable
        // even though the restriction names no workspace.
        let merged = merge_workspaces(
            derive_state(&[set(&[]), use_("@rumu")]),
            &registry,
            &SessionId::new(),
        );
        assert_eq!(names(&merged), ["@scratch"]);
        assert_eq!(merged.default_workspace.as_deref(), Some("@rumu"));
    }

    #[test]
    fn scratch_is_the_sessions_directory_and_survives_restrictions() {
        let session = SessionId::new();
        let registry = registry().with_scratch(std::path::PathBuf::from("/scratch"));

        // A restriction naming an absolute path synthesizes an entry plus
        // `@scratch`, whose root is the session's own directory.
        let merged = merge_workspaces(derive_state(&[set(&["/opt/box"])]), &registry, &session);
        assert_eq!(names(&merged), ["box", "@scratch"]);
        assert_eq!(merged.workspaces[0].root.as_str(), "/opt/box");
        let scratch = merged.workspaces.last().expect("`@scratch` is last");
        assert_eq!(scratch.name, SCRATCH_WORKSPACE);
        assert_eq!(scratch.root.as_str(), format!("/scratch/{session}"));
        // No marker and no project: it is the default.
        assert_eq!(merged.default_workspace.as_deref(), Some(SCRATCH_WORKSPACE));
    }

    #[test]
    fn a_reset_returns_the_path_to_its_assistants_model() {
        let start = root(Vec::new());
        assert_eq!(derive_state(std::slice::from_ref(&start)).model, None);
        let picked = ModelUse {
            model: "a/m".into(),
            effort: Some(rumu_core::Effort::Low),
        };
        let path = [start, marker(&picked)];
        assert_eq!(derive_state(&path).model, Some(picked));
        let path = [path[0].clone(), path[1].clone(), marker(&ModelReset {})];
        assert_eq!(derive_state(&path).model, None);
    }
}
