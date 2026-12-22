// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![doc = include_str!("../README.md")]
//!
//! # Modules
//!
//! The functions above are the stable entry points. The modules underneath
//! are public so editors and tools can reach the tree, the lexer and the
//! tables directly:
//!
//! - [`lexer`], [`cst`]: tokens and the lossless concrete syntax tree.
//! - [`bind`], [`emit`]: name resolution and lowering to [`CompiledDoc`].
//! - [`decompile`](mod@decompile), [`format`](mod@format), [`layout`]: from the compiled form back to
//!   text, and the canonical layout.
//! - [`edit`](mod@edit), [`outline`](mod@outline), [`spine_diff`]: structural editing and editor support.
//! - [`expr`]: the expression and query sub-languages and their lowering to
//!   `JSONLogic`.
//! - [`keywords`], [`site_keywords`], [`tables`], [`keys`]: the closed
//!   vocabularies.
//! - [`diagnostics`], [`lint`](mod@lint), [`humanize`]: error codes, linting, and
//!   sentence-case labels derived from identifiers.
//! - [`reference`](mod@reference), [`schema`], [`llm_notes`]: the grammar, the compiled
//!   document's JSON Schema, and authoring notes for code assistants.
//! - [`compiled`]: the compiled document's types.

#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod bind;
pub mod compiled;
pub mod cst;
pub mod decompile;
pub mod diagnostics;
pub mod edit;
pub mod emit;
pub mod expr;
#[cfg(test)]
pub(crate) mod fixtures;
pub mod format;
pub mod humanize;
pub mod keys;
pub mod keywords;
pub mod layout;
pub mod lexer;
pub mod lint;
pub mod llm_notes;
pub mod outline;
mod parser;
pub mod reference;
pub mod schema;
pub mod site_keywords;
pub mod spine_diff;
pub mod tables;
pub(crate) mod walk;

use serde::{Deserialize, Serialize};

/// Version of the language's format contract. Bumped together with the
/// compiled form it targets, so a source written for one version always
/// compiles to the document format that version names.
pub const LANGUAGE_VERSION: &str = "1.0";

/// A half-open byte range `[start, end)` in the source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Span {
    /// Byte offset of the first byte.
    pub start: usize,
    /// Byte offset one past the last byte.
    pub end: usize,
}

impl Span {
    /// Build a span from byte offsets.
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// Length in bytes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the span covers no bytes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// A diagnostic from the lexer (`syntax/*`), the parser (`syntax/*`) or the
/// compiler (`compile/*`). Codes are stable and kebab-case; the ruleset's
/// lint findings (see [`lint()`]) are a separate report and never appear
/// here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Stable code, e.g. `syntax/unterminated-string`.
    pub code: String,
    /// Where in the source the diagnostic anchors.
    pub span: Span,
    /// Human-readable message.
    pub message: String,
}

impl Diagnostic {
    /// Build a diagnostic from a catalog entry. `message` may be more
    /// specific than [`diagnostics::DiagMeta::summary`].
    #[must_use]
    pub fn new(
        meta: &'static diagnostics::DiagMeta,
        span: Span,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: meta.code.to_owned(),
            span,
            message: message.into(),
        }
    }
}

/// The compile report: the language version plus every error
/// that prevented emission. An empty `errors` never reaches a caller; a
/// successful compile returns the document instead.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Report {
    /// [`LANGUAGE_VERSION`] at the time of the compile.
    pub language_version: String,
    /// Errors in source order.
    pub errors: Vec<Diagnostic>,
}

impl Report {
    /// A report stamped with the current [`LANGUAGE_VERSION`].
    fn with(errors: Vec<Diagnostic>) -> Self {
        Self {
            language_version: LANGUAGE_VERSION.to_owned(),
            errors,
        }
    }
}

/// The result of [`parse`]: a lossless tree that prints back to the exact
/// input, plus the syntax diagnostics collected on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// The lossless concrete syntax tree.
    pub cst: cst::SyntaxNode,
    /// Syntax diagnostics; the tree is complete even when this is non-empty.
    pub errors: Vec<Diagnostic>,
}

pub use compiled::{package_interface, CompiledDoc, Dependency, PackageBinding, PackageInterface};

pub use edit::{transition_effects, EditError, EditOp, EffectLine};

pub use outline::{Outline, OutlineItem, OutlineKind};

pub use lint::lint;

/// Parse source text into a lossless tree. Never fails: malformed input
/// yields `Error` nodes plus `syntax/*` diagnostics, and [`print()`] of the
/// result is byte-identical to `src`, whatever `src` is.
#[must_use]
pub fn parse(src: &str) -> Parsed {
    let (cst, errors) = parser::parse(src);
    Parsed { cst, errors }
}

/// Parse a single expression on its own (the grammar of a `when`, `where`
/// or `stat` value). The tree's first child node is the expression; a
/// `syntax/unexpected-token` diagnostic marks anything after it.
#[must_use]
pub fn parse_expr(src: &str) -> Parsed {
    let (cst, errors) = parser::parse_expr(src);
    Parsed { cst, errors }
}

/// The source of a `JSONLogic` value in the language's expression syntax,
/// when the value is in a sugar's image (what the decompiler prints for
/// it); `None` for a shape the language has no form for. The Studio's
/// design frame inline editor shows this for an expression-valued property.
#[must_use]
pub fn print_expr(value: &serde_json::Value) -> Option<String> {
    expr::jsonlogic::lift(value).map(|e| decompile::print::expr(&e))
}

/// Parse a single `select …` body on its own. The tree's first child node
/// is the `SelectBody`; anything after it is a `syntax/unexpected-token`.
#[must_use]
pub fn parse_select(src: &str) -> Parsed {
    let (cst, errors) = parser::parse_select(src);
    Parsed { cst, errors }
}

/// Compile a parsed tree to the compiled form, or report why not.
///
/// A tree with syntax errors is reported as is; otherwise the binder
/// resolves names ([`bind::bind`]) and the emitter writes the document
/// ([`emit::emit`]). Every error carries a `compile/*` code and the span
/// of the construct.
///
/// # Errors
///
/// A [`Report`] with every syntax, binding or emission error.
pub fn compile(parsed: &Parsed) -> Result<CompiledDoc, Report> {
    compile_with(parsed, &[])
}

/// Compile against published package interfaces.
///
/// `interfaces` is what bind checks when the file names an entity or event
/// it does not declare. An empty list means a `use package` file may not
/// name anything the (absent) interface does not export.
///
/// # Errors
///
/// A [`Report`] with every syntax, binding or emission error, including
/// `package/unknown-interface`.
pub fn compile_with(parsed: &Parsed, interfaces: &[PackageBinding]) -> Result<CompiledDoc, Report> {
    if !parsed.errors.is_empty() {
        return Err(Report::with(parsed.errors.clone()));
    }
    let bound = bind::bind_with(&parsed.cst, interfaces)?;
    emit::emit(&bound)
}

/// Build the canonical tree of a compiled document: what the
/// parser builds for the canonical source of `doc`.
#[must_use]
pub fn decompile(doc: &CompiledDoc) -> cst::SyntaxNode {
    decompile::decompile(doc)
}

/// Print a tree exactly: every token and every piece of trivia in order.
#[must_use]
pub fn print(cst: &cst::SyntaxNode) -> String {
    cst.print()
}

/// Re-print a tree in the canonical layout (what `fy fmt` writes).
/// Idempotent, comment-preserving, never run implicitly.
#[must_use]
pub fn fmt(cst: &cst::SyntaxNode) -> String {
    format::fmt(cst)
}

/// The outline of a parsed source: every declaration and
/// canvas-selectable item with the spans of its head and its whole text,
/// from the lossless tree alone.
#[must_use]
pub fn outline(parsed: &Parsed) -> Outline {
    outline::outline(parsed)
}

/// Apply one edit to a tree, changing no byte outside the edit's spans
/// (so formatting and comments elsewhere survive). [`edit::plan`] shows the
/// spans first.
///
/// # Errors
///
/// An [`EditError`] when the op's target is missing, the op would leave
/// the document inconsistent, or the given line does not parse.
pub fn edit(cst: &cst::SyntaxNode, op: &EditOp) -> Result<cst::SyntaxNode, EditError> {
    edit::edit(cst, op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_then_print_is_identity_on_any_text() {
        for src in ["", "app crm \"CRM\" {}\n", "  // comment\r\n\tentity X {}"] {
            assert_eq!(print(&parse(src).cst), src);
        }
    }

    #[test]
    fn parse_reports_lexer_errors_with_spans() {
        let parsed = parse("app x \"oops\n");
        let first = parsed.errors.first();
        assert!(first.is_some_and(|d| d.code == "syntax/unterminated-string"));
        assert_eq!(first.map(|d| d.span), Some(Span::new(6, 11)));
        assert_eq!(print(&parsed.cst), "app x \"oops\n");
    }

    #[test]
    fn compile_reports_syntax_errors_first() {
        let report = compile(&parse("app x \"x\" { if }")).err();
        let report = report.map(|r| r.errors);
        assert!(report.is_some_and(|e| e.iter().any(|d| d.code.starts_with("syntax/"))));
    }
}
