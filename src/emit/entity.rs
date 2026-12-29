// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! `entity … { … }` → `entities[]`, and its `workflow { … }` → `boards[]`
//! with guards, actions and primitive bindings.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{object, Emitter};
use crate::bind::implicit_binding_id;
use crate::compiled::{
    guard, Board, Computed, Entity, Field, Locality, Rollup, Sequence, Sla, State, Transition,
    UiAliases, Validate,
};
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::expr::{dal, jsonlogic, Expr, Lit, Position};
use crate::lexer::TokenKind;
use crate::tables::{self, DAL_BUILTINS};
use crate::walk::{self, Named};

/// The field types a `computed` value may have.
const SIMPLE_TYPES: &[&str] = &[
    "text", "longtext", "number", "boolean", "date", "datetime", "file", "json",
];

/// The `place <edge|replicated> conflict <lww|fsm|reject>` clause of an
/// entity, or `None` when there is no clause or either half is missing.
fn locality_of(node: &SyntaxNode) -> Option<Locality> {
    let clause = walk::child(node, K::LocalityClause)?;
    let mut place = None;
    let mut conflict = None;
    for token in walk::tokens(clause) {
        if token.is_word("edge") || token.is_word("replicated") {
            place = Some(token.name().to_owned());
        } else if token.is_word("lww") || token.is_word("fsm") || token.is_word("reject") {
            conflict = Some(token.name().to_owned());
        }
    }
    Some(Locality {
        place: place?,
        conflict: conflict?,
    })
}

impl Emitter<'_> {
    /// `entity <Name> ["<singular>" plural "<plural>"] … { … }` → an
    /// `entities[]` item and, with a `workflow`, a board.
    ///
    /// A `rollup` entity becomes a rollup item with no fields. A
    /// workflow-only entity with nothing else to say (no fields, kind,
    /// comment, locality or invariants) emits only its board. The board's UI
    /// aliases default to the name and the name plus `s`.
    pub(super) fn entity_decl(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        let comment = walk::doc_comment(node);
        if let Some(rollup) = walk::child(node, K::RollupClause) {
            let rollup = self.rollup(rollup);
            self.entities.push(Entity {
                name: name.text,
                kind: Some("rollup".to_owned()),
                fields: Vec::new(),
                rollup,
                locality: None,
                invariants: Vec::new(),
                comment,
                message_key: None,
            });
            return;
        }
        let fields: Vec<Field> = walk::children(node, K::FieldDecl)
            .filter_map(|f| self.field_decl(f))
            .collect();
        self.check_sequence_scopes(node, &fields);
        let kind = walk::has_word(node, "ledger").then(|| "ledger".to_owned());
        let locality = locality_of(node);
        let invariants = self.invariants_of(node);
        let has_workflow = walk::child(node, K::WorkflowDecl).is_some();
        if let Some(workflow) = walk::child(node, K::WorkflowDecl) {
            let labels = walk::strings(node);
            let singular = labels
                .first()
                .map_or_else(|| name.text.clone(), |(s, _)| s.clone());
            let plural = labels
                .get(1)
                .map_or_else(|| format!("{}s", name.text), |(s, _)| s.clone());
            self.entity_fields.clone_from(&fields);
            self.workflow(&name.text, UiAliases { singular, plural }, workflow);
            self.entity_fields.clear();
        }
        // A workflow-only entity is its board; an `entities[]` item would
        // say nothing a `YokeDoc` 1.x document does not already say. An
        // entity with neither keeps its item, or the declaration would be
        // lost and the pages that name it would not compile back.
        if has_workflow
            && fields.is_empty()
            && kind.is_none()
            && comment.is_none()
            && locality.is_none()
            && invariants.is_empty()
        {
            return;
        }
        self.entities.push(Entity {
            name: name.text,
            kind,
            fields,
            rollup: None,
            locality,
            invariants,
            comment,
            message_key: None,
        });
    }

    /// A `sequence scoped by <field>` must name a sibling, and not itself.
    ///
    /// A scope that names nothing is not a narrower counter — it is one
    /// counter keyed on a value that is always absent, which looks like it
    /// works until two records collide. Cheap to catch here, and invisible
    /// afterwards.
    fn check_sequence_scopes(&mut self, node: &SyntaxNode, fields: &[Field]) {
        let declared: Vec<&str> = fields.iter().map(|f| f.key.as_str()).collect();
        for decl in walk::children(node, K::FieldDecl) {
            let Some(type_ref) = walk::child(decl, K::TypeRef) else {
                continue;
            };
            if !walk::has_word(type_ref, "sequence") {
                continue;
            }
            let Some(scope) = walk::nth_name(type_ref, 0) else {
                continue;
            };
            let own_key = walk::nth_name(decl, 0).map(|n| n.text);
            if own_key.as_deref() == Some(scope.text.as_str()) {
                self.error(
                    DiagMeta::COMPILE_SEQUENCE_SCOPE,
                    scope.span,
                    format!("a sequence cannot be scoped by itself (`{}`)", scope.text),
                );
            } else if !declared.contains(&scope.text.as_str()) {
                self.error(
                    DiagMeta::COMPILE_SEQUENCE_SCOPE,
                    scope.span,
                    format!(
                        "no field named `{}` on this entity to scope the sequence by",
                        scope.text
                    ),
                );
            }
        }
    }

    /// `rollup over <Entity> <agg> <field> [by …] [where …]`
    fn rollup(&mut self, node: &SyntaxNode) -> Option<Rollup> {
        let names = walk::names(node);
        let over = names.first()?.text.clone();
        let field = names.get(1)?.text.clone();
        let agg = walk::tokens(node)
            .find(|t| crate::expr::AggFunc::from_name(t.name()).is_some())
            .map(|t| t.name().to_owned())
            .unwrap_or_default();
        let by = walk::child(node, K::ByClause)
            .map(|c| walk::list_names(c).into_iter().map(|n| n.text).collect())
            .unwrap_or_default();
        let filter = match walk::child(node, K::WhereClause).and_then(walk::expr_child) {
            Some(predicate) => Some(self.dal(predicate, &dal::Scope::new())?),
            None => None,
        };
        Some(Rollup {
            over,
            agg,
            field,
            by,
            filter,
        })
    }

    // ── fields ───────────────────────────────────────────────────────

    /// One `<key>: <type> <modifier>*` field. A `raw { … }` type is taken
    /// verbatim. `required` and `validate` on a `sequence` are reported and
    /// dropped. `None` when the declaration is incomplete or a raw field is
    /// not a field object.
    fn field_decl(&mut self, node: &SyntaxNode) -> Option<Field> {
        let key = walk::nth_name(node, 0)?.text;
        let type_ref = walk::child(node, K::TypeRef)?;
        let mut field = Field {
            key,
            ..Field::default()
        };
        if walk::has_word(type_ref, "raw") {
            return self.raw_field(type_ref, field.key);
        }
        self.type_ref(type_ref, &mut field);
        for modifier in walk::children(node, K::Modifier) {
            // A sequence is issued by the platform, so the two modifiers that
            // police a value someone typed have nothing to police. Silently
            // keeping them would read like a constraint that is enforced.
            if field.field_type == "sequence" {
                if let Some(word) = walk::first_word(modifier) {
                    if matches!(word.name(), "required" | "validate") {
                        self.error(
                            DiagMeta::COMPILE_SEQUENCE_MODIFIER,
                            modifier.span(),
                            format!(
                                "`{}` does not apply to a sequence: the platform issues the number, so there is nothing for it to check",
                                word.name()
                            ),
                        );
                        continue;
                    }
                }
            }
            self.modifier(modifier, &mut field);
        }
        Some(field)
    }

    /// `<name>: raw { … }`: the field object verbatim, keyed by the name.
    fn raw_field(&mut self, type_ref: &SyntaxNode, key: String) -> Option<Field> {
        let mut map = self.json_object(type_ref)?;
        map.insert("key".to_owned(), Value::String(key));
        match serde_json::from_value::<Field>(Value::Object(map)) {
            Ok(field) => Some(field),
            Err(error) => {
                self.error(
                    DiagMeta::COMPILE_RAW_SHAPE,
                    type_ref.span(),
                    format!("a raw field is a field object: {error}"),
                );
                None
            }
        }
    }

    /// Set `field`'s type and its type-specific keys (`currency`, `options`,
    /// `sequence`, `entity` and `on_delete`, `computed`) from a type
    /// reference. `ref` becomes `relationship`; any other word is taken as a
    /// simple type name.
    fn type_ref(&mut self, node: &SyntaxNode, field: &mut Field) {
        let Some(head) = walk::first_word(node) else {
            return;
        };
        match head.name() {
            "money" => {
                field.field_type = String::from("money");
                field.currency = walk::nth_name(node, 0).map(|n| n.text);
            }
            "enum" => {
                field.field_type = String::from("enum");
                field.options = walk::list_names(node).into_iter().map(|n| n.text).collect();
            }
            "sequence" => {
                field.field_type = String::from("sequence");
                // No `scoped by` means one counter for the whole entity, and
                // the key is left off the compiled field entirely rather than
                // written as null: a document says what it has.
                field.sequence = walk::nth_name(node, 0).map(|n| Sequence { scope: n.text });
            }
            "ref" => {
                field.field_type = String::from("relationship");
                field.entity = walk::nth_name(node, 0).map(|n| n.text);
                field.on_delete = walk::token_after(node, "delete").map(|t| t.name().to_owned());
            }
            "computed" => {
                field.field_type = String::from("computed");
                field.computed = self.computed(node);
            }
            simple => field.field_type = String::from(simple),
        }
    }

    /// `computed <type> = <expr> | rule <name> | script <name>`; the type
    /// is one of the simple words (a computed value has no currency,
    /// options or target entity).
    fn computed(&mut self, node: &SyntaxNode) -> Option<Computed> {
        let inner = walk::child(node, K::TypeRef)?;
        let value_type = walk::first_word(inner).map(|t| t.name().to_owned())?;
        if !SIMPLE_TYPES.contains(&value_type.as_str()) {
            self.error(
                DiagMeta::COMPILE_COMPUTED_TYPE,
                inner.span(),
                format!(
                    "a computed value is one of {}; `{value_type}` carries more than a value",
                    SIMPLE_TYPES.join(", ")
                ),
            );
            return None;
        }
        let mut computed = Computed {
            value_type,
            expr: None,
            rule: None,
            script: None,
        };
        if walk::has_word(node, "rule") {
            let name = walk::nth_name(node, 0)?;
            if !self.symbols.rules.contains(&name.text) {
                self.error(
                    DiagMeta::COMPILE_UNKNOWN_RULE,
                    name.span,
                    format!("no rule named `{}`", name.text),
                );
            }
            computed.rule = Some(name.text);
        } else if walk::has_word(node, "script") {
            let name = walk::nth_name(node, 0)?;
            self.check_script(&name);
            computed.script = Some(name.text);
        } else {
            let expr = walk::expr_child(node)?;
            computed.expr = Some(self.jsonlogic(expr, Position::Validation)?);
        }
        Some(computed)
    }

    /// Report `name` when no `script` declaration has it.
    pub(super) fn check_script(&mut self, name: &Named) {
        if !self.symbols.scripts.contains(&name.text) {
            self.error(
                DiagMeta::COMPILE_UNKNOWN_SCRIPT,
                name.span,
                format!("no script named `{}`", name.text),
            );
        }
    }

    /// Apply one field modifier (`required`, `pii`, `hidden`, `readonly`,
    /// `mask except …`, `allow …`, `label`, `help`,
    /// `validate <expr> "<message>"`) to `field`; unknown words are ignored.
    /// A `validate` whose expression cannot be lowered is left off, and the
    /// lowering error is reported.
    fn modifier(&mut self, node: &SyntaxNode, field: &mut Field) {
        let Some(head) = walk::first_word(node) else {
            return;
        };
        match head.name() {
            "required" => field.required = true,
            "pii" => field.is_pii = true,
            "hidden" => field.hidden = true,
            "readonly" => field.readonly = true,
            "mask" => {
                field.mask_except = walk::list_names(node)
                    .into_iter()
                    .map(|name| name.text)
                    .collect();
            }
            "allow" => {
                field.allow_roles = walk::list_names(node)
                    .into_iter()
                    .map(|name| name.text)
                    .collect();
            }
            "label" => field.label = walk::first_string(node).map(|(s, _)| s),
            "help" => field.help = walk::first_string(node).map(|(s, _)| s),
            "validate" => {
                let logic =
                    walk::expr_child(node).and_then(|e| self.jsonlogic(e, Position::Validation));
                let message = walk::first_string(node).map(|(s, _)| s).unwrap_or_default();
                if let Some(logic) = logic {
                    field.validate = Some(Validate { logic, message });
                }
            }
            _ => {}
        }
    }

    // ── workflow ─────────────────────────────────────────────────────

    /// `workflow { … }` → one [`Board`] for `entity`: `initial`, `states`,
    /// `terminal`, `guarantee`, `idempotency`, invariants, `state`
    /// decorations, `aliases`, and one transition row per source state.
    ///
    /// An alias naming a state outside `states` is reported (and still
    /// recorded). Without `initial`, no state is marked initial.
    fn workflow(&mut self, entity: &str, ui_aliases: UiAliases, node: &SyntaxNode) {
        let initial = walk::child(node, K::InitialClause)
            .and_then(|c| walk::nth_name(c, 0))
            .map(|n| n.text)
            .unwrap_or_default();
        let mut states: Vec<State> = walk::children(node, K::StatesClause)
            .flat_map(walk::list_names)
            .map(|n| State {
                is_initial: n.text == initial,
                name: n.text,
                color: None,
                sla: None,
            })
            .collect();
        let terminal_states = walk::children(node, K::TerminalClause)
            .flat_map(walk::list_names)
            .map(|n| n.text)
            .collect();
        let guarantee = walk::child(node, K::GuaranteeClause)
            .map(|c| walk::names(c).into_iter().map(|n| n.text).collect())
            .unwrap_or_default();
        let idempotency = walk::child(node, K::IdempotencyClause)
            .map(|c| crate::compiled::Idempotency {
                parts: walk::list_names(c).into_iter().map(|n| n.text).collect(),
            })
            .unwrap_or_default();
        let invariants = self.invariants_of(node);
        let enforce_actors = walk::child(node, K::EnforceActorsClause).is_some();
        self.state_decorations(entity, node, &mut states);
        let mut transitions = Vec::new();
        for decl in walk::children(node, K::TransitionDecl) {
            self.transition(entity, decl, &mut transitions);
        }
        let mut state_labels = BTreeMap::new();
        if let Some(clause) = walk::child(node, K::AliasesClause) {
            for entry in walk::children(clause, K::AliasEntry) {
                let Some(name) = walk::nth_name(entry, 0) else {
                    continue;
                };
                let Some((label, _)) = walk::first_string(entry) else {
                    continue;
                };
                if !states.iter().any(|s| s.name == name.text) {
                    self.error(
                        DiagMeta::WORKFLOW_UNKNOWN_ALIAS,
                        name.span,
                        format!("`{}` is not a state of this workflow", name.text),
                    );
                }
                state_labels.insert(name.text, label);
            }
        }
        self.boards.push(Board {
            entity_name: entity.to_owned(),
            ui_aliases,
            states,
            transitions,
            terminal_states,
            state_labels,
            guarantee,
            idempotency,
            invariants,
            enforce_actors,
        });
    }

    /// Each `invariant <expr>`, lowered with the record-local expression
    /// the language already has. An expression outside that set is an error
    /// and is left out of the list.
    fn invariants_of(&mut self, node: &SyntaxNode) -> Vec<Value> {
        let mut out = Vec::new();
        for clause in walk::children(node, K::InvariantClause) {
            let Some(expr) = walk::expr_child(clause) else {
                continue;
            };
            if let Some(value) = self.jsonlogic(expr, Position::Validation) {
                out.push(value);
            }
        }
        out
    }

    /// `state <Name> [color …] [sla <duration> { do … }]` onto the states
    /// the `states` list already declared.
    fn state_decorations(&mut self, entity: &str, node: &SyntaxNode, states: &mut [State]) {
        for decl in walk::children(node, K::StateDecl) {
            let Some(name) = walk::nth_name(decl, 0) else {
                continue;
            };
            let Some(state) = states.iter_mut().find(|s| s.name == name.text) else {
                self.error(
                    DiagMeta::COMPILE_UNKNOWN_STATE,
                    name.span,
                    format!("state `{}` is not in the `states` list", name.text),
                );
                continue;
            };
            if let Some(token) = walk::token_after(decl, "color") {
                state.color = Some(match token.kind {
                    TokenKind::Str => walk::string_value(token),
                    _ => token.text.clone(),
                });
            }
            let Some(sla) = walk::child(decl, K::SlaClause) else {
                continue;
            };
            let Some(token) = walk::tokens(sla).find(|t| t.kind == TokenKind::Duration) else {
                continue;
            };
            let Some(threshold_secs) = duration_secs(&token.text) else {
                self.error(
                    DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                    token.span,
                    "an SLA threshold is a duration like `30m`, `48h` or `2d`",
                );
                continue;
            };
            if threshold_secs == 0 {
                self.error(
                    DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                    token.span,
                    "an SLA threshold must be longer than zero",
                );
                continue;
            }
            let actions = match walk::child(sla, K::EffectBlock) {
                Some(block) => self.sla_actions(entity, block),
                None => Vec::new(),
            };
            state.sla = Some(Sla {
                threshold_secs,
                actions,
            });
        }
    }

    /// Engine actions only. A breach is swept, so a binding-shaped verb
    /// (`do notify`, `do schedule`) is refused rather than hung on an event
    /// the board never declared.
    fn sla_actions(&mut self, entity: &str, block: &SyntaxNode) -> Vec<Value> {
        let mut actions = Vec::new();
        for stmt in walk::children(block, K::EffectStmt) {
            match self.effect(entity, "", stmt, 0) {
                Some(Effect::Action(action)) => actions.push(action),
                Some(Effect::Binding(_)) => self.error(
                    DiagMeta::COMPILE_SLA_EFFECT_SHAPE,
                    stmt.span(),
                    "an `sla` block runs engine actions; `do notify` and \
                     `do schedule` need a transition to fire on",
                ),
                None => {}
            }
        }
        actions
    }

    /// One `<event>: <From>, … -> <To> [guard] [signature] [{ do … }]`, one
    /// compiled row per source state.
    fn transition(&mut self, entity: &str, node: &SyntaxNode, out: &mut Vec<Transition>) {
        let heads = walk::names(node);
        let (Some(event), Some(to)) = (heads.first(), heads.get(1)) else {
            return;
        };
        let guard = walk::child(node, K::GuardClause).and_then(|g| self.guard(g));
        let actions = match walk::child(node, K::EffectBlock) {
            Some(block) => self.effects(entity, &event.text, block),
            None => Vec::new(),
        };
        let requires_signature = walk::has_word(node, "signature");
        let aside = walk::has_word(node, "aside");
        let idempotency =
            walk::child(node, K::IdempotencyClause).map(|c| crate::compiled::Idempotency {
                parts: walk::list_names(c).into_iter().map(|n| n.text).collect(),
            });
        let fail_state = walk::name_after(node, "fail").map(|n| n.text);
        let actors: Vec<String> = walk::child(node, K::ActorClause)
            .map(|c| walk::list_names(c).into_iter().map(|n| n.text).collect())
            .unwrap_or_default();
        let froms = walk::child(node, K::FromList)
            .map(walk::list_names)
            .unwrap_or_default();
        for from in froms {
            out.push(Transition {
                event: event.text.clone(),
                from: from.text,
                to: to.text.clone(),
                guard: guard.clone(),
                actions: actions.clone(),
                requires_signature,
                aside,
                idempotency: idempotency.clone(),
                fail_state: fail_state.clone(),
                actors: actors.clone(),
            });
        }
    }

    /// `requires a, b` | `when <expr>` | `guard jsonlogic { … }`, tagged
    /// the way the platform stores a guard.
    fn guard(&mut self, node: &SyntaxNode) -> Option<Value> {
        let logic = if walk::has_word(node, "requires") {
            let fields: Vec<String> = walk::list_names(node).into_iter().map(|n| n.text).collect();
            jsonlogic::lower_requires(&fields)
        } else if walk::has_word(node, "when") {
            let expr = walk::expr_child(node)?;
            self.jsonlogic(expr, Position::Guard)?
        } else {
            Value::Object(self.json_object(node)?)
        };
        if let Ok(tagged) = guard::tag(logic) {
            Some(tagged)
        } else {
            self.error(
                DiagMeta::COMPILE_GUARD_SHAPE,
                node.span(),
                "a guard is an operator application, not a bare value",
            );
            None
        }
    }

    // ── effects ──────────────────────────────────────────────────────

    /// The `do` lines of a transition: engine actions in order, primitive
    /// bindings appended to the document.
    ///
    /// A binding fires on its event, whichever edge of that event ran, so
    /// implicit binding ids are numbered per `(entity, event)` across every
    /// transition line that shares the event: two `go:` lines with one
    /// `do notify` each get `Order.go.0` and `Order.go.1`, never the same id.
    fn effects(&mut self, entity: &str, event: &str, block: &SyntaxNode) -> Vec<Value> {
        let mut actions = Vec::new();
        let mut binding_index = self
            .bindings
            .iter()
            .filter(|binding| {
                let trigger = binding.get("trigger");
                trigger.and_then(|t| t.get("board")).and_then(Value::as_str) == Some(entity)
                    && trigger.and_then(|t| t.get("event")).and_then(Value::as_str) == Some(event)
            })
            .count();
        for stmt in walk::children(block, K::EffectStmt) {
            match self.effect(entity, event, stmt, binding_index) {
                Some(Effect::Action(action)) => actions.push(action),
                Some(Effect::Binding(binding)) => {
                    self.bindings.push(binding);
                    binding_index += 1;
                }
                None => {}
            }
        }
        actions
    }

    /// One `do <verb> …` line of a transition (or of an `sla` block) on
    /// `entity`'s board.
    ///
    /// Engine verbs become an [`Effect::Action`]. `notify`, `schedule` and a
    /// `do raw` that names a `primitive` become an [`Effect::Binding`] whose
    /// trigger is `on_transition` for `event` and whose implicit id is
    /// derived from `binding_index`. An unknown verb is reported. `None`
    /// means nothing is emitted for the line.
    fn effect(
        &mut self,
        entity: &str,
        event: &str,
        stmt: &SyntaxNode,
        binding_index: usize,
    ) -> Option<Effect> {
        let verb = walk::token_after(stmt, "do")?.name().to_owned();
        let trigger = object(vec![
            ("kind", Value::String("on_transition".to_owned())),
            ("board", Value::String(entity.to_owned())),
            ("event", Value::String(event.to_owned())),
        ]);
        let binding_id = implicit_binding_id(entity, event, binding_index);
        match verb.as_str() {
            "raw" => self.raw_effect(stmt, trigger, &binding_id),
            "append" | "update" | "delete" | "transition" => {
                self.statement_effect(&verb, stmt).map(Effect::Action)
            }
            "spawn" => {
                let target = walk::nth_name(stmt, 0)?.text;
                let from = if walk::has_word(stmt, "this") {
                    Value::String("this".to_owned())
                } else {
                    Value::Null
                };
                Some(Effect::Action(action(
                    "BATCH_SPAWN",
                    object(vec![
                        ("schema_id", Value::String(String::new())),
                        ("schema_name", Value::String(target)),
                        ("from", from),
                    ]),
                )))
            }
            "webhook" => {
                let name = walk::first_string(stmt)
                    .map(|(s, _)| s)
                    .or_else(|| walk::nth_name(stmt, 0).map(|n| n.text))?;
                Some(Effect::Action(action(
                    "WEBHOOK",
                    object(vec![("webhook", Value::String(name))]),
                )))
            }
            "run" => {
                let name = walk::nth_name(stmt, 0)?;
                self.check_script(&name);
                Some(Effect::Action(action(
                    "WASM_EXECUTE",
                    object(vec![("script", Value::String(name.text))]),
                )))
            }
            "algorithm" => Some(Effect::Action(action(
                "ALGORITHM_EXECUTE",
                object(vec![(
                    "algorithm",
                    Value::String(walk::nth_name(stmt, 0)?.text),
                )]),
            ))),
            "recompute" => Some(Effect::Action(action(
                "ROLLUP_RECOMPUTE",
                object(vec![(
                    "rollup",
                    Value::String(walk::nth_name(stmt, 0)?.text),
                )]),
            ))),
            "infer" => self.infer_effect(stmt),
            "classify" | "extract" | "summarize" => self.named_infer_effect(&verb, stmt),
            "notify" => self.notify(stmt, trigger, &binding_id),
            "schedule" => {
                let (cron, _) = walk::first_string(stmt)?;
                let config = match walk::child(stmt, K::ObjectLit) {
                    Some(_) => Value::Object(self.json_object(stmt)?),
                    None => object(Vec::new()),
                };
                Some(Effect::Binding(object(vec![
                    ("binding_id", Value::String(binding_id)),
                    ("primitive", Value::String("fastyoke.scheduler".to_owned())),
                    (
                        "trigger",
                        object(vec![
                            ("kind", Value::String("on_schedule".to_owned())),
                            ("cron", Value::String(cron)),
                        ]),
                    ),
                    ("config", config),
                ])))
            }
            other => {
                self.error(
                    DiagMeta::COMPILE_EFFECT_UNKNOWN_VERB,
                    stmt.span(),
                    format!("`do {other}` has no row in the effect table"),
                );
                None
            }
        }
    }

    /// `do infer "…" [from …] schema { … } timeout <duration> [into …]`.
    fn infer_effect(&mut self, stmt: &SyntaxNode) -> Option<Effect> {
        let (prompt, _) = walk::first_string(stmt)?;
        let from: Vec<Value> = walk::child(stmt, K::InferFrom)
            .map(|clause| {
                walk::list_names(clause)
                    .into_iter()
                    .map(|name| Value::String(name.text))
                    .collect()
            })
            .unwrap_or_default();
        let mut schema = Vec::new();
        for decl in walk::children(stmt, K::FieldDecl) {
            let field = self.field_decl(decl)?;
            schema.push(schema_field(&field));
        }
        let token = walk::tokens(stmt).find(|t| t.kind == TokenKind::Duration)?;
        let Some(timeout_secs) = duration_secs(&token.text).filter(|secs| *secs > 0) else {
            self.error(
                DiagMeta::COMPILE_INFER_TIMEOUT,
                token.span,
                "an infer effect needs a timeout greater than zero",
            );
            return None;
        };
        let into_fields: Vec<Value> = walk::child(stmt, K::InferInto)
            .map(|clause| {
                walk::list_names(clause)
                    .into_iter()
                    .map(|name| Value::String(name.text))
                    .collect()
            })
            .unwrap_or_default();
        let mut entries = vec![
            ("prompt", Value::String(prompt)),
            ("schema", Value::Array(schema)),
            ("timeout_secs", Value::from(timeout_secs)),
        ];
        if !from.is_empty() {
            entries.push(("from", Value::Array(from)));
        }
        if !into_fields.is_empty() {
            entries.push(("into", Value::Array(into_fields)));
        }
        Some(Effect::Action(action("INFER", object(entries))))
    }

    /// `do classify|extract|summarize <capability> [from …] [schema { … }] [into …] timeout <duration>`.
    ///
    /// The same `INFER` action as `do infer`. The capability names the
    /// prompt, which lives outside the workflow, so the payload has no
    /// `prompt` string. A written schema is used as given. Otherwise the
    /// schema is the types of the `into` fields on this entity.
    fn named_infer_effect(&mut self, verb: &str, stmt: &SyntaxNode) -> Option<Effect> {
        let capability = walk::nth_name(stmt, 0)?;
        let from: Vec<Value> = walk::child(stmt, K::InferFrom)
            .map(|clause| {
                walk::list_names(clause)
                    .into_iter()
                    .map(|name| Value::String(name.text))
                    .collect()
            })
            .unwrap_or_default();
        let mut schema = Vec::new();
        for decl in walk::children(stmt, K::FieldDecl) {
            let field = self.field_decl(decl)?;
            schema.push(schema_field(&field));
        }
        let into_names = walk::child(stmt, K::InferInto)
            .map(walk::list_names)
            .unwrap_or_default();
        if schema.is_empty() {
            if into_names.is_empty() {
                self.error(
                    DiagMeta::COMPILE_INFER_SCHEMA,
                    capability.span,
                    "a named inference names the fields it writes, or a schema",
                );
                return None;
            }
            for name in &into_names {
                let Some(field) = self
                    .entity_fields
                    .iter()
                    .find(|field| field.key == name.text)
                else {
                    self.error(
                        DiagMeta::COMPILE_INFER_SCHEMA,
                        name.span,
                        format!(
                            "`{}` is not a field of this entity, so the schema cannot be derived",
                            name.text
                        ),
                    );
                    return None;
                };
                schema.push(schema_field(field));
            }
        }
        let token = walk::tokens(stmt).find(|t| t.kind == TokenKind::Duration)?;
        let Some(timeout_secs) = duration_secs(&token.text).filter(|secs| *secs > 0) else {
            self.error(
                DiagMeta::COMPILE_INFER_TIMEOUT,
                token.span,
                "an infer effect needs a timeout greater than zero",
            );
            return None;
        };
        let into_fields: Vec<Value> = into_names
            .iter()
            .map(|name| Value::String(name.text.clone()))
            .collect();
        let mut entries = vec![
            ("verb", Value::String(verb.to_owned())),
            ("capability", Value::String(capability.text)),
            ("schema", Value::Array(schema)),
            ("timeout_secs", Value::from(timeout_secs)),
        ];
        if !from.is_empty() {
            entries.push(("from", Value::Array(from)));
        }
        if !into_fields.is_empty() {
            entries.push(("into", Value::Array(into_fields)));
        }
        Some(Effect::Action(action("INFER", object(entries))))
    }

    /// `do raw { … }`: an action (`action_type`) or a binding
    /// (`primitive`) verbatim, the trigger and id filled in when absent.
    fn raw_effect(
        &mut self,
        stmt: &SyntaxNode,
        trigger: Value,
        binding_id: &str,
    ) -> Option<Effect> {
        let mut map = self.json_object(stmt)?;
        if map.contains_key("action_type") {
            return Some(Effect::Action(Value::Object(map)));
        }
        if map.contains_key("primitive") {
            map.entry("trigger").or_insert(trigger);
            map.entry("binding_id")
                .or_insert_with(|| Value::String(binding_id.to_owned()));
            return Some(Effect::Binding(Value::Object(map)));
        }
        self.error(
            DiagMeta::COMPILE_EFFECT_SHAPE,
            stmt.span(),
            "`do raw { … }` names an `action_type` or a `primitive`",
        );
        None
    }

    /// `do notify <who> "<message>"` → a `fastyoke.notifier` binding.
    fn notify(&mut self, stmt: &SyntaxNode, trigger: Value, binding_id: &str) -> Option<Effect> {
        let who_node = walk::expr_child(stmt)?;
        let who = self.expr(who_node)?;
        let recipient = match &who {
            Expr::Field(path) | Expr::This(path) if !path.is_empty() => {
                format!("{{{{{}}}}}", path.join("."))
            }
            Expr::Me => "{{me}}".to_owned(),
            Expr::Lit(Lit::Str(address)) => address.clone(),
            _ => {
                self.error(
                    DiagMeta::COMPILE_NOTIFY_RECIPIENT,
                    who_node.span(),
                    "`do notify` takes a field, `me` or an address string",
                );
                return None;
            }
        };
        let (message, _) = walk::first_string(stmt)?;
        Some(Effect::Binding(object(vec![
            ("binding_id", Value::String(binding_id.to_owned())),
            ("primitive", Value::String("fastyoke.notifier".to_owned())),
            ("trigger", trigger),
            (
                "config",
                object(vec![
                    ("channel", Value::String("email".to_owned())),
                    ("to", Value::Array(vec![Value::String(recipient)])),
                    ("body_template", Value::String(message)),
                ]),
            ),
        ])))
    }

    /// The statement-shaped verbs (`append`, `update`, `delete`,
    /// `transition`): a `DAL_EXEC` action whose payload is the DAL
    /// statement (`Insert`, `Update`, `Delete` or `FsmFire`).
    fn statement_effect(&mut self, verb: &str, stmt: &SyntaxNode) -> Option<Value> {
        let target = walk::nth_name(stmt, 0)?;
        if DAL_BUILTINS.iter().any(|(word, _)| *word == target.text) {
            self.error(
                DiagMeta::COMPILE_SELECT_ON_WRITE_TARGET_BUILTIN,
                target.span,
                format!(
                    "`{}` is read-only; a `do {verb}` targets an entity",
                    target.text
                ),
            );
            return None;
        }
        let scope = dal::Scope::new();
        let filter = match walk::child(stmt, K::WhereClause).and_then(walk::expr_child) {
            Some(predicate) => self.dal(predicate, &scope)?,
            None => Value::Null,
        };
        let name = object(vec![("name", Value::String(target.text.clone()))]);
        let payload = match verb {
            "append" => {
                let row = self.row_values(stmt, &scope)?;
                object(vec![(
                    "Insert",
                    object(vec![
                        ("into", name),
                        ("rows", Value::Array(vec![Value::Array(row)])),
                    ]),
                )])
            }
            "update" => {
                let mut set = Vec::new();
                for assignment in walk::children(stmt, K::Assignment) {
                    let field = walk::nth_name(assignment, 0)?.text;
                    let value = walk::expr_child(assignment)?;
                    let value = self.dal(value, &scope)?;
                    set.push(Value::Array(vec![Value::String(field), value]));
                }
                object(vec![(
                    "Update",
                    object(vec![
                        ("target", name),
                        ("set", Value::Array(set)),
                        ("filter", filter),
                    ]),
                )])
            }
            "delete" => object(vec![(
                "Delete",
                object(vec![("target", name), ("filter", filter)]),
            )]),
            _ => {
                let event = walk::nth_name(stmt, 1)?;
                if let Some(workflow) = self
                    .symbols
                    .entities
                    .get(&target.text)
                    .and_then(|e| e.workflow.as_ref())
                {
                    if !workflow.events.contains(&event.text) {
                        self.error(
                            DiagMeta::COMPILE_UNKNOWN_EVENT,
                            event.span,
                            format!("`{}` has no event `{}`", target.text, event.text),
                        );
                    }
                }
                object(vec![(
                    "FsmFire",
                    object(vec![
                        ("entity", Value::String(target.text)),
                        ("id", Value::Null),
                        ("event", Value::String(event.text)),
                        ("payload", Value::Null),
                        ("where", filter),
                    ]),
                )])
            }
        };
        Some(action("DAL_EXEC", payload))
    }

    /// The `{ k: v, … }` of a `do append`, each value a DAL expression.
    fn row_values(&mut self, stmt: &SyntaxNode, scope: &dal::Scope) -> Option<Vec<Value>> {
        let object_lit = walk::child(stmt, K::ObjectLit)?;
        let Expr::Object(members) = self.expr(object_lit)? else {
            return None;
        };
        let mut row = Vec::new();
        for (key, value) in &members {
            let lowered = self.dal_expr(value, object_lit.span(), scope)?;
            row.push(Value::Array(vec![Value::String(key.clone()), lowered]));
        }
        Some(row)
    }
}

/// What one `do` line compiles to.
enum Effect {
    /// An engine action (`action_type` plus `payload_template`) that runs
    /// inside the transition.
    Action(Value),
    /// A primitive binding, appended to the document's `primitive_bindings`.
    Binding(Value),
}

/// `<int><d|h|m|s>` in seconds.
fn duration_secs(text: &str) -> Option<u64> {
    let (digits, unit) = text.split_at(text.len().checked_sub(1)?);
    let value: u64 = digits.parse().ok()?;
    let secs = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => return None,
    };
    value.checked_mul(secs)
}

/// The `INFER` schema entry for one field; see
/// [`crate::compiled::infer_schema_field`].
fn schema_field(field: &Field) -> Value {
    crate::compiled::infer_schema_field(field)
}

/// An action object `{ action_type, payload_template }`. Debug builds
/// assert that `action_type` is a known engine action.
fn action(action_type: &str, payload_template: Value) -> Value {
    debug_assert!(
        tables::EXISTING_ACTIONS.contains(&action_type)
            || tables::NEW_ACTIONS.contains(&action_type)
    );
    object(vec![
        ("action_type", Value::String(action_type.to_owned())),
        ("payload_template", payload_template),
    ])
}
