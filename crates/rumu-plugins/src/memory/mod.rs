//! The memory plugin.
//!
//! Memory is the capability of keeping, finding and using **cards**: markdown
//! files in the **decks** mounted on the branch (`@rumu:/cards/<mount>/<path>`).
//! The decks, their identity and history live in the `rumu-cards` crate; this
//! plugin surfaces their cards to the model through four built-in hooks:
//!
//! - `assistant-intro` on `llm.pre`: once per path, which assistant deck this
//!   is, the mount table, the placement rules and the mounted decks' pinned
//!   cards;
//! - `card-catalog` on `llm.pre`: one catalog per mounted deck (once per
//!   path), skipped when a `recall` role model is configured;
//! - `recall` on `prompt`: asks the `recall` role model to select relevant
//!   cards from the mounted decks' descriptions and imports them as notes;
//! - `card-updates` on `llm.pre`: cards (keyed by deck id and path) whose current
//!   revision differs from the path's last-used revision get a one-line
//!   notice; a pinned one gets its new text instead, and so does a pinned
//!   card the path has not seen.

use std::collections::{BTreeMap, BTreeSet};

use crate::Result;
use async_trait::async_trait;
use rumu_cards::cards::{Loaded, default_mount_point};
use rumu_cards::catalog::{self, CatalogNote};
use rumu_cards::deck::Action;
use rumu_cards::{Cards, Decks, card, usage};
use rumu_core::{
    CardMount, Content, Cx, Decision, Event, HookOutput, HookSpec, Manifest, NodeBody, PathState,
    Plugin, RUMU_WORKSPACE, Role, Structured, Workspaces,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::approve::allowed;

#[cfg(test)]
mod tests;

/// Built-in hook id for the assistant's introduction (fires on `llm.pre`, first).
const ASSISTANT_INTRO_HOOK: &str = "assistant-intro";
/// Built-in hook id for the per-deck card catalogs (fires on `llm.pre`).
const CARD_CATALOG_HOOK: &str = "card-catalog";
/// Built-in hook id for update notices (fires on `llm.pre`, runs last).
const CARD_UPDATES_HOOK: &str = "card-updates";
/// Built-in hook id for prompt recall (fires on `prompt`).
const RECALL_HOOK: &str = "recall";
/// At most this many cards recall selects per prompt.
const RECALL_LIMIT: usize = 3;
/// Rendered-text budget for the bodies recall inlines in one prompt.
const RECALL_BUDGET: usize = 10_000;
/// Tail of the latest assistant reply sent to the selector for short follow-ups.
const RECALL_REPLY_TAIL_CHARS: usize = 600;

const INSTRUCTIONS: &str = "Cards are your memory across conversations: markdown notes at \
`@rumu:/cards/<mount>/<path>`. The decks mounted on this branch appear under `/cards`; your own \
deck is `/cards/self`, and `/cards/<other>` are other mounted decks. Writing to another deck asks \
the user unless they already allowed it. Where a card belongs is in the placement rules of your \
introduction.\n\n\
Finding cards. Relevant cards may arrive on their own, in full, as notes — don't re-read them. \
When a catalog note is present, it lists a deck's most-used cards by path and description, with \
folded directories for the rest. Use `list` and `search` to inspect cards not shown in context, \
and `read` any card that looks relevant. When a note says a card changed, re-read it if it still \
matters.\n\n\
Saving cards. Save what will matter in later conversations: the user's preferences and \
corrections, project facts and conventions, decisions with their reasons, procedures that worked. \
Don't save the state of the current task or anything easily re-derived from the files. `search` \
before creating a card, and update an existing one rather than adding a near-duplicate. A card \
says what holds now: when something changes, rewrite it in place and delete what no longer holds \
— no strikethrough, no dated update notes, no \"previously…\". Its earlier versions stay readable \
at `@rumu:/cards/<path>@`. Keep a dropped approach only as a rule with its reason, when \
that stops it from being tried again. Keep one \
topic per card, grouped with related cards under a shared directory. Name paths with short \
English kebab-case segments, such as `user/profile`.\n\n\
Every card's frontmatter has a one-sentence `description` that clearly states what the card \
covers and when it is useful — recall and catalogs rely on it. Write a card's description and \
body in the language of the conversation. A link card is only `link: @rumu:/cards/<path>` \
(anything else is dropped); reads follow it, writes are refused.";

/// Payload of the `assistant.intro` note (v1): the once-per-path assistant introduction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AssistantIntro {
    name: String,
}

impl Structured for AssistantIntro {
    const TAG: &'static str = "assistant.intro";
    const V: u32 = 1;
}

/// The memory plugin. Card content is read from disk on demand.
pub struct MemoryPlugin {
    decks: Decks,
    workspaces: Workspaces,
}

impl MemoryPlugin {
    pub fn new(decks: Decks) -> Self {
        Self {
            decks,
            workspaces: Workspaces::default(),
        }
    }

    pub fn with_workspaces(mut self, workspaces: Workspaces) -> Self {
        self.workspaces = workspaces;
        self
    }

    /// The mounted card space of the branch.
    fn cards(&self, cx: &Cx) -> Result<Cards> {
        let state = cx.state()?;
        Ok(Cards::new(&self.decks, &state.mounts))
    }
}

/// The built-in hooks: the `llm.pre` passes (introduction, catalog index,
/// then update notices) and prompt recall.
fn builtin_hooks() -> Vec<HookSpec> {
    vec![
        HookSpec {
            id: ASSISTANT_INTRO_HOOK.into(),
            matcher: json!({ "event": "llm.pre" }),
            priority: i32::MAX - 2,
        },
        HookSpec {
            id: CARD_CATALOG_HOOK.into(),
            matcher: json!({ "event": "llm.pre" }),
            priority: i32::MAX - 1,
        },
        HookSpec {
            id: CARD_UPDATES_HOOK.into(),
            matcher: json!({ "event": "llm.pre" }),
            priority: i32::MAX,
        },
        HookSpec {
            id: RECALL_HOOK.into(),
            matcher: json!({ "event": "prompt" }),
            priority: 0,
        },
    ]
}

#[async_trait]
impl Plugin for MemoryPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "memory".into(),
            instructions: Some(INSTRUCTIONS.into()),
            tools: vec![],
            hooks: builtin_hooks(),
        }
    }

    async fn on_hook(
        &self,
        hook_id: &str,
        event: &Event,
        cx: &Cx,
    ) -> rumu_core::Result<HookOutput> {
        let out = match hook_id {
            ASSISTANT_INTRO_HOOK => self.assistant_intro(cx).await,
            CARD_CATALOG_HOOK => self.catalog_notes(cx).await,
            CARD_UPDATES_HOOK => self.update_notices(cx).await,
            RECALL_HOOK => self.recall(event, cx).await,
            _ => Ok(HookOutput::default()),
        };
        out.map_err(rumu_core::Error::from)
    }
}

impl MemoryPlugin {
    /// The `assistant-intro` hook: once per path, say which assistant deck
    /// this is, its mount table, the placement rules and the mounted decks'
    /// pinned cards. Written as a note, so the prompt cache is unaffected.
    async fn assistant_intro(&self, cx: &Cx) -> Result<HookOutput> {
        let state = cx.state()?;
        let Some(deck) = self.decks.get(&state.assistant) else {
            return Ok(HookOutput::default());
        };
        if !cx.index()?.all::<AssistantIntro>().is_empty() {
            return Ok(HookOutput::default());
        }
        let mut text = format!(
            "You are the assistant `{}` (deck id {}). Cards live in the decks mounted under `{RUMU_WORKSPACE}:/cards`.",
            deck.meta.name, deck.meta.id
        );
        match state.project_mount() {
            Some(project) => {
                let name = self.decks.get(&project.deck).map_or_else(
                    || format!("`{}`", project.deck),
                    |d| {
                        format!(
                            "`{}` (`{RUMU_WORKSPACE}:/decks/{}`)",
                            d.meta.name, d.meta.name
                        )
                    },
                );
                text.push_str(&format!(
                    "\nProject: {name}, mounted at `{RUMU_WORKSPACE}:{}`.",
                    project.at
                ));
                let mounted: Vec<_> = state
                    .mounted
                    .iter()
                    .filter_map(|n| state.workspaces.iter().find(|w| &w.name == n))
                    .collect();
                if mounted.is_empty() {
                    text.push_str(" It mounts no workspace.");
                } else {
                    text.push_str(" Its workspaces: ");
                    text.push_str(
                        &mounted
                            .iter()
                            .map(|w| {
                                let rw = if w.read_only { "ro" } else { "rw" };
                                format!("`{}` ({} {}, {rw})", w.name, w.label(), w.root)
                            })
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                    text.push('.');
                }
            }
            None => {
                text.push_str("\nThis session is in no project.");
                if !state.auto_project_disabled {
                    let available: Vec<String> = self
                        .decks
                        .projects()
                        .into_iter()
                        .filter(|d| !d.private())
                        .map(|d| match d.summary() {
                            Some(s) => format!(
                                "- `{}` (`{RUMU_WORKSPACE}:/decks/{}`) — {s}",
                                d.meta.name, d.meta.name
                            ),
                            None => {
                                format!(
                                    "- `{}` (`{RUMU_WORKSPACE}:/decks/{}`)",
                                    d.meta.name, d.meta.name
                                )
                            }
                        })
                        .collect();
                    if !available.is_empty() {
                        text.push_str(
                            "\nAvailable projects (if this conversation clearly belongs to one, \
                             invoke `deck.mount` with `{ project: true }` on its deck immediately \
                             — no approval is needed from an unassigned session):\n",
                        );
                        text.push_str(&available.join("\n"));
                    }
                }
            }
        }
        if let Some(name) = state.default_workspace.as_deref() {
            text.push_str(&format!(
                "\nDefault workspace: `{name}`{} — plain paths and `bash` resolve there.",
                state
                    .workspaces
                    .iter()
                    .find(|w| w.name == name)
                    .map(|w| format!(" ({} {})", w.label(), w.root))
                    .unwrap_or_default()
            ));
        }
        let cards = Cards::new(&self.decks, &state.mounts);
        if cards.mounts().is_empty() {
            text.push_str(" No deck is mounted.");
        } else {
            text.push_str("\nMounts:");
            let session = cx.session.to_string();
            for mounted in cards.mounts() {
                let asks = !allowed(
                    &self.decks,
                    &state,
                    &session,
                    Action::Write,
                    mounted.deck.id(),
                );
                text.push_str(&format!(
                    "\n- `{RUMU_WORKSPACE}:/cards/{}` — deck `{}`{}",
                    mounted.point(),
                    mounted.deck.meta.name,
                    if asks { " (writes ask the user)" } else { "" }
                ));
            }
        }
        text.push_str(&format!(
            "\n`list {RUMU_WORKSPACE}:/decks` lists every deck; `invoke` `deck.mount` (`args: {{at: \
             \"<point>\"}}`, by default its name) or `deck.unmount` on \
             `{RUMU_WORKSPACE}:/decks/<name>` mounts or unmounts one. Another project's deck mounts \
             like any deck, leaving this session's project as it is; `project: true` moves the \
             session into it."
        ));
        text.push_str(
            "\n\nPlacement rules:\n\
1. Put a card in the mounted deck whose charter (its pinned `about` card) fits what the card is \
about, whichever assistant learned it: a fact about the user goes to the user's deck, a fact \
about a project goes to that project's deck.\n\
2. Your own deck (`/cards/self`) is your own memory: your persona and instructions, what you \
learned from your own work (approaches that worked, mistakes to avoid), and work under way outside \
any project. A card no mounted deck fits also stays there until one does; then move it (`write` \
with `from`).\n\
3. Process stays in sessions (`@rumu:/sessions` is memory too); only conclusions become cards.\n\
4. Link related cards instead of copying them. In a card's body, link a card of the same deck by \
its path relative to the card (`[deploy](../ops/deploy)`), never by its mount path. For a card in \
another deck, write a link card in this deck (`link: @rumu:/cards/<path>`) and link to that.\n\
5. A deck's structure lives in its charter: when you add a directory or change what one holds, \
update the charter (what each directory holds, what to read first). Keep no separate index card: \
the catalog lists the cards.",
        );
        let others: Vec<String> = self
            .decks
            .assistants()
            .into_iter()
            .filter(|d| d.id() != deck.id() && self.decks.visible(d.id(), deck.id(), &state.mounts))
            .map(|d| match d.summary() {
                Some(s) => format!("`{}` (id {}: {s})", d.meta.name, d.id()),
                None => format!("`{}` (id {})", d.meta.name, d.id()),
            })
            .collect();
        if !others.is_empty() {
            text.push_str(&format!(
                "\n\nOther assistants (`session.create` on `@rumu:/sessions` takes the id as `assistant`): {}.",
                others.join(", ")
            ));
        }
        let mut pinned = Vec::new();
        // Each pinned card shown is a use of its revision, so a later change
        // brings the new text (see `update_notices`).
        let mut seen = Vec::new();
        for mounted in cards.mounts() {
            for card in mounted.deck.pinned()? {
                let public = mounted.card_path(&card.path);
                pinned.push(format!("## {public}\n{}", card.body.trim_end()));
                seen.push(Content::marker(&usage::CardImport {
                    deck: mounted.deck.id().to_owned(),
                    path: card.path.clone(),
                    rev: card.revision.clone(),
                }));
            }
        }
        if !pinned.is_empty() {
            text.push_str("\n\nPinned cards:\n\n");
            text.push_str(&pinned.join("\n\n"));
        }
        let mut effects = vec![Content::note_with(
            text,
            &AssistantIntro {
                name: deck.meta.name.clone(),
            },
        )];
        effects.extend(seen);
        Ok(HookOutput {
            effects,
            decision: Decision::Pass,
        })
    }

    /// The `card-catalog` hook: one note per mounted deck at the first model
    /// call of a path that has no catalog yet. Skipped when the `recall` role
    /// is configured (the selector reads the full list on each turn instead).
    async fn catalog_notes(&self, cx: &Cx) -> Result<HookOutput> {
        if cx.has_role(Role::Recall) || !cx.index()?.all::<CatalogNote>().is_empty() {
            return Ok(HookOutput::default());
        }
        let cards = self.cards(cx)?;
        let state = cx.state()?;
        let now_ms = rumu_core::now();
        let mut effects = Vec::new();
        for mounted in cards.mounts() {
            let note = catalog::deck_catalog(
                &self.decks,
                &mounted.deck,
                &mounted.mount.at,
                &state.assistant,
                now_ms,
            )?;
            if !note.entries.is_empty() || !note.folded.is_empty() {
                effects.push(Content::note_with(note.markdown(), &note));
            }
        }
        Ok(HookOutput {
            effects,
            decision: Decision::Pass,
        })
    }

    /// The `card-updates` hook: one-line notices for used cards whose current
    /// revision differs from the last-used one. A notice already on the path
    /// for that `(deck, path, rev)` is not repeated.
    async fn update_notices(&self, cx: &Cx) -> Result<HookOutput> {
        let cards = self.cards(cx)?;
        let nodes = cx.path()?;
        let uses = usage::uses_on_path(&nodes);
        let seen = cx.index()?.all::<usage::CardUpdate>();
        let mounted = cards.deck_ids();
        // Live cards outside the mounted decks that a mounted link still
        // shares; read only when a changed card's deck is not mounted.
        let mut linked: Option<BTreeSet<(String, String)>> = None;
        let mut out = HookOutput::default();
        for ((deck_id, path), u) in &uses {
            let deck = self.decks.get(deck_id);
            let card = deck
                .as_ref()
                .and_then(|deck| deck.read(path).ok().flatten())
                .map(|text| card::parse_card(path, &text));
            let shown = cards.public_path(deck_id, path).unwrap_or_else(|| {
                let name = deck
                    .as_ref()
                    .map(|d| d.meta.name.clone())
                    .unwrap_or_else(|| deck_id.clone());
                format!("{name}:{path}")
            });
            let (rev, text) = match card {
                Some(c) if Some(c.revision.as_str()) == u.rev.as_deref() => continue,
                // A pinned card is meant to be in context: its new text comes
                // in full, and records the revision as seen.
                Some(c) if c.pinned() && mounted.contains(deck_id) => {
                    out.effects.push(Content::note_with(
                        format!(
                            "(Updated pinned card — supersedes rev {} seen earlier on this branch.)\n{}",
                            u.rev.as_deref().unwrap_or("?"),
                            card::render(&shown, &c.body),
                        ),
                        &usage::CardImport {
                            deck: deck_id.clone(),
                            path: path.clone(),
                            rev: c.revision,
                        },
                    ));
                    continue;
                }
                Some(c) => {
                    // An unmounted card is no longer updated.
                    if !mounted.contains(deck_id) {
                        if linked.is_none() {
                            linked = Some(cards.identities()?.into_values().collect());
                        }
                        if !linked
                            .as_ref()
                            .is_some_and(|l| l.contains(&(deck_id.clone(), path.clone())))
                        {
                            continue;
                        }
                    }
                    (
                        c.revision.clone(),
                        format!(
                            "Card `{RUMU_WORKSPACE}:/cards/{shown}` changed since this branch last \
                             read it (rev {} → {}). Re-read it if it is still relevant.",
                            u.rev.as_deref().unwrap_or("?"),
                            c.revision,
                        ),
                    )
                }
                None => {
                    // The card is gone; its path is where it was.
                    if !mounted.contains(deck_id) {
                        continue;
                    }
                    (
                        "deleted".to_owned(),
                        format!(
                            "Card `{RUMU_WORKSPACE}:/cards/{shown}` was deleted after this branch last read it (last seen rev {}); its snapshot in this conversation is unchanged.",
                            u.rev.as_deref().unwrap_or("?"),
                        ),
                    )
                }
            };
            if seen
                .iter()
                .any(|e| e.value.deck == *deck_id && e.value.path == *path && e.value.rev == rev)
            {
                continue;
            }
            out.effects.push(Content::note_with(
                text,
                &usage::CardUpdate {
                    deck: deck_id.clone(),
                    path: path.clone(),
                    rev,
                },
            ));
        }
        // Pinned cards the branch has not seen: pinned (or written) since.
        for m in cards.mounts() {
            for c in m.deck.pinned()? {
                if uses.contains_key(&(m.deck.id().to_owned(), c.path.clone())) {
                    continue;
                }
                out.effects.push(Content::note_with(
                    format!(
                        "(Pinned card, not seen on this branch before.)\n{}",
                        card::render(&m.card_path(&c.path), &c.body),
                    ),
                    &usage::CardImport {
                        deck: m.deck.id().to_owned(),
                        path: c.path,
                        rev: c.revision,
                    },
                ));
            }
        }
        Ok(out)
    }

    /// The `recall` hook: first checks whether an unassigned session's prompt
    /// mentions a path inside a non-private project workspace and auto-enters
    /// that project; then, when a `recall` role model is configured, asks it to
    /// pick up to [`RECALL_LIMIT`] relevant cards from the mounted decks'
    /// `path: description` list and imports them as notes until
    /// [`RECALL_BUDGET`] is spent.
    async fn recall(&self, event: &Event, cx: &Cx) -> Result<HookOutput> {
        let Some(text) = event.fields.text.as_deref().map(str::trim) else {
            return Ok(HookOutput::default());
        };
        if text.is_empty() {
            return Ok(HookOutput::default());
        }
        let state = cx.state()?;
        let mut out = HookOutput::default();
        let mut mounts = state.mounts.clone();
        if let Some((mount, effects)) = self.maybe_auto_project(text, &state, cx)? {
            mounts.retain(|m| m.at != mount.at);
            mounts.push(mount);
            out.effects.extend(effects);
        }
        if !cx.has_role(Role::Recall) {
            return Ok(out);
        }
        let cards = Cards::new(&self.decks, &mounts);
        let all = cards.all()?;
        // Stable, display-path-ordered manifest of non-pinned live cards so
        // the selector's system prompt hits prefix cache across turns.
        let mut by_path: BTreeMap<String, Loaded> = BTreeMap::new();
        let mut by_public: BTreeMap<String, String> = BTreeMap::new();
        for loaded in all.into_values() {
            if loaded.dangling.is_some() || (loaded.card.pinned() && loaded.link.is_none()) {
                continue;
            }
            let display = loaded.card.path.clone();
            if loaded.path != display {
                by_public.insert(loaded.path.clone(), display.clone());
            }
            by_path.insert(display, loaded);
        }
        if by_path.is_empty() {
            return Ok(out);
        }

        let system = selector_system(&by_path);
        let nodes = cx.path()?;
        let prompt = selector_prompt(text, last_reply_tail(&nodes));
        let Some(reply) = cx.complete_role(Role::Recall, &system, &prompt).await? else {
            return Ok(out);
        };
        let selected = parse_selected(&reply);
        if selected.is_empty() {
            return Ok(out);
        }

        let uses = usage::uses_on_path(&nodes);
        let mut budget = RECALL_BUDGET;
        let mut seen = BTreeSet::new();
        for raw in selected {
            let norm = raw
                .trim()
                .trim_start_matches("@rumu:/cards/")
                .trim_start_matches("/cards/")
                .trim_start_matches('/');
            let key = by_public.get(norm).map(String::as_str).unwrap_or(norm);
            let Some(loaded) = by_path.get(key) else {
                continue;
            };
            if !seen.insert((loaded.deck.clone(), loaded.content_path.clone())) {
                continue;
            }
            let last = uses
                .get(&(loaded.deck.clone(), loaded.content_path.clone()))
                .and_then(|u| u.rev.as_deref());
            let Some(body) = import_body(loaded, last) else {
                continue;
            };
            if body.len() > budget {
                continue;
            }
            budget -= body.len();
            out.effects.push(Content::note_with(
                body,
                &usage::CardImport {
                    deck: loaded.deck.clone(),
                    path: loaded.content_path.clone(),
                    rev: loaded.card.revision.clone(),
                },
            ));
        }
        Ok(out)
    }

    /// If the branch has no project and auto-attachment is not disabled, scan
    /// `text` for local paths matching a unique non-private project workspace
    /// root and return its auto-mount plus note effects.
    fn maybe_auto_project(
        &self,
        text: &str,
        state: &PathState,
        cx: &Cx,
    ) -> Result<Option<(CardMount, Vec<Content>)>> {
        if state.project().is_some() || state.auto_project_disabled {
            return Ok(None);
        }
        let mut matched: Option<(String, String)> = None;
        for candidate in extract_local_paths(text) {
            let Some(pid) = self
                .workspaces
                .find_project_by_path(&candidate, None, |id| {
                    self.decks
                        .get(id)
                        .is_some_and(|d| d.project() && !d.private())
                })
            else {
                continue;
            };
            match &matched {
                None => matched = Some((pid, candidate)),
                Some((prev, _)) if prev == &pid => {}
                // Prompt references paths from multiple distinct projects: don't guess.
                Some(_) => return Ok(None),
            }
        }
        let Some((pid, matched_path)) = matched else {
            return Ok(None);
        };
        let Some(deck) = self.decks.get(&pid) else {
            return Ok(None);
        };
        let at = state
            .mounts
            .iter()
            .find(|m| m.deck == pid)
            .map(|m| m.at.clone())
            .unwrap_or_else(|| default_mount_point(&deck.meta.name, "project", &state.mounts));
        let mount = CardMount::auto_project(pid, &at);
        let workspaces = self.workspaces.project(deck.id());
        let ws_note = if workspaces.is_empty() {
            String::new()
        } else {
            let list = workspaces
                .iter()
                .map(|w| format!("`{}` ({} {})", w.name, w.label(), w.root))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                " Its workspaces: {list}. Default workspace is now `{}`.",
                workspaces[0].name
            )
        };
        let mut note_text = format!(
            "Auto-entered project `{}` from path `{matched_path}`, mounted at \
             `{RUMU_WORKSPACE}:{at}`.{ws_note}",
            deck.meta.name
        );
        let mut effects = Vec::new();
        let intro_seen = !cx.index()?.all::<AssistantIntro>().is_empty();
        if intro_seen {
            let point = at.trim_start_matches("/cards/");
            let pinned = deck.pinned().unwrap_or_default();
            if !pinned.is_empty() {
                note_text.push_str("\nPinned cards:\n");
                for c in &pinned {
                    note_text.push_str(&format!("## {point}/{}\n{}\n", c.path, c.body.trim_end()));
                    effects.push(Content::marker(&usage::CardImport {
                        deck: deck.id().to_owned(),
                        path: c.path.clone(),
                        rev: c.revision.clone(),
                    }));
                }
            }
        }
        let mut all_effects = vec![Content::note_with(note_text, &mount)];
        all_effects.extend(effects);
        Ok(Some((mount, all_effects)))
    }
}

/// Extract local absolute or `~/…` path-like tokens from free text, expanding
/// `~` to `$HOME`.
fn extract_local_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split_whitespace() {
        let trimmed = raw.trim_matches(|c: char| {
            matches!(
                c,
                '`' | '"'
                    | '\''
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | ','
                    | ';'
                    | '。'
                    | '，'
                    | '、'
                    | '（'
                    | '）'
                    | '「'
                    | '」'
                    | '《'
                    | '》'
                    | ':'
            )
        });
        if trimmed.len() < 2 {
            continue;
        }
        if trimmed.starts_with("~/") {
            out.push(crate::workspaces::expand_tilde(trimmed));
        } else if trimmed.starts_with('/') && !trimmed.starts_with("//") {
            out.push(trimmed.to_owned());
        }
    }
    out
}

/// The selector's system prompt: instructions + every eligible mounted card's
/// `path: description` line. Kept invariant across turns for prefix caching.
fn selector_system(cards: &BTreeMap<String, Loaded>) -> String {
    let mut out = format!(
        "You select memory cards relevant to the user's message.\n\n\
         Rules:\n\
         - Return a JSON object `{{\"selected\": [\"path\", ...]}}` with at most {RECALL_LIMIT} \
         paths from the list below, most relevant first.\n\
         - Only select cards you are certain will clearly help answer or act on the message.\n\
         - When no card is clearly useful, return `{{\"selected\": []}}`.\n\
         - Be conservative with broad profile or about cards unless the message specifically \
         depends on them.\n\
         - Reply with only the JSON object.\n\n\
         Available cards:\n"
    );
    for (path, loaded) in cards {
        match loaded.card.summary() {
            Some(desc) => out.push_str(&format!("- {path}: {desc}\n")),
            None => out.push_str(&format!("- {path}\n")),
        }
    }
    out
}

/// The selector's user prompt: the current message, preceded by the tail of
/// the latest assistant reply when there is one (for short follow-ups).
fn selector_prompt(message: &str, prev_reply: Option<String>) -> String {
    match prev_reply {
        Some(tail) => format!(
            "Previous assistant reply (tail):\n{tail}\n\nSelect cards relevant to:\n{message}"
        ),
        None => format!("Select cards relevant to:\n{message}"),
    }
}

/// Tail of the latest non-empty assistant reply on `nodes`, capped to
/// [`RECALL_REPLY_TAIL_CHARS`] characters.
fn last_reply_tail(nodes: &[rumu_core::Node]) -> Option<String> {
    let text = nodes.iter().rev().find_map(|n| match &n.body {
        NodeBody::Assistant { content, .. } if !content.text.trim().is_empty() => {
            Some(content.text.trim())
        }
        _ => None,
    })?;
    let total = text.chars().count();
    if total <= RECALL_REPLY_TAIL_CHARS {
        return Some(text.to_owned());
    }
    let skip = total - RECALL_REPLY_TAIL_CHARS;
    Some(text.chars().skip(skip).collect())
}

/// Parse `{"selected": [...]}` (or `selected_memories`), tolerating markdown
/// code fences and surrounding prose.
fn parse_selected(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let body = trimmed
        .strip_prefix("```")
        .and_then(|s| s.split_once('\n').map(|(_, rest)| rest))
        .and_then(|s| s.rsplit_once("```").map(|(inner, _)| inner))
        .unwrap_or(trimmed);
    let Some(start) = body.find('{') else {
        return Vec::new();
    };
    let Some(end) = body.rfind('}') else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&body[start..=end]) else {
        return Vec::new();
    };
    let Some(list) = val
        .get("selected")
        .or_else(|| val.get("selected_memories"))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    list.iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_owned)
        .take(RECALL_LIMIT)
        .collect()
}

/// The revision-aware body to import: `None` when the branch already saw this
/// revision (an import or a read — both are usage records); an "Updated card"
/// prefix when it saw an older one.
fn import_body(loaded: &Loaded, last: Option<&str>) -> Option<String> {
    let rendered = loaded.card.render();
    match last {
        Some(rev) if rev == loaded.card.revision => None,
        Some(old) => Some(format!(
            "(Updated card — supersedes rev {old} read earlier on this branch.)\n{rendered}"
        )),
        None => Some(rendered),
    }
}
