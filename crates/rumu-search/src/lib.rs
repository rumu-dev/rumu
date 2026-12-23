//! rumu-search: the full-text index of session history.
//!
//! One tantivy document per node: its session, id, time, kind and the text a
//! search matches (see [`searchable`]). Text is indexed in lowercase by short
//! overlapping pieces (two chars of Chinese, three letters), not by words: the
//! pieces of a query tell which texts may contain it, wherever a segmenter
//! would have cut, and the stored text then tells which do (see
//! [`SessionIndex::search`]).
//!
//! The index is derived data. Its commit payload records, per session, the
//! journal length it covers; a session whose journal differs (a crash before
//! a commit, an index from another build) is re-indexed from the journal,
//! and an index of another [`VERSION`] or one that does not open is rebuilt
//! from scratch. Writes go through a channel to one indexing thread, which
//! commits once writes pause for [`COMMIT_AFTER`] (at most [`COMMIT_EVERY`]
//! after the first), so the store's appends never wait on the index; a
//! search commits whatever is pending first.

mod text;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use rumu_core::{HistoryHit, HistoryHits, Node, NodeBody, SessionId};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use tantivy::collector::{DocSetCollector, TopDocs};
use tantivy::columnar::{Column, StrColumn};
use tantivy::query::{BooleanQuery, ConstScoreQuery, Occur, Query, TermQuery, TermSetQuery};
use tantivy::schema::{
    FAST, Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions, Value,
};
use tantivy::{
    DocAddress, Index, IndexReader, IndexWriter, ReloadPolicy, Searcher, TantivyDocument, Term,
};
use tracing::warn;

use text::{Match, Needle, Piece, Pieces, fold, pieces, snippet};

/// Bumped whenever what is indexed or how it is tokenized changes: an index
/// of another version is rebuilt.
pub const VERSION: u32 = 4;
/// Commit once writes have paused this long ...
pub const COMMIT_AFTER: Duration = Duration::from_secs(2);
/// ... or this long after the first uncommitted one.
pub const COMMIT_EVERY: Duration = Duration::from_secs(30);
/// The indexing thread's memory budget (tantivy's minimum is 15 MB).
const WRITER_BUDGET: usize = 20 << 20;
const TOKENIZER: &str = "pieces";
/// Blocks of stored text (16 KB each) a segment keeps decompressed.
const STORE_CACHE_BLOCKS: usize = 8;

pub type Error = tantivy::TantivyError;
pub type Result<T> = std::result::Result<T, Error>;

/// Tools whose call args are not indexed: they only look things up, so their
/// args just echo earlier queries and paths back as noise hits.
const LOOKUP_TOOLS: [&str; 3] = ["read", "list", "search"];

/// The text a search matches against, with the node's kind label: user text
/// and assistant text + tool-call args (bar [`LOOKUP_TOOLS`]) — images as
/// their `[image: …]` placeholder. Tool results and notes carry nothing
/// searchable: tool outputs (read files, card reads, search listings, command
/// dumps) and injected context (recalled cards, catalogs, intros) match
/// unrelated queries across dozens of sessions.
pub fn searchable(body: &NodeBody) -> Option<(&'static str, String)> {
    match body {
        NodeBody::User { content } => Some(("user", content.rendered())),
        NodeBody::Assistant {
            content,
            tool_calls,
            ..
        } => {
            let mut text = content.rendered();
            for call in tool_calls {
                if LOOKUP_TOOLS.contains(&call.name.as_str()) {
                    continue;
                }
                text.push('\n');
                text.push_str(&call.name);
                push_values(&call.args, &mut text);
            }
            Some(("assistant", text))
        }
        NodeBody::ToolResult { .. } | NodeBody::Note { .. } => None,
    }
}

/// Add the values in `args`, a line each, as they are: in JSON a line break
/// is `\n`, whose letter would run into the word after it.
fn push_values(args: &Json, out: &mut String) {
    match args {
        Json::Null => {}
        Json::String(s) => {
            out.push('\n');
            out.push_str(s);
        }
        Json::Array(items) => items.iter().for_each(|v| push_values(v, out)),
        Json::Object(fields) => fields.values().for_each(|v| push_values(v, out)),
        Json::Bool(_) | Json::Number(_) => {
            out.push('\n');
            out.push_str(&args.to_string());
        }
    }
}

#[derive(Clone, Copy)]
struct Fields {
    /// `<session>/<node>`: what a node's document is replaced by.
    key: Field,
    session: Field,
    node: Field,
    at: Field,
    kind: Field,
    text: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let text = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TOKENIZER)
                .set_index_option(IndexRecordOption::Basic),
        )
        .set_stored();
    let fields = Fields {
        key: b.add_text_field("key", STRING),
        session: b.add_text_field("session", STRING | FAST),
        node: b.add_text_field("node", STRING | FAST),
        at: b.add_i64_field("at", FAST),
        kind: b.add_text_field("kind", STORED),
        text: b.add_text_field("text", text),
    };
    (b.build(), fields)
}

/// The commit payload.
#[derive(Default, Serialize, Deserialize)]
struct Payload {
    version: u32,
    /// Session id → the journal length its nodes are indexed up to.
    sessions: BTreeMap<String, u64>,
}

/// One search hit.
pub type Hit = HistoryHit;
/// What a search found.
pub type Found = HistoryHits;

enum Op {
    Upsert(Box<Node>, u64),
    Touch(String, u64),
    Delete(String),
    /// These sessions are being re-indexed: until [`Op::Reindexed`], their
    /// recorded lengths stay out of the payload.
    Stale(Vec<String>),
    Reindexed(String, u64),
    Flush(Sender<()>),
}

struct Shared {
    fields: Fields,
    reader: IndexReader,
    writer: RwLock<IndexWriter>,
}

impl Shared {
    fn upsert(&self, node: &Node) {
        let f = self.fields;
        let key = format!("{}/{}", node.session, node.id);
        let mut doc = TantivyDocument::new();
        doc.add_text(f.key, &key);
        doc.add_text(f.session, &node.session.0);
        doc.add_text(f.node, &node.id.0);
        doc.add_i64(f.at, node.at);
        let (kind, text) = searchable(&node.body).unwrap_or(("marker", String::new()));
        doc.add_text(f.kind, kind);
        doc.add_text(f.text, text);
        let writer = self.writer.read().unwrap();
        // A node indexed twice (live and by a re-index) keeps one document.
        writer.delete_term(Term::from_field_text(f.key, &key));
        if let Err(e) = writer.add_document(doc) {
            warn!(error = %e, "indexing a node failed");
        }
    }
}

/// The session history index (see the crate docs).
pub struct SessionIndex {
    shared: Arc<Shared>,
    /// `None` once dropping: the worker then commits and stops.
    tx: Option<Sender<Op>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for SessionIndex {
    /// Wait for the last commit, so the directory can be opened again.
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl SessionIndex {
    /// Open the index in `dir`, or start a new one there when there is none,
    /// it is of another [`VERSION`] or it does not open. Also returns the
    /// journal length each session is indexed up to.
    pub fn open(dir: &Path) -> Result<(Self, BTreeMap<String, u64>)> {
        let (schema, fields) = schema();
        let opened = Index::open_in_dir(dir).and_then(|index| {
            let payload = index.load_metas()?.payload;
            let payload = payload
                .and_then(|p| serde_json::from_str::<Payload>(&p).ok())
                .unwrap_or_default();
            if payload.version != VERSION || index.schema() != schema {
                return Err(Error::SchemaError(format!(
                    "index version {} (this build: {VERSION})",
                    payload.version
                )));
            }
            Ok((index, payload.sessions))
        });
        let (index, sessions) = match opened {
            Ok(opened) => opened,
            Err(e) => {
                if dir.exists() {
                    warn!(dir = %dir.display(), error = %e, "rebuilding the session index");
                    std::fs::remove_dir_all(dir)?;
                }
                std::fs::create_dir_all(dir)?;
                (Index::create_in_dir(dir, schema)?, BTreeMap::new())
            }
        };
        Ok((Self::start(index, fields, sessions.clone())?, sessions))
    }

    /// An index in memory (for in-memory stores and tests).
    pub fn in_memory() -> Self {
        let (schema, fields) = schema();
        Self::start(Index::create_in_ram(schema), fields, BTreeMap::new())
            .expect("an index in memory starts")
    }

    fn start(index: Index, fields: Fields, sessions: BTreeMap<String, u64>) -> Result<Self> {
        index.tokenizers().register(TOKENIZER, Pieces);
        let writer = index.writer_with_num_threads(1, WRITER_BUDGET)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .doc_store_cache_num_blocks(STORE_CACHE_BLOCKS)
            .try_into()?;
        let shared = Arc::new(Shared {
            fields,
            reader,
            writer: RwLock::new(writer),
        });
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            shared: shared.clone(),
            sessions,
            stale: HashMap::new(),
            dirty: None,
        };
        let worker = std::thread::Builder::new()
            .name("session-index".into())
            .spawn(move || worker.run(rx))?;
        Ok(Self {
            shared,
            tx: Some(tx),
            worker: Some(worker),
        })
    }

    fn send(&self, op: Op) {
        // The worker only stops when this sender is dropped.
        if let Some(tx) = &self.tx {
            let _ = tx.send(op);
        }
    }

    /// Index (or re-index) `node`, whose journal is now `len` bytes long.
    pub fn upsert(&self, node: &Node, len: u64) {
        self.send(Op::Upsert(Box::new(node.clone()), len));
    }

    /// `session`'s journal grew to `len` bytes by a record that is no node.
    pub fn touch(&self, session: &SessionId, len: u64) {
        self.send(Op::Touch(session.0.clone(), len));
    }

    /// Drop every node of `session`.
    pub fn delete_session(&self, session: &SessionId) {
        self.send(Op::Delete(session.0.clone()));
    }

    /// `sessions` are about to be re-indexed from their journals: index
    /// each node with [`reindex_node`](Self::reindex_node), then call
    /// [`reindexed`](Self::reindexed).
    pub fn stale(&self, sessions: Vec<String>) {
        self.send(Op::Stale(sessions));
    }

    /// Index a node read back from a journal being re-indexed. Blocks while
    /// the index commits, so it is for the re-indexing thread, not the store.
    pub fn reindex_node(&self, node: &Node) {
        self.shared.upsert(node);
    }

    /// `session` is re-indexed from its first `len` journal bytes.
    pub fn reindexed(&self, session: &SessionId, len: u64) {
        self.send(Op::Reindexed(session.0.clone(), len));
    }

    /// Commit what is pending and wait for it.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        self.send(Op::Flush(tx));
        let _ = rx.recv();
    }

    /// The nodes of `sessions` that match `query`, at most `limit` and at
    /// most `per_session` of one session: first those with the whole query as
    /// written, then those with every word of it, both newest first; if that
    /// leaves room, those with at least a third of its
    /// [`units`](Needle::units), best first by BM25.
    pub fn search(
        &self,
        query: &str,
        sessions: &[SessionId],
        limit: usize,
        per_session: usize,
    ) -> Result<Found> {
        self.flush();
        let needle = Needle::new(query);
        if needle.words.is_empty() || sessions.is_empty() || limit == 0 {
            return Ok(Found::default());
        }
        let search = Search::new(self.shared.fields, self.shared.reader.searcher(), sessions)?;
        let mut picks = Picks::new(limit, per_session);
        let matched = search.containing(&needle, &mut picks)?;
        if !picks.full() {
            search.sharing(&needle, &matched, &mut picks)?;
        }
        Ok(Found {
            hits: picks.hits,
            more: picks.more,
        })
    }

    /// Every node id of `session` in the index (committed ones).
    pub fn node_ids(&self, session: &SessionId) -> Result<Vec<String>> {
        let f = self.shared.fields;
        let searcher = self.shared.reader.searcher();
        let query = TermQuery::new(
            Term::from_field_text(f.session, &session.0),
            IndexRecordOption::Basic,
        );
        let docs = searcher.search(&query, &DocSetCollector)?;
        let columns = Columns::of(&searcher)?;
        docs.into_iter().map(|doc| columns.node(doc)).collect()
    }
}

/// The fast fields of each segment.
struct Columns(Vec<Segment>);

struct Segment {
    at: Column<i64>,
    session: Option<StrColumn>,
    node: Option<StrColumn>,
}

impl Columns {
    fn of(searcher: &Searcher) -> Result<Self> {
        let segments = searcher.segment_readers().iter().map(|segment| {
            let fast = segment.fast_fields();
            Ok(Segment {
                at: fast.i64("at")?,
                session: fast.str("session")?,
                node: fast.str("node")?,
            })
        });
        Ok(Self(segments.collect::<Result<_>>()?))
    }

    fn at(&self, doc: DocAddress) -> i64 {
        let column = &self.0[doc.segment_ord as usize].at;
        column.first(doc.doc_id).unwrap_or(0)
    }

    fn session(&self, doc: DocAddress) -> Result<SessionId> {
        text_at(&self.0[doc.segment_ord as usize].session, doc).map(SessionId)
    }

    fn node(&self, doc: DocAddress) -> Result<String> {
        text_at(&self.0[doc.segment_ord as usize].node, doc)
    }
}

fn text_at(column: &Option<StrColumn>, doc: DocAddress) -> Result<String> {
    let mut out = String::new();
    if let Some(column) = column
        && let Some(ord) = column.term_ords(doc.doc_id).next()
    {
        column.ord_to_str(ord, &mut out)?;
    }
    Ok(out)
}

/// The hits a search keeps, best first.
struct Picks {
    limit: usize,
    per_session: usize,
    hits: Vec<Hit>,
    of_session: HashMap<SessionId, usize>,
    /// Something that matches was left out.
    more: bool,
}

impl Picks {
    fn new(limit: usize, per_session: usize) -> Self {
        Self {
            limit,
            per_session,
            hits: Vec::new(),
            of_session: HashMap::new(),
            more: false,
        }
    }

    fn full(&self) -> bool {
        self.hits.len() >= self.limit
    }

    /// Is there no room for another hit in `session`?
    fn closed(&self, session: &SessionId) -> bool {
        self.full() || self.of_session.get(session).copied().unwrap_or(0) >= self.per_session
    }

    fn push(&mut self, hit: Hit) {
        if self.closed(&hit.session) {
            self.more = true;
            return;
        }
        *self.of_session.entry(hit.session.clone()).or_default() += 1;
        self.hits.push(hit);
    }
}

/// One search over one state of the index.
struct Search {
    fields: Fields,
    searcher: Searcher,
    columns: Columns,
    /// Matches the nodes of the sessions searched, scoring nothing.
    within: Box<dyn Query>,
}

impl Search {
    fn new(fields: Fields, searcher: Searcher, sessions: &[SessionId]) -> Result<Self> {
        let within = TermSetQuery::new(
            sessions
                .iter()
                .map(|s| Term::from_field_text(fields.session, &s.0)),
        );
        Ok(Self {
            fields,
            columns: Columns::of(&searcher)?,
            searcher,
            within: Box::new(ConstScoreQuery::new(Box::new(within), 0.0)),
        })
    }

    /// Pick the nodes with the whole query, then those with every word.
    /// Returns every node seen to match, picked or not; all there are, unless
    /// `picks` filled up.
    fn containing(&self, needle: &Needle, picks: &mut Picks) -> Result<HashSet<DocAddress>> {
        let mut query = vec![(Occur::Must, self.within.box_clone())];
        for word in &needle.words {
            query.extend(self.having(word)?);
        }
        let docs = self
            .searcher
            .search(&BooleanQuery::new(query), &DocSetCollector)?;
        let mut docs: Vec<DocAddress> = docs.into_iter().collect();
        // Newest first; the address only makes the order of equals stable.
        docs.sort_by_cached_key(|doc| std::cmp::Reverse((self.columns.at(*doc), *doc)));

        let certain = needle.is_one_piece();
        let mut words = Picks::new(picks.limit, picks.per_session);
        let mut matched = HashSet::new();
        for doc in docs {
            let session = self.columns.session(doc)?;
            if picks.closed(&session) {
                picks.more = true;
                if picks.full() {
                    return Ok(matched);
                }
                // Its best hits are picked; it has no use for lesser ones.
                matched.insert(doc);
                continue;
            }
            let read = self.read(doc, session)?;
            let found = if certain {
                Some(Match::Phrase)
            } else {
                needle.matches(&read.folded)
            };
            let Some(found) = found else {
                continue;
            };
            matched.insert(doc);
            if found == Match::Phrase {
                picks.push(read.hit(vec![needle.phrase()]));
            } else if words.closed(&read.session) {
                words.more = true;
            } else {
                words.push(read.hit(needle.words.clone()));
            }
        }
        picks.more |= words.more;
        words.hits.into_iter().for_each(|hit| picks.push(hit));
        Ok(matched)
    }

    /// Pick nodes that share a part of the query, leaving out `matched`.
    fn sharing(
        &self,
        needle: &Needle,
        matched: &HashSet<DocAddress>,
        picks: &mut Picks,
    ) -> Result<()> {
        let units = needle.units();
        // A query that is its only unit was just searched for.
        if units.is_empty() || (units.len() == 1 && units == needle.words) {
            return Ok(());
        }
        let any = units
            .iter()
            .map(|unit| {
                let unit: Box<dyn Query> = Box::new(BooleanQuery::new(self.having(unit)?));
                Ok((Occur::Should, unit))
            })
            .collect::<Result<Vec<_>>>()?;
        let query = BooleanQuery::new(vec![
            (Occur::Must, self.within.box_clone()),
            (Occur::Must, Box::new(BooleanQuery::new(any))),
        ]);
        // Some of these are picked already, some have the pieces of a unit
        // apart, and some are too many of one session.
        let top = TopDocs::with_limit(picks.limit * 8 + matched.len().min(1000)).order_by_score();
        for (_, doc) in self.searcher.search(&query, &top)? {
            if matched.contains(&doc) {
                continue;
            }
            let session = self.columns.session(doc)?;
            if picks.closed(&session) {
                picks.more = true;
                if picks.full() {
                    break;
                }
                continue;
            }
            let read = self.read(doc, session)?;
            let mut terms = units.clone();
            terms.retain(|u| read.folded.contains(u.as_str()));
            if !terms.is_empty() && terms.len() * 3 >= units.len() {
                picks.push(read.hit(terms));
            }
        }
        Ok(())
    }

    /// Queries that every text with `word` in it matches (few others do).
    fn having(&self, word: &str) -> Result<Vec<(Occur, Box<dyn Query>)>> {
        pieces(word)
            .iter()
            .map(|piece| {
                let query: Box<dyn Query> = match piece {
                    Piece::Whole(p) => Box::new(TermQuery::new(
                        Term::from_field_text(self.fields.text, p),
                        IndexRecordOption::Basic,
                    )),
                    Piece::Prefix(p) => Box::new(self.starting(p)?),
                };
                Ok((Occur::Must, query))
            })
            .collect()
    }

    /// Matches the texts with a piece that starts with `prefix`.
    fn starting(&self, prefix: &str) -> Result<TermSetQuery> {
        let field = self.fields.text;
        let mut found = HashSet::new();
        for segment in self.searcher.segment_readers() {
            let index = segment.inverted_index(field)?;
            let mut terms = index.terms().range().ge(prefix.as_bytes()).into_stream()?;
            while terms.advance() && terms.key().starts_with(prefix.as_bytes()) {
                if let Ok(term) = std::str::from_utf8(terms.key()) {
                    found.insert(Term::from_field_text(field, term));
                }
            }
        }
        Ok(TermSetQuery::new(found))
    }

    fn read(&self, doc: DocAddress, session: SessionId) -> Result<Read> {
        let stored: TantivyDocument = self.searcher.doc(doc)?;
        let value = |field| {
            let value = stored.get_first(field).and_then(|v| v.as_str());
            value.unwrap_or_default().to_owned()
        };
        let text = value(self.fields.text);
        Ok(Read {
            session,
            node: self.columns.node(doc)?,
            at: self.columns.at(doc),
            kind: value(self.fields.kind),
            folded: fold(&text),
            text,
        })
    }
}

/// A node read back from the index.
struct Read {
    session: SessionId,
    node: String,
    at: i64,
    kind: String,
    text: String,
    folded: String,
}

impl Read {
    fn hit(self, terms: Vec<String>) -> Hit {
        Hit {
            snippet: snippet(&self.text, &self.folded, &terms),
            session: self.session,
            node: self.node,
            at: self.at,
            kind: self.kind,
            terms,
        }
    }
}

/// The indexing thread's state.
struct Worker {
    shared: Arc<Shared>,
    /// Session → the journal length its nodes are indexed up to.
    sessions: BTreeMap<String, u64>,
    /// Sessions being re-indexed → the longest length seen meanwhile.
    stale: HashMap<String, u64>,
    /// When the first uncommitted write came.
    dirty: Option<Instant>,
}

impl Worker {
    fn run(mut self, rx: mpsc::Receiver<Op>) {
        loop {
            let wait = match self.dirty {
                Some(since) => COMMIT_AFTER.min(COMMIT_EVERY.saturating_sub(since.elapsed())),
                None => Duration::from_secs(3600),
            };
            match rx.recv_timeout(wait) {
                Ok(op) => self.apply(op),
                Err(RecvTimeoutError::Timeout) => self.commit(),
                Err(RecvTimeoutError::Disconnected) => {
                    self.commit();
                    return;
                }
            }
            if self
                .dirty
                .is_some_and(|since| since.elapsed() >= COMMIT_EVERY)
            {
                self.commit();
            }
        }
    }

    fn apply(&mut self, op: Op) {
        match op {
            Op::Upsert(node, len) => {
                self.shared.upsert(&node);
                self.grew(&node.session.0, len);
            }
            Op::Touch(session, len) => self.grew(&session, len),
            Op::Delete(session) => {
                let term = Term::from_field_text(self.shared.fields.session, &session);
                self.shared.writer.read().unwrap().delete_term(term);
                self.sessions.remove(&session);
                self.stale.remove(&session);
            }
            Op::Stale(sessions) => {
                for s in sessions {
                    self.sessions.remove(&s);
                    self.stale.insert(s, 0);
                }
            }
            Op::Reindexed(session, len) => {
                if let Some(seen) = self.stale.remove(&session) {
                    self.sessions.insert(session, len.max(seen));
                }
            }
            Op::Flush(done) => {
                self.commit();
                let _ = done.send(());
                return;
            }
        }
        self.dirty.get_or_insert_with(Instant::now);
    }

    fn grew(&mut self, session: &str, len: u64) {
        let at = match self.stale.get_mut(session) {
            Some(seen) => seen,
            None => self.sessions.entry(session.to_owned()).or_default(),
        };
        *at = (*at).max(len);
    }

    fn commit(&mut self) {
        if self.dirty.take().is_none() {
            return;
        }
        let payload = serde_json::to_string(&Payload {
            version: VERSION,
            sessions: self.sessions.clone(),
        })
        .expect("the payload serializes");
        let mut writer = self.shared.writer.write().unwrap();
        let committed = writer.prepare_commit().and_then(|mut prepared| {
            prepared.set_payload(&payload);
            prepared.commit()
        });
        drop(writer);
        match committed.and_then(|_| self.shared.reader.reload()) {
            Ok(()) => {}
            Err(e) => warn!(error = %e, "committing the session index failed"),
        }
    }
}

#[cfg(test)]
mod tests;
