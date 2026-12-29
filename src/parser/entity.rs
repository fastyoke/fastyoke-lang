// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! `entity`, fields and types, `workflow`, transitions, guards and effects.

use super::Parser;
use crate::cst::SyntaxKind as K;
use crate::diagnostics::DiagMeta;
use crate::lexer::TokenKind;
use crate::tables;

/// Type names that take no arguments; every other type (`money`, `enum`,
/// `sequence`, `ref`, `raw`, `computed`) has its own branch in
/// [`Parser::type_ref`].
const SIMPLE_TYPES: &[&str] = &[
    "text", "longtext", "number", "boolean", "date", "datetime", "file", "json",
];

impl Parser {
    /// `entity <Name> ["<label>" [plural "<labels>"]] [ledger] [place …] { … }`,
    /// or the body-less rollup form `entity <Name> rollup over …`.
    ///
    /// The body admits field declarations (`name: type …`), one or more
    /// `workflow` blocks and `invariant` clauses; anything else is wrapped as
    /// an error by [`Parser::body`].
    pub(super) fn entity_decl(&mut self) {
        self.start(K::EntityDecl);
        self.bump();
        self.name("the entity name");
        if self.at_word("rollup") {
            self.rollup_clause();
            self.finish();
            return;
        }
        if self.kind() == TokenKind::Str {
            self.bump();
            if self.eat_word("plural") {
                self.string("the plural label");
            }
        }
        self.eat_word("ledger");
        self.locality_clause();
        self.body(|p| {
            if p.at_word("workflow") {
                p.workflow_decl();
                true
            } else if p.at_ident() && p.nth(1).is_punct(":") {
                p.field_decl();
                true
            } else if p.at_word("invariant") {
                p.invariant_clause();
                true
            } else {
                false
            }
        });
        self.finish();
    }

    /// `place edge|replicated conflict lww|fsm|reject`
    fn locality_clause(&mut self) {
        if !self.at_word("place") {
            return;
        }
        self.start(K::LocalityClause);
        self.bump();
        if self.at_word("edge") || self.at_word("replicated") {
            self.bump();
        } else {
            self.expected("`edge` or `replicated`");
        }
        self.expect_word("conflict");
        if self.at_word("lww") || self.at_word("fsm") || self.at_word("reject") {
            self.bump();
        } else {
            self.expected("`lww`, `fsm`, or `reject`");
        }
        self.finish();
    }

    /// `rollup over <Entity> <agg> <field> [by <field>] [where <expr>]`
    fn rollup_clause(&mut self) {
        self.start(K::RollupClause);
        self.bump();
        self.expect_word("over");
        self.name("the source entity");
        if self.at_any_word(super::expr::AGGS) {
            self.bump();
        } else {
            self.expected("an aggregate (count, sum, avg, min, max)");
        }
        self.name("the aggregated field");
        if self.at_word("by") {
            self.start(K::ByClause);
            self.bump();
            self.ident_list("a field");
            self.finish();
        }
        if self.at_word("where") {
            self.start(K::WhereClause);
            self.bump();
            self.expr();
            self.finish();
        }
        self.finish();
    }

    /// `<name>: <type> <modifier>*`
    fn field_decl(&mut self) {
        self.start(K::FieldDecl);
        self.name("a field name");
        self.expect_punct(":");
        self.type_ref(true);
        while self.modifier() {}
        self.finish();
    }

    /// A field type. `computed` is admitted only at the top level of a
    /// field, never nested.
    pub(super) fn type_ref(&mut self, allow_computed: bool) {
        self.start(K::TypeRef);
        if self.at_any_word(SIMPLE_TYPES) {
            self.bump();
        } else if self.eat_word("money") {
            self.name("a currency code");
        } else if self.eat_word("enum") {
            self.enum_options();
        } else if self.eat_word("sequence") {
            // `sequence` on its own counts per entity; `scoped by <field>`
            // gives each distinct value of that field its own counter.
            if self.eat_word("scoped") {
                self.expect_word("by");
                self.name("the scoping field");
            }
        } else if self.eat_word("ref") {
            self.name("the referenced entity");
            if self.eat_word("on") {
                self.expect_word("delete");
                if self.at_any_word(&["restrict", "nullify", "cascade"]) {
                    self.bump();
                } else {
                    self.expected("`restrict`, `nullify` or `cascade`");
                }
            }
        } else if allow_computed && self.eat_word("raw") {
            self.object_lit();
        } else if allow_computed && self.eat_word("computed") {
            self.type_ref(false);
            self.expect_punct("=");
            if self.eat_word("rule") || self.eat_word("script") {
                self.name("a name");
            } else {
                self.expr();
            }
        } else {
            self.expected("a field type");
        }
        self.finish();
    }

    /// One field modifier (`required`, `pii`, `hidden`, `readonly`,
    /// `mask except <roles>`, `allow <roles>`, `label "…"`, `help "…"`,
    /// `validate <expr> "<message>"`) as a `Modifier` node. Returns `false`,
    /// consuming nothing, when the current token starts no modifier; the field
    /// loop uses that to stop.
    fn modifier(&mut self) -> bool {
        let word = self.current().text.clone();
        match word.as_str() {
            "required" | "pii" | "hidden" | "readonly" => {
                self.start(K::Modifier);
                self.bump();
                self.finish();
                true
            }
            "mask" => {
                self.start(K::Modifier);
                self.bump();
                self.expect_word("except");
                self.ident_list("a role");
                self.finish();
                true
            }
            "allow" => {
                self.start(K::Modifier);
                self.bump();
                self.ident_list("a role");
                self.finish();
                true
            }
            "label" | "help" => {
                self.start(K::Modifier);
                self.bump();
                self.string("a string");
                self.finish();
                true
            }
            "validate" => {
                self.start(K::Modifier);
                self.bump();
                self.expr();
                self.string("the validation message");
                self.finish();
                true
            }
            _ => false,
        }
    }

    /// `workflow { … }` — the entity's state machine, as a `WorkflowDecl`
    /// node. The body admits `initial`, `states`, `terminal`, `guarantee`,
    /// `idempotency`, `state` decorations, an `aliases` block, transitions
    /// (`event: from -> to …`) and `invariant` clauses, in any order.
    pub(super) fn workflow_decl(&mut self) {
        self.start(K::WorkflowDecl);
        self.bump();
        self.body(|p| {
            if p.at_word("initial") {
                p.start(K::InitialClause);
                p.bump();
                p.name("the initial state");
                p.finish();
                true
            } else if p.at_word("states") {
                p.start(K::StatesClause);
                p.bump();
                p.ident_list("a state");
                p.finish();
                true
            } else if p.at_word("terminal") {
                p.start(K::TerminalClause);
                p.bump();
                p.ident_list("a state");
                p.finish();
                true
            } else if p.at_word("guarantee") {
                p.guarantee_clause();
                true
            } else if p.at_word("idempotency") {
                p.idempotency_clause();
                true
            } else if p.at_word("enforce") && p.nth(1).text == "actors" {
                p.start(K::EnforceActorsClause);
                p.bump();
                p.bump();
                p.finish();
                true
            } else if p.at_word("state") && p.nth(1).kind == TokenKind::Ident {
                p.state_decl();
                true
            } else if p.at_word("aliases") {
                p.start(K::AliasesClause);
                p.bump();
                p.body(|p| {
                    if p.at_ident() {
                        p.start(K::AliasEntry);
                        p.name("a state");
                        p.string("the display label");
                        p.finish();
                        true
                    } else {
                        false
                    }
                });
                p.finish();
                true
            } else if p.at_ident() && p.nth(1).is_punct(":") {
                p.transition_decl();
                true
            } else if p.at_word("invariant") {
                p.invariant_clause();
                true
            } else {
                false
            }
        });
        self.finish();
    }

    /// `state <Name> [color <colour>] [sla <duration> [{ do … }]]`.
    /// Membership stays on the `states` list; this only decorates a name
    /// that list already carries.
    fn state_decl(&mut self) {
        self.start(K::StateDecl);
        self.bump();
        self.name("a state name");
        if self.at_word("color") {
            self.bump();
            if self.kind() == TokenKind::Color || self.kind() == TokenKind::Str {
                self.bump();
            } else {
                self.expected("a colour (`#rrggbb` or a string)");
            }
        }
        if self.at_word("sla") {
            self.start(K::SlaClause);
            self.bump();
            if self.kind() == TokenKind::Duration {
                self.bump();
            } else {
                self.expected("a duration (`30m`, `48h`, `2d`)");
            }
            if self.at_punct("{") {
                self.effect_block();
            }
            self.finish();
        }
        self.finish();
    }

    /// `guarantee <A> -> <B> (-> <C>)+` — the spine, at least one step.
    fn guarantee_clause(&mut self) {
        self.start(K::GuaranteeClause);
        self.bump();
        self.name("a state");
        if self.at_punct("->") {
            while self.at_punct("->") {
                self.bump();
                self.name("a state");
            }
        } else {
            self.expected("`->` and the next guarantee state");
        }
        self.finish();
    }

    /// `idempotency <atom> (, <atom>)*` on a workflow or one transition.
    fn idempotency_clause(&mut self) {
        self.start(K::IdempotencyClause);
        self.bump();
        self.ident_list("an idempotency atom");
        self.finish();
    }

    /// `invariant <expr>` on an entity or inside its workflow. The
    /// expression is the one the language already has.
    fn invariant_clause(&mut self) {
        self.start(K::InvariantClause);
        self.bump();
        self.expr();
        self.finish();
    }

    /// `<event>: <From>, … -> <To> [guard] [signature] [aside] [by] [idempotency] [{ effects }]`
    fn transition_decl(&mut self) {
        self.start(K::TransitionDecl);
        self.name("an event name");
        self.expect_punct(":");
        self.start(K::FromList);
        self.ident_list("a source state");
        self.finish();
        self.expect_punct("->");
        self.name("the target state");
        if self.eat_word("fail") {
            self.name("the failure state");
        }
        self.guard_clause();
        self.eat_word("signature");
        self.eat_word("aside");
        if self.at_word("by") {
            self.start(K::ActorClause);
            self.bump();
            self.ident_list("a role");
            self.finish();
        }
        if self.at_word("idempotency") {
            self.idempotency_clause();
        }
        if self.at_punct("{") {
            self.effect_block();
        }
        self.finish();
    }

    /// An optional transition guard: `requires <fields>`, `when <expr>`, or the
    /// escape hatch `guard jsonlogic { … }`. Consumes nothing when none of the
    /// three is present.
    fn guard_clause(&mut self) {
        if self.at_word("requires") {
            self.start(K::GuardClause);
            self.bump();
            self.ident_list("a field");
            self.finish();
        } else if self.at_word("when") {
            self.start(K::GuardClause);
            self.bump();
            self.expr();
            self.finish();
        } else if self.at_word("guard") {
            self.start(K::GuardClause);
            self.bump();
            self.expect_word("jsonlogic");
            self.object_lit();
            self.finish();
        }
    }

    /// `{ do …; … }` — the effects a transition runs, as an `EffectBlock` of
    /// effect statements.
    fn effect_block(&mut self) {
        self.start(K::EffectBlock);
        self.body(|p| {
            if p.at_word("do") {
                p.effect_stmt();
                true
            } else {
                false
            }
        });
        self.finish();
    }

    /// `do <verb> …`, one arm per row of [`tables::EFFECTS`].
    fn effect_stmt(&mut self) {
        self.start(K::EffectStmt);
        self.bump();
        let verb = self.current().text.clone();
        if self.at_word("raw") {
            self.bump();
            self.object_lit();
            self.finish();
            return;
        }
        if tables::effect(&verb).is_none() || !self.at_ident() {
            let known: Vec<&str> = tables::EFFECTS.iter().map(|r| r.verb).collect();
            let message = format!(
                "`do {verb}` has no row in the effect table; the verbs are {}",
                known.join(", ")
            );
            if self.at_ident() || self.kind() == TokenKind::Keyword {
                self.bump_error(DiagMeta::SYNTAX_CLOSED_GRAMMAR, message);
            } else {
                self.expected("an effect verb");
            }
            self.finish();
            return;
        }
        self.bump();
        match verb.as_str() {
            "append" => {
                self.name("an entity");
                self.object_lit();
            }
            "update" => self.update_effect(),
            "delete" => {
                self.name("an entity");
                if self.at_word("where") {
                    self.optional_where();
                } else {
                    self.expected("`where`");
                }
            }
            "transition" => {
                self.name("an entity");
                self.expect_punct(".");
                self.name("an event");
                self.optional_where();
            }
            "spawn" => {
                self.name("an entity");
                if self.eat_word("from") {
                    self.expect_word("this");
                }
            }
            "webhook" => {
                if self.kind() == TokenKind::Str {
                    self.bump();
                } else {
                    self.name("a webhook name");
                }
            }
            "run" => {
                self.expect_word("script");
                self.name("a script name");
            }
            "algorithm" | "recompute" => {
                self.name("a name");
            }
            "notify" => {
                self.expr();
                self.string("the message");
            }
            "schedule" => {
                self.string("a cron expression");
                if self.at_punct("{") {
                    self.object_lit();
                }
            }
            "infer" => self.infer_effect(),
            "classify" | "extract" | "summarize" => self.named_infer_effect(),
            _ => {}
        }
        self.finish();
    }

    /// `do infer "<prompt>" [from <field>, …] schema { <field>: <type>, … } timeout <duration> [into <field>, …]`
    fn infer_effect(&mut self) {
        self.string("a prompt");
        if self.at_word("from") {
            self.start(K::InferFrom);
            self.bump();
            self.ident_list("a field");
            self.finish();
        }
        self.expect_word("schema");
        self.expect_punct("{");
        while self.at_ident() && self.nth(1).is_punct(":") {
            self.field_decl();
            self.eat_punct(",");
        }
        self.expect_punct("}");
        self.expect_word("timeout");
        if self.kind() == TokenKind::Duration {
            self.bump();
        } else {
            self.expected("a duration");
        }
        if self.at_word("into") {
            self.start(K::InferInto);
            self.bump();
            self.ident_list("a field");
            self.finish();
        }
    }

    /// `do classify|extract|summarize <capability> [from …] [schema { … }] [into …] timeout <duration>`
    fn named_infer_effect(&mut self) {
        self.name("a capability");
        if self.at_word("from") {
            self.start(K::InferFrom);
            self.bump();
            self.ident_list("a field");
            self.finish();
        }
        if self.at_word("schema") {
            self.bump();
            self.expect_punct("{");
            while self.at_ident() && self.nth(1).is_punct(":") {
                self.field_decl();
                self.eat_punct(",");
            }
            self.expect_punct("}");
        }
        if self.at_word("into") {
            self.start(K::InferInto);
            self.bump();
            self.ident_list("a field");
            self.finish();
        }
        self.expect_word("timeout");
        if self.kind() == TokenKind::Duration {
            self.bump();
        } else {
            self.expected("a duration");
        }
    }

    /// Enum options, stopping before a following `name:` schema field.
    fn enum_options(&mut self) {
        self.start(K::IdentList);
        if self.name("an enum option") {
            while self.at_punct(",") {
                let next_field = self.nth(1).kind == TokenKind::Ident && self.nth(2).is_punct(":");
                if next_field {
                    break;
                }
                self.bump();
                if !self.name("an enum option") {
                    break;
                }
            }
        }
        self.finish();
    }

    /// `<Entity> set <f> = <expr>, … [where <expr>]`
    fn update_effect(&mut self) {
        self.name("an entity");
        self.expect_word("set");
        loop {
            self.start(K::Assignment);
            let ok = self.name("a field");
            if ok {
                self.expect_punct("=");
                self.expr();
            }
            self.finish();
            if !ok || !self.eat_punct(",") {
                break;
            }
        }
        self.optional_where();
    }

    /// An optional `where <expr>` clause; consumes nothing when absent.
    fn optional_where(&mut self) {
        if self.at_word("where") {
            self.start(K::WhereClause);
            self.bump();
            self.expr();
            self.finish();
        }
    }
}
