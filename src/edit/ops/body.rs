// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `ReplaceBody`: the items of a body — a scope's, or a container
//! element's — replaced by element lines an assistant (or an operator,
//! in the same review) wrote, and the body's current text for the prompt
//! that asks for them. One splice between the braces; nothing outside
//! them changes.

use super::super::{EditError, Splice};
use super::{path_text, Planner};
use crate::cst::{SyntaxNode, SyntaxToken};
use crate::walk;
use crate::Span;

impl Planner<'_> {
    /// The body's items as source lines at column zero.
    pub(crate) fn body_text(&self, scope: &str, parent: &[usize]) -> Result<String, EditError> {
        let container = self.container_at(scope, parent)?;
        let mut out = String::new();
        for (i, child) in Self::elements_of(container).iter().enumerate() {
            if i > 0 {
                out.push_str(self.newline);
            }
            let indent = self.indent_of(child);
            out.push_str(&self.reindent(&self.element_text(child), &indent, ""));
        }
        Ok(out)
    }

    /// Plan [`EditOp::ReplaceBody`](super::super::EditOp::ReplaceBody):
    /// replace everything from the container's `{` to its `}` with `text`,
    /// dedented and re-indented one level inside the container.
    ///
    /// `text` is parsed as element items first; any diagnostic is
    /// [`EditError::Syntax`] with spans relative to `text`, so nothing is
    /// spliced. An empty `text` leaves an empty body. A container without a
    /// body is [`EditError::Unsupported`].
    pub(super) fn replace_body(
        &self,
        scope: &str,
        parent: &[usize],
        text: &str,
    ) -> Result<Vec<Splice>, EditError> {
        let container = self.container_at(scope, parent)?;
        let (_, diagnostics) = crate::parser::parse_elements(text);
        if !diagnostics.is_empty() {
            return Err(EditError::Syntax(diagnostics));
        }
        let (open, close) = Self::body_braces(container).ok_or_else(|| {
            EditError::Unsupported(format!(
                "element {} of `{scope}` (it has no body to replace)",
                path_text(parent)
            ))
        })?;
        let nl = self.newline;
        let indent = self.indent_of(container);
        let inner = self.child_indent(container);
        let body = dedent(text);
        let replacement = if body.is_empty() {
            format!("{{{nl}{indent}}}")
        } else {
            format!(
                "{{{nl}{inner}{}{nl}{indent}}}",
                self.reindent(&body, "", &inner)
            )
        };
        Ok(vec![Splice {
            span: Span::new(open.span.start, close.span.end),
            text: replacement,
        }])
    }

    /// The `{` and `}` of a body: the container's direct brace tokens
    /// (children's braces belong to the child nodes).
    fn body_braces(container: &SyntaxNode) -> Option<(&SyntaxToken, &SyntaxToken)> {
        let open = walk::tokens(container).find(|t| t.is_punct("{"))?;
        let close = walk::tokens(container).filter(|t| t.is_punct("}")).last()?;
        Some((open, close))
    }
}

/// `text` trimmed, with the indentation its non-blank lines share removed,
/// so a body pasted with its own indentation lands at the container's.
pub(super) fn dedent(text: &str) -> String {
    let trimmed = text.trim_matches(|c: char| c == '\n' || c == '\r');
    let common = trimmed
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    trimmed
        .lines()
        .map(|l| {
            let own = l.len() - l.trim_start().len();
            l.get(common.min(own)..).unwrap_or_default().trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}
