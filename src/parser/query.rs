// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `query` declarations and `select` bodies.

use super::Parser;
use crate::cst::SyntaxKind as K;
use crate::diagnostics::DiagMeta;

impl Parser {
    /// `query <name>[(params)] = select … | dal { … }`
    pub(super) fn query_decl(&mut self) {
        self.start(K::QueryDecl);
        self.bump();
        self.name("the query name");
        if self.at_punct("(") {
            self.param_list();
        }
        self.expect_punct("=");
        if self.at_word("select") {
            self.select_body();
        } else if self.at_word("dal") {
            self.start(K::DalLiteral);
            self.bump();
            self.object_lit();
            self.finish();
        } else {
            self.expected("`select …` or `dal { … }`");
        }
        self.finish();
    }

    /// `(<name>: <type>, …)`
    fn param_list(&mut self) {
        self.start(K::ParamList);
        self.bump();
        while !self.at_punct(")") && !self.at_eof() {
            let before = self.pos;
            self.start(K::Param);
            if self.name("a parameter name") && self.expect_punct(":") {
                self.type_ref(false);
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
        self.finish();
    }

    /// `select <projections> from <source> [where] [by] [having] [sort]
    /// [limit] [offset]`. Also used for `( select … )` subqueries.
    pub(crate) fn select_body(&mut self) {
        self.start(K::SelectBody);
        self.bump();
        self.projections();
        self.start(K::FromClause);
        self.expect_word("from");
        self.name("a source (an entity, jobs, event_log or fsm_schemas)");
        self.finish();
        if self.at_word("where") {
            self.start(K::WhereClause);
            self.bump();
            self.expr();
            self.finish();
        }
        if self.at_word("by") {
            self.start(K::ByClause);
            self.bump();
            self.ident_list("a field");
            self.finish();
        }
        if self.at_word("having") {
            self.start(K::HavingClause);
            self.bump();
            self.expr();
            self.finish();
        }
        if self.at_word("sort") {
            self.order_clause();
        }
        if self.at_word("limit") {
            self.start(K::LimitClause);
            self.bump();
            self.int("a row count");
            self.finish();
        }
        if self.at_word("offset") {
            self.start(K::OffsetClause);
            self.bump();
            self.int("a row count");
            self.finish();
        }
        self.finish();
    }

    /// `* | <proj> (, <proj>)*`
    fn projections(&mut self) {
        self.start(K::Projections);
        if self.eat_punct("*") {
            self.finish();
            return;
        }
        loop {
            let before = self.pos;
            self.projection();
            if self.pos == before || !self.eat_punct(",") {
                break;
            }
        }
        self.finish();
    }

    /// `<agg>( <field> | * )`, a field, or any other expression (a DAL
    /// `Computed` projection).
    fn projection(&mut self) {
        self.start(K::Projection);
        if self.at_any_word(super::expr::AGGS) && self.nth(1).is_punct("(") {
            self.bump();
            self.bump();
            if !self.eat_punct("*") {
                self.path("a field");
            }
            self.expect_punct(")");
        } else {
            self.expr();
        }
        self.finish();
    }

    /// `sort <field> [asc|desc] (, <field> [asc|desc])*`
    fn order_clause(&mut self) {
        self.start(K::OrderClause);
        self.bump();
        loop {
            self.start(K::OrderItem);
            let ok = self.name("a field");
            if ok && self.at_any_word(&["asc", "desc"]) {
                self.bump();
            }
            self.finish();
            if !ok || !self.eat_punct(",") {
                break;
            }
        }
        self.finish();
    }
}
