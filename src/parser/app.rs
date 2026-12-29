// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! `app <name> "<title>" { … }`: the app header, its fields and its
//! `catalog` clause.

use super::Parser;
use crate::cst::SyntaxKind as K;
use crate::lexer::TokenKind;

/// The keys of a `catalog { … }` clause, which end an optional price.
const CATALOG_FIELDS: &[&str] = &[
    "kind",
    "visibility",
    "pricing",
    "version",
    "owned",
    "requires",
    "launch",
    "cap",
];

impl Parser {
    /// `app <name> "<title>" { <appfield>* }` — the app header declaration,
    /// producing an `AppDecl` node whose body items are `AppField`s and at most
    /// one `CatalogClause`.
    pub(super) fn app_decl(&mut self) {
        self.start(K::AppDecl);
        self.bump();
        self.name("the app name");
        self.string("the app title");
        self.body(Self::app_field);
        self.finish();
    }

    /// One item of an `app` body, dispatched on its key. Returns `false` for an
    /// unknown key so [`Parser::body`] wraps it as an error.
    fn app_field(&mut self) -> bool {
        let word = self.current().text.clone();
        match word.as_str() {
            "tagline" | "category" => self.field_with(|p| {
                p.string("a string");
            }),
            "icon" | "recipe" => self.field_with(|p| {
                p.name("a name");
            }),
            "authors" | "industries" | "bindings" => self.field_with(Self::list_lit),
            "version" => self.field_with(|p| {
                p.int("a revision number");
            }),
            "classification" => self.field_with(|p| {
                if p.at_any_word(&["pure_declarative", "engine_backed"]) {
                    p.bump();
                } else {
                    p.expected("`pure_declarative` or `engine_backed`");
                }
            }),
            "engine" | "extra" => self.field_with(Self::object_lit),
            "tier" => self.field_with(Self::tier_value),
            "brand" => self.field_with(Self::brand_value),
            "spec" => self.field_with(|p| p.number("a version such as 2.0")),
            "catalog" => {
                self.start(K::CatalogClause);
                self.bump();
                self.body(Self::catalog_field);
                self.finish();
                true
            }
            _ => false,
        }
    }

    /// Wrap the key token and the value `value` parses in one `AppField` node.
    /// Always returns `true` (the key was recognized).
    fn field_with(&mut self, value: impl FnOnce(&mut Self)) -> bool {
        self.start(K::AppField);
        self.bump();
        value(self);
        self.finish();
        true
    }

    /// `free | pro_trial <duration> | paid <price-ident>`
    fn tier_value(&mut self) {
        if self.eat_word("free") {
            return;
        }
        if self.eat_word("pro_trial") {
            if self.kind() == TokenKind::Duration || self.kind() == TokenKind::Int {
                self.bump();
            } else {
                self.expected("a trial length such as 90d");
            }
            return;
        }
        if self.eat_word("paid") {
            self.name("a Stripe price constant");
            return;
        }
        self.expected("`free`, `pro_trial <days>` or `paid <price>`");
    }

    /// `primary <color> [accent <color>] [mode light|dark|system]`
    fn brand_value(&mut self) {
        self.expect_word("primary");
        self.color();
        if self.eat_word("accent") {
            self.color();
        }
        if self.eat_word("mode") {
            if self.at_any_word(&["light", "dark", "system"]) {
                self.bump();
            } else {
                self.expected("`light`, `dark` or `system`");
            }
        }
    }

    /// A `#rrggbb` colour, or a string for any other colour value.
    fn color(&mut self) {
        if self.kind() == TokenKind::Color || self.kind() == TokenKind::Str {
            self.bump();
        } else {
            self.expected("a colour such as #4f46e5");
        }
    }

    /// Consume an integer or float literal, or report `what` as expected.
    fn number(&mut self, what: &str) {
        if matches!(self.kind(), TokenKind::Int | TokenKind::Float) {
            self.bump();
        } else {
            self.expected(what);
        }
    }

    /// One item of a `catalog { … }` clause (the Marketplace listing metadata),
    /// dispatched on its key. Returns `false` for an unknown key.
    fn catalog_field(&mut self) -> bool {
        let word = self.current().text.clone();
        let ok = match word.as_str() {
            "kind" => self.catalog_with(|p| {
                if p.at_any_word(&["app", "yoke", "connector", "app_extension", "playbook"]) {
                    p.bump();
                } else {
                    p.expected("`app`, `yoke`, `connector`, `app_extension` or `playbook`");
                }
            }),
            "visibility" => self.catalog_with(|p| {
                if p.at_any_word(&["public", "private"]) {
                    p.bump();
                } else {
                    p.expected("`public` or `private`");
                }
            }),
            "pricing" => self.catalog_with(|p| {
                if p.eat_word("free") {
                } else if p.eat_word("recurring") || p.eat_word("one_time") {
                    // The price constant is optional: a const listing's
                    // price ids resolve from the environment, not the doc.
                    // The next catalog field's key is not a price.
                    if p.at_ident() && !p.at_any_word(CATALOG_FIELDS) {
                        p.name("a price constant");
                    }
                } else {
                    p.expected("`free`, `recurring <price>` or `one_time <price>`");
                }
            }),
            "version" | "launch" => self.catalog_with(|p| {
                p.string("a string");
            }),
            "owned" => self.catalog_with(|p| p.bracket_ident_list("a schema name")),
            // `requires` is a reserved keyword; its value is a list of listing
            // slugs (`fastyoke.job-costing`), so each item is a dotted path.
            "requires" => self.catalog_with(|p| p.bracket_path_list("a listing id")),
            "cap" => self.catalog_with(Self::object_lit),
            _ => false,
        };
        ok
    }

    /// Wrap the key token and the value `value` parses in one `CatalogField`
    /// node. Always returns `true`.
    fn catalog_with(&mut self, value: impl FnOnce(&mut Self)) -> bool {
        self.start(K::CatalogField);
        self.bump();
        value(self);
        self.finish();
        true
    }
}
