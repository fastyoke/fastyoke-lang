// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Keyword index for the language site.
//!
//! [`generate`] maps each reserved word, contextual word, effect verb, block
//! head, field type, and compiler diagnostic code to one public path. A term
//! lands on the reference page that documents it: a heading, a table cell, or
//! a vocabulary line of backtick tokens. A sentence that merely uses the word
//! does not count. Rule ids are merged by the ignored regenerate test from
//! `fastyoke-rules`; this crate does not call that crate outside tests.

use std::collections::{BTreeMap, BTreeSet};

use crate::keywords::{self, RESERVED};
use crate::tables;

/// Reference pages, most specific first. Equal scores take the earlier page,
/// and the words list loses a tie to a page that exists to document the term.
const PAGE_RANK: &[&str] = &[
    "reference/expressions.md",
    "reference/effects.md",
    "reference/blocks.md",
    "reference/types.md",
    "reference/queries.md",
    "reference/scripts.md",
    "reference/literals.md",
    "reference/lexicon.md",
    "reference/grammar.md",
    "reference/words.md",
    "reference/index.md",
];

/// Language terms and compiler diagnostic codes, sorted by term.
///
/// Each item is `(term, path)`. Diagnostic codes are `/error/<code>`.
/// A language term is `/reference/...`.
#[must_use]
pub fn generate() -> Vec<(String, String)> {
    let pages = crate::reference::generate_site();
    let mut rows = BTreeMap::new();
    for term in language_terms() {
        if let Some(path) = best_path(&pages, term) {
            rows.insert(term.to_owned(), path);
        }
    }
    for meta in crate::diagnostics::CATALOG {
        let code = meta.code;
        rows.insert(code.to_owned(), format!("/error/{code}"));
    }
    rows.into_iter().collect()
}

/// Every term the index covers: reserved words, contextual words, effect
/// verbs, block sugar keywords and field types, deduplicated and sorted.
fn language_terms() -> BTreeSet<&'static str> {
    let mut terms = BTreeSet::new();
    for word in RESERVED {
        terms.insert(*word);
    }
    for word in keywords::contextual() {
        terms.insert(word);
    }
    for row in tables::EFFECTS {
        terms.insert(row.verb);
    }
    for row in tables::BLOCK_SUGAR {
        terms.insert(row.keyword);
    }
    for word in contextual_group("field types") {
        terms.insert(*word);
    }
    terms
}

/// The words of the named [`keywords::CONTEXTUAL_GROUPS`] entry; empty when
/// no group has that name.
fn contextual_group(name: &str) -> &'static [&'static str] {
    keywords::CONTEXTUAL_GROUPS
        .iter()
        .find(|(group, _)| *group == name)
        .map_or(&[], |(_, words)| *words)
}

/// The public URL of the page that best documents `term`, or `None` when
/// no page scores above zero. Higher [`documentation_score`] wins; a tie
/// goes to the page earlier in [`PAGE_RANK`].
fn best_path(pages: &[(String, String)], term: &str) -> Option<String> {
    let mut best: Option<(u8, usize, String)> = None;
    for (path, markdown) in pages {
        let score = documentation_score(markdown, term);
        if score == 0 {
            continue;
        }
        let rank = page_rank(path);
        let url = public_url(path);
        let replace = match &best {
            None => true,
            Some((best_score, best_rank, _)) => {
                score > *best_score || (score == *best_score && rank < *best_rank)
            }
        };
        if replace {
            best = Some((score, rank, url));
        }
    }
    best.map(|(_, _, url)| url)
}

/// The position of `path` in [`PAGE_RANK`]; unlisted pages rank after every
/// listed one.
fn page_rank(path: &str) -> usize {
    PAGE_RANK
        .iter()
        .position(|candidate| *candidate == path)
        .unwrap_or(PAGE_RANK.len())
}

/// The site URL for a page path: drop `.md`, add a leading `/`, and map the
/// reference index to `/reference`.
fn public_url(rel: &str) -> String {
    let without = rel.strip_suffix(".md").unwrap_or(rel);
    if without == "reference/index" {
        "/reference".to_owned()
    } else {
        format!("/{without}")
    }
}

/// The page markdown without its leading `---` frontmatter block; the
/// whole input when there is none.
fn body(markdown: &str) -> &str {
    markdown
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(markdown, |(_, after)| after)
}

/// How strongly `markdown` documents `term`. Zero means the page only
/// mentions it in prose, or not at all.
fn documentation_score(markdown: &str, term: &str) -> u8 {
    let mut best = 0u8;
    let mut in_fence = false;
    for line in body(markdown).lines() {
        let line = line.trim();
        if line.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || line.is_empty() {
            continue;
        }
        let score = line_score(line, term);
        best = best.max(score);
    }
    best
}

/// Score one non-empty, non-fenced line: a heading, a table row (separator
/// rows score zero), a vocabulary line of backtick spans, or a
/// `` - `term`: meaning `` definition line. Prose scores zero.
fn line_score(line: &str, term: &str) -> u8 {
    if let Some(text) = heading_text(line) {
        return heading_score(text, term);
    }
    if line.starts_with('|') {
        if is_separator(line) {
            return 0;
        }
        return table_score(line, term);
    }
    if let Some(spans) = vocab_spans(line) {
        return spans
            .iter()
            .map(|span| vocab_score(span, term))
            .max()
            .unwrap_or(0);
    }
    if let Some(span) = definition_span(line) {
        return definition_score(span, term);
    }
    0
}

/// The text of an ATX heading (one to six `#` and a space), or `None` when
/// the line is not a heading or the heading is empty.
fn heading_text(line: &str) -> Option<&str> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = line.get(hashes..)?.strip_prefix(' ')?;
    let text = rest.trim();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// 100 when the heading is exactly the term, 60 when the term appears as a
/// lowercase word in it, else 0.
fn heading_score(text: &str, term: &str) -> u8 {
    if text == term {
        return 100;
    }
    let mentioned = text
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit() && c != '_')
        .any(|word| word == term);
    if mentioned {
        60
    } else {
        0
    }
}

/// Whether a table row is the header separator (`|---|:--:|`).
fn is_separator(line: &str) -> bool {
    let cells = table_cells(line);
    !cells.is_empty()
        && cells
            .iter()
            .all(|cell| !cell.is_empty() && cell.chars().all(|c| c == '-' || c == ':' || c == ' '))
}

/// The trimmed, non-empty cells of a markdown table row.
fn table_cells(line: &str) -> Vec<&str> {
    let line = line.trim().trim_matches('|');
    if line.is_empty() {
        return Vec::new();
    }
    line.split('|')
        .map(str::trim)
        .filter(|cell| !cell.is_empty())
        .collect()
}

/// The best [`cell_score`] across a table row's cells.
fn table_score(line: &str, term: &str) -> u8 {
    let mut best = 0u8;
    for cell in table_cells(line) {
        best = best.max(cell_score(cell, term));
    }
    best
}

/// Score one table cell.
///
/// A cell made only of backtick spans is a vocabulary cell: each span, split
/// on commas, counts (90 for a single exact token, 70 when the cell lists
/// several, 55 when a token starts with the term). In a prose cell only a
/// span that is exactly the term counts.
fn cell_score(cell: &str, term: &str) -> u8 {
    let spans = spans_anywhere(cell);
    if spans.is_empty() {
        return 0;
    }
    // A meaning cell may mention a form in passing (`where <field> = this`).
    // Only a cell made of backtick spans documents those spans. A span inside
    // a sentence counts when it is exactly the term.
    let vocabulary_cell = pure_spans(cell.trim()).is_some();
    let mut tokens = Vec::new();
    if vocabulary_cell {
        for span in &spans {
            tokens.extend(expand(span));
        }
    } else {
        for span in &spans {
            if span == term {
                tokens.push(span.clone());
            }
        }
    }
    if tokens.is_empty() {
        return 0;
    }
    let exact = if tokens.len() > 1 { 70 } else { 90 };
    let shaped = if vocabulary_cell { 55 } else { 0 };
    let mut best = 0u8;
    for token in &tokens {
        best = best.max(token_score(token, term, exact, shaped));
    }
    best
}

/// The spans of a vocabulary line: either the whole line (after an
/// optional `- ` bullet) or the part after its last `: ` is nothing but
/// backtick spans. `None` for any other line.
fn vocab_spans(line: &str) -> Option<Vec<String>> {
    let line = line.trim().strip_prefix("- ").unwrap_or(line);
    if let Some(spans) = pure_spans(line) {
        return Some(spans);
    }
    line.rsplit_once(": ")
        .and_then(|(_, suffix)| pure_spans(suffix.trim()))
}

/// 50 when a token of the vocabulary span is the term or starts with it,
/// else 0.
fn vocab_score(span: &str, term: &str) -> u8 {
    expand(span)
        .iter()
        .map(|token| token_score(token, term, 50, 50))
        .max()
        .unwrap_or(0)
}

/// The span of a definition bullet, `` - `span`: meaning ``; `None` for any
/// other line or an empty span.
fn definition_span(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("- ")?;
    let rest = rest.strip_prefix('`')?;
    let (span, after) = rest.split_once('`')?;
    if span.is_empty() {
        return None;
    }
    if after.trim_start().starts_with(':') {
        Some(span)
    } else {
        None
    }
}

/// 80 when a token of the definition span is the term, 55 when one starts
/// with it, else 0.
fn definition_score(span: &str, term: &str) -> u8 {
    expand(span)
        .iter()
        .map(|token| token_score(token, term, 80, 55))
        .max()
        .unwrap_or(0)
}

/// Backtick spans anywhere in `text`. Prose outside the spans is ignored.
fn spans_anywhere(text: &str) -> Vec<String> {
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some((_, after_tick)) = rest.split_once('`') {
        if let Some((span, tail)) = after_tick.split_once('`') {
            if !span.is_empty() {
                spans.push(span.to_owned());
            }
            rest = tail;
        } else {
            break;
        }
    }
    spans
}

/// Split a span on commas into its trimmed, non-empty tokens.
fn expand(span: &str) -> Vec<String> {
    span.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// `exact` when `token` is the term, `shaped` when its first
/// whitespace-separated word is the term (a form such as `where <field>`),
/// else 0.
fn token_score(token: &str, term: &str, exact: u8, shaped: u8) -> u8 {
    if token == term {
        exact
    } else if token.split_whitespace().next() == Some(term) {
        shaped
    } else {
        0
    }
}

/// A line whose only content is backtick spans separated by commas and spaces.
fn pure_spans(text: &str) -> Option<Vec<String>> {
    let mut spans = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch.is_whitespace() || ch == ',' {
            continue;
        }
        if ch != '`' {
            return None;
        }
        let mut span = String::new();
        let mut closed = false;
        for inner in chars.by_ref() {
            if inner == '`' {
                closed = true;
                break;
            }
            span.push(inner);
        }
        if !closed || span.is_empty() {
            return None;
        }
        spans.push(span);
    }
    if spans.is_empty() {
        None
    } else {
        Some(spans)
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use std::collections::{BTreeMap, BTreeSet};
    #[cfg(fastyoke_monorepo)]
    use std::fs;
    #[cfg(fastyoke_monorepo)]
    use std::path::PathBuf;

    use super::{documentation_score, public_url, PAGE_RANK};
    use crate::diagnostics::CATALOG as DIAGNOSTICS;
    use crate::keywords::{self, RESERVED};
    use crate::tables;

    #[cfg(fastyoke_monorepo)]
    const REGENERATE: &str =
        "cargo test -p fastyoke-lang --lib site_keywords::tests::regenerate_keywords -- --ignored";

    #[derive(serde::Serialize, serde::Deserialize)]
    struct KeywordRow {
        term: String,
        path: String,
    }

    #[test]
    fn a_passing_mention_is_not_a_keyword_hit() {
        assert_eq!(
            documentation_score("A guard requires a field.\n", "requires"),
            0
        );
        assert!(documentation_score("`requires`, `when`\n", "requires") > 0);
        assert!(documentation_score("| `requires` | guard |\n", "requires") > 0);
        assert_eq!(documentation_score("### requires\n", "requires"), 100);
        let example = "| `each` | example (`each <var> in <Entity where …>`) |\n";
        assert_eq!(documentation_score(example, "where"), 0);
        let meaning = "| `related` | Records (`where <field> = this`). |\n";
        assert_eq!(documentation_score(meaning, "where"), 0);
        assert!(documentation_score(meaning, "related") > 0);
    }

    #[test]
    fn every_reference_page_has_a_rank() {
        for (path, _) in crate::reference::generate_site() {
            assert!(
                PAGE_RANK.contains(&path.as_str()),
                "{path} has no keyword rank"
            );
        }
    }

    #[test]
    fn language_terms_point_at_the_page_that_documents_them() {
        let pages = crate::reference::generate_site();
        let by_url: BTreeMap<String, &str> = pages
            .iter()
            .map(|(path, markdown)| (public_url(path), markdown.as_str()))
            .collect();
        let rows = super::generate();
        let mut seen = BTreeSet::new();
        for (term, path) in &rows {
            assert!(seen.insert(term.clone()), "duplicate term {term}");
            if term.contains('/') {
                assert_eq!(path, &format!("/error/{term}"), "{term}");
                continue;
            }
            assert!(
                path.starts_with("/reference"),
                "{term} -> {path} is not a reference page"
            );
            let markdown = by_url
                .get(path.as_str())
                .unwrap_or_else(|| panic!("{term} -> {path} is not a generated reference page"));
            assert!(
                documentation_score(markdown, term) > 0,
                "{term} is not a heading, table cell, or vocabulary token on {path}"
            );
        }
        for word in RESERVED {
            assert!(seen.contains(*word), "reserved {word}");
        }
        let contextual: Vec<&str> = keywords::contextual().collect();
        assert!(contextual.len() > RESERVED.len());
        for word in &contextual {
            assert!(seen.contains(*word), "contextual {word}");
        }
        let field_types = super::contextual_group("field types");
        assert!(field_types.len() > 5, "field type group missing");
        for word in field_types {
            assert!(seen.contains(*word), "field type {word}");
        }
        let map: BTreeMap<&str, &str> = rows
            .iter()
            .map(|(term, path)| (term.as_str(), path.as_str()))
            .collect();
        assert_eq!(map["requires"], "/reference/lexicon");
        assert_eq!(map["and"], "/reference/expressions");
        assert_eq!(map["append"], "/reference/effects");
        assert_eq!(map["list"], "/reference/blocks");
        assert_eq!(map["longtext"], "/reference/types");
        for row in tables::EFFECTS {
            assert_eq!(map[row.verb], "/reference/effects", "effect {}", row.verb);
        }
        for row in tables::BLOCK_SUGAR {
            assert_eq!(
                map[row.keyword], "/reference/blocks",
                "block {}",
                row.keyword
            );
        }
        for meta in DIAGNOSTICS {
            let expected = format!("/error/{}", meta.code);
            assert_eq!(map[meta.code], expected.as_str());
        }
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn keywords_match_disk() {
        let path = keywords_path();
        let disk = fs::read_to_string(&path).unwrap_or_else(|err| {
            panic!(
                "{} is missing ({err}); regenerate with: {REGENERATE}",
                path.display()
            );
        });
        assert_eq!(
            disk,
            keywords_document(),
            "keywords.json is stale; regenerate with: {REGENERATE}"
        );
    }

    #[test]
    fn merged_keywords_include_every_rule_id() {
        let rows: Vec<KeywordRow> = serde_json::from_str(&keywords_document()).expect("json");
        let map: BTreeMap<&str, &str> = rows
            .iter()
            .map(|row| (row.term.as_str(), row.path.as_str()))
            .collect();
        assert_eq!(map.len(), rows.len(), "duplicate terms");
        for meta in fastyoke_rules::CATALOG {
            let expected = format!("/error/{}", meta.id);
            assert_eq!(map[meta.id], expected.as_str());
        }
        assert_eq!(map["fsm/unknown-state"], "/error/fsm/unknown-state");
        assert_eq!(map["syntax/closed-grammar"], "/error/syntax/closed-grammar");
        assert!(map.len() > RESERVED.len() + DIAGNOSTICS.len());
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes web/content-lang/keywords.json; run on demand only"]
    fn regenerate_keywords() {
        let path = keywords_path();
        let json = keywords_document();
        fs::write(&path, &json).unwrap_or_else(|err| panic!("write {}: {err}", path.display()));
        eprintln!("wrote {} ({} bytes)", path.display(), json.len());
    }

    /// Language terms from this crate, rule ids from `fastyoke-rules`.
    fn keywords_document() -> String {
        let mut rows: BTreeMap<String, String> = BTreeMap::new();
        for (term, path) in super::generate() {
            let previous = rows.insert(term.clone(), path);
            assert!(previous.is_none(), "duplicate term {term}");
        }
        for (term, path) in fastyoke_rules::pages::keywords() {
            let previous = rows.insert(term.clone(), path);
            assert!(previous.is_none(), "rule id {term} collides");
        }
        let list: Vec<KeywordRow> = rows
            .into_iter()
            .map(|(term, path)| KeywordRow { term, path })
            .collect();
        let mut json = serde_json::to_string_pretty(&list).expect("json");
        json.push('\n');
        json
    }

    #[cfg(fastyoke_monorepo)]
    fn keywords_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/content-lang/keywords.json")
    }
}
