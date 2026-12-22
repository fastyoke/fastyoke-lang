// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `rule`, `script`, `use`, `seed` and `data` declarations.

use super::Parser;
use crate::cst::SyntaxKind as K;
use crate::diagnostics::DiagMeta;
use crate::lexer::TokenKind;

/// The words a `using db` grant may name.
const DB_GRANT_WORDS: &[&str] = &["read", "write", "fsm"];
/// The words a `using sdk` grant may name (a component's or SPA page's
/// access to the browser SDK; a superset of the `using db` words).
const SDK_GRANT_WORDS: &[&str] = &["read", "write", "fsm", "files", "forms"];
/// The words that start a field type in a prop (an entity name otherwise).
const PROP_TYPE_WORDS: &[&str] = &[
    "text", "longtext", "number", "boolean", "date", "datetime", "file", "json", "money", "enum",
    "ref",
];

impl Parser {
    /// `rule <name> (predicate <expr> | decision (…) { … } | json { … })` — a
    /// named, reusable piece of logic, as a `RuleDecl` node: a boolean
    /// predicate, a decision table, or a raw `JSONLogic` object.
    pub(super) fn rule_decl(&mut self) {
        self.start(K::RuleDecl);
        self.bump();
        self.name("the rule name");
        if self.eat_word("predicate") {
            self.expr();
        } else if self.at_word("decision") {
            self.decision_table();
        } else if self.eat_word("json") {
            self.object_lit();
        } else {
            self.expected("`predicate <expr>`, `decision (<params>) { … }` or `json { … }`");
        }
        self.finish();
    }

    /// `decision (<params>) { <expr> -> <value> … else <value> }`
    fn decision_table(&mut self) {
        self.start(K::DecisionTable);
        self.bump();
        if self.expect_punct("(") {
            self.ident_list("a parameter");
            self.expect_punct(")");
        }
        self.body(|p| {
            if p.at_word("else") {
                p.start(K::DecisionElse);
                p.bump();
                p.expr();
                p.finish();
                true
            } else if p.at_punct("}") {
                false
            } else {
                p.start(K::DecisionRow);
                let before = p.pos;
                p.expr();
                if p.pos == before {
                    p.finish();
                    return false;
                }
                p.expect_punct("->");
                p.expr();
                p.finish();
                true
            }
        });
        self.finish();
    }

    /// `script <name> <kind> [using db <grant>, …] (from "…" | js """…""")`
    pub(super) fn script_decl(&mut self) {
        self.start(K::ScriptDecl);
        self.bump();
        self.name("the script name");
        let is_component = self.at_word("component");
        if self.at_any_word(&["guard", "action", "compute", "process", "component"]) {
            self.bump();
        } else {
            self.expected("`guard`, `action`, `compute`, `process` or `component`");
        }
        if self.at_word("props") {
            self.props_list();
        }
        let mut granted = self.grant_list();
        if self.eat_word("from") {
            self.string("the script path");
        } else if self.at_word("js") {
            if is_component {
                let span = self.span();
                self.diag(
                    DiagMeta::SYNTAX_COMPONENT_INLINE,
                    span,
                    "a component is written in its own file: `from \"<path>.tsx\"`, never `js \"\"\"…\"\"\"`",
                );
            }
            self.bump();
            if self.kind() == TokenKind::RawStr {
                self.bump();
            } else {
                self.expected("a raw string (\"\"\"…\"\"\")");
            }
        } else {
            self.expected("`from \"<path>\"` or `js \"\"\"…\"\"\"`");
        }
        if !granted {
            granted = self.grant_list();
        }
        let _ = granted;
        self.finish();
    }

    /// `props ( <name>: <type> [required] [label "…"], … )` on a component;
    /// the type is a field type or an entity name.
    fn props_list(&mut self) {
        self.start(K::PropsList);
        self.bump();
        if self.expect_punct("(") {
            while !self.at_punct(")") && !self.at_eof() {
                let before = self.pos;
                self.start(K::PropDecl);
                if self.name("a prop name") && self.expect_punct(":") {
                    if self.at_word("enum") {
                        // The options end where the next prop begins
                        // (`enum a, b, next: text`), so the list stops
                        // before a name that a `:` follows.
                        self.start(K::TypeRef);
                        self.bump();
                        self.start(K::IdentList);
                        loop {
                            if self.at_ident() && self.nth(1).is_punct(":") {
                                break;
                            }
                            if !self.name("an enum option") {
                                break;
                            }
                            // Leave the comma to the props list when the
                            // next prop follows it.
                            if !self.at_punct(",")
                                || (self.nth(1).is_wordlike() && self.nth(2).is_punct(":"))
                            {
                                break;
                            }
                            self.bump();
                        }
                        self.finish();
                        self.finish();
                    } else if self.at_any_word(PROP_TYPE_WORDS) {
                        self.type_ref(false);
                    } else {
                        self.name("a type or an entity");
                    }
                    if self.at_word("required") {
                        self.bump();
                    }
                    if self.eat_word("label") {
                        self.string("the prop's label");
                    }
                }
                self.finish();
                if !self.eat_punct(",") && !self.at_punct(")") {
                    self.expected("`,` or `)`");
                }
                if self.pos == before {
                    self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected a prop");
                }
            }
            self.expect_punct(")");
        }
        self.finish();
    }

    /// `using db <grant>, …` or `using sdk <grant>, …`; may precede or
    /// follow the script source.
    pub(super) fn grant_list(&mut self) -> bool {
        if !self.at_word("using") {
            return false;
        }
        self.start(K::GrantList);
        self.bump();
        let words: &[&str] = if self.eat_word("sdk") {
            SDK_GRANT_WORDS
        } else {
            self.expect_word("db");
            DB_GRANT_WORDS
        };
        loop {
            if self.at_any_word(words) {
                self.bump();
            } else {
                self.expected(if words.len() == DB_GRANT_WORDS.len() {
                    "`read`, `write` or `fsm`"
                } else {
                    "`read`, `write`, `fsm`, `files` or `forms`"
                });
                break;
            }
            if !self.eat_punct(",") {
                break;
            }
        }
        self.finish();
        true
    }

    /// `use package <slug> <version>` — a dependency. The package body is
    /// not parsed here; print stays the one line.
    pub(super) fn package_decl(&mut self) {
        self.start(K::PackageDecl);
        self.bump();
        self.expect_word("package");
        self.path("a package id");
        match self.kind() {
            TokenKind::Int | TokenKind::Float | TokenKind::Str => {
                self.bump();
            }
            _ => self.expected("a version (`1`, `1.2`, or `\"1.2.3\"`)"),
        }
        self.finish();
    }

    /// `use extension <slug> [at page <slug> path "…"]`
    pub(super) fn use_decl(&mut self) {
        self.start(K::UseDecl);
        self.bump();
        self.expect_word("extension");
        self.path("an extension id");
        if self.eat_word("at") {
            self.expect_word("page");
            self.name("a page slug");
            self.expect_word("path");
            self.string("the page path");
        } else if self.eat_word("mount") {
            self.object_lit();
        }
        self.finish();
    }

    /// `seed demo|starter [requires <slug>] (from "…" | { rows })`
    pub(super) fn seed_decl(&mut self) {
        self.start(K::SeedDecl);
        self.bump();
        if self.at_any_word(&["demo", "starter"]) {
            self.bump();
        }
        if self.eat_word("requires") {
            self.path("a listing id");
        }
        if self.eat_word("from") {
            self.string("the seed file path");
        } else if self.at_punct("{") {
            self.body(|p| {
                if p.at_ident() {
                    p.seed_row();
                    true
                } else {
                    false
                }
            });
        } else {
            self.expected("`from \"<path>\"` or `{ … }`");
        }
        self.finish();
    }

    /// `<Entity> [<name>] { … } [state <State>]`
    fn seed_row(&mut self) {
        if self.at_word("job") && self.nth(1).is_punct("{") {
            self.start(K::SeedJob);
            self.bump();
            self.object_lit();
            self.finish();
            return;
        }
        self.start(K::SeedRow);
        self.name("an entity");
        if self.at_ident() {
            self.name("a row name");
        }
        self.object_lit();
        if self.eat_word("state") {
            self.name("a state");
        }
        self.finish();
    }

    /// `data <Entity> { upsert <field> | hide [ … ] | filter "…" "…" }`
    pub(super) fn data_decl(&mut self) {
        self.start(K::DataDecl);
        self.bump();
        self.name("an entity");
        self.body(|p| {
            let word = p.current().text.clone();
            match word.as_str() {
                "upsert" => {
                    p.start(K::DataField);
                    p.bump();
                    p.name("a field");
                    p.finish();
                    true
                }
                "hide" => {
                    p.start(K::DataField);
                    p.bump();
                    p.bracket_ident_list("a field");
                    p.finish();
                    true
                }
                "filter" => {
                    p.start(K::DataField);
                    p.bump();
                    p.string("the filter label");
                    p.string("the filter expression");
                    p.finish();
                    true
                }
                _ => false,
            }
        });
        self.finish();
    }
}
