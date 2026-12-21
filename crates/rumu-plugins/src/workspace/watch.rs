//! `bash` watch mode: a background bash whose new output lines reach its
//! owner branch while it runs, until its `timeout` if it has one. Lines are scanned as
//! they arrive (`match` picks the event lines, `until` ends the watch),
//! batched (a quiet gap or a longest wait) and posted through the plugin's
//! inbox as notes, under a token-bucket rate limit that defers batches
//! rather than dropping them; a sustained flood pauses watching without
//! killing the command. With `silence`, a stretch without events is one.
//! `task.update` on `@rumu:/tasks/<id>` adjusts, attaches, or stops watching
//! while the command keeps running. The batch still pending
//! when the watch ends is not posted: it is the task's result, so the
//! kernel's completion note carries it once. Dropping the run (`task.kill`,
//! an abort) drops the batching with it, so nothing is posted afterwards.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use rumu_core::{
    BranchId, BranchKind, Content, Cx, Inbox, Post, QUOTE_CHARS, RUMU_WORKSPACE, SessionId,
    Structured, TaskId, TaskInfo, ToolError, ToolResult, quote, truncate_middle,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::Instant;
use tracing::warn;

use super::WorkspacePlugin;

/// `bash`'s `watch` argument (`{}` watches every line).
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct WatchArgs {
    /// regex: only matching lines are events (all output still lands in
    /// `@rumu:/tasks/<id>/output`)
    #[serde(rename = "match")]
    filter: Option<String>,
    /// regex: a matching line is the last event; the command is then killed
    until: Option<String>,
    /// seconds: an event when no new output (matching lines with `match`)
    /// came for this long
    silence: Option<u64>,
}

/// The longest lifetime (`bash`'s `timeout` in watch mode), in seconds.
pub(super) const LIFETIME_MAX: u64 = 86_400;

/// Posts the rate limit lets through in a burst.
const BUCKET: u32 = 10;

/// Characters of a batch shown inline; a longer one keeps its start and end
/// and points at its lines in `@rumu:/tasks/<id>/output`.
const INLINE_LIMIT: usize = 2_000;

/// Characters a batch keeps of its start, and of its end: within
/// [`INLINE_LIMIT`] together with the omission marker.
const KEEP: usize = INLINE_LIMIT * 9 / 20;

/// Bytes of one line kept for matching; the rest of a longer line is only
/// in the task's output.
const LINE_MAX: usize = 64 * 1024;

/// When a batch is flushed (after `quiet` without new event lines, or `max`
/// after its first, whichever comes first) and the rate limit: one post per
/// `refill` beyond a burst of [`BUCKET`]; batches deferred for longer than
/// `flood` end the watch. `second` is the unit of `silence`.
#[derive(Debug, Clone, Copy)]
pub(super) struct WatchTiming {
    pub quiet: Duration,
    pub max: Duration,
    pub refill: Duration,
    pub flood: Duration,
    pub second: Duration,
}

impl Default for WatchTiming {
    fn default() -> Self {
        Self {
            quiet: Duration::from_secs(1),
            max: Duration::from_secs(5),
            refill: Duration::from_secs(2),
            flood: Duration::from_secs(30),
            second: Duration::from_secs(1),
        }
    }
}

/// Payload of a watch event note (`workspace.watch` v1): the batch's lines in
/// `@rumu:/tasks/<id>/output`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct WatchEvent {
    pub task: TaskId,
    pub from: usize,
    pub to: usize,
    /// Whether the note cut the middle of the batch.
    pub truncated: bool,
    /// Event lines in the batch (0 in notes written before it existed).
    #[serde(default)]
    pub count: usize,
    /// Whether the watch has a `match` filter (the lines are matching ones).
    #[serde(default)]
    pub matching: bool,
}

impl Structured for WatchEvent {
    const TAG: &'static str = "workspace.watch";
    const V: u32 = 1;
}

/// Payload of a watch's `silence` note (`workspace.watch_silence` v1): no
/// event came for `secs` seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct WatchSilence {
    pub task: TaskId,
    pub secs: u64,
    /// Whether the watch has a `match` filter (no matching line came).
    pub matching: bool,
}

impl Structured for WatchSilence {
    const TAG: &'static str = "workspace.watch_silence";
    const V: u32 = 1;
}

/// Event lines not yet posted, numbered by their place in the task's output
/// (1-based), and when the batch started and last grew. Only its start and
/// end are kept, as much as a note shows.
#[derive(Default)]
struct Batch {
    head: Vec<(usize, String)>,
    tail: VecDeque<(usize, String)>,
    head_chars: usize,
    tail_chars: usize,
    count: usize,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Batch {
    fn push(&mut self, n: usize, text: &str, now: Instant) {
        self.touch(now);
        self.count += 1;
        let chars = text.chars().count() + 1;
        if self.head_chars < KEEP {
            self.head_chars += chars;
            self.head.push((n, text.to_owned()));
            return;
        }
        self.tail_chars += chars;
        self.tail.push_back((n, text.to_owned()));
        while self.tail_chars > KEEP && self.tail.len() > 1 {
            if let Some((_, t)) = self.tail.pop_front() {
                self.tail_chars -= t.chars().count() + 1;
            }
        }
    }

    /// Mark new pending output (a line, or an unfinished one).
    fn touch(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// When the pending output is due; `None` when there is none.
    fn due(&self, timing: WatchTiming) -> Option<Instant> {
        Some((self.last? + timing.quiet).min(self.first? + timing.max))
    }
}

/// The scan of the command's output so far.
#[derive(Default)]
struct Scan {
    /// The unfinished last line, up to [`LINE_MAX`] bytes.
    partial: String,
    /// Bytes of `partial` already posted (without `match`, a quiet gap posts
    /// an unfinished line).
    shown: usize,
    /// Finished lines in the task's output.
    seen: usize,
    /// The output ends inside a line.
    open: bool,
    batch: Batch,
    /// The line `until` matched: the watch is over.
    until: Option<usize>,
    /// When the last event line came (`None`: none yet), and whether the
    /// silence since then was posted.
    heard: Option<Instant>,
    hushed: bool,
}

impl Scan {
    fn heard(&mut self, now: Instant) {
        self.heard = Some(now);
        self.hushed = false;
    }
}

/// A batch rendered with its task-view line numbers.
struct Rendered {
    body: String,
    count: usize,
    from: usize,
    to: usize,
    truncated: bool,
}

/// The rate limit: up to [`BUCKET`] tokens, one more per `refill`.
struct Bucket {
    tokens: u32,
    since: Instant,
}

impl Bucket {
    fn new(now: Instant) -> Self {
        Self {
            tokens: BUCKET,
            since: now,
        }
    }

    /// Spend a token, or tell when the next one comes.
    fn take(&mut self, now: Instant, refill: Duration) -> Result<(), Instant> {
        if self.tokens >= BUCKET {
            self.since = now;
        } else {
            let earned = (now - self.since).as_nanos() / refill.as_nanos().max(1);
            let earned = earned.min(u128::from(BUCKET - self.tokens)) as u32;
            self.tokens += earned;
            self.since = if self.tokens >= BUCKET {
                now
            } else {
                self.since + refill * earned
            };
        }
        if self.tokens == 0 {
            return Err(self.since + refill);
        }
        self.tokens -= 1;
        Ok(())
    }
}

/// Key identifying a running `bash` call in [`WorkspacePlugin::watches`].
pub(super) type WatchKey = (SessionId, BranchId, String);

/// Compiled watch rules (replaceable while the command keeps running).
pub(super) struct WatchSpec {
    filter: Option<Regex>,
    until: Option<Regex>,
    /// The `silence` argument, and as a duration.
    silence: Option<(u64, Duration)>,
}

impl WatchSpec {
    fn compile(args: WatchArgs, second: Duration) -> ToolResult<Self> {
        let regex = |name: &str, re: Option<String>| {
            re.map(|re| Regex::new(&re))
                .transpose()
                .map_err(|e| ToolError::model(format!("`watch.{name}`: {e}")))
        };
        let filter = regex("match", args.filter)?;
        let until = regex("until", args.until)?;
        let silence = match args.silence {
            Some(0) => return Err(ToolError::model("`watch.silence` must be at least 1")),
            s => s.map(|s| {
                let d = second * u32::try_from(s).unwrap_or(u32::MAX);
                (s, d)
            }),
        };
        Ok(Self {
            filter,
            until,
            silence,
        })
    }

    /// One-line summary of the active rules (`all lines`, or `match="…", …`).
    pub(super) fn describe(&self) -> String {
        let mut parts = Vec::new();
        match &self.filter {
            Some(re) => parts.push(format!("match={}", quote(re.as_str(), QUOTE_CHARS))),
            None => parts.push("all lines".into()),
        }
        if let Some(re) = &self.until {
            parts.push(format!("until={}", quote(re.as_str(), QUOTE_CHARS)));
        }
        if let Some((secs, _)) = self.silence {
            parts.push(format!("silence={secs}s"));
        }
        parts.join(", ")
    }
}

/// Active watching state: the task id and inbox events go to, the rules, and
/// when this configuration took effect (baseline for `silence`).
struct Active {
    task: TaskId,
    inbox: Arc<dyn Inbox>,
    spec: WatchSpec,
    started: Instant,
}

/// Mutable state of a [`Watch`], updated by output chunks and live
/// `task.watch` / `task.unwatch` calls.
#[derive(Default)]
struct State {
    active: Option<Active>,
    generation: u64,
    scan: Scan,
}

/// Why a watch ended its command before the command exited on its own.
pub(super) enum WatchEnd {
    Until(String),
    ExpiredWatched(String),
    ExpiredPlain(u64),
}

/// A live watch handle attached to a running `bash` call. Watching may be
/// active from the start (`bash`'s `watch` arg) or turned on, replaced, and
/// turned off while the command keeps running (`task.update`).
pub(super) struct Watch {
    /// ` (<description>)`, or empty.
    label: String,
    timing: WatchTiming,
    /// Its `timeout`, if it has one.
    lifetime: Option<Duration>,
    state: Mutex<State>,
    notify: Notify,
}

/// Removes a running `bash` call from [`WorkspacePlugin::watches`] when the
/// call ends or is dropped (killed / aborted).
pub(super) struct WatchGuard<'a> {
    plugin: &'a WorkspacePlugin,
    key: WatchKey,
}

impl Drop for WatchGuard<'_> {
    fn drop(&mut self) {
        self.plugin.watches.lock().unwrap().remove(&self.key);
    }
}

fn format_label(description: Option<&str>) -> String {
    description
        .filter(|d| !d.trim().is_empty())
        .map(|d| format!(" ({})", d.trim()))
        .unwrap_or_default()
}

/// Check that `branch` is not a sub-agent (sub-agents wait for their own
/// tasks and cannot watch).
fn check_not_sub_agent(cx: &Cx) -> ToolResult<()> {
    let (_, _, branches) = cx.history().session_tree(&cx.session)?;
    if branches
        .iter()
        .any(|b| b.id == cx.branch && matches!(b.kind, BranchKind::Agent { .. }))
    {
        return Err(ToolError::model(
            "`watch` is not available in a sub-agent: it waits for its own tasks; run the \
             command without `watch`",
        ));
    }
    Ok(())
}

/// Look up the live kernel task backing the current `bash` call.
fn current_task_id(cx: &Cx, param: &str) -> ToolResult<TaskId> {
    let call = cx
        .call()
        .filter(|c| c.background)
        .ok_or_else(|| ToolError::model(format!("`{param}` needs `background: true`")))?;
    cx.history()
        .tasks(&cx.session)?
        .into_iter()
        .find(|t| t.call_id == call.id && t.branch == cx.branch)
        .map(|t| t.id)
        .ok_or_else(|| ToolError::model(format!("`{param}`: no task runs this call")))
}

/// A validated `watch` change from `task.update`, ready to apply after
/// `set_resident` succeeds.
pub(super) enum PreparedWatch {
    Set {
        watch: Arc<Watch>,
        task: TaskId,
        inbox: Arc<dyn Inbox>,
        spec: WatchSpec,
    },
    Clear(Arc<Watch>),
}

impl PreparedWatch {
    pub(super) fn apply(self) -> String {
        match self {
            Self::Set {
                watch,
                task,
                inbox,
                spec,
            } => {
                let desc = spec.describe();
                watch.configure(task, inbox, spec);
                format!("watching ({desc})")
            }
            Self::Clear(watch) => {
                if watch.unwatch() {
                    "watch stopped; the command keeps running".to_owned()
                } else {
                    "not being watched".to_owned()
                }
            }
        }
    }
}

impl WorkspacePlugin {
    /// Check that this `bash` call may watch: a model's background call on a
    /// branch that is not a sub-agent (it waits for its own tasks), with the
    /// task the kernel started for it and valid patterns. `timeout` is the
    /// watch's lifetime. `resident` defaults to `true` for a watch unless the
    /// caller explicitly passed `false`.
    pub(super) fn watch_for(
        &self,
        cx: &Cx,
        args: WatchArgs,
        resident: bool,
        timeout: Option<u64>,
        description: Option<&str>,
    ) -> ToolResult<Watch> {
        let task = current_task_id(cx, "watch")?;
        let spec = WatchSpec::compile(args, self.watch_timing.second)?;
        let inbox = self
            .inbox
            .get()
            .cloned()
            .ok_or_else(|| ToolError::model("`watch` is not available on this host"))?;
        check_not_sub_agent(cx)?;
        if resident {
            cx.set_resident(&task, true)
                .map_err(|e| ToolError::model(format!("`watch`: {e}")))?;
        }
        Ok(Watch {
            label: format_label(description),
            timing: self.watch_timing,
            lifetime: timeout.map(|t| Duration::from_secs(t.clamp(1, LIFETIME_MAX))),
            state: Mutex::new(State {
                active: Some(Active {
                    task,
                    inbox,
                    spec,
                    started: Instant::now(),
                }),
                generation: 0,
                scan: Scan::default(),
            }),
            notify: Notify::new(),
        })
    }

    /// Build and register a live [`Watch`] handle for a `bash` call so
    /// `task.update` can control it while it runs, and apply `resident` when
    /// asked. Returns `None` for calls outside a top-level model call (e.g.
    /// `code` scripts).
    pub(super) fn bash_watch(
        &self,
        cx: &Cx,
        args: Option<WatchArgs>,
        resident: Option<bool>,
        timeout: Option<u64>,
        description: Option<&str>,
    ) -> ToolResult<Option<(Arc<Watch>, WatchGuard<'_>)>> {
        if resident.is_some() && !cx.call().is_some_and(|c| c.background) {
            return Err(ToolError::model("`resident` needs `background: true`"));
        }
        let watch = match args {
            Some(args) => {
                self.watch_for(cx, args, resident.unwrap_or(true), timeout, description)?
            }
            None => {
                if resident == Some(true) {
                    let task = current_task_id(cx, "resident")?;
                    cx.set_resident(&task, true)
                        .map_err(|e| ToolError::model(format!("`resident`: {e}")))?;
                }
                let Some(call) = cx.call().filter(|c| c.parent.is_none()) else {
                    return Ok(None);
                };
                let lifetime = timeout
                    .filter(|_| call.background)
                    .map(|t| Duration::from_secs(t.clamp(1, LIFETIME_MAX)));
                Watch {
                    label: format_label(description),
                    timing: self.watch_timing,
                    lifetime,
                    state: Mutex::default(),
                    notify: Notify::new(),
                }
            }
        };
        let call = cx.call().expect("checked above");
        let key = (cx.session.clone(), cx.branch.clone(), call.id.clone());
        let watch = Arc::new(watch);
        self.watches
            .lock()
            .unwrap()
            .insert(key.clone(), Arc::clone(&watch));
        Ok(Some((watch, WatchGuard { plugin: self, key })))
    }

    /// Validate a `watch` change from `task.update` (`Some(args)` sets or
    /// replaces it, `None` stops watching) without mutating anything yet.
    pub(super) fn prepare_watch_update(
        &self,
        cx: &Cx,
        info: &TaskInfo,
        patch: Option<WatchArgs>,
    ) -> ToolResult<PreparedWatch> {
        let watch = self.running_bash_watch(cx, info)?;
        match patch {
            Some(args) => {
                let spec = WatchSpec::compile(args, self.watch_timing.second)?;
                let inbox = self
                    .inbox
                    .get()
                    .cloned()
                    .ok_or_else(|| ToolError::model("`watch` is not available on this host"))?;
                check_not_sub_agent(cx)?;
                Ok(PreparedWatch::Set {
                    watch,
                    task: info.id.clone(),
                    inbox,
                    spec,
                })
            }
            None => Ok(PreparedWatch::Clear(watch)),
        }
    }

    /// One-line description of `info`'s active watch, if any (shown in
    /// `read @rumu:/tasks/<id>`).
    pub(super) fn task_watch_summary(&self, info: &TaskInfo) -> Option<String> {
        if !info.status.is_running() {
            return None;
        }
        let key = (
            info.session.clone(),
            info.branch.clone(),
            info.call_id.clone(),
        );
        let watch = self.watches.lock().unwrap().get(&key).cloned()?;
        watch.describe()
    }

    fn running_bash_watch(&self, cx: &Cx, info: &TaskInfo) -> ToolResult<Arc<Watch>> {
        if !info.status.is_running() {
            return Err(ToolError::model(format!(
                "task {} is not running ({})",
                info.id,
                info.status.label()
            )));
        }
        if info.branch != cx.branch {
            return Err(ToolError::model(format!(
                "task {} belongs to another branch",
                info.id
            )));
        }
        let key = (
            info.session.clone(),
            info.branch.clone(),
            info.call_id.clone(),
        );
        self.watches
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or_else(|| ToolError::model(format!("task {} is not a running bash task", info.id)))
    }
}

/// Append `text` to a line, keeping at most [`LINE_MAX`] bytes.
fn append_capped(line: &mut String, text: &str) {
    let room = LINE_MAX.saturating_sub(line.len());
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    line.push_str(&text[..end]);
}

/// Batch one finished line `n` if it is an event under `spec`; `true` when
/// `until` matched it.
fn scan_line(spec: &WatchSpec, s: &mut Scan, n: usize, line: &str, now: Instant) -> bool {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let rest = line.get(std::mem::take(&mut s.shown)..).unwrap_or("");
    if spec.until.as_ref().is_some_and(|re| re.is_match(line)) {
        s.batch.push(n, rest, now);
        s.until = Some(n);
        return true;
    }
    let event = match &spec.filter {
        Some(re) => re.is_match(line),
        None => !rest.is_empty(),
    };
    if event {
        s.batch.push(n, rest, now);
        s.heard(now);
    }
    false
}

/// Render a taken batch with task-view line numbers (lock-free).
fn render_batch(
    cx: &Cx,
    task: &TaskId,
    numbered: bool,
    batch: Batch,
    lines: usize,
) -> Option<Rendered> {
    if batch.count == 0 {
        return None;
    }
    // The output so far ends the task's output: count back from its last
    // line. (Later trimming of the buffer shifts older events' numbers.)
    let view = match cx.history().task(task) {
        Ok(Some((_, output))) => output.lines().count(),
        _ => lines,
    };
    let at = |n: usize| (n + view).saturating_sub(lines).max(1);
    let show = |(n, text): &(usize, String)| {
        if numbered {
            format!("L{}: {text}", at(*n))
        } else {
            text.clone()
        }
    };
    let mut body: Vec<String> = batch.head.iter().map(show).collect();
    let omitted = batch.count - batch.head.len() - batch.tail.len();
    if omitted > 0 {
        body.push(format!("… [{omitted} lines omitted] …"));
    }
    body.extend(batch.tail.iter().map(show));
    let body = body.join("\n");
    let (from, to) = match (batch.head.first(), batch.tail.back().or(batch.head.last())) {
        (Some(first), Some(last)) => (at(first.0), at(last.0)),
        _ => return None,
    };
    let mut truncated = omitted > 0;
    let mut body = if body.chars().count() > INLINE_LIMIT {
        truncated = true;
        truncate_middle(body, INLINE_LIMIT)
    } else {
        body
    };
    if truncated {
        body.push_str(&format!(
            "\n(whole batch: read {RUMU_WORKSPACE}:/tasks/{task}/output offset={from} limit={})",
            to + 1 - from
        ));
    }
    Some(Rendered {
        body,
        count: batch.count,
        from,
        to,
        truncated,
    })
}

/// Taken pending batch along with the metadata needed to post it after
/// releasing the state lock.
struct Taken {
    task: TaskId,
    inbox: Arc<dyn Inbox>,
    matching: bool,
    batch: Batch,
    lines: usize,
}

impl State {
    /// Drain the pending batch when watching is active.
    fn take_pending(&mut self, finished: bool) -> Option<Taken> {
        let active = self.active.as_ref()?;
        let s = &mut self.scan;
        let now = Instant::now();
        if s.until.is_none() && !s.partial.is_empty() {
            if finished {
                s.seen += 1;
                s.open = false;
                let line = std::mem::take(&mut s.partial);
                scan_line(&active.spec, s, s.seen, &line, now);
            } else if active.spec.filter.is_none() && s.partial.len() > s.shown {
                let text = s.partial[s.shown..].to_owned();
                s.shown = s.partial.len();
                s.batch.push(s.seen + 1, &text, now);
            }
        }
        let batch = std::mem::take(&mut s.batch);
        if batch.count == 0 {
            return None;
        }
        Some(Taken {
            task: active.task.clone(),
            inbox: active.inbox.clone(),
            matching: active.spec.filter.is_some(),
            batch,
            lines: s.seen + usize::from(s.open),
        })
    }

    fn clear_active(&mut self) {
        self.active = None;
        self.scan.batch = Batch::default();
        self.scan.heard = None;
        self.scan.hushed = false;
        self.scan.shown = 0;
        self.scan.until = None;
        self.generation += 1;
    }
}

impl Watch {
    /// Whether watching is currently active.
    pub(super) fn is_active(&self) -> bool {
        self.state.lock().unwrap().active.is_some()
    }

    /// One-line summary of the active rules, if watching.
    pub(super) fn describe(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(|a| a.spec.describe())
    }

    /// Start or replace watching on this running command. Drops any pending
    /// batch from the previous watch and restarts the silence clock from now.
    fn configure(&self, task: TaskId, inbox: Arc<dyn Inbox>, spec: WatchSpec) {
        let now = Instant::now();
        {
            let mut st = self.state.lock().unwrap();
            // Without `match`, avoid re-emitting bytes of an unfinished line
            // that arrived before this watch started.
            st.scan.shown = if spec.filter.is_none() {
                st.scan.partial.len()
            } else {
                0
            };
            st.scan.batch = Batch::default();
            st.scan.heard = None;
            st.scan.hushed = false;
            st.scan.until = None;
            st.active = Some(Active {
                task,
                inbox,
                spec,
                started: now,
            });
            st.generation += 1;
        }
        self.notify.notify_one();
    }

    /// Stop watching without stopping the command. Returns `true` if a watch
    /// was active.
    fn unwatch(&self) -> bool {
        let was_active = {
            let mut st = self.state.lock().unwrap();
            let active = st.active.is_some();
            if active {
                st.clear_active();
            }
            active
        };
        if was_active {
            self.notify.notify_one();
        }
        was_active
    }

    /// Scan a chunk of the command's output (it is already in the task's
    /// buffer).
    pub(super) fn push(&self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut st = self.state.lock().unwrap();
        let State {
            active, scan: s, ..
        } = &mut *st;
        let Some(active) = active.as_ref() else {
            // Keep line boundaries accurate in case `task.watch` attaches later.
            s.open = !chunk.ends_with('\n');
            let mut rest = chunk;
            while let Some(i) = rest.find('\n') {
                s.partial.clear();
                rest = &rest[i + 1..];
                s.seen += 1;
            }
            if !rest.is_empty() {
                append_capped(&mut s.partial, rest);
            }
            return;
        };
        if s.until.is_some() {
            return;
        }
        s.open = !chunk.ends_with('\n');
        let mut rest = chunk;
        while let Some(i) = rest.find('\n') {
            append_capped(&mut s.partial, &rest[..i]);
            rest = &rest[i + 1..];
            s.seen += 1;
            let line = std::mem::take(&mut s.partial);
            if scan_line(&active.spec, s, s.seen, &line, now) {
                break;
            }
        }
        if s.until.is_none() && !rest.is_empty() {
            append_capped(&mut s.partial, rest);
            if active.spec.filter.is_none() {
                s.batch.touch(now);
                s.heard(now);
            }
        }
        drop(st);
        self.notify.notify_one();
    }

    /// Drive `exec` to its end, posting each batch once it is due and the
    /// rate limit allows. `Err` carries the outcome of a watch that ended
    /// the command first (`until` or its `timeout`); `exec` is dropped then,
    /// which kills the command. A flood pauses watching without killing the
    /// command.
    pub(super) async fn run<T>(
        &self,
        exec: impl Future<Output = T>,
        cx: &Cx,
    ) -> Result<T, WatchEnd> {
        tokio::pin!(exec);
        let start = Instant::now();
        let expiry = async {
            match self.lifetime {
                Some(d) => tokio::time::sleep_until(start + d).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(expiry);
        let mut bucket = Bucket::new(start);
        let mut posted = 0;
        let mut last_rev = self.state.lock().unwrap().generation;
        // Since when due batches have had to wait for the bucket, and until
        // when the one pending now must wait.
        let mut throttled: Option<Instant> = None;
        let mut hold: Option<Instant> = None;
        loop {
            let (due, until, quiet, rev) = {
                let st = self.state.lock().unwrap();
                let (due, until, quiet) = match &st.active {
                    Some(active) => {
                        let quiet = active
                            .spec
                            .silence
                            .filter(|_| !st.scan.hushed)
                            .map(|(_, d)| st.scan.heard.unwrap_or(active.started) + d);
                        (
                            st.scan.batch.due(self.timing),
                            st.scan.until.is_some(),
                            quiet,
                        )
                    }
                    None => (None, false, None),
                };
                (due, until, quiet, st.generation)
            };
            if rev != last_rev {
                last_rev = rev;
                throttled = None;
                hold = None;
                bucket = Bucket::new(Instant::now());
            }
            if until {
                return Err(WatchEnd::Until(self.ending_until(posted, cx)));
            }
            let at = due.map(|d| hold.map_or(d, |h| d.max(h)));
            // Disabled when nothing is pending (the deadline is never polled).
            let sleep = tokio::time::sleep_until(at.unwrap_or(start));
            let silent = tokio::time::sleep_until(quiet.unwrap_or(start));
            tokio::select! {
                biased;
                out = &mut exec => {
                    // Not `match self.state.lock()…`: the guard would live
                    // through the arms, and `ending_until` takes the lock again.
                    let until = {
                        let st = self.state.lock().unwrap();
                        st.active.is_some() && st.scan.until.is_some()
                    };
                    return match until {
                        true => Err(WatchEnd::Until(self.ending_until(posted, cx))),
                        false => Ok(out),
                    };
                }
                _ = &mut expiry => {
                    return Err(match self.ending_expired(posted, cx) {
                        Some(msg) => WatchEnd::ExpiredWatched(msg),
                        None => WatchEnd::ExpiredPlain(self.lifetime.unwrap_or_default().as_secs()),
                    });
                }
                _ = self.notify.notified() => {}
                // At most one note per silence, and only after an event or
                // the start, so it stays within the rate of the events.
                _ = silent, if quiet.is_some() => {
                    let info = {
                        let mut st = self.state.lock().unwrap();
                        if st.generation == rev
                            && !st.scan.hushed
                            && let Some(active) = st.active.as_ref()
                            && let Some((secs, _)) = active.spec.silence
                        {
                            let out = (
                                active.task.clone(),
                                active.inbox.clone(),
                                secs,
                                active.spec.filter.is_some(),
                            );
                            st.scan.hushed = true;
                            Some(out)
                        } else {
                            None
                        }
                    };
                    if let Some((task, inbox, secs, matching)) = info {
                        self.post_silence(cx, &task, &inbox, secs, matching);
                        posted += 1;
                    }
                }
                _ = sleep, if at.is_some() => {
                    if self.state.lock().unwrap().generation != rev {
                        continue;
                    }
                    let now = Instant::now();
                    match bucket.take(now, self.timing.refill) {
                        Ok(()) => {
                            // A batch posted when due ends a throttled spell.
                            if hold.take().is_none() {
                                throttled = None;
                            }
                            if self.post(cx) {
                                posted += 1;
                            }
                        }
                        Err(next) => {
                            let since = *throttled.get_or_insert(now);
                            if now - since >= self.timing.flood {
                                if let Some(new_rev) = self.pause_flood(cx, posted) {
                                    last_rev = new_rev;
                                    throttled = None;
                                    hold = None;
                                    bucket = Bucket::new(now);
                                }
                                continue;
                            }
                            hold = Some(next);
                        }
                    }
                }
            }
        }
    }

    /// Post the pending batch as a note; `false` when there was none.
    fn post(&self, cx: &Cx) -> bool {
        let Some(taken) = self.state.lock().unwrap().take_pending(false) else {
            return false;
        };
        let Some(r) = render_batch(cx, &taken.task, taken.matching, taken.batch, taken.lines)
        else {
            return false;
        };
        let what = match taken.matching {
            true => "matching lines",
            false => "lines",
        };
        let note = Content::note_with(
            format!(
                "watch {}{}: +{} {what} (L {}–{})\n{}",
                taken.task, self.label, r.count, r.from, r.to, r.body
            ),
            &WatchEvent {
                task: taken.task.clone(),
                from: r.from,
                to: r.to,
                truncated: r.truncated,
                count: r.count,
                matching: taken.matching,
            },
        );
        let post = Post {
            effects: vec![note],
            wake: true,
        };
        if let Err(e) = taken.inbox.post(&cx.branch, post) {
            warn!(task = %taken.task, error = %e, "watch event post failed");
        }
        true
    }

    /// Post that no event came for `silence`.
    fn post_silence(
        &self,
        cx: &Cx,
        task: &TaskId,
        inbox: &Arc<dyn Inbox>,
        secs: u64,
        matching: bool,
    ) {
        let what = match matching {
            true => "no matching line",
            false => "no new output",
        };
        let note = Content::note_with(
            format!("watch {task}{}: {what} for {secs}s", self.label),
            &WatchSilence {
                task: task.clone(),
                secs,
                matching,
            },
        );
        let post = Post {
            effects: vec![note],
            wake: true,
        };
        if let Err(e) = inbox.post(&cx.branch, post) {
            warn!(task = %task, error = %e, "watch silence post failed");
        }
    }

    /// Pause watching after a sustained flood without killing the command.
    fn pause_flood(&self, cx: &Cx, posted: usize) -> Option<u64> {
        let (task, inbox, taken, new_gen) = {
            let mut st = self.state.lock().unwrap();
            let active = st.active.as_ref()?;
            let task = active.task.clone();
            let inbox = active.inbox.clone();
            let taken = st.take_pending(false);
            st.clear_active();
            (task, inbox, taken, st.generation)
        };
        let pending = taken.and_then(|t| render_batch(cx, &t.task, t.matching, t.batch, t.lines));
        let mut text = format!(
            "watch {task}{} paused: events kept outrunning the rate limit for {}s ({posted} \
             events delivered). The command is still running — invoke `task.update` on \
             {RUMU_WORKSPACE}:/tasks/{task} with a stricter `watch`, or `task.kill` if it was \
             only a monitor.",
            self.label,
            self.timing.flood.as_secs()
        );
        if let Some(r) = pending {
            text.push('\n');
            text.push_str(&r.body);
        }
        let post = Post {
            effects: vec![Content::text(text)],
            wake: true,
        };
        if let Err(e) = inbox.post(&cx.branch, post) {
            warn!(task = %task, error = %e, "watch flood post failed");
        }
        Some(new_gen)
    }

    /// What the command left pending at its exit: the result after its exit
    /// code.
    pub(super) fn tail(&self, cx: &Cx) -> String {
        let Some(taken) = self.state.lock().unwrap().take_pending(true) else {
            return String::new();
        };
        render_batch(cx, &taken.task, taken.matching, taken.batch, taken.lines)
            .map(|r| r.body)
            .unwrap_or_default()
    }

    /// Result text when `until` matched and killed the command.
    fn ending_until(&self, posted: usize, cx: &Cx) -> String {
        let pending = self
            .state
            .lock()
            .unwrap()
            .take_pending(false)
            .and_then(|t| render_batch(cx, &t.task, t.matching, t.batch, t.lines));
        let mut text = format!(
            "watch ended: `until` matched the last line below, and the command was killed \
             ({posted} events before it)"
        );
        if let Some(r) = pending {
            text.push('\n');
            text.push_str(&r.body);
        }
        text
    }

    /// Result text when `timeout` expired while watching is active; `None`
    /// when watching is inactive (the caller formats the plain timeout error).
    fn ending_expired(&self, posted: usize, cx: &Cx) -> Option<String> {
        let (matching, taken) = {
            let mut st = self.state.lock().unwrap();
            let matching = st.active.as_ref()?.spec.filter.is_some();
            (matching, st.take_pending(false))
        };
        let pending = taken.and_then(|t| render_batch(cx, &t.task, t.matching, t.batch, t.lines));
        let mut text = format!(
            "watch expired after {}s, and the command was killed; {posted} events \
             delivered. Start it again if you still need it.",
            self.lifetime.unwrap_or_default().as_secs()
        );
        if posted == 0 && pending.is_none() {
            text.push_str(match matching {
                true => " No line matched: if that is unexpected, loosen `match`.",
                false => " It printed nothing: if that is unexpected, check the command.",
            });
        }
        if let Some(r) = pending {
            text.push('\n');
            text.push_str(&r.body);
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{FakeInbox, FakeRuntime};
    use rumu_core::{
        Branch, BranchId, BranchStatus, Call, NodeId, Plugin, Progress, ProgressSink, SessionId,
        SessionInfo, TaskInfo, TaskKind, TaskStatus, Workspace,
    };
    use serde_json::{Value, json};

    const MS: Duration = Duration::from_millis(1);

    fn timing() -> WatchTiming {
        WatchTiming {
            quiet: 150 * MS,
            max: 400 * MS,
            refill: 2_000 * MS,
            flood: 30_000 * MS,
            second: 100 * MS,
        }
    }

    #[test]
    fn batch_is_due_after_a_quiet_gap_or_the_longest_wait() {
        let t = Instant::now();
        let mut batch = Batch::default();
        assert_eq!(batch.due(timing()), None);
        batch.push(1, "a", t);
        assert_eq!(batch.due(timing()), Some(t + 150 * MS));
        batch.push(2, "b", t + 100 * MS);
        assert_eq!(batch.due(timing()), Some(t + 250 * MS));
        // Steady output: the longest wait caps it.
        batch.push(3, "c", t + 300 * MS);
        assert_eq!(batch.due(timing()), Some(t + 400 * MS));
    }

    #[test]
    fn bucket_allows_a_burst_then_one_post_per_refill() {
        let t = Instant::now();
        let refill = 2_000 * MS;
        let mut bucket = Bucket::new(t);
        for _ in 0..BUCKET {
            assert_eq!(bucket.take(t, refill), Ok(()));
        }
        assert_eq!(bucket.take(t + 500 * MS, refill), Err(t + refill));
        assert_eq!(bucket.take(t + refill, refill), Ok(()));
        assert_eq!(bucket.take(t + refill, refill), Err(t + refill * 2));
        // A long pause refills it up to the burst only.
        for _ in 0..BUCKET {
            assert_eq!(bucket.take(t + refill * 100, refill), Ok(()));
        }
        assert!(bucket.take(t + refill * 100, refill).is_err());
    }

    /// A plugin over `root` with `timing`, a fake inbox, and a background
    /// call's `Cx` whose task (`t-w`) buffers its progress like the kernel's.
    fn setup_with(
        root: &std::path::Path,
        kind: BranchKind,
        timing: WatchTiming,
    ) -> (
        Arc<WorkspacePlugin>,
        Arc<FakeRuntime>,
        Arc<FakeInbox>,
        Cx,
        tempfile::TempDir,
    ) {
        let home_dir = tempfile::tempdir().unwrap();
        let home = home_dir.path();
        crate::testutil::main_deck(home);
        let decks = rumu_cards::Decks::load(home).unwrap();
        let mut plugin = WorkspacePlugin::new(home, decks, Default::default());
        plugin.watch_timing = timing;
        let inbox = FakeInbox::arc();
        plugin.attach(inbox.clone());
        let host = FakeRuntime::arc();
        {
            let mut state = host.state.lock().unwrap();
            state.workspaces = vec![Workspace {
                name: "proj".into(),
                ssh: None,
                root: root.to_string_lossy().as_ref().into(),
                read_only: false,
            }];
            state.default_workspace = Some("proj".into());
        }
        let session = SessionId::new();
        let branch = BranchId::new();
        let info = SessionInfo {
            id: session.clone(),
            title: String::new(),
            title_by: rumu_core::TitleBy::Auto,
            main_branch: branch.clone(),
            created_at: 0,
            updated_at: 0,
            touched_at: 0,
            seen_at: None,
            assistant: crate::testutil::TEST_ASSISTANT.into(),
            project: None,
            status: rumu_core::SessionStatus::Idle,
        };
        let row = Branch {
            id: branch.clone(),
            session: session.clone(),
            head: NodeId::from("N1"),
            forked_from: None,
            kind,
            status: BranchStatus::Active,
            created_at: 0,
        };
        host.session_trees
            .lock()
            .unwrap()
            .push((session.clone(), info, vec![], vec![row]));
        host.tasks.lock().unwrap().push((
            TaskInfo {
                id: TaskId::from("t-w"),
                session: session.clone(),
                branch: branch.clone(),
                call_id: "call-1".into(),
                kind: TaskKind::Tool {
                    name: "bash".into(),
                    args_summary: "watch".into(),
                },
                summary: "watch".into(),
                status: TaskStatus::Running,
                started_at: 0,
                ended_at: None,
                truncated: false,
                is_error: false,
                resident: false,
                result: None,
                data: None,
            },
            String::new(),
        ));
        let sink: ProgressSink = {
            let host = host.clone();
            Arc::new(move |update| {
                if let Progress::Append(text) = update {
                    host.tasks.lock().unwrap()[0].1.push_str(&text);
                }
            })
        };
        let cx = Cx::new(
            session,
            branch,
            Some(Call::new("call-1".into(), None, true, sink)),
            Some("workspace".into()),
            0,
            host.clone(),
        );
        (Arc::new(plugin), host, inbox, cx, home_dir)
    }

    fn setup(
        root: &std::path::Path,
        kind: BranchKind,
    ) -> (
        Arc<WorkspacePlugin>,
        Arc<FakeRuntime>,
        Arc<FakeInbox>,
        Cx,
        tempfile::TempDir,
    ) {
        setup_with(root, kind, timing())
    }

    /// The posted notes' texts; every post wakes.
    fn texts(inbox: &FakeInbox) -> Vec<String> {
        inbox
            .posts()
            .into_iter()
            .map(|(_, post)| {
                assert!(post.wake);
                post.effects[0].text.clone()
            })
            .collect()
    }

    /// Run one watching `bash` call to its end.
    async fn watch(plugin: &WorkspacePlugin, cx: &Cx, args: Value) -> String {
        let out = plugin.call_tool("bash", args, cx).await.unwrap();
        assert!(!out.is_error, "{}", out.content.text);
        out.content.text
    }

    /// Output separated by a quiet gap arrives as separate waking notes whose
    /// line range reads back the same lines from `@rumu:/tasks/<id>`; what is
    /// pending at exit is the result, not a note.
    #[tokio::test]
    async fn watch_posts_batches_and_leaves_the_tail_to_the_result() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let script = "echo one; echo two; sleep 0.6; echo three; sleep 0.6; echo tail";
        let out = watch(&plugin, &cx, json!({ "command": script, "watch": {} })).await;
        assert_eq!(out, "exit code: 0\ntail");
        assert_eq!(
            texts(&inbox),
            [
                "watch t-w: +2 lines (L 1–2)\none\ntwo",
                "watch t-w: +1 lines (L 3–3)\nthree",
            ]
        );
        // The pointer lines are the task output's lines.
        let read = plugin
            .call_tool(
                "read",
                json!({ "path": "@rumu:/tasks/t-w/output", "offset": 1, "limit": 2 }),
                &cx,
            )
            .await
            .unwrap();
        assert_eq!(read.content.text, "one\ntwo");
    }

    /// Steady output is still flushed at the longest wait, and an unfinished
    /// line shows after a quiet gap without being repeated when it ends.
    #[tokio::test]
    async fn watch_flushes_steady_output_and_unfinished_lines() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let script = "for i in $(seq 30); do echo $i; sleep 0.05; done; printf 'ask: '; sleep 0.4; \
                      echo yes";
        let out = watch(&plugin, &cx, json!({ "command": script, "watch": {} })).await;
        let posts = texts(&inbox);
        assert!(posts.len() >= 3, "{posts:?}");
        assert!(posts.last().unwrap().ends_with("\nask: "), "{posts:?}");
        // Nothing is lost or repeated between the notes and the result.
        let mut seen: Vec<String> = posts
            .iter()
            .flat_map(|p| p.lines().skip(1).map(str::to_owned).collect::<Vec<_>>())
            .collect();
        seen.extend(out.lines().skip(1).map(str::to_owned));
        let mut want: Vec<String> = (1..=30).map(|i| i.to_string()).collect();
        want.extend(["ask: ".into(), "yes".into()]);
        assert_eq!(seen, want);
    }

    /// With `match` only matching lines are events, each numbered by its line in
    /// the task view (the rest is there too); the description labels the notes.
    #[tokio::test]
    async fn watch_match_posts_numbered_matching_lines() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let script = "echo ok 1; echo ERROR a; echo ok 2; echo ok 3; echo ERROR b; sleep 0.4; \
                      echo ok 4; echo ERROR c";
        let args = json!({
            "command": script,
            "description": "errors in app",
            "watch": { "match": "ERROR" },
        });
        let out = watch(&plugin, &cx, args).await;
        assert_eq!(out, "exit code: 0\nL7: ERROR c");
        assert_eq!(
            texts(&inbox),
            ["watch t-w (errors in app): +2 matching lines (L 2–5)\nL2: ERROR a\nL5: ERROR b"]
        );
        let read = plugin
            .call_tool(
                "read",
                json!({ "path": "@rumu:/tasks/t-w/output", "offset": 1, "limit": 5 }),
                &cx,
            )
            .await
            .unwrap();
        assert_eq!(read.content.text, "ok 1\nERROR a\nok 2\nok 3\nERROR b");
    }

    /// `until` ends the watch at its line: the command is killed, the line is
    /// the last event (in the result, once) and nothing after it counts.
    #[tokio::test]
    async fn watch_until_kills_the_command_at_its_line() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let script = "echo start; sleep 0.4; echo working; echo READY; echo after; sleep 30";
        let started = std::time::Instant::now();
        let out = watch(
            &plugin,
            &cx,
            json!({ "command": script, "watch": { "until": "READY" } }),
        )
        .await;
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(
            out,
            "watch ended: `until` matched the last line below, and the command was killed (1 \
             events before it)\nworking\nREADY"
        );
        assert_eq!(texts(&inbox), ["watch t-w: +1 lines (L 1–1)\nstart"]);
    }

    /// `until` matching a line the command printed as it exited (the line
    /// and the exit seen in one poll) still ends the watch: this used to
    /// deadlock on the scan lock, so the task could never end or be killed.
    #[tokio::test]
    async fn watch_until_on_the_last_line_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, _inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let args = serde_json::from_value(json!({ "until": "EXIT=" })).unwrap();
        let watch = plugin.watch_for(&cx, args, true, None, None).unwrap();
        let exec = async { watch.push("EXIT=0\n") };
        let ended = match watch.run(exec, &cx).await {
            Err(WatchEnd::Until(msg)) => msg,
            _ => panic!("expected WatchEnd::Until"),
        };
        assert_eq!(
            ended,
            "watch ended: `until` matched the last line below, and the command was killed (0 \
             events before it)\nEXIT=0"
        );
    }

    /// The lifetime (`timeout`) kills the command and says so; with nothing
    /// delivered it suggests loosening `match`.
    #[tokio::test]
    async fn watch_expires_after_its_lifetime() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let args = json!({
            "command": "echo noise; sleep 30",
            "timeout": 1,
            "watch": { "match": "ERROR" },
        });
        let started = std::time::Instant::now();
        let out = watch(&plugin, &cx, args).await;
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(
            out,
            "watch expired after 1s, and the command was killed; 0 events delivered. Start it \
             again if you still need it. No line matched: if that is unexpected, loosen `match`."
        );
        assert!(inbox.posts().is_empty());
    }

    /// A background `bash` without `watch` is killed at its `timeout`, and
    /// its result says so with its last lines.
    #[tokio::test]
    async fn background_bash_is_killed_at_its_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, _inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let args = json!({ "command": "echo one; echo two; sleep 30", "timeout": 1 });
        let started = std::time::Instant::now();
        let out = plugin.call_tool("bash", args, &cx).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(out.is_error);
        assert_eq!(
            out.content.text,
            "killed at its timeout: still running after 1s, so the command and its whole \
             process tree were killed; its last output:\none\ntwo\n"
        );
    }

    /// Output beyond the rate limit is deferred into later batches, not lost;
    /// a sustained flood pauses watching without killing the command.
    #[tokio::test]
    async fn watch_defers_events_over_the_rate_limit_and_pauses_a_flood() {
        let dir = tempfile::tempdir().unwrap();
        let fast = WatchTiming {
            quiet: 10 * MS,
            max: 20 * MS,
            refill: 150 * MS,
            flood: 600 * MS,
            second: 100 * MS,
        };
        let (plugin, _host, inbox, cx, _home) = setup_with(dir.path(), BranchKind::Main, fast);
        let script = "for i in $(seq 1 80); do echo $i; sleep 0.03; done; echo DONE";
        let out = watch(&plugin, &cx, json!({ "command": script, "watch": {} })).await;
        // Command finished on its own despite the flood pausing the watch.
        assert!(out.starts_with("exit code: 0\n"), "{out}");
        assert!(out.ends_with("DONE\n"), "{out}");
        let posts = texts(&inbox);
        assert!(posts.len() > BUCKET as usize, "{posts:?}");
        let pause = posts.last().unwrap();
        assert!(pause.starts_with("watch t-w paused: "), "{pause}");
        assert!(pause.contains("task.update"), "{pause}");
        assert!(pause.contains("stricter `watch`"), "{pause}");
        // Every line delivered up to the pause arrived in order, exactly once.
        let seen: Vec<u64> = posts
            .iter()
            .flat_map(|p| {
                p.lines()
                    .skip(1)
                    .map(|l| l.parse().unwrap())
                    .collect::<Vec<_>>()
            })
            .collect();
        let want: Vec<u64> = (1..=seen.len() as u64).collect();
        assert_eq!(seen, want);
        assert!(seen.len() < 80, "flood should pause before the loop ends");
    }

    /// A long batch keeps both ends inline and points at all of its lines.
    #[tokio::test]
    async fn watch_long_batches_keep_both_ends_and_point_at_their_lines() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let script = "for i in $(seq 500); do echo line $i; done; sleep 0.6";
        let out = watch(&plugin, &cx, json!({ "command": script, "watch": {} })).await;
        assert_eq!(out, "exit code: 0\n");
        let posts = texts(&inbox);
        assert_eq!(posts.len(), 1, "{posts:?}");
        let note = &posts[0];
        assert!(
            note.starts_with("watch t-w: +500 lines (L 1–500)\nline 1\n"),
            "{note}"
        );
        assert!(note.contains("lines omitted"), "{note}");
        assert!(
            note.ends_with(
                "line 500\n(whole batch: read @rumu:/tasks/t-w/output offset=1 limit=500)"
            ),
            "{note}"
        );
        assert!(note.chars().count() < INLINE_LIMIT + 200);
        let data: WatchEvent = inbox.posts()[0].1.effects[0].decode().unwrap();
        assert!(data.truncated);
    }

    /// `silence` posts once per stretch without events, counting only
    /// matching lines with `match`.
    #[tokio::test]
    async fn watch_silence_posts_once_per_quiet_stretch() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let args = json!({
            "command": "echo hi; sleep 0.8; echo ERROR x; sleep 30",
            "timeout": 2,
            "watch": { "match": "ERROR", "silence": 3 },
        });
        let out = watch(&plugin, &cx, args).await;
        assert!(out.starts_with("watch expired after 2s"), "{out}");
        assert_eq!(
            texts(&inbox),
            [
                "watch t-w: no matching line for 3s",
                "watch t-w: +1 matching lines (L 2–2)\nL2: ERROR x",
                "watch t-w: no matching line for 3s",
            ]
        );
    }

    /// Once the run is dropped (`task.kill`), nothing more is posted.
    #[tokio::test]
    async fn watch_posts_nothing_after_the_task_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let args = json!({ "command": "while true; do echo tick; sleep 0.05; done", "watch": {} });
        let handle = tokio::spawn(async move {
            let _ = plugin.call_tool("bash", args, &cx).await;
        });
        for _ in 0..100 {
            if !inbox.posts().is_empty() {
                break;
            }
            tokio::time::sleep(20 * MS).await;
        }
        assert!(!inbox.posts().is_empty(), "no event before the kill");
        handle.abort();
        let _ = handle.await;
        let posted = inbox.posts().len();
        tokio::time::sleep(timing().max * 2).await;
        assert_eq!(inbox.posts().len(), posted);
    }

    /// `watch` is refused in a sub-agent, in the foreground and with a bad
    /// pattern.
    #[tokio::test]
    async fn watch_is_refused_in_sub_agents_in_the_foreground_and_with_bad_patterns() {
        let dir = tempfile::tempdir().unwrap();
        let agent = BranchKind::Agent {
            task: "t".into(),
            parent_branch: BranchId::new(),
            call_id: "c".into(),
            via_plugin: false,
            inherit: Default::default(),
        };
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), agent);
        let args = json!({ "command": "echo hi", "watch": {} });
        let out = plugin.call_tool("bash", args.clone(), &cx).await.unwrap();
        assert!(out.is_error);
        assert!(
            out.content.text.contains("sub-agent"),
            "{}",
            out.content.text
        );

        let (plugin, host, _, cx, _home2) = setup(dir.path(), BranchKind::Main);
        let out = plugin.call_tool("bash", args, &host.cx()).await.unwrap();
        assert!(out.is_error);
        assert!(
            out.content.text.contains("needs `background: true`"),
            "{}",
            out.content.text
        );
        for (extra, want) in [
            (json!({ "watch": { "until": "(" } }), "`watch.until`"),
            (
                json!({ "watch": { "silence": 0 } }),
                "`watch.silence` must be at least 1",
            ),
            (json!({ "watch": { "bogus": 5 } }), "unknown field"),
        ] {
            let mut bad = json!({ "command": "echo hi" });
            bad.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let out = plugin.call_tool("bash", bad, &cx).await.unwrap();
            assert!(out.is_error);
            assert!(out.content.text.contains(want), "{}", out.content.text);
        }
        assert!(inbox.posts().is_empty());
    }

    /// `task.watch` tightens or replaces the active watch in place,
    /// `read @rumu:/tasks/<id>` reflects the active rules, and `task.unwatch`
    /// stops events while letting the command run to completion.
    #[tokio::test]
    async fn task_watch_and_unwatch_reconfigure_a_running_bash_task() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, _host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let gate1 = dir.path().join("gate1");
        let gate2 = dir.path().join("gate2");
        let script = format!(
            "echo noise-1; \
             until [ -f {} ]; do sleep 0.02; done; \
             echo noise-2; echo ERROR hit; \
             until [ -f {} ]; do sleep 0.02; done; \
             echo ERROR after-unwatch; echo done",
            gate1.display(),
            gate2.display(),
        );
        let run_plugin = plugin.clone();
        let run_cx = cx.clone();
        let handle = tokio::spawn(async move {
            run_plugin
                .call_tool("bash", json!({ "command": script, "watch": {} }), &run_cx)
                .await
                .unwrap()
        });

        // Wait for the initial unfiltered watch event (`noise-1`).
        for _ in 0..100 {
            if !inbox.posts().is_empty() {
                break;
            }
            tokio::time::sleep(20 * MS).await;
        }
        assert_eq!(texts(&inbox), ["watch t-w: +1 lines (L 1–1)\nnoise-1"]);

        // Tighten the watch in place via `task.update`.
        let tightened = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": { "match": "ERROR" } },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!tightened.is_error, "{}", tightened.content.text);
        assert_eq!(
            tightened.content.text,
            "task t-w: watching (match=\"ERROR\")"
        );

        // `read @rumu:/tasks/t-w` reports both `resident: true` and the active watch.
        let summary = plugin
            .call_tool("read", json!({ "path": "@rumu:/tasks/t-w" }), &cx)
            .await
            .unwrap();
        assert!(
            summary.content.text.contains("\nresident: true\n"),
            "{}",
            summary.content.text
        );
        assert!(
            summary.content.text.contains("\nwatch: match=\"ERROR\"\n"),
            "{}",
            summary.content.text
        );

        // Release gate 1: `noise-2` is filtered out, `ERROR hit` arrives with its line number.
        std::fs::write(&gate1, "").unwrap();
        for _ in 0..100 {
            if inbox.posts().len() >= 2 {
                break;
            }
            tokio::time::sleep(20 * MS).await;
        }
        assert_eq!(
            texts(&inbox),
            [
                "watch t-w: +1 lines (L 1–1)\nnoise-1",
                "watch t-w: +1 matching lines (L 3–3)\nL3: ERROR hit",
            ]
        );

        // Stop watching (and keep or toggle resident independently) without killing the command.
        let unwatched = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": null },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!unwatched.is_error, "{}", unwatched.content.text);
        let summary = plugin
            .call_tool("read", json!({ "path": "@rumu:/tasks/t-w" }), &cx)
            .await
            .unwrap();
        assert!(
            summary.content.text.contains("\nresident: true\n"),
            "{}",
            summary.content.text
        );
        assert!(
            !summary.content.text.contains("\nwatch: "),
            "{}",
            summary.content.text
        );

        // Release gate 2: command finishes cleanly; no further watch notes post.
        std::fs::write(&gate2, "").unwrap();
        let out = handle.await.unwrap();
        assert!(!out.is_error, "{}", out.content.text);
        assert!(
            out.content.text.starts_with("exit code: 0\n"),
            "{}",
            out.content.text
        );
        assert!(out.content.text.contains("done\n"), "{}", out.content.text);
        assert_eq!(inbox.posts().len(), 2);
    }

    /// `task.watch` can also attach to a running `bash` task that was started
    /// without `watch`.
    #[tokio::test]
    async fn task_watch_attaches_to_an_unwatched_bash_task() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let gate = dir.path().join("gate");
        let script = format!(
            "echo before; \
             until [ -f {} ]; do sleep 0.02; done; \
             echo skip; echo MATCH me",
            gate.display()
        );
        let run_plugin = plugin.clone();
        let run_cx = cx.clone();
        let handle = tokio::spawn(async move {
            run_plugin
                .call_tool("bash", json!({ "command": script }), &run_cx)
                .await
                .unwrap()
        });

        // Wait until `before` has landed in the task buffer.
        for _ in 0..100 {
            if host.tasks.lock().unwrap()[0].1.contains("before\n") {
                break;
            }
            tokio::time::sleep(20 * MS).await;
        }
        assert!(inbox.posts().is_empty());

        let attached = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": { "match": "MATCH" } },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!attached.is_error, "{}", attached.content.text);

        std::fs::write(&gate, "").unwrap();
        let out = handle.await.unwrap();
        assert!(!out.is_error, "{}", out.content.text);
        // `MATCH me` was line 3 and arrived right at exit (delivered as tail).
        assert_eq!(out.content.text, "exit code: 0\nL3: MATCH me");
        assert!(inbox.posts().is_empty());
    }

    /// After a flood pauses watching, `task.watch` can attach a stricter
    /// rule to the still-running command and receive matching lines.
    #[tokio::test]
    async fn task_watch_resumes_after_flood() {
        let dir = tempfile::tempdir().unwrap();
        let fast = WatchTiming {
            quiet: 10 * MS,
            max: 20 * MS,
            refill: 150 * MS,
            flood: 400 * MS,
            second: 100 * MS,
        };
        let (plugin, _host, inbox, cx, _home) = setup_with(dir.path(), BranchKind::Main, fast);
        let gate = dir.path().join("gate");
        let script = format!(
            "i=0; while [ ! -f {} ]; do i=$((i+1)); echo noise-$i; sleep 0.03; done; \
             echo ALERT recovered; sleep 0.2",
            gate.display()
        );
        let run_plugin = plugin.clone();
        let run_cx = cx.clone();
        let handle = tokio::spawn(async move {
            run_plugin
                .call_tool("bash", json!({ "command": script, "watch": {} }), &run_cx)
                .await
                .unwrap()
        });

        // Wait until the flood pauses the watch.
        for _ in 0..200 {
            if texts(&inbox)
                .last()
                .is_some_and(|t| t.starts_with("watch t-w paused: "))
            {
                break;
            }
            tokio::time::sleep(20 * MS).await;
        }
        assert!(
            texts(&inbox)
                .last()
                .is_some_and(|t| t.starts_with("watch t-w paused: ")),
            "{:?}",
            texts(&inbox)
        );
        let paused_count = inbox.posts().len();

        // Resume with a stricter `match` and release the gate.
        let resumed = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": { "match": "ALERT" } },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!resumed.is_error, "{}", resumed.content.text);
        std::fs::write(&gate, "").unwrap();

        let out = handle.await.unwrap();
        assert!(!out.is_error, "{}", out.content.text);
        let after: Vec<String> = texts(&inbox).into_iter().skip(paused_count).collect();
        assert!(
            after.iter().any(|t| t.contains("ALERT recovered"))
                || out.content.text.contains("ALERT recovered"),
            "posts={after:?}, out={}",
            out.content.text
        );
    }

    /// `task.update` refuses ended tasks, tasks on another branch, non-bash
    /// tasks, empty updates, and invalid patterns.
    #[tokio::test]
    async fn task_watch_refuses_invalid_targets_and_bad_patterns() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, host, inbox, cx, _home) = setup(dir.path(), BranchKind::Main);

        // Running non-bash task (no runner registered).
        let out = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": {} },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.content.text.contains("not a running bash task"),
            "{}",
            out.content.text
        );

        // Task on another branch is refused.
        let other = BranchId::new();
        host.tasks.lock().unwrap()[0].0.branch = other;
        let out = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": null },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.content.text.contains("another branch"),
            "{}",
            out.content.text
        );

        // Ended task is refused.
        host.tasks.lock().unwrap()[0].0.branch = cx.branch.clone();
        host.tasks.lock().unwrap()[0].0.status = TaskStatus::Done;
        let out = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "watch": {} },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.content.text.contains("not running"),
            "{}",
            out.content.text
        );
        assert!(inbox.posts().is_empty());

        // Empty update is refused.
        let out = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": {},
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.content
                .text
                .contains("at least one of `resident` or `watch`"),
            "{}",
            out.content.text
        );
    }

    /// `bash` accepts `resident` with `background: true` (including in a
    /// sub-agent), rejects it in the foreground, and `watch` defaults
    /// `resident` to `true` unless `resident: false` is passed.
    #[tokio::test]
    async fn bash_resident_parameter_and_watch_default() {
        let dir = tempfile::tempdir().unwrap();

        // Foreground `resident` is refused.
        let (plugin, host, _, _, _home) = setup(dir.path(), BranchKind::Main);
        let out = plugin
            .call_tool(
                "bash",
                json!({ "command": "echo hi", "resident": true }),
                &host.cx(),
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.content
                .text
                .contains("`resident` needs `background: true`"),
            "{}",
            out.content.text
        );

        // Background `resident: true` marks the task resident (also in a sub-agent).
        let agent = BranchKind::Agent {
            task: "t".into(),
            parent_branch: BranchId::new(),
            call_id: "c".into(),
            via_plugin: false,
            inherit: Default::default(),
        };
        let (plugin, host, _, cx, _home2) = setup(dir.path(), agent);
        let out = plugin
            .call_tool(
                "bash",
                json!({ "command": "echo ok", "resident": true }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!out.is_error, "{}", out.content.text);
        assert!(host.tasks.lock().unwrap()[0].0.resident);

        // `watch` defaults `resident` to `true`, but `resident: false` overrides it.
        let (plugin, host, _, cx, _home3) = setup(dir.path(), BranchKind::Main);
        let out = plugin
            .call_tool(
                "bash",
                json!({ "command": "echo ok", "watch": {}, "resident": false }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!out.is_error, "{}", out.content.text);
        assert!(!host.tasks.lock().unwrap()[0].0.resident);
    }

    /// `task.update` can change `resident` and `watch` in one call, and leaves
    /// `resident` untouched when `watch` validation fails.
    #[tokio::test]
    async fn task_update_combines_resident_and_watch_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let (plugin, host, _inbox, cx, _home) = setup(dir.path(), BranchKind::Main);
        let gate = dir.path().join("gate");
        let script = format!(
            "echo hi; until [ -f {} ]; do sleep 0.02; done",
            gate.display()
        );
        let run_plugin = plugin.clone();
        let run_cx = cx.clone();
        let handle = tokio::spawn(async move {
            run_plugin
                .call_tool("bash", json!({ "command": script }), &run_cx)
                .await
                .unwrap()
        });
        for _ in 0..100 {
            if host.tasks.lock().unwrap()[0].1.contains("hi\n") {
                break;
            }
            tokio::time::sleep(20 * MS).await;
        }

        // Invalid regex in `watch` fails before touching `resident`.
        let bad = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "resident": true, "watch": { "match": "(" } },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(bad.is_error);
        assert!(!host.tasks.lock().unwrap()[0].0.resident);

        // Both `resident` and `watch` apply together.
        let ok = plugin
            .call_tool(
                "invoke",
                json!({
                    "action": "task.update",
                    "path": "@rumu:/tasks/t-w",
                    "args": { "resident": true, "watch": { "match": "ERR" } },
                }),
                &cx,
            )
            .await
            .unwrap();
        assert!(!ok.is_error, "{}", ok.content.text);
        assert!(
            ok.content.text.contains("resident = true"),
            "{}",
            ok.content.text
        );
        assert!(
            ok.content.text.contains("watching (match=\"ERR\")"),
            "{}",
            ok.content.text
        );
        assert!(host.tasks.lock().unwrap()[0].0.resident);

        std::fs::write(&gate, "").unwrap();
        let out = handle.await.unwrap();
        assert!(!out.is_error, "{}", out.content.text);
    }
}
