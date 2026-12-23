use super::*;
use rumu_core::{Content, NodeId, Timestamp};

fn node(session: &str, id: &str, at: Timestamp, body: NodeBody) -> Node {
    Node {
        id: NodeId(id.into()),
        parent: None,
        session: SessionId(session.into()),
        at,
        dur_ms: None,
        body,
    }
}

fn user(session: &str, id: &str, at: Timestamp, text: &str) -> Node {
    let content = Content::text(text);
    node(session, id, at, NodeBody::User { content })
}

fn ids(found: &Found) -> Vec<&str> {
    found.hits.iter().map(|h| h.node.as_str()).collect()
}

fn sid(s: &str) -> SessionId {
    SessionId(s.into())
}

#[test]
fn any_stretch_of_a_text_finds_it() {
    let index = SessionIndex::in_memory();
    index.upsert(&user("s", "zh", 1, "我们讨论了倒排索引的实现"), 10);
    index.upsert(
        &user("s", "en", 2, "Inverted Index: `session_search` in Rust"),
        20,
    );
    let all = [sid("s")];
    let find = |q: &str| {
        let found = index.search(q, &all, 10, 10).unwrap();
        found.hits.into_iter().map(|h| h.node).collect::<Vec<_>>()
    };
    for q in ["倒排索引", "排索", "论", "了倒排", "现"] {
        assert_eq!(find(q), ["zh"], "{q}");
    }
    for q in [
        "INVERTED",
        "vert",
        "sess",
        "session_s",
        "n_se",
        "in rust",
        "x",
        "`",
    ] {
        assert_eq!(find(q), ["en"], "{q}");
    }
    // Its pieces are all in the text, but it is not.
    assert!(find("session-search").is_empty());
    assert!(find("tantivy").is_empty() && find("  ").is_empty() && find("🐱").is_empty());
}

#[test]
fn the_whole_query_comes_before_its_words_and_those_before_a_part() {
    let index = SessionIndex::in_memory();
    index.upsert(&user("a", "phrase", 1, "run cargo\ntest here"), 1);
    index.upsert(&user("a", "words", 2, "test it with cargo"), 2);
    index.upsert(&user("b", "part", 3, "cargo cargo cargo"), 3);
    index.upsert(&user("b", "none", 4, "nothing"), 4);
    let both = [sid("a"), sid("b")];
    let found = index.search("Cargo test", &both, 10, 10).unwrap();
    assert_eq!(ids(&found), ["phrase", "words", "part"]);
    assert!(!found.more);
    let terms: Vec<_> = found.hits.iter().map(|h| h.terms.join("|")).collect();
    assert_eq!(terms, ["cargo test", "cargo|test", "cargo"]);
    assert_eq!(found.hits[0].snippet, "run cargo test here");
    // One of each session, its best.
    let found = index.search("cargo test", &both, 10, 1).unwrap();
    assert_eq!(ids(&found), ["phrase", "part"]);
    assert!(found.more);
    let found = index.search("cargo test", &both, 1, 1).unwrap();
    assert_eq!(ids(&found), ["phrase"]);
    // A question shares some of its words with what it is about.
    index.upsert(&user("b", "zh", 5, "倒排索引的实现"), 5);
    let found = index.search("倒排索引怎么做", &both, 10, 10).unwrap();
    assert_eq!(ids(&found), ["zh"]);
}

#[test]
fn tool_args_are_searched_as_they_are() {
    let args =
        serde_json::json!({ "command": "cd x\nfoobar --baz", "n": [7, null, { "q": "a \"b\"" }] });
    let body = NodeBody::Assistant {
        content: Content::text("ok"),
        reasoning: Default::default(),
        tool_calls: vec![rumu_core::ToolCall::new("c", "bash", args)],
        model: "m".into(),
        reasoning_reset: Default::default(),
        stats: Default::default(),
        usage: Default::default(),
    };
    let (_, text) = searchable(&body).unwrap();
    assert_eq!(text, "ok\nbash\ncd x\nfoobar --baz\n7\na \"b\"");
}

#[test]
fn sessions_filter_skips_tool_results_and_ties_are_newest_first() {
    let index = SessionIndex::in_memory();
    let result = NodeBody::ToolResult {
        call_id: "c".into(),
        content: Content::text("deploy"),
        is_error: false,
        invoke: None,
    };
    index.upsert(&node("a", "tool", 3, result), 1);
    index.upsert(&user("a", "old", 1, "deploy"), 2);
    index.upsert(&user("a", "new", 2, "deploy"), 3);
    index.upsert(&user("b", "other", 4, "deploy"), 4);
    let found = index.search("deploy", &[sid("a")], 10, 10).unwrap();
    assert_eq!(ids(&found), ["new", "old"]);
    assert!(!found.more);
    assert!(index.search("deploy", &[sid("a")], 1, 10).unwrap().more);
    assert!(index.search("deploy", &[], 10, 10).unwrap().hits.is_empty());
    // A marker is indexed (its id counts) but matches nothing.
    let marker = NodeBody::Note {
        source: "system".into(),
        content: Content::marker(&rumu_core::SessionRoot::default()),
    };
    index.upsert(&node("a", "mark", 5, marker), 5);
    // So is a note with text.
    let note = NodeBody::Note {
        source: "memory".into(),
        content: Content::text("deploy"),
    };
    index.upsert(&node("a", "note", 6, note), 7);
    // The same node twice is one document.
    index.upsert(&user("a", "new", 2, "deploy"), 6);
    index.flush();
    let mut nodes = index.node_ids(&sid("a")).unwrap();
    nodes.sort();
    assert_eq!(nodes, ["mark", "new", "note", "old", "tool"]);
    index.delete_session(&sid("a"));
    assert_eq!(
        ids(&index
            .search("deploy", &[sid("a"), sid("b")], 10, 10)
            .unwrap()),
        ["other"]
    );
}

#[test]
fn lengths_persist_and_a_stale_session_waits_for_its_reindex() {
    let dir = std::env::temp_dir().join(format!("rumu-search-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let (index, lens) = SessionIndex::open(&dir).unwrap();
        assert!(lens.is_empty());
        index.upsert(&user("a", "n1", 1, "hello"), 100);
        index.touch(&sid("a"), 150);
        index.stale(vec!["b".into()]);
        index.upsert(&user("b", "n2", 2, "hello"), 70);
        index.flush();
    }
    {
        let (index, lens) = SessionIndex::open(&dir).unwrap();
        // `b` was mid re-index: it has no length, so it is re-indexed again.
        assert_eq!(lens, BTreeMap::from([("a".into(), 150)]));
        assert_eq!(
            index
                .search("hello", &[sid("a"), sid("b")], 10, 10)
                .unwrap()
                .hits
                .len(),
            2
        );
        index.stale(vec!["b".into()]);
        index.upsert(&user("b", "n3", 3, "later"), 90);
        index.reindexed(&sid("b"), 80);
        index.flush();
    }
    let (_, lens) = SessionIndex::open(&dir).unwrap();
    assert_eq!(lens.get("b"), Some(&90));
    // Another version starts over.
    {
        let (index, _) = SessionIndex::open(&dir).unwrap();
        let payload = serde_json::to_string(&Payload {
            version: VERSION + 1,
            sessions: BTreeMap::new(),
        })
        .unwrap();
        let mut writer = index.shared.writer.write().unwrap();
        let mut prepared = writer.prepare_commit().unwrap();
        prepared.set_payload(&payload);
        prepared.commit().unwrap();
    }
    let (index, lens) = SessionIndex::open(&dir).unwrap();
    assert!(lens.is_empty());
    assert_eq!(
        index
            .search("hello", &[sid("a")], 10, 10)
            .unwrap()
            .hits
            .len(),
        0
    );
    std::fs::remove_dir_all(&dir).ok();
}
