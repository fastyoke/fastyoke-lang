// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The canonical formatter behind `fy fmt`: re-prints any tree in the
//! canonical layout. Two-space indentation, one item per line inside
//! every `{ … }` body, one blank line between top-level declarations,
//! inline `{ key: value }` and `[a, b]` literals, and the heads of app
//! fields, entity fields and transitions padded into columns.
//!
//! Comments survive: a comment that shared a line with the token before
//! it stays a trailing comment, any other comment keeps its own line, and
//! a single blank line an author left before an item is kept. The layout
//! depends only on the tree's structure and those two facts about each
//! comment, both of which the output reproduces, so `fmt` is idempotent.

use crate::cst::{Element, SyntaxKind as K, SyntaxNode};
use crate::lexer::{Token, TokenKind, TriviaKind};

/// Re-print `root` in the canonical layout.
#[must_use]
pub fn fmt(root: &SyntaxNode) -> String {
    let mut formatter = Formatter::default();
    let mut ancestors = Vec::new();
    formatter.node(root, &mut ancestors);
    formatter.finish()
}

/// Node kinds whose `{ … }` holds one item per line.
const fn has_body(kind: K) -> bool {
    matches!(
        kind,
        K::Root
            | K::AppDecl
            | K::CatalogClause
            | K::EntityDecl
            | K::WorkflowDecl
            | K::AliasesClause
            | K::EffectBlock
            | K::PageDecl
            | K::ViewDecl
            | K::BlockDecl
            | K::ContributeDecl
            | K::DecisionTable
            | K::SeedDecl
            | K::DataDecl
    )
}

/// How many leading tokens form the head that is padded into a column.
const fn head_tokens(kind: K) -> Option<usize> {
    match kind {
        K::AppField | K::CatalogField | K::DataField => Some(1),
        K::FieldDecl | K::TransitionDecl => Some(2),
        _ => None,
    }
}

/// The formatter's running state while it walks one tree.
///
/// Whitespace is decided lazily: a token records what it owes (a line
/// break, a blank line, column padding) and the next token pays it in
/// [`Formatter::separator`], so trailing whitespace is never written.
#[derive(Default)]
struct Formatter {
    /// The output so far.
    out: String,
    /// Current body depth; one level is two spaces.
    indent: usize,
    /// Characters since the last newline.
    column: usize,
    /// A line break is owed before the next token.
    newline_pending: bool,
    /// Extra blank line owed before the next token.
    blank_pending: bool,
    /// Whether any token has been written.
    started: bool,
    /// The last token written, if any.
    prev: Option<Prev>,
    /// The column widths of the enclosing bodies' heads.
    widths: Vec<usize>,
    /// Padding owed inside the current item: (column to reach, tokens
    /// still to write before it applies).
    align: Option<(usize, usize)>,
    /// The tokens written since the last whitespace, so a glued token can be
    /// checked against the whole run it joins (see `separator`).
    run: Vec<String>,
}

/// What the formatter remembers about the last token.
struct Prev {
    /// The token's text.
    text: String,
    /// The `-` of a unary minus or the `:` of a `custom:type` name.
    glue_next: bool,
    /// The `{` of a body (a newline follows unless `}` closes it at once).
    opened_body: bool,
}

impl Formatter {
    /// Trim trailing spaces and newlines and end non-empty output with
    /// exactly one newline.
    fn finish(mut self) -> String {
        while self.out.ends_with(['\n', ' ']) {
            self.out.pop();
        }
        if !self.out.is_empty() {
            self.out.push('\n');
        }
        self.out
    }

    /// Format `node` and its subtree.
    ///
    /// A body node pushes its aligned-head width for its items; an item with
    /// an aligned head arms the padding for its head tokens. Each child node
    /// inside a body (every child of the root) starts a new item line.
    /// `ancestors` holds the kinds of the enclosing nodes, innermost last.
    fn node(&mut self, node: &SyntaxNode, ancestors: &mut Vec<K>) {
        let kind = node.kind();
        if has_body(kind) {
            self.widths.push(head_width(node));
        }
        if let Some(head) = head_tokens(kind) {
            let width = self.widths.last().copied().unwrap_or(0);
            if width > 0 {
                self.align = Some((self.indent * 2 + width + 1, head));
            }
        }
        let mut in_body = kind == K::Root;
        ancestors.push(kind);
        for child in node.children() {
            match child {
                Element::Node(inner) => {
                    if in_body {
                        self.item_break(inner, kind == K::Root);
                    }
                    self.node(inner, ancestors);
                }
                Element::Token(token) => {
                    if has_body(kind) && kind != K::Root && token.is_punct("{") {
                        self.token(token, kind, ancestors);
                        in_body = true;
                        continue;
                    }
                    if in_body && kind != K::Root && token.is_punct("}") {
                        in_body = false;
                        self.close_body(token, kind, ancestors);
                        continue;
                    }
                    self.token(token, kind, ancestors);
                }
            }
        }
        ancestors.pop();
        if head_tokens(kind).is_some() {
            self.align = None;
        }
        if has_body(kind) {
            self.widths.pop();
        }
    }

    /// Before an item of a body: a line break, and a blank line when the
    /// author left one (always, between top-level declarations).
    fn item_break(&mut self, item: &SyntaxNode, top_level: bool) {
        if !self.started {
            return;
        }
        self.newline_pending = true;
        let author_blank = item
            .first_token()
            .and_then(|t| t.leading.first())
            .is_some_and(|t| t.kind == TriviaKind::Whitespace && t.text.matches('\n').count() >= 2);
        if top_level || author_blank {
            self.blank_pending = true;
        }
    }

    /// The `}` of a body: comments before it stay inside the body, at the
    /// inner indentation; an empty body closes as `{}`.
    fn close_body(&mut self, token: &Token, parent: K, ancestors: &[K]) {
        self.leading(token);
        let empty = self.prev.as_ref().is_some_and(|p| p.opened_body);
        self.indent = self.indent.saturating_sub(1);
        self.newline_pending = !empty;
        self.blank_pending = false;
        self.emit_token(token, parent, ancestors);
    }

    /// Write a token's comments and then the token; for `Eof` only the
    /// comments are written.
    fn token(&mut self, token: &Token, parent: K, ancestors: &[K]) {
        if token.kind == TokenKind::Eof {
            self.leading(token);
            return;
        }
        self.leading(token);
        self.emit_token(token, parent, ancestors);
    }

    /// Write the token itself, after its leading trivia has been handled.
    fn emit_token(&mut self, token: &Token, parent: K, ancestors: &[K]) {
        if self.separator(token, parent, ancestors) {
            self.run.push(token.text.clone());
        } else {
            self.run = vec![token.text.clone()];
        }
        self.out.push_str(&token.text);
        self.advance(&token.text);
        self.started = true;
        let opened_body = has_body(parent) && parent != K::Root && token.is_punct("{");
        if opened_body {
            self.indent += 1;
            self.newline_pending = true;
        }
        let glue_next = (parent == K::UnaryExpr && token.is_punct("-"))
            || (parent == K::Name && token.is_punct(":"));
        self.prev = Some(Prev {
            text: token.text.clone(),
            glue_next,
            opened_body,
        });
        if let Some((target, remaining)) = self.align {
            self.align = Some((target, remaining.saturating_sub(1)));
        }
    }

    /// Write the token's comments; whitespace only informs the layout.
    fn leading(&mut self, token: &Token) {
        let mut newline_seen = !self.started;
        for trivia in &token.leading {
            match trivia.kind {
                TriviaKind::Whitespace => {
                    if trivia.text.contains('\n') {
                        newline_seen = true;
                    }
                }
                TriviaKind::LineComment | TriviaKind::DocComment => {
                    // A comment inside a body means the body is not empty:
                    // its `}` must not close on the comment's line.
                    if let Some(prev) = &mut self.prev {
                        prev.opened_body = false;
                    }
                    let text = trivia.text.trim_end();
                    if newline_seen || self.column == 0 {
                        self.break_line();
                        self.out.push_str(text);
                        self.advance(text);
                    } else {
                        self.out.push_str("  ");
                        self.out.push_str(text);
                        self.advance(text);
                    }
                    self.newline_pending = true;
                    newline_seen = true;
                }
                TriviaKind::BlockComment => {
                    if let Some(prev) = &mut self.prev {
                        prev.opened_body = false;
                    }
                    if trivia.text.contains('\n') || newline_seen {
                        self.break_line();
                        self.out.push_str(&trivia.text);
                        self.advance(&trivia.text);
                        self.newline_pending = true;
                        newline_seen = true;
                    } else {
                        if self.started {
                            self.out.push(' ');
                            self.column += 1;
                        }
                        self.out.push_str(&trivia.text);
                        self.advance(&trivia.text);
                    }
                }
            }
        }
    }

    /// Start a fresh line at the current indentation (honouring an owed
    /// blank line), unless already at the start of one.
    fn break_line(&mut self) {
        if self.column > 0 {
            self.out.push('\n');
        }
        if self.blank_pending && self.started {
            self.out.push('\n');
        }
        self.blank_pending = false;
        self.newline_pending = false;
        let indent = "  ".repeat(self.indent);
        self.out.push_str(&indent);
        self.column = indent.len();
    }

    /// The whitespace before `token`; `true` when it is written with no
    /// whitespace at all, so it extends the previous run of tokens.
    fn separator(&mut self, token: &Token, parent: K, ancestors: &[K]) -> bool {
        if self.newline_pending {
            self.break_line();
            return false;
        }
        let Some(prev) = &self.prev else {
            return false;
        };
        if let Some((target, 0)) = self.align {
            self.align = None;
            let pad = target.saturating_sub(self.column).max(1);
            self.out.push_str(&" ".repeat(pad));
            self.column += pad;
            return false;
        }
        let text = token.text.as_str();
        let glued = prev.glue_next
            || matches!(prev.text.as_str(), "(" | "[" | ".")
            || matches!(text, "," | ")" | "]" | "." | ":")
            || (text == "}" && prev.text == "{")
            || (text == "("
                && matches!(parent, K::CallExpr | K::AggExpr | K::ArgList | K::ParamList));
        let _ = ancestors;
        // Gluing must not change how the output lexes: `5` `.` `90d` written
        // as `5.90d` reads back as the float `5.90` and an identifier `d`, so
        // a second pass would space it differently from the first.
        let glued = glued && self.lexes_as_written(text);
        if !glued {
            self.out.push(' ');
            self.column += 1;
        }
        glued
    }

    /// Whether the run of glued tokens, with `next` appended, lexes back into
    /// exactly those tokens.
    fn lexes_as_written(&self, next: &str) -> bool {
        let joined: String = self.run.iter().map(String::as_str).chain([next]).collect();
        let lexed = crate::lexer::lex(&joined);
        lexed.len() == self.run.len() + 2
            && lexed
                .iter()
                .zip(self.run.iter().map(String::as_str).chain([next]))
                .all(|(token, text)| token.text == text)
    }

    /// Update [`Formatter::column`] after writing `text`: reset after its last
    /// newline, otherwise add its length in characters.
    fn advance(&mut self, text: &str) {
        match text.rfind('\n') {
            Some(pos) => self.column = text[pos + 1..].chars().count(),
            None => self.column += text.chars().count(),
        }
    }
}

/// The widest head among the body's aligned items.
fn head_width(body: &SyntaxNode) -> usize {
    body.child_nodes()
        .filter_map(|item| {
            let count = head_tokens(item.kind())?;
            let width: usize = item
                .tokens()
                .into_iter()
                .take(count)
                .map(|t| t.text.chars().count())
                .sum();
            Some(width)
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::fmt;

    fn format(src: &str) -> String {
        fmt(&crate::parse(src).cst)
    }

    #[test]
    fn lays_out_bodies_and_keeps_comments() {
        let src = "app crm \"CRM\" {   tagline \"t\"\n\n\n category \"c\" // trailing\n // own line\n icon x }\nentity L{a:text\nb:  money USD required}";
        let expected = "app crm \"CRM\" {\n  tagline  \"t\"\n\n  category \"c\"  // trailing\n  // own line\n  icon     x\n}\n\nentity L {\n  a: text\n  b: money USD required\n}\n";
        let once = format(src);
        assert_eq!(once, expected);
        assert_eq!(format(&once), once, "fmt is idempotent");
    }

    #[test]
    fn spaces_operators_calls_and_literals() {
        let src = "app a \"A\" {}\npage p list { list from q ( who : me ) columns [ a , b ]\nstat \"n\" = count ( Lead where a == - 1 and not ( b in [ 1 ] ) )\nblock t #x { k : { a : 1 } , l : [ ] }\njson { } }\nentity E { workflow { initial A states A , B go : A , B -> A when x is not null { do append X { a : this . id } } } }";
        let expected = "app a \"A\" {}\n\npage p list {\n  list from q(who: me) columns [a, b]\n  stat \"n\" = count(Lead where a == -1 and not (b in [1]))\n  block t #x { k: { a: 1 }, l: [] }\n  json {}\n}\n\nentity E {\n  workflow {\n    initial A\n    states A, B\n    go: A, B -> A when x is not null {\n      do append X { a: this.id }\n    }\n  }\n}\n";
        let once = format(src);
        assert_eq!(once, expected);
        assert_eq!(format(&once), once);
    }

    #[test]
    fn aligns_transitions_and_keeps_doc_comments() {
        let src = "/// Doc.\nentity E {\n  workflow {\n    initial A\n    states A, B\n    go: A -> B\n    finish_now: B -> A\n  }\n}";
        let expected = "/// Doc.\nentity E {\n  workflow {\n    initial A\n    states A, B\n    go:         A -> B\n    finish_now: B -> A\n  }\n}\n";
        assert_eq!(format(src), expected);
    }

    #[test]
    fn keeps_a_dot_from_merging_a_number_into_a_float() {
        // `5` `.` `90d` must not collapse to `5.90d`, which lexes as the
        // float `5.90` followed by `d`.
        let once = format("app2.5 . 90d ");
        assert_eq!(once, "app2.5. 90d\n");
        assert_eq!(format(&once), once, "fmt is idempotent");
        // Glued tokens that read back unchanged stay glued.
        assert_eq!(format("a . 90d"), "a.90d\n");
        assert_eq!(format("x . y"), "x.y\n");
    }

    #[test]
    fn counts_the_column_after_a_newline_in_characters() {
        let mut formatter = super::Formatter::default();
        formatter.advance("/* a\n é */");
        assert_eq!(formatter.column, " é */".chars().count());
    }

    #[test]
    fn is_total_on_broken_input() {
        for src in [
            "",
            "app",
            "entity X { if",
            "page p list { list }",
            "app a \"A\" { tier",
        ] {
            let once = format(src);
            assert_eq!(format(&once), once, "{src:?}");
        }
    }
}
