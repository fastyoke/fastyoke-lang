// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! `entities[]` and `boards[]` → `entity … { … workflow { … } }`.

// Source generation appends many small formatted pieces; `write!` would
// only trade the allocation for a `Result` to ignore.
#![allow(clippy::format_push_string)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::print::{expr, ident, json, json_without, path};
use super::Writer;
use crate::bind::implicit_binding_id;
use crate::compiled::{guard, Board, CompiledDoc, Entity, Field, Transition};
use crate::expr::{dal, jsonlogic, quote, Expr, Lit};

/// Field types that print as a bare word (the same set the emitter
/// accepts for a `computed` value).
const SIMPLE_TYPES: &[&str] = &[
    "text", "longtext", "number", "boolean", "date", "datetime", "file", "json",
];

/// Print every entity: `entities[]` items merged with `boards[]` in
/// declaration order, each board printed as its entity's `workflow`.
/// `bindings` are the transition-attached primitive bindings by
/// `(board, event)`.
pub(super) fn entities(
    w: &mut Writer,
    doc: &CompiledDoc,
    bindings: &BTreeMap<(String, String), Vec<&Value>>,
) {
    // `entities[]` orders the entities that carry fields and `boards[]` the
    // ones that carry a workflow; both are declaration order, so the source
    // is their merge. An entity present in both is printed where the two
    // sequences agree (where they disagree, `entities[]` wins), a
    // workflow-only entity is printed where `boards[]` puts it.
    let mut printed: BTreeSet<String> = BTreeSet::new();
    let mut next_entity = 0;
    let mut next_board = 0;
    loop {
        while doc
            .boards
            .get(next_board)
            .is_some_and(|b| printed.contains(&b.entity_name))
        {
            next_board += 1;
        }
        let entity = doc.entities.get(next_entity);
        let board = doc.boards.get(next_board);
        let (Some(entity), _) = (entity, board) else {
            if let Some(board) = board {
                print_board_only(w, board, bindings);
                printed.insert(board.entity_name.clone());
                next_board += 1;
                continue;
            }
            break;
        };
        let own_board = doc.boards.iter().find(|b| b.entity_name == entity.name);
        let board_is_next = board.is_some_and(|b| b.entity_name == entity.name);
        let board_is_fielded =
            board.is_some_and(|b| doc.entities.iter().any(|e| e.name == b.entity_name));
        if own_board.is_none() || board_is_next || board_is_fielded {
            w.blank();
            entity_decl(w, entity, own_board, bindings);
            printed.insert(entity.name.clone());
            next_entity += 1;
        } else if let Some(board) = board {
            print_board_only(w, board, bindings);
            printed.insert(board.entity_name.clone());
            next_board += 1;
        }
    }
}

/// An entity that has a workflow and nothing else.
fn print_board_only(
    w: &mut Writer,
    board: &Board,
    bindings: &BTreeMap<(String, String), Vec<&Value>>,
) {
    w.blank();
    let placeholder = Entity {
        name: board.entity_name.clone(),
        kind: None,
        fields: Vec::new(),
        rollup: None,
        locality: None,
        invariants: Vec::new(),
        comment: None,
        message_key: None,
    };
    entity_decl(w, &placeholder, Some(board), bindings);
}

/// One `entity` declaration: a rollup on one line; otherwise the head
/// (UI aliases when they differ from the defaults, `ledger`, locality),
/// the fields, the workflow and the invariants. An entity with no fields
/// and no board prints as `entity <Name> {}`.
fn entity_decl(
    w: &mut Writer,
    entity: &Entity,
    board: Option<&Board>,
    bindings: &BTreeMap<(String, String), Vec<&Value>>,
) {
    w.doc(entity.comment.as_ref());
    if let Some(rollup) = &entity.rollup {
        let mut line = format!(
            "entity {} rollup over {} {} {}",
            ident(&entity.name),
            ident(&rollup.over),
            rollup.agg,
            ident(&rollup.field)
        );
        if !rollup.by.is_empty() {
            line.push_str(&format!(
                " by {}",
                rollup
                    .by
                    .iter()
                    .map(|b| ident(b))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(filter) = rollup.filter.as_ref().and_then(dal::lift) {
            line.push_str(&format!(" where {}", expr(&filter)));
        }
        w.line(line);
        return;
    }
    let mut head = format!("entity {}", ident(&entity.name));
    if let Some(board) = board {
        let aliases = &board.ui_aliases;
        if aliases.singular != entity.name || aliases.plural != format!("{}s", entity.name) {
            head.push_str(&format!(
                " {} plural {}",
                quote(&aliases.singular),
                quote(&aliases.plural)
            ));
        }
    }
    if entity.kind.as_deref() == Some("ledger") {
        head.push_str(" ledger");
    }
    if let Some(locality) = &entity.locality {
        head.push_str(&format!(
            " place {} conflict {}",
            ident(&locality.place),
            ident(&locality.conflict)
        ));
    }
    if entity.fields.is_empty() && board.is_none() && entity.invariants.is_empty() {
        w.line(format!("{head} {{}}"));
        return;
    }
    w.open(head);
    for field in &entity.fields {
        w.line(field_decl(field));
    }
    if let Some(board) = board {
        if !entity.fields.is_empty() {
            w.blank();
        }
        workflow(w, board, &entity.fields, bindings);
    }
    for invariant in &entity.invariants {
        if let Some(line) = invariant_source(invariant) {
            w.line(line);
        }
    }
    w.close();
}

// ── fields ───────────────────────────────────────────────────────────

/// `<key>: <sugar>` for a field the sugar can say, otherwise
/// `<key>: raw { … }` (the field object without `key` and `message_key`).
fn field_decl(field: &Field) -> String {
    if let Some(sugar) = field_sugar(field) {
        format!("{}: {sugar}", ident(&field.key))
    } else {
        let value = serde_json::to_value(field).unwrap_or(Value::Null);
        format!(
            "{}: raw {}",
            ident(&field.key),
            json_without(&value, &["key", "message_key"])
        )
    }
}

/// The type and modifiers of a field, or `None` when the field holds
/// something the sugar cannot say.
fn field_sugar(field: &Field) -> Option<String> {
    if !field.extra.is_empty() {
        return None;
    }
    let mut out = match field.field_type.as_str() {
        simple if SIMPLE_TYPES.contains(&simple) => simple.to_owned(),
        "money" => format!("money {}", ident(field.currency.as_ref()?)),
        "enum" => {
            if field.options.is_empty() {
                return None;
            }
            format!(
                "enum {}",
                field
                    .options
                    .iter()
                    .map(|o| ident(o))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        "sequence" => match &field.sequence {
            Some(sequence) => format!("sequence scoped by {}", ident(&sequence.scope)),
            None => "sequence".to_owned(),
        },
        "relationship" => {
            let mut text = format!("ref {}", ident(field.entity.as_ref()?));
            if let Some(policy) = &field.on_delete {
                text.push_str(&format!(" on delete {policy}"));
            }
            text
        }
        "computed" => {
            let computed = field.computed.as_ref()?;
            if !SIMPLE_TYPES.contains(&computed.value_type.as_str()) {
                return None;
            }
            let value = if let Some(rule) = &computed.rule {
                format!("rule {}", ident(rule))
            } else if let Some(script) = &computed.script {
                format!("script {}", ident(script))
            } else {
                expr(&jsonlogic::lift(computed.expr.as_ref()?)?)
            };
            format!("computed {} = {value}", computed.value_type)
        }
        _ => return None,
    };
    if field.required {
        out.push_str(" required");
    }
    if field.is_pii {
        out.push_str(" pii");
    }
    if !field.mask_except.is_empty() {
        out.push_str(" mask except ");
        out.push_str(&role_list(&field.mask_except));
    }
    if !field.allow_roles.is_empty() {
        out.push_str(" allow ");
        out.push_str(&role_list(&field.allow_roles));
    }
    if field.hidden {
        out.push_str(" hidden");
    }
    if field.readonly {
        out.push_str(" readonly");
    }
    if let Some(label) = &field.label {
        out.push_str(&format!(" label {}", quote(label)));
    }
    if let Some(help) = &field.help {
        out.push_str(&format!(" help {}", quote(help)));
    }
    if let Some(validate) = &field.validate {
        let logic = jsonlogic::lift(&validate.logic)?;
        out.push_str(&format!(
            " validate {} {}",
            expr(&logic),
            quote(&validate.message)
        ));
    }
    Some(out)
}

/// `invariant <expr>` when the stored expression lifts. A value outside
/// the expression grammar is omitted, and the round-trip law catches it.
fn invariant_source(value: &Value) -> Option<String> {
    jsonlogic::lift(value).map(|lifted| format!("invariant {}", expr(&lifted)))
}

/// Comma-separated identifiers (roles or actors).
fn role_list(names: &[String]) -> String {
    names
        .iter()
        .map(|name| ident(name))
        .collect::<Vec<_>>()
        .join(", ")
}

// ── workflow ─────────────────────────────────────────────────────────

/// The `workflow { … }` body of a board.
///
/// Consecutive transition rows that differ only in their source state
/// print as one multi-`from` line. An event's attached bindings print on
/// the first line for that event.
fn workflow(
    w: &mut Writer,
    board: &Board,
    fields: &[Field],
    bindings: &BTreeMap<(String, String), Vec<&Value>>,
) {
    w.open("workflow");
    if let Some(initial) = board.states.iter().find(|s| s.is_initial) {
        w.line(format!("initial {}", ident(&initial.name)));
    }
    if !board.states.is_empty() {
        let names: Vec<String> = board.states.iter().map(|s| ident(&s.name)).collect();
        w.line(format!("states {}", names.join(", ")));
    }
    if !board.terminal_states.is_empty() {
        let names: Vec<String> = board.terminal_states.iter().map(|s| ident(s)).collect();
        w.line(format!("terminal {}", names.join(", ")));
    }
    if !board.guarantee.is_empty() {
        let names: Vec<String> = board.guarantee.iter().map(|s| ident(s)).collect();
        w.line(format!("guarantee {}", names.join(" -> ")));
    }
    if !board.idempotency.parts.is_empty() {
        let parts: Vec<String> = board.idempotency.parts.iter().map(|s| ident(s)).collect();
        w.line(format!("idempotency {}", parts.join(", ")));
    }
    if board.enforce_actors {
        w.line("enforce actors");
    }
    for invariant in &board.invariants {
        if let Some(line) = invariant_source(invariant) {
            w.line(line);
        }
    }
    if !board.state_labels.is_empty() {
        w.open("aliases");
        for (state, label) in &board.state_labels {
            w.line(format!("{} {}", ident(state), quote(label)));
        }
        w.close();
    }
    for state in &board.states {
        if state.color.is_none() && state.sla.is_none() {
            continue;
        }
        let mut line = format!("state {}", ident(&state.name));
        if let Some(color) = &state.color {
            line.push_str(&format!(" color {}", super::print::color(color)));
        }
        if let Some(sla) = &state.sla {
            line.push_str(&format!(" sla {}", duration_source(sla.threshold_secs)));
            if sla.actions.is_empty() {
                w.line(line);
            } else {
                w.open(line);
                for action in &sla.actions {
                    w.line(action_source(action, fields));
                }
                w.close();
            }
        } else {
            w.line(line);
        }
    }
    if !board.transitions.is_empty() {
        w.blank();
    }
    let mut printed_events: Vec<String> = Vec::new();
    let mut index = 0;
    while let Some(first) = board.transitions.get(index) {
        let mut froms = vec![first.from.clone()];
        let mut next = index + 1;
        while let Some(t) = board.transitions.get(next) {
            if same_transition(first, t) {
                froms.push(t.from.clone());
                next += 1;
            } else {
                break;
            }
        }
        index = next;
        let attached = if printed_events.contains(&first.event) {
            Vec::new()
        } else {
            printed_events.push(first.event.clone());
            bindings
                .get(&(board.entity_name.clone(), first.event.clone()))
                .cloned()
                .unwrap_or_default()
        };
        transition(w, board, fields, first, &froms, &attached);
    }
    w.close();
}

/// Whether two transition rows differ only in `from`, so they can share
/// one line.
fn same_transition(a: &Transition, b: &Transition) -> bool {
    a.event == b.event
        && a.to == b.to
        && a.fail_state == b.fail_state
        && a.guard == b.guard
        && a.actions == b.actions
        && a.requires_signature == b.requires_signature
        && a.aside == b.aside
        && a.actors == b.actors
        && a.idempotency == b.idempotency
}

/// One `<event>: <from>, … -> <to> …` line with its options, and a
/// `{ … }` body for its actions and `bindings`. A binding id equal to the
/// implicit one is left off.
fn transition(
    w: &mut Writer,
    board: &Board,
    fields: &[Field],
    t: &Transition,
    froms: &[String],
    bindings: &[&Value],
) {
    let mut head = format!(
        "{}: {} -> {}",
        ident(&t.event),
        froms
            .iter()
            .map(|f| ident(f))
            .collect::<Vec<_>>()
            .join(", "),
        ident(&t.to)
    );
    if let Some(fail) = &t.fail_state {
        head.push_str(&format!(" fail {}", ident(fail)));
    }
    if let Some(guard) = &t.guard {
        head.push_str(&format!(" {}", guard_source(guard)));
    }
    if t.requires_signature {
        head.push_str(" signature");
    }
    if t.aside {
        head.push_str(" aside");
    }
    if !t.actors.is_empty() {
        head.push_str(&format!(" by {}", role_list(&t.actors)));
    }
    if let Some(key) = t.idempotency.as_ref().filter(|k| !k.parts.is_empty()) {
        let parts: Vec<String> = key.parts.iter().map(|s| ident(s)).collect();
        head.push_str(&format!(" idempotency {}", parts.join(", ")));
    }
    if t.actions.is_empty() && bindings.is_empty() {
        w.line(head);
        return;
    }
    w.open(head);
    for action in &t.actions {
        w.line(action_source(action, fields));
    }
    for (index, binding) in bindings.iter().enumerate() {
        let implicit = implicit_binding_id(&board.entity_name, &t.event, index);
        w.line(binding_source(binding, &implicit));
    }
    w.close();
}

/// Largest unit that divides the threshold, so `172800` prints as `2d`.
fn duration_source(secs: u64) -> String {
    for (unit, size) in [("d", 86_400u64), ("h", 3_600), ("m", 60)] {
        if size != 0 && secs >= size && secs % size == 0 {
            return format!("{}{unit}", secs / size);
        }
    }
    format!("{secs}s")
}

/// `requires …`, `when …` or `guard jsonlogic { … }` for a tagged guard.
fn guard_source(guard_value: &Value) -> String {
    let body = guard::body(guard_value);
    if guard::kind(guard_value) == Some(guard::JSON_LOGIC) {
        if let Some(fields) = jsonlogic::lift_requires(&body) {
            let names: Vec<String> = fields.iter().map(|f| ident(f)).collect();
            return format!("requires {}", names.join(", "));
        }
    }
    if let Some(lifted) = jsonlogic::lift(&body) {
        return format!("when {}", expr(&lifted));
    }
    format!("guard jsonlogic {}", json(&body))
}

// ── effects ──────────────────────────────────────────────────────────

/// A `do …` line for an engine action, `do raw { … }` when the action is
/// outside the effect table's image.
fn action_source(action: &Value, fields: &[Field]) -> String {
    action_sugar(action, fields).unwrap_or_else(|| format!("do raw {}", json(action)))
}

/// The `do` sugar for an action that is exactly
/// `{ action_type, payload_template }` with a payload in the effect
/// table's image, or `None`. `fields` are the entity's, for a named
/// inference whose schema the emitter derived from its `into` fields.
fn action_sugar(action: &Value, fields: &[Field]) -> Option<String> {
    let map = action.as_object()?;
    if map.len() != 2 {
        return None;
    }
    let action_type = map.get("action_type")?.as_str()?;
    let payload = map.get("payload_template")?.as_object()?;
    match action_type {
        "DAL_EXEC" => dal_exec_sugar(payload),
        "BATCH_SPAWN" => {
            if payload.len() != 3 || !payload.get("schema_id")?.as_str()?.is_empty() {
                return None;
            }
            let entity = payload.get("schema_name")?.as_str()?;
            match payload.get("from")? {
                Value::Null => Some(format!("do spawn {}", ident(entity))),
                Value::String(from) if from == "this" => {
                    Some(format!("do spawn {} from this", ident(entity)))
                }
                _ => None,
            }
        }
        "WEBHOOK" => Some(format!("do webhook {}", quote(single(payload, "webhook")?))),
        "WASM_EXECUTE" => Some(format!(
            "do run script {}",
            ident(single(payload, "script")?)
        )),
        "ALGORITHM_EXECUTE" => Some(format!(
            "do algorithm {}",
            ident(single(payload, "algorithm")?)
        )),
        "ROLLUP_RECOMPUTE" => Some(format!(
            "do recompute {}",
            ident(single(payload, "rollup")?)
        )),
        "INFER" => infer_sugar(payload).or_else(|| named_infer_sugar(payload, fields)),
        _ => None,
    }
}

/// `do infer "…" [from …] schema { … } timeout <duration> [into …]` when
/// the payload is exactly the shape the emitter writes.
fn infer_sugar(payload: &serde_json::Map<String, Value>) -> Option<String> {
    let allowed = ["prompt", "from", "schema", "timeout_secs", "into"];
    if payload.keys().any(|key| !allowed.contains(&key.as_str())) {
        return None;
    }
    let prompt = payload.get("prompt")?.as_str()?;
    let timeout = payload.get("timeout_secs")?.as_u64()?;
    if timeout == 0 {
        return None;
    }
    let schema = payload.get("schema")?.as_array()?;
    let fields = schema_fields_source(schema)?;
    let mut out = format!("do infer {} ", quote(prompt));
    if let Some(from) = payload.get("from") {
        let names = ident_list(from.as_array()?)?;
        if !names.is_empty() {
            out.push_str(&format!("from {names} "));
        }
    }
    out.push_str(&format!(
        "schema {{ {} }} timeout {}",
        fields.join(", "),
        duration_source(timeout)
    ));
    if let Some(into_fields) = payload.get("into") {
        let names = ident_list(into_fields.as_array()?)?;
        if !names.is_empty() {
            out.push_str(&format!(" into {names}"));
        }
    }
    Some(out)
}

/// `do classify|extract|summarize <capability> [from …] [schema { … }] [into …] timeout …`
/// when the payload is the named form. A schema that is exactly the types
/// of the `into` fields is left off, so the line prints the way it was written.
fn named_infer_sugar(
    payload: &serde_json::Map<String, Value>,
    entity_fields: &[Field],
) -> Option<String> {
    let allowed = [
        "verb",
        "capability",
        "from",
        "schema",
        "timeout_secs",
        "into",
    ];
    if payload.keys().any(|key| !allowed.contains(&key.as_str())) {
        return None;
    }
    let verb = payload.get("verb")?.as_str()?;
    if !crate::tables::is_named_infer(verb) {
        return None;
    }
    let capability = ident(payload.get("capability")?.as_str()?);
    let timeout = payload.get("timeout_secs")?.as_u64()?;
    if timeout == 0 {
        return None;
    }
    let schema = payload.get("schema")?.as_array()?;
    let into = payload.get("into").and_then(Value::as_array);
    let omit_schema = into.is_some_and(|names| schema_matches_into(schema, names, entity_fields));
    let mut out = format!("do {verb} {capability}");
    if let Some(from) = payload.get("from") {
        let names = ident_list(from.as_array()?)?;
        if !names.is_empty() {
            out.push_str(&format!(" from {names}"));
        }
    }
    if !omit_schema {
        let pieces = schema_fields_source(schema)?;
        out.push_str(&format!(" schema {{ {} }}", pieces.join(", ")));
    }
    if let Some(into_fields) = into {
        let names = ident_list(into_fields)?;
        if !names.is_empty() {
            out.push_str(&format!(" into {names}"));
        }
    }
    out.push_str(&format!(" timeout {}", duration_source(timeout)));
    Some(out)
}

/// Whether a named inference's schema is exactly what the emitter derives
/// from its `into` fields on this entity, so the line can leave
/// `schema { … }` off.
fn schema_matches_into(schema: &[Value], into: &[Value], entity_fields: &[Field]) -> bool {
    if entity_fields.is_empty() || schema.len() != into.len() {
        return false;
    }
    schema.iter().zip(into).all(|(entry, name)| {
        let Some(name) = name.as_str() else {
            return false;
        };
        let Some(field) = entity_fields.iter().find(|field| field.key == name) else {
            return false;
        };
        entry == &crate::compiled::infer_schema_field(field)
    })
}

/// The `<name>: <type>` pieces of an `INFER` schema, or `None` when an
/// entry is outside the sugar's image.
fn schema_fields_source(schema: &[Value]) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    for field in schema {
        let name = field.get("name")?.as_str()?;
        let kind = field.get("type")?.as_str()?;
        let body = match kind {
            simple if SIMPLE_TYPES.contains(&simple) => simple.to_owned(),
            "money" => format!("money {}", ident(field.get("currency")?.as_str()?)),
            "enum" => {
                let options = field.get("options")?.as_array()?;
                if options.is_empty() {
                    return None;
                }
                let mut words = Vec::new();
                for option in options {
                    words.push(ident(option.as_str()?));
                }
                format!("enum {}", words.join(", "))
            }
            "sequence" => "sequence".to_owned(),
            _ => return None,
        };
        fields.push(format!("{}: {body}", ident(name)));
    }
    Some(fields)
}

/// Comma-separated identifiers from an array of strings; `None` when an
/// item is not a string.
fn ident_list(items: &[Value]) -> Option<String> {
    let mut names = Vec::new();
    for item in items {
        names.push(ident(item.as_str()?));
    }
    Some(names.join(", "))
}

/// The `do` line of a `DAL_EXEC` action, when its statement is one
/// the statement-shaped verbs produce.
fn dal_exec_sugar(payload: &serde_json::Map<String, Value>) -> Option<String> {
    if payload.len() != 1 {
        return None;
    }
    let (kind, stmt) = payload.iter().next()?;
    let stmt = stmt.as_object()?;
    match kind.as_str() {
        "Insert" => {
            let entity = stmt.get("into")?.get("name")?.as_str()?;
            let rows = stmt.get("rows")?.as_array()?;
            let [row] = rows.as_slice() else {
                return None;
            };
            let mut members = Vec::new();
            for pair in row.as_array()? {
                let [key, value] = pair.as_array()?.as_slice() else {
                    return None;
                };
                members.push(format!(
                    "{}: {}",
                    super::print::key(key.as_str()?),
                    expr(&dal::lift(value)?)
                ));
            }
            let body = if members.is_empty() {
                "{}".to_owned()
            } else {
                format!("{{ {} }}", members.join(", "))
            };
            Some(format!("do append {} {body}", ident(entity)))
        }
        "Update" => {
            let entity = stmt.get("target")?.get("name")?.as_str()?;
            let mut assignments = Vec::new();
            for pair in stmt.get("set")?.as_array()? {
                let [field, value] = pair.as_array()?.as_slice() else {
                    return None;
                };
                assignments.push(format!(
                    "{} = {}",
                    ident(field.as_str()?),
                    expr(&dal::lift(value)?)
                ));
            }
            let mut out = format!("do update {} set {}", ident(entity), assignments.join(", "));
            out.push_str(&filter_suffix(stmt.get("filter"))?);
            Some(out)
        }
        "Delete" => {
            let entity = stmt.get("target")?.get("name")?.as_str()?;
            let filter = stmt.get("filter").filter(|f| !f.is_null())?;
            Some(format!(
                "do delete {} where {}",
                ident(entity),
                expr(&dal::lift(filter)?)
            ))
        }
        "FsmFire" => {
            if stmt.len() != 5 || !stmt.get("id")?.is_null() || !stmt.get("payload")?.is_null() {
                return None;
            }
            let entity = stmt.get("entity")?.as_str()?;
            let event = stmt.get("event")?.as_str()?;
            let mut out = format!("do transition {}.{}", ident(entity), ident(event));
            out.push_str(&filter_suffix(stmt.get("where"))?);
            Some(out)
        }
        _ => None,
    }
}

/// The string under `key` when it is the payload's only entry.
fn single<'a>(payload: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    if payload.len() != 1 {
        return None;
    }
    payload.get(key)?.as_str()
}

/// ` where <expr>` for a filter, empty for `null`, `None` when it cannot
/// be lifted.
fn filter_suffix(filter: Option<&Value>) -> Option<String> {
    match filter {
        None | Some(Value::Null) => Some(String::new()),
        Some(value) => Some(format!(" where {}", expr(&dal::lift(value)?))),
    }
}

/// A `do notify …` line for a notifier binding, `do raw { … }` otherwise
/// (the trigger implied by the transition, the id when it is implicit).
fn binding_source(binding: &Value, implicit_id: &str) -> String {
    if let Some(notify) = notify_sugar(binding, implicit_id) {
        return notify;
    }
    let mut drop = vec!["trigger"];
    if binding.get("binding_id").and_then(Value::as_str) == Some(implicit_id) {
        drop.push("binding_id");
    }
    format!("do raw {}", json_without(binding, &drop))
}

/// `do notify <who> "<message>"` for a binding exactly in the shape the
/// emitter writes for `do notify` (the implicit id, one email recipient),
/// or `None`.
fn notify_sugar(binding: &Value, implicit_id: &str) -> Option<String> {
    let map = binding.as_object()?;
    if map.len() != 4
        || map.get("binding_id")?.as_str()? != implicit_id
        || map.get("primitive")?.as_str()? != "fastyoke.notifier"
    {
        return None;
    }
    let config = map.get("config")?.as_object()?;
    if config.len() != 3 || config.get("channel")?.as_str()? != "email" {
        return None;
    }
    let [recipient] = config.get("to")?.as_array()?.as_slice() else {
        return None;
    };
    let recipient = recipient.as_str()?;
    let who = match recipient
        .strip_prefix("{{")
        .and_then(|r| r.strip_suffix("}}"))
    {
        Some("me") => Expr::Me,
        Some(field) => Expr::Field(field.split('.').map(str::to_owned).collect()),
        None => Expr::Lit(Lit::Str(recipient.to_owned())),
    };
    let message = config.get("body_template")?.as_str()?;
    Some(format!("do notify {} {}", expr(&who), quote(message)))
}

/// Keeps the `path` printer imported here referenced; never called.
#[allow(dead_code)]
fn unused_path(p: &[String]) -> String {
    path(p)
}
