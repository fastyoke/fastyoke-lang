// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The decompiler: a canonical tree for a compiled document, used only
//! when no source exists. Declarations come out in the order `app,
//! entity*, view*, page*, nav, home, contribute*, bridge*, rule*, query*,
//! script*, use extension*, use package*, data*, seed`; sugar is printed whenever the
//! compiled value is in a sugar's image ([`crate::expr::jsonlogic::lift`],
//! [`crate::expr::dal::lift`], the block-sugar key check) and a literal
//! form otherwise; `#id` appears only when a compiled id differs from the
//! implicit one; doc comments come back from `_comment`.
//!
//! The decompiler writes source text and parses it, then runs the
//! canonical formatter over the tree, so the tree it returns is exactly
//! what the parser builds for canonical text, never a hand-built shape.

mod app;
mod entity;
pub(crate) mod logic;
mod page;
pub(crate) mod print;

pub(crate) use page::block_lines;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use serde_json::Value;

use crate::compiled::CompiledDoc;
use crate::cst::SyntaxNode;

/// Build the canonical tree of `doc`.
#[must_use]
pub fn decompile(doc: &CompiledDoc) -> SyntaxNode {
    let raw = to_source(doc);
    let parsed = crate::parse(&raw);
    let formatted = crate::format::fmt(&parsed.cst);
    crate::parse(&formatted).cst
}

/// The canonical source of `doc`, before formatting.
#[must_use]
pub fn to_source(doc: &CompiledDoc) -> String {
    let mut w = Writer::default();
    let bindings = Bindings::of(doc);
    app::app(&mut w, doc, &bindings.orphans);
    entity::entities(&mut w, doc, &bindings.attached);
    page::views(&mut w, doc);
    page::pages(&mut w, doc);
    page::nav_and_home(&mut w, doc);
    page::contributions(&mut w, doc);
    page::bridges(&mut w, doc);
    logic::rules(&mut w, doc);
    logic::queries(&mut w, doc);
    logic::scripts(&mut w, doc);
    logic::extensions(&mut w, doc);
    logic::packages(&mut w, doc);
    logic::data(&mut w, doc);
    logic::seed(&mut w, doc);
    w.out
}

/// Indented line writer.
#[derive(Default)]
pub(crate) struct Writer {
    /// The source written so far.
    out: String,
    /// The current nesting depth; each level indents two spaces.
    indent: usize,
}

impl Writer {
    /// Write `text` as one line at the current indentation.
    pub(crate) fn line(&mut self, text: impl AsRef<str>) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text.as_ref());
        self.out.push('\n');
    }

    /// Write `<head> {` and indent the lines that follow.
    pub(crate) fn open(&mut self, head: impl AsRef<str>) {
        self.line(format!("{} {{", head.as_ref()));
        self.indent += 1;
    }

    /// Dedent and write `}`.
    pub(crate) fn close(&mut self) {
        self.close_with("");
    }

    /// `}` followed by `suffix` on the same line (an element's trailing
    /// `when` gate after its body).
    pub(crate) fn close_with(&mut self, suffix: &str) {
        self.indent = self.indent.saturating_sub(1);
        self.line(format!("}}{suffix}"));
    }

    /// Write an empty line, with no indentation.
    pub(crate) fn blank(&mut self) {
        self.out.push('\n');
    }

    /// `/// …` lines for a doc comment.
    pub(crate) fn doc(&mut self, comment: Option<&String>) {
        if let Some(comment) = comment {
            for line in comment.lines() {
                if line.is_empty() {
                    self.line("///");
                } else {
                    self.line(format!("/// {line}"));
                }
            }
        }
    }
}

/// Where each primitive binding prints: on a transition (`do …`) when its
/// trigger is exactly `on_transition` for a board and event the document
/// declares, in the app clause otherwise.
pub(crate) struct Bindings<'a> {
    /// Bindings that print as `do …` lines on a transition, keyed by
    /// `(board, event)`, in document order.
    pub attached: BTreeMap<(String, String), Vec<&'a Value>>,
    /// Bindings that print in the app clause's `bindings [ … ]`.
    pub orphans: Vec<&'a Value>,
}

impl<'a> Bindings<'a> {
    /// Split `doc.primitive_bindings` into attached and orphan bindings.
    pub(crate) fn of(doc: &'a CompiledDoc) -> Self {
        let mut attached: BTreeMap<(String, String), Vec<&'a Value>> = BTreeMap::new();
        let mut orphans = Vec::new();
        for binding in &doc.primitive_bindings {
            match transition_trigger(binding) {
                Some((board, event))
                    if doc.boards.iter().any(|b| {
                        b.entity_name == board && b.transitions.iter().any(|t| t.event == event)
                    }) =>
                {
                    attached.entry((board, event)).or_default().push(binding);
                }
                _ => orphans.push(binding),
            }
        }
        Self { attached, orphans }
    }
}

/// `(board, event)` of a binding whose trigger is exactly an
/// `on_transition` with no predicate.
fn transition_trigger(binding: &Value) -> Option<(String, String)> {
    let trigger = binding.get("trigger")?.as_object()?;
    if trigger.len() != 3 || trigger.get("kind")?.as_str()? != "on_transition" {
        return None;
    }
    Some((
        trigger.get("board")?.as_str()?.to_owned(),
        trigger.get("event")?.as_str()?.to_owned(),
    ))
}
