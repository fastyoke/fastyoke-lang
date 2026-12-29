// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Expression parsing. One expression grammar serves every position in a
//! Yoke document; the lowering stage later decides, per position, whether
//! the tree becomes `JSONLogic` or a DAL statement.
//!
//! Precedence, lowest first: `or`; `and`; `not`; comparison (equality,
//! ordering, `like`, `in`, `is null`); additive; multiplicative; unary
//! minus; primary. Comparisons do not chain. The words that end an
//! expression are reserved, so the parser never has to guess whether a
//! field name is a clause boundary.

use super::{Parser, FORBIDDEN, MAX_DEPTH};
use crate::cst::SyntaxKind as K;
use crate::diagnostics::DiagMeta;
use crate::lexer::TokenKind;

/// Scalar functions the grammar admits, by name.
pub(crate) const FUNCS: &[&str] = &["lower", "upper", "coalesce", "length", "substr"];
/// Aggregates the grammar admits, by name.
pub(crate) const AGGS: &[&str] = &["count", "sum", "avg", "min", "max"];

/// Comparison operators; `=` and `==` are both accepted for equality.
const COMPARISON: &[&str] = &["==", "=", "!=", "<", "<=", ">", ">="];

impl Parser {
    /// Parse one expression. Never fails to make progress on a token that
    /// cannot start an expression: it reports and leaves the token alone,
    /// so the caller's loop can wrap it.
    pub(crate) fn expr(&mut self) {
        if self.depth > MAX_DEPTH {
            self.bump_error(DiagMeta::SYNTAX_TOO_DEEP, "expression nests too deeply");
            return;
        }
        self.depth += 1;
        self.expr_or();
        self.depth -= 1;
    }

    /// `or` level: a left-associative chain of `and` operands.
    fn expr_or(&mut self) {
        let cp = self.checkpoint();
        self.expr_and();
        while self.at_word("or") {
            self.bump();
            self.expr_and();
            self.start_at(cp, K::BinaryExpr);
            self.finish();
        }
    }

    /// `and` level: a left-associative chain of `not` operands.
    fn expr_and(&mut self) {
        let cp = self.checkpoint();
        self.expr_not();
        while self.at_word("and") {
            self.bump();
            self.expr_not();
            self.start_at(cp, K::BinaryExpr);
            self.finish();
        }
    }

    /// `not` level: any number of prefix `not`s, each its own `UnaryExpr`.
    fn expr_not(&mut self) {
        if self.at_word("not") {
            self.start(K::UnaryExpr);
            self.bump();
            self.expr_not();
            self.finish();
        } else {
            self.expr_comparison();
        }
    }

    /// Comparison level: at most one comparison, `like`, `in [ … ]`,
    /// `in ( select … )` or `is [not] null` after an additive operand.
    /// Comparisons do not chain, so `a < b < c` leaves the second `<` for the
    /// caller to reject.
    fn expr_comparison(&mut self) {
        let cp = self.checkpoint();
        let all_are = self.at_word("all") && self.at_ident() && self.starts_all_are();
        self.expr_additive();
        if all_are && self.at_word("as") {
            // `all … are S as "label"`: the only non-comparison a label takes.
            self.label_suffix(cp);
        } else if COMPARISON.iter().any(|op| self.at_punct(op)) || self.at_word("like") {
            self.bump();
            self.expr_additive();
            self.start_at(cp, K::BinaryExpr);
            self.finish();
            self.label_suffix(cp);
        } else if self.at_word("in") {
            self.bump();
            if self.at_punct("[") {
                self.list_lit();
            } else if self.at_punct("(") {
                self.subquery();
            } else {
                self.expected("`[ … ]` or `( select … )` after `in`");
            }
            self.start_at(cp, K::InExpr);
            self.finish();
        } else if self.at_word("is") {
            self.bump();
            self.eat_word("not");
            self.expect_word("null");
            self.start_at(cp, K::IsNullExpr);
            self.finish();
        }
    }

    /// `… as "label"` after a comparison: a guard condition's label. `as`
    /// is contextual, recognized only here (a comparison never continues
    /// with a field name), so a field named `as` still parses elsewhere.
    /// Where a label may appear is the compiler's call, not the grammar's.
    fn label_suffix(&mut self, cp: usize) {
        if !self.at_word("as") {
            return;
        }
        self.bump();
        if matches!(self.kind(), TokenKind::Str | TokenKind::RawStr) {
            self.bump();
        } else {
            self.expected("a string label after `as`");
        }
        self.start_at(cp, K::LabeledExpr);
        self.finish();
    }

    /// Additive level: a left-associative chain of `+` / `-`.
    fn expr_additive(&mut self) {
        let cp = self.checkpoint();
        self.expr_multiplicative();
        while self.at_punct("+") || self.at_punct("-") {
            self.bump();
            self.expr_multiplicative();
            self.start_at(cp, K::BinaryExpr);
            self.finish();
        }
    }

    /// Multiplicative level: a left-associative chain of `*` / `/`.
    fn expr_multiplicative(&mut self) {
        let cp = self.checkpoint();
        self.expr_unary();
        while self.at_punct("*") || self.at_punct("/") {
            self.bump();
            self.expr_unary();
            self.start_at(cp, K::BinaryExpr);
            self.finish();
        }
    }

    /// Unary minus, nested as many times as written, over a primary.
    fn expr_unary(&mut self) {
        if self.at_punct("-") {
            self.start(K::UnaryExpr);
            self.bump();
            self.expr_unary();
            self.finish();
        } else {
            self.expr_primary();
        }
    }

    /// Primary: a literal, a field reference, a call or aggregate, a
    /// parenthesized expression or subquery, or a list or object literal. A
    /// forbidden imperative word here is reported as `syntax/closed-grammar`
    /// and consumed.
    fn expr_primary(&mut self) {
        match self.kind() {
            TokenKind::Str | TokenKind::RawStr | TokenKind::Int | TokenKind::Float => {
                self.literal();
            }
            TokenKind::Keyword if self.at_any_word(&["true", "false", "null"]) => self.literal(),
            TokenKind::Keyword if self.at_any_word(&["this", "me"]) => self.field_ref(),
            TokenKind::Ident if self.at_any_word(FORBIDDEN) => {
                let text = self.current().text.clone();
                self.bump_error(
                    DiagMeta::SYNTAX_CLOSED_GRAMMAR,
                    format!("`{text}` is not part of the Yoke language"),
                );
            }
            TokenKind::Ident => self.ident_primary(),
            TokenKind::Punct if self.at_punct("(") => self.paren_or_subquery(),
            TokenKind::Punct if self.at_punct("[") => self.list_lit(),
            TokenKind::Punct if self.at_punct("{") => self.object_lit(),
            _ => {
                if self.at_any_word(FORBIDDEN) {
                    let text = self.current().text.clone();
                    self.bump_error(
                        DiagMeta::SYNTAX_CLOSED_GRAMMAR,
                        format!("`{text}` is not part of the Yoke language"),
                    );
                } else {
                    self.expected("an expression");
                }
            }
        }
    }

    /// One literal token (string, number, boolean, `null`) in a `Literal` node.
    fn literal(&mut self) {
        self.start(K::Literal);
        self.bump();
        self.finish();
    }

    /// `this`/`me` with an optional `.a.b` path, or a plain path.
    fn field_ref(&mut self) {
        self.start(K::FieldRef);
        self.bump();
        while self.at_punct(".") && self.nth(1).is_wordlike() {
            self.bump();
            self.bump();
        }
        self.finish();
    }

    /// An identifier in primary position: an aggregate call, `exists ( … )`, a
    /// scalar function call, or a field reference, decided by one token of
    /// lookahead for `(`.
    fn ident_primary(&mut self) {
        let word = self.current().text.clone();
        let is_call = self.nth(1).is_punct("(");
        if is_call && AGGS.contains(&word.as_str()) {
            self.agg_expr();
        } else if is_call && word == "exists" {
            self.start(K::ExistsExpr);
            self.bump();
            self.subquery();
            self.finish();
        } else if is_call {
            self.call_expr(&word);
        } else if word == "all" && self.starts_all_are() {
            self.all_are_expr();
        } else {
            self.field_ref();
        }
    }

    /// `all` begins `all E [where P] are S` only when a word follows that
    /// isn't an operator, so a field named `all` keeps working
    /// (`all == 1`, `all and x`).
    fn starts_all_are(&self) -> bool {
        let next = self.nth(1);
        next.is_wordlike()
            && !["and", "or", "not", "in", "is", "like", "as", "are"]
                .iter()
                .any(|w| next.is_word(w))
    }

    /// `all <path> [where <expr>] are <state>`: every record's lifecycle
    /// job is in that state. Only a guard condition; the compiler says so.
    fn all_are_expr(&mut self) {
        self.start(K::AllAreExpr);
        self.bump();
        self.path("an entity after `all`");
        if self.at_word("where") {
            self.start(K::WhereClause);
            self.bump();
            self.expr();
            self.finish();
        }
        if self.at_word("are") {
            self.bump();
            self.name("a state after `are`");
        } else {
            self.expected("`are` and a state after `all …`");
        }
        self.finish();
    }

    /// `<agg>( * | <path> [where <expr>] )`
    fn agg_expr(&mut self) {
        self.start(K::AggExpr);
        self.bump();
        self.expect_punct("(");
        if self.at_punct("*") {
            self.bump();
        } else {
            self.path("an entity or field");
        }
        if self.at_word("where") {
            self.start(K::WhereClause);
            self.bump();
            self.expr();
            self.finish();
        }
        self.expect_punct(")");
        self.finish();
    }

    /// `<func>( <expr>, … )`; a function outside the allowlist is the
    /// closed grammar's `syntax/closed-grammar`, still parsed so the tree
    /// stays lossless.
    fn call_expr(&mut self, name: &str) {
        if !FUNCS.contains(&name) {
            let span = self.span();
            self.diag(
                DiagMeta::SYNTAX_CLOSED_GRAMMAR,
                span,
                format!(
                    "`{name}(…)` is not a function of the Yoke language; only {} and the aggregates exist",
                    FUNCS.join(", ")
                ),
            );
        }
        self.start(K::CallExpr);
        self.bump();
        self.expect_punct("(");
        self.start(K::ArgList);
        while !self.at_punct(")") && !self.at_eof() {
            let before = self.pos;
            self.expr();
            if !self.eat_punct(",") && !self.at_punct(")") {
                self.expected("`,` or `)`");
            }
            if self.pos == before {
                self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected an argument");
            }
        }
        self.finish();
        self.expect_punct(")");
        self.finish();
    }

    /// `( select … )` or `( <expr> )`.
    fn paren_or_subquery(&mut self) {
        if self.nth(1).is_word("select") {
            self.subquery();
        } else {
            self.start(K::ParenExpr);
            self.bump();
            self.expr();
            self.expect_punct(")");
            self.finish();
        }
    }

    /// `( select … )`
    pub(crate) fn subquery(&mut self) {
        self.start(K::SubqueryExpr);
        if self.expect_punct("(") {
            if self.at_word("select") {
                self.select_body();
            } else {
                self.expected("`select`");
            }
            self.expect_punct(")");
        }
        self.finish();
    }
}
