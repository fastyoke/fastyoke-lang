// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Read-only navigation over the lossless tree, shared by the binder, the
//! emitter and the formatter.

use crate::cst::{Element, SyntaxKind as K, SyntaxNode};
use crate::expr::{raw_content, unescape};
use crate::lexer::{Token, TokenKind, TriviaKind};
use crate::Span;

/// A name with the span of the token it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    /// The name, backticks stripped.
    pub text: String,
    /// Where it was written.
    pub span: Span,
}

impl Named {
    /// The name a token spells (backticks stripped) and the token's span.
    fn of(token: &Token) -> Self {
        Self {
            text: token.name().to_owned(),
            span: token.span,
        }
    }
}

/// The first child node of `kind`.
pub(crate) fn child(node: &SyntaxNode, kind: K) -> Option<&SyntaxNode> {
    node.child_nodes().find(|n| n.kind() == kind)
}

/// Every child node of `kind`, in order.
pub(crate) fn children(node: &SyntaxNode, kind: K) -> impl Iterator<Item = &SyntaxNode> {
    node.child_nodes().filter(move |n| n.kind() == kind)
}

/// The node's direct tokens (not those of its child nodes), in order.
pub(crate) fn tokens(node: &SyntaxNode) -> impl Iterator<Item = &Token> {
    node.children().iter().filter_map(|c| match c {
        Element::Token(t) => Some(t),
        Element::Node(_) => None,
    })
}

/// Whether a direct token is the (unquoted) word `word`.
pub(crate) fn has_word(node: &SyntaxNode, word: &str) -> bool {
    tokens(node).any(|t| t.is_word(word))
}

/// The direct token that follows the word `word`.
pub(crate) fn token_after<'a>(node: &'a SyntaxNode, word: &str) -> Option<&'a Token> {
    let mut found = false;
    for token in tokens(node) {
        if found {
            return Some(token);
        }
        found = token.is_word(word);
    }
    None
}

/// The first direct word-like token, if any.
pub(crate) fn first_word(node: &SyntaxNode) -> Option<&Token> {
    tokens(node).find(|t| t.is_wordlike())
}

/// The name held by a `Name` node.
pub(crate) fn name_of(node: &SyntaxNode) -> Option<Named> {
    if node.kind() != K::Name {
        return None;
    }
    tokens(node).next().map(Named::of)
}

/// The first `Name` child that follows the direct token `word`.
pub(crate) fn name_after(node: &SyntaxNode, word: &str) -> Option<Named> {
    let mut found = false;
    for child in node.children() {
        match child {
            Element::Token(t) if t.is_word(word) => found = true,
            Element::Node(n) if found && n.kind() == K::Name => return name_of(n),
            _ => {}
        }
    }
    None
}

/// The names of the direct `Name` children, in order (an `IdentList`, the
/// heads of a declaration).
pub(crate) fn names(node: &SyntaxNode) -> Vec<Named> {
    children(node, K::Name).filter_map(name_of).collect()
}

/// The direct `Name` children that come before the first child node of
/// `kind` (the heads of a seed row: its entity and optional row name,
/// never the state named after its object literal).
pub(crate) fn names_before(node: &SyntaxNode, kind: K) -> Vec<Named> {
    let mut out = Vec::new();
    for child in node.child_nodes() {
        if child.kind() == kind {
            break;
        }
        if let Some(name) = name_of(child) {
            out.push(name);
        }
    }
    out
}

/// The `n`-th direct `Name` child.
pub(crate) fn nth_name(node: &SyntaxNode, n: usize) -> Option<Named> {
    children(node, K::Name).nth(n).and_then(name_of)
}

/// The names of the first `IdentList` child.
pub(crate) fn list_names(node: &SyntaxNode) -> Vec<Named> {
    child(node, K::IdentList).map(names).unwrap_or_default()
}

/// The names of a `Path` node, one per segment.
pub(crate) fn path_segments(node: &SyntaxNode) -> Vec<Named> {
    tokens(node)
        .filter(|t| t.is_wordlike())
        .map(Named::of)
        .collect()
}

/// The dotted text of the first `Path` child.
pub(crate) fn path_text(node: &SyntaxNode) -> Option<(String, Span)> {
    let path = child(node, K::Path)?;
    let segments = path_segments(path);
    let text = segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(".");
    Some((text, path.span()))
}

/// The value of a string token (`"…"` unescaped, `"""…"""` verbatim).
pub(crate) fn string_value(token: &Token) -> String {
    match token.kind {
        TokenKind::RawStr => raw_content(&token.text),
        _ => unescape(&token.text),
    }
}

/// The direct string tokens, in order, with their values.
pub(crate) fn strings(node: &SyntaxNode) -> Vec<(String, Span)> {
    tokens(node)
        .filter(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))
        .map(|t| (string_value(t), t.span))
        .collect()
}

/// The first direct string token's value.
pub(crate) fn first_string(node: &SyntaxNode) -> Option<(String, Span)> {
    strings(node).into_iter().next()
}

/// The first direct integer token.
pub(crate) fn first_int(node: &SyntaxNode) -> Option<&Token> {
    tokens(node).find(|t| t.kind == TokenKind::Int)
}

/// Whether `kind` is an expression production.
pub(crate) const fn is_expr_kind(kind: K) -> bool {
    matches!(
        kind,
        K::BinaryExpr
            | K::UnaryExpr
            | K::ParenExpr
            | K::CallExpr
            | K::AggExpr
            | K::InExpr
            | K::IsNullExpr
            | K::LabeledExpr
            | K::AllAreExpr
            | K::ExistsExpr
            | K::SubqueryExpr
            | K::FieldRef
            | K::Literal
            | K::ListLit
            | K::ObjectLit
    )
}

/// The first child node that is an expression.
pub(crate) fn expr_child(node: &SyntaxNode) -> Option<&SyntaxNode> {
    node.child_nodes().find(|n| is_expr_kind(n.kind()))
}

/// Every child node that is an expression, in order.
pub(crate) fn expr_children(node: &SyntaxNode) -> impl Iterator<Item = &SyntaxNode> {
    node.child_nodes().filter(|n| is_expr_kind(n.kind()))
}

/// The `///` doc comment attached to the node's first token, lines joined
/// with newlines and the `///` plus one following space stripped.
pub(crate) fn doc_comment(node: &SyntaxNode) -> Option<String> {
    let first = node.first_token()?;
    let lines: Vec<&str> = first
        .leading
        .iter()
        .filter(|t| t.kind == TriviaKind::DocComment)
        .map(|t| {
            let body = t.text.strip_prefix("///").unwrap_or(&t.text);
            body.strip_prefix(' ')
                .unwrap_or(body)
                .trim_end_matches('\r')
        })
        .collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}
