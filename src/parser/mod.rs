// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The recursive-descent parser that turns Yoke source into the lossless
//! concrete syntax tree, the stage between the lexer and the binder.
//!
//! The parser drives a [`TreeBuilder`]: every token is pushed exactly once,
//! in order, so the tree always prints back to the input regardless of how
//! much of it made sense. Errors are localized: an unrecognized token
//! inside a body becomes a one-token `Error` node and parsing continues
//! with the next item; an unrecognized top-level run becomes one `Error`
//! node that ends at the next declaration head at brace depth zero.
//!
//! Diagnostics carry `syntax/*` codes. `syntax/closed-grammar` is the
//! closed-grammar rejection: Yoke deliberately has no loops, functions or
//! conditionals, so an imperative construct, or a verb or function the
//! grammar has no row for, is refused outright rather than guessed at.

mod app;
mod entity;
mod expr;
mod logic;
mod page;
mod query;
#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;

use crate::cst::{SyntaxKind as K, SyntaxNode, TreeBuilder};
use crate::diagnostics::DiagMeta;
use crate::lexer::{self, Token, TokenKind};
use crate::{Diagnostic, Span};

/// Top-level declaration heads, matched by text: every one is reserved
/// except `home`, which the parser recognizes by its position.
pub(crate) const DECL_HEADS: &[&str] = &[
    "app",
    "entity",
    "page",
    "nav",
    "home",
    "contribute",
    "bridge",
    "rule",
    "query",
    "script",
    "use",
    "seed",
    "data",
    "view",
];

/// Imperative words the closed grammar keeps out for good; each yields
/// `syntax/closed-grammar` when it appears where a declaration or an
/// expression is expected.
pub(crate) const FORBIDDEN: &[&str] = &[
    "if", "for", "while", "loop", "fn", "function", "let", "var", "const", "return", "import",
    "include", "require", "class", "def", "match", "switch",
];

/// Parse `src` into a lossless tree plus diagnostics (lexer errors first,
/// then parser errors, all sorted by position).
pub(crate) fn parse(src: &str) -> (SyntaxNode, Vec<Diagnostic>) {
    parse_with(src, Parser::file)
}

/// Parse one expression on its own; whatever follows it is an error.
pub(crate) fn parse_expr(src: &str) -> (SyntaxNode, Vec<Diagnostic>) {
    parse_with(src, |p| {
        p.expr();
        p.rest("the end of the expression");
    })
}

/// Parse the items of a page or element body on their own (no braces):
/// the text a `ReplaceBody` edit carries.
pub(crate) fn parse_elements(src: &str) -> (SyntaxNode, Vec<Diagnostic>) {
    parse_with(src, Parser::element_items)
}

/// Parse one `select …` body on its own; whatever follows it is an error.
pub(crate) fn parse_select(src: &str) -> (SyntaxNode, Vec<Diagnostic>) {
    parse_with(src, |p| {
        if p.at_word("select") {
            p.select_body();
        } else {
            p.expected("`select`");
        }
        p.rest("the end of the query");
    })
}

/// Shared driver for every entry point: lex `src`, run the production
/// `run` over a fresh [`Parser`], then merge lexer and parser diagnostics.
///
/// Lexer diagnostics come from tokens whose kind is an error; the merged
/// list is sorted by span so callers see problems in source order. The
/// returned tree is rooted at a `Root` node and, because every token is
/// pushed exactly once, prints back to `src` byte for byte.
fn parse_with(src: &str, run: impl FnOnce(&mut Parser)) -> (SyntaxNode, Vec<Diagnostic>) {
    let tokens = lexer::lex(src);
    let mut diagnostics: Vec<Diagnostic> = tokens
        .iter()
        .filter_map(|t| {
            t.error_meta()
                .map(|meta| Diagnostic::new(meta, t.span, meta.summary))
        })
        .collect();
    let mut parser = Parser {
        tokens,
        pos: 0,
        builder: TreeBuilder::new(K::Root),
        diagnostics: Vec::new(),
        depth: 0,
    };
    run(&mut parser);
    let Parser {
        builder,
        diagnostics: mut parsed,
        ..
    } = parser;
    diagnostics.append(&mut parsed);
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    (builder.finish(), diagnostics)
}

/// The recursive-descent parser state: a token cursor feeding a
/// [`TreeBuilder`].
///
/// Productions are methods on this type, spread over the submodules by
/// declaration family (`app`, `entity`, `page`, `logic`, `query`, `expr`).
/// The invariant every production upholds is that tokens are only ever
/// consumed through [`Parser::bump`], so none is lost or duplicated and the
/// resulting tree is lossless.
pub(crate) struct Parser {
    /// The lexed input, always ending with an `Eof` token.
    tokens: Vec<Token>,
    /// Index of the current token in `tokens`; never moves past `Eof`.
    pos: usize,
    /// The builder that receives every token and node boundary.
    builder: TreeBuilder,
    /// Diagnostics raised while parsing (lexer diagnostics are kept apart and
    /// merged in [`parse_with`]).
    diagnostics: Vec<Diagnostic>,
    /// Recursion guard for nested literals and expressions.
    depth: u32,
}

/// Nesting limit for expressions and literals; deeper input is reported as
/// `syntax/too-deep` instead of overflowing the stack.
const MAX_DEPTH: u32 = 256;

impl Parser {
    // ── token access ─────────────────────────────────────────────────

    /// The token under the cursor (`Eof` once the input is exhausted).
    fn current(&self) -> &Token {
        // `lex` always ends with Eof and `bump` never moves past it, so
        // `pos` is always in range; the fallback keeps the accessor total.
        self.tokens
            .get(self.pos)
            .or_else(|| self.tokens.last())
            .unwrap_or(&EOF)
    }

    /// The token `n` positions ahead of the cursor, clamped to the final `Eof`.
    fn nth(&self, n: usize) -> &Token {
        self.tokens
            .get(self.pos + n)
            .or_else(|| self.tokens.last())
            .unwrap_or(&EOF)
    }

    /// The kind of the current token.
    fn kind(&self) -> TokenKind {
        self.current().kind
    }

    /// Whether the cursor has reached the end of input.
    fn at_eof(&self) -> bool {
        self.kind() == TokenKind::Eof
    }

    /// Whether the current token is the word `word` (keyword or identifier).
    fn at_word(&self, word: &str) -> bool {
        self.current().is_word(word)
    }

    /// Whether the current token is any of `words`.
    fn at_any_word(&self, words: &[&str]) -> bool {
        words.iter().any(|w| self.at_word(w))
    }

    /// Whether the current token is the punctuation `p`.
    fn at_punct(&self, p: &str) -> bool {
        self.current().is_punct(p)
    }

    /// Whether the current token is a plain identifier (not a reserved word).
    fn at_ident(&self) -> bool {
        self.kind() == TokenKind::Ident
    }

    /// At a top-level declaration head: a reserved head, or the contextual
    /// `home`, which is only ever a head at this position.
    fn at_decl_head(&self) -> bool {
        self.current().is_wordlike() && DECL_HEADS.iter().any(|h| self.at_word(h))
    }

    /// The source span of the current token.
    fn span(&self) -> Span {
        self.current().span
    }

    // ── tree building ────────────────────────────────────────────────

    /// Open a node of `kind`; every subsequent token lands inside it until the
    /// matching [`Parser::finish`].
    fn start(&mut self, kind: K) {
        self.builder.start_node(kind);
    }

    /// Close the most recently opened node.
    fn finish(&mut self) {
        self.builder.finish_node();
    }

    /// Remember the current position in the builder so a node can later be
    /// opened retroactively around what follows (used for left-associative
    /// binary expressions).
    fn checkpoint(&self) -> usize {
        self.builder.checkpoint()
    }

    /// Open a node of `kind` that starts at an earlier `checkpoint`, wrapping
    /// everything pushed since then.
    fn start_at(&mut self, checkpoint: usize, kind: K) {
        self.builder.start_node_at(checkpoint, kind);
    }

    /// Push the current token and advance. At `Eof` the token is pushed
    /// once and the cursor stays.
    fn bump(&mut self) {
        let token = self.current().clone();
        let is_eof = token.kind == TokenKind::Eof;
        self.builder.token(token);
        if !is_eof {
            self.pos += 1;
        }
    }

    /// Wrap the current token in an `Error` node with a diagnostic and
    /// advance. The one way the parser makes progress on junk.
    fn bump_error(&mut self, meta: &'static DiagMeta, message: impl Into<String>) {
        let span = self.span();
        self.diag(meta, span, message);
        if self.at_eof() {
            return;
        }
        self.start(K::Error);
        self.bump();
        self.finish();
    }

    /// Record a diagnostic at `span` without touching the token stream.
    fn diag(&mut self, meta: &'static DiagMeta, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::new(meta, span, message));
    }

    /// Report `syntax/expected` at the current token without consuming it.
    fn expected(&mut self, what: &str) {
        let found = describe(self.current());
        let span = self.span();
        self.diag(
            DiagMeta::SYNTAX_EXPECTED,
            span,
            format!("expected {what}, found {found}"),
        );
    }

    /// Consume the punctuation `p` if it is current; return whether it was.
    fn eat_punct(&mut self, p: &str) -> bool {
        if self.at_punct(p) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Consume the word `word` if it is current; return whether it was.
    fn eat_word(&mut self, word: &str) -> bool {
        if self.at_word(word) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Like [`Parser::eat_punct`], but report `syntax/expected` when `p` is
    /// missing. Nothing is consumed on failure.
    fn expect_punct(&mut self, p: &str) -> bool {
        if self.eat_punct(p) {
            true
        } else {
            self.expected(&format!("`{p}`"));
            false
        }
    }

    /// Like [`Parser::eat_word`], but report `syntax/expected` when `word` is
    /// missing. Nothing is consumed on failure.
    fn expect_word(&mut self, word: &str) -> bool {
        if self.eat_word(word) {
            true
        } else {
            self.expected(&format!("`{word}`"));
            false
        }
    }

    // ── shared productions ───────────────────────────────────────────

    /// A `Name` node around one identifier token. Reserved words are not
    /// names (they need backticks), so a keyword here is reported.
    fn name(&mut self, what: &str) -> bool {
        if self.at_ident() {
            self.start(K::Name);
            self.bump();
            self.finish();
            true
        } else {
            self.expected(what);
            false
        }
    }

    /// `ident (. ident)*`
    fn path(&mut self, what: &str) -> bool {
        if !self.at_ident() {
            self.expected(what);
            return false;
        }
        self.start(K::Path);
        self.bump();
        while self.at_punct(".") && self.nth(1).is_wordlike() {
            self.bump();
            self.bump();
        }
        self.finish();
        true
    }

    /// `name (, name)*`
    fn ident_list(&mut self, what: &str) {
        self.start(K::IdentList);
        if self.name(what) {
            while self.at_punct(",") {
                self.bump();
                if !self.name(what) {
                    break;
                }
            }
        }
        self.finish();
    }

    /// `[ name, name, … ]`
    fn bracket_ident_list(&mut self, what: &str) {
        if !self.expect_punct("[") {
            return;
        }
        self.start(K::IdentList);
        while self.at_ident() {
            self.name(what);
            if !self.eat_punct(",") {
                break;
            }
        }
        self.finish();
        self.expect_punct("]");
    }

    /// `[ path, path, … ]` — a bracketed list of dotted slugs.
    fn bracket_path_list(&mut self, what: &str) {
        if !self.expect_punct("[") {
            return;
        }
        while self.at_ident() {
            if !self.path(what) || !self.eat_punct(",") {
                break;
            }
        }
        self.expect_punct("]");
    }

    /// Consume a string literal, or report `what` as expected and consume
    /// nothing. Raw strings are not accepted here.
    fn string(&mut self, what: &str) -> bool {
        if self.kind() == TokenKind::Str {
            self.bump();
            true
        } else {
            self.expected(what);
            false
        }
    }

    /// Consume an integer literal, or report `what` as expected and consume
    /// nothing.
    fn int(&mut self, what: &str) -> bool {
        if self.kind() == TokenKind::Int {
            self.bump();
            true
        } else {
            self.expected(what);
            false
        }
    }

    /// `{ key: expr, … }` with optional trailing comma; keys are
    /// identifiers or strings.
    fn object_lit(&mut self) {
        if !self.at_punct("{") {
            self.expected("`{`");
            return;
        }
        self.start(K::ObjectLit);
        self.bump();
        self.depth += 1;
        while !self.at_punct("}") && !self.at_eof() {
            if self.at_ident() || self.kind() == TokenKind::Str || self.kind() == TokenKind::Keyword
            {
                self.start(K::ObjectMember);
                self.bump();
                if self.expect_punct(":") {
                    self.expr();
                }
                self.finish();
                if !self.eat_punct(",") && !self.at_punct("}") {
                    self.expected("`,` or `}`");
                }
            } else {
                self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected a key");
            }
        }
        self.depth -= 1;
        self.expect_punct("}");
        self.finish();
    }

    /// `[ expr, … ]` with optional trailing comma.
    fn list_lit(&mut self) {
        if !self.at_punct("[") {
            self.expected("`[`");
            return;
        }
        self.start(K::ListLit);
        self.bump();
        self.depth += 1;
        while !self.at_punct("]") && !self.at_eof() {
            let before = self.pos;
            self.expr();
            if !self.eat_punct(",") && !self.at_punct("]") {
                self.expected("`,` or `]`");
            }
            if self.pos == before {
                self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected a value");
            }
        }
        self.depth -= 1;
        self.expect_punct("]");
        self.finish();
    }

    // ── file level ───────────────────────────────────────────────────

    /// The whole-file production: declarations until `Eof`, recovering over
    /// anything that is not a declaration head, then the `Eof` token itself.
    fn file(&mut self) {
        while !self.at_eof() {
            if self.at_decl_head() {
                self.declaration();
            } else {
                self.recover_top_level();
            }
        }
        self.bump();
    }

    /// After a standalone fragment: wrap every remaining token in an
    /// `Error` node, then take the end of input.
    fn rest(&mut self, what: &str) {
        while !self.at_eof() {
            self.bump_error(
                DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
                format!("expected {what}"),
            );
        }
        self.bump();
    }

    /// Dispatch on the declaration head under the cursor. `use package` is told
    /// apart from a plain `use` by one token of lookahead.
    fn declaration(&mut self) {
        let head = self.current().text.clone();
        match head.as_str() {
            "app" => self.app_decl(),
            "entity" => self.entity_decl(),
            "page" => self.page_decl(),
            "nav" => self.nav_decl(),
            "home" => self.home_decl(),
            "contribute" => self.contribute_decl(),
            "bridge" => self.bridge_decl(),
            "rule" => self.rule_decl(),
            "query" => self.query_decl(),
            "script" => self.script_decl(),
            "use" if self.nth(1).is_word("package") => self.package_decl(),
            "use" => self.use_decl(),
            "seed" => self.seed_decl(),
            "data" => self.data_decl(),
            "view" => self.view_decl(),
            _ => self.recover_top_level(),
        }
    }

    /// `view <name> ( <params> ) { <element>* }`
    fn view_decl(&mut self) {
        self.start(K::ViewDecl);
        self.bump();
        self.name("the view name");
        self.view_params();
        self.blocks();
        self.finish();
    }

    /// `( <name>: <Entity|query>, … )` — one or more.
    fn view_params(&mut self) {
        self.start(K::ViewParams);
        if self.expect_punct("(") {
            if self.at_punct(")") {
                self.expected("at least one parameter (`name: Entity`)");
            }
            while !self.at_punct(")") && !self.at_eof() {
                let before = self.pos;
                self.start(K::ViewParam);
                if self.name("a parameter name") && self.expect_punct(":") {
                    self.name("an entity or a query");
                }
                self.finish();
                if !self.eat_punct(",") && !self.at_punct(")") {
                    self.expected("`,` or `)`");
                }
                if self.pos == before {
                    self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected a parameter");
                }
            }
            self.expect_punct(")");
        }
        self.finish();
    }

    /// Wrap everything up to the next declaration head at brace depth
    /// zero in one `Error` node.
    fn recover_top_level(&mut self) {
        let span = self.span();
        let (code, message) = if self.at_any_word(FORBIDDEN) {
            (
                DiagMeta::SYNTAX_CLOSED_GRAMMAR,
                format!(
                    "`{}` is not part of the Yoke language: the grammar has no loops, functions or conditionals",
                    self.current().text
                ),
            )
        } else {
            (
                DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
                format!(
                    "expected a declaration (one of {}), found {}",
                    DECL_HEADS.join(", "),
                    describe(self.current())
                ),
            )
        };
        self.diag(code, span, message);
        self.skip_to_next_declaration();
    }

    /// One `Error` node over everything up to the next declaration head at
    /// brace depth zero (the current token included).
    fn skip_to_next_declaration(&mut self) {
        self.start(K::Error);
        let mut braces: u32 = 0;
        loop {
            if self.at_punct("{") {
                braces += 1;
            } else if self.at_punct("}") {
                braces = braces.saturating_sub(1);
            }
            self.bump();
            if self.at_eof() || (braces == 0 && self.at_decl_head()) {
                break;
            }
        }
        self.finish();
    }

    /// A body loop helper: `{` items `}` where `item` returns whether it
    /// recognized and consumed something.
    fn body(&mut self, mut item: impl FnMut(&mut Self) -> bool) {
        if !self.expect_punct("{") {
            return;
        }
        while !self.at_punct("}") && !self.at_eof() {
            let before = self.pos;
            let recognized = item(self);
            if !recognized || self.pos == before {
                let message = if self.at_any_word(FORBIDDEN) {
                    (
                        DiagMeta::SYNTAX_CLOSED_GRAMMAR,
                        format!("`{}` is not part of the Yoke language", self.current().text),
                    )
                } else {
                    (
                        DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
                        format!("unexpected {}", describe(self.current())),
                    )
                };
                self.bump_error(message.0, message.1);
            }
        }
        self.expect_punct("}");
    }

    /// `#id` pin after a block subject.
    fn id_pin(&mut self) {
        if self.kind() == TokenKind::IdPin {
            self.start(K::IdPin);
            self.bump();
            self.finish();
        }
    }
}

/// Fallback token for [`Parser::current`] and [`Parser::nth`] should the
/// token vector ever be empty; never pushed in practice.
static EOF: Token = Token {
    kind: TokenKind::Eof,
    text: String::new(),
    span: Span { start: 0, end: 0 },
    leading: Vec::new(),
    unescaped: None,
};

/// Describe a token for a diagnostic message: strings and numbers by
/// category, end of input and malformed input by name, everything else
/// quoted verbatim.
fn describe(token: &Token) -> String {
    match token.kind {
        TokenKind::Eof => "end of file".to_owned(),
        TokenKind::Str | TokenKind::RawStr => "a string".to_owned(),
        TokenKind::Int | TokenKind::Float => format!("the number `{}`", token.text),
        TokenKind::Error(_) => "malformed input".to_owned(),
        _ => format!("`{}`", token.text),
    }
}
