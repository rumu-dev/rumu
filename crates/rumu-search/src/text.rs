//! Text as the index sees it: folded case, the pieces it is indexed by, and
//! a query matched against it.

use tantivy::tokenizer::{Token, TokenStream, Tokenizer};

/// `text` in lowercase, byte for byte aligned with it: a char whose
/// lowercase takes another number of bytes stays as it is.
pub(crate) fn fold(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

/// What a char is to the index. Pieces never cross from one class to another.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Whitespace, punctuation, symbols: in no piece.
    Other,
    /// Letters and digits of scripts with an alphabet.
    Letter,
    /// Chinese, Japanese and Korean.
    Cjk,
}

impl Class {
    fn of(c: char) -> Self {
        match c {
            '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{f900}'..='\u{faff}'
            | '\u{20000}'..='\u{3ffff}' => Self::Cjk,
            c if c.is_alphanumeric() => Self::Letter,
            _ => Self::Other,
        }
    }

    /// How many chars a full piece has.
    fn piece_chars(self) -> usize {
        match self {
            Self::Other => 0,
            Self::Letter => 3,
            Self::Cjk => 2,
        }
    }
}

/// The piece starting at byte `at` of `text`: the longest one there, shorter
/// than a full piece only at the end of its run. `None` at a char that is in
/// no piece.
fn piece_at(text: &str, at: usize) -> Option<(&str, bool)> {
    let rest = &text[at..];
    let class = Class::of(rest.chars().next()?);
    let full = class.piece_chars();
    if full == 0 {
        return None;
    }
    let (chars, bytes) = rest
        .chars()
        .take(full)
        .take_while(|c| Class::of(*c) == class)
        .fold((0, 0), |(n, len), c| (n + 1, len + c.len_utf8()));
    Some((&rest[..bytes], chars == full))
}

/// Indexes the piece that starts at every char, so any stretch of a run is a
/// piece, or a prefix of one.
#[derive(Clone)]
pub(crate) struct Pieces;

pub(crate) struct PieceStream {
    text: String,
    /// Where the next piece starts.
    next: usize,
    token: Token,
}

impl Tokenizer for Pieces {
    type TokenStream<'a> = PieceStream;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> PieceStream {
        PieceStream {
            text: fold(text),
            next: 0,
            token: Token::default(),
        }
    }
}

impl TokenStream for PieceStream {
    fn advance(&mut self) -> bool {
        while let Some(c) = self.text[self.next..].chars().next() {
            let at = self.next;
            self.next += c.len_utf8();
            if let Some((piece, _)) = piece_at(&self.text, at) {
                self.token.text.clear();
                self.token.text.push_str(piece);
                self.token.offset_from = at;
                self.token.offset_to = at + piece.len();
                self.token.position = self.token.position.wrapping_add(1);
                return true;
            }
        }
        false
    }

    fn token(&self) -> &Token {
        &self.token
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.token
    }
}

/// What the index can say about a stretch of text: every text containing it
/// has all of these.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Piece {
    /// This piece.
    Whole(String),
    /// A piece starting with this (the stretch is shorter than a full one).
    Prefix(String),
}

/// The pieces of `word`, which is folded.
pub(crate) fn pieces(word: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut before = Class::Other;
    for (at, c) in word.char_indices() {
        let class = Class::of(c);
        match piece_at(word, at) {
            Some((piece, true)) => out.push(Piece::Whole(piece.into())),
            // The tail of a longer run is inside its last full piece.
            Some((piece, false)) if before != class => out.push(Piece::Prefix(piece.into())),
            _ => {}
        }
        before = class;
    }
    out.sort();
    out.dedup();
    out
}

/// How well a text matches a query.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Match {
    /// It has every word.
    Words,
    /// It has the whole query, as written.
    Phrase,
}

/// A query, folded.
pub(crate) struct Needle {
    pub words: Vec<String>,
}

impl Needle {
    pub fn new(query: &str) -> Self {
        let words = fold(query).split_whitespace().map(str::to_owned).collect();
        Self { words }
    }

    /// The query as one string, its words one space apart.
    pub fn phrase(&self) -> String {
        self.words.join(" ")
    }

    /// Does `text` (folded) have the whole query, or at least every word?
    /// Whitespace in the query stands for any whitespace.
    pub fn matches(&self, text: &str) -> Option<Match> {
        let (first, rest) = self.words.split_first()?;
        if !rest.iter().all(|w| text.contains(w.as_str())) {
            return None;
        }
        let mut found = None;
        for (at, _) in text.match_indices(first.as_str()) {
            let follows = rest.iter().try_fold(&text[at + first.len()..], |tail, w| {
                let next = tail.trim_start();
                (next.len() < tail.len())
                    .then(|| next.strip_prefix(w.as_str()))
                    .flatten()
            });
            if follows.is_some() {
                return Some(Match::Phrase);
            }
            found = Some(Match::Words);
        }
        found
    }

    /// Is the query one piece (or the start of one)? The index alone then
    /// tells which texts have it.
    pub fn is_one_piece(&self) -> bool {
        let [word] = self.words.as_slice() else {
            return false;
        };
        match pieces(word).as_slice() {
            [Piece::Whole(p) | Piece::Prefix(p)] => p == word,
            _ => false,
        }
    }

    /// What a text that lacks some word can still share with the query: its
    /// words without the punctuation around them, and as Chinese has no
    /// spaces, each two adjacent chars of it. A single letter or char says
    /// too little to be one.
    pub fn units(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for word in &self.words {
            if !word.chars().any(|c| Class::of(c) == Class::Cjk) {
                let word = word.trim_matches(|c| Class::of(c) == Class::Other);
                if word.chars().nth(1).is_some() {
                    out.push(word.into());
                }
                continue;
            }
            for (at, c) in word.char_indices() {
                let class = Class::of(c);
                let starts = !word[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|b| Class::of(b) == class);
                if class == Class::Cjk {
                    if let Some((piece, true)) = piece_at(word, at) {
                        out.push(piece.into());
                    }
                } else if class == Class::Letter && starts {
                    let run: String = word[at..]
                        .chars()
                        .take_while(|c| Class::of(*c) == class)
                        .collect();
                    if run.chars().nth(1).is_some() {
                        out.push(run);
                    }
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|u| seen.insert(u.clone()));
        out
    }
}

/// Bytes of a snippet before the match, and from its start on.
const LEAD: usize = 36;
const TAIL: usize = 130;
/// How many places a snippet is chosen from.
const PLACES: usize = 500;

/// One line of `text` (`folded` is its [`fold`]) around the place where the
/// most of `terms` are close together.
pub(crate) fn snippet(text: &str, folded: &str, terms: &[String]) -> String {
    let mut places: Vec<(usize, usize)> = terms
        .iter()
        .enumerate()
        .flat_map(|(i, t)| {
            folded
                .match_indices(t.as_str())
                .take(PLACES)
                .map(move |(at, _)| (at, i))
        })
        .collect();
    places.sort_unstable();
    let (mut best, mut start) = (0, 0);
    for (n, &(at, _)) in places.iter().enumerate() {
        let mut near: Vec<usize> = places[n..]
            .iter()
            .take_while(|(p, _)| *p < at + TAIL - LEAD)
            .map(|&(_, i)| i)
            .collect();
        near.sort_unstable();
        near.dedup();
        if near.len() > best {
            (best, start) = (near.len(), at);
        }
        if best == terms.len() {
            break;
        }
    }
    let from = text.ceil_char_boundary(start.saturating_sub(LEAD));
    let to = text.floor_char_boundary((start + TAIL).min(text.len()));
    let line = text[from..to]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lead = if from > 0 { "…" } else { "" };
    let tail = if to < text.len() { "…" } else { "" };
    format!("{lead}{line}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_keeps_byte_offsets() {
        // `İ` and the Kelvin sign change length in lowercase.
        for text in ["ABC 索引", "İX K É ẞ"] {
            assert_eq!(fold(text).len(), text.len());
        }
        assert_eq!(fold("ÉA İB"), "éa İb");
    }

    #[test]
    fn every_stretch_of_a_text_is_covered_by_its_pieces() {
        let text = "把 session_search 换成倒排索引v2，see fn X";
        let mut tokens = Vec::new();
        let mut pieces_of = Pieces;
        let mut stream = pieces_of.token_stream(text);
        while stream.advance() {
            tokens.push(stream.token().text.clone());
        }
        let folded = fold(text);
        let bounds: Vec<usize> = folded
            .char_indices()
            .map(|(i, _)| i)
            .chain([folded.len()])
            .collect();
        for (n, &from) in bounds.iter().enumerate() {
            for &to in &bounds[n + 1..] {
                for piece in pieces(&folded[from..to]) {
                    let found = match &piece {
                        Piece::Whole(p) => tokens.contains(p),
                        Piece::Prefix(p) => tokens.iter().any(|t| t.starts_with(p.as_str())),
                    };
                    assert!(found, "{:?} of {:?}", piece, &folded[from..to]);
                }
            }
        }
    }

    #[test]
    fn a_phrase_beats_words_and_whitespace_is_any() {
        let q = Needle::new("Cargo  test");
        assert_eq!(q.matches("run cargo\n  test now"), Some(Match::Phrase));
        assert_eq!(q.matches("cargo run; cargo test"), Some(Match::Phrase));
        assert_eq!(q.matches("test with cargo"), Some(Match::Words));
        assert_eq!(q.matches("cargotest"), Some(Match::Words));
        assert_eq!(q.matches("cargo build"), None);
        assert_eq!(Needle::new(" ").matches("x"), None);
    }

    #[test]
    fn units_split_chinese_and_drop_edge_punctuation() {
        let units = |q: &str| Needle::new(q).units();
        assert_eq!(units("(session_search)?"), ["session_search"]);
        assert_eq!(units("用tantivy建索引"), ["tantivy", "建索", "索引"]);
        assert_eq!(units("a 的 索引 索引"), ["索引"]);
        for (query, one) in [
            ("索引", true),
            ("的", true),
            ("fn", true),
            ("ses", true),
            ("sess", false),
            ("a_", false),
            ("索引 的", false),
            ("--", false),
        ] {
            assert_eq!(Needle::new(query).is_one_piece(), one, "{query}");
        }
    }

    #[test]
    fn a_snippet_shows_where_the_terms_meet() {
        let far = "x".repeat(300);
        let text = format!("Alpha {far} alpha\nbeta {far} beta");
        let terms = ["alpha".to_owned(), "beta".to_owned()];
        let got = snippet(&text, &fold(&text), &terms);
        assert!(got.contains(" alpha beta "), "{got}");
        assert!(got.starts_with('…') && got.ends_with('…'), "{got}");
        assert_eq!(snippet("索引", "索引", &["索引".into()]), "索引");
    }
}
