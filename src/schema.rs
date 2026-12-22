// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The property schema (committed at [`SCHEMA_PATH`]) that the Studio's
//! visual builder reads: every element head, its subject, its option words
//! with their kinds and config keys, its slots; the declaration heads; the
//! effect verbs; the field types. Rendered from the crate's own tables so the
//! Studio inspector, the reference and the compiler cannot disagree — a
//! control exists only where a table row does. A test compares the
//! committed file with [`json()`]; the ignored test
//! `tests::regenerate_schema` rewrites it.

use serde_json::{json, Map, Value};

use crate::keywords::CONTEXTUAL_GROUPS;
use crate::tables::{self, EffectTarget, Placement, PropKind};
use crate::LANGUAGE_VERSION;

/// Where the committed schema lives, relative to the repository root.
pub const SCHEMA_PATH: &str = "docs/yoke-language/schema.json";

/// The command that rewrites the committed schema.
pub const REGENERATE: &str =
    "cargo test -p fastyoke-lang --lib schema::tests::regenerate_schema -- --ignored";

/// The declaration heads and what each declares; rendered as the schema's
/// `declarations` object.
pub const DECLARATIONS: &[(&str, &str)] = &[
    ("app", "The app: slug, name, catalog metadata, brand."),
    (
        "entity",
        "A record type: its fields, and its workflow when it has one.",
    ),
    (
        "workflow",
        "An entity's state machine: states, transitions, guards, effects.",
    ),
    ("page", "A list, detail or custom page of blocks."),
    ("nav", "The order of pages in the navigation."),
    ("home", "The landing page."),
    ("query", "A named DAL query with parameters."),
    ("rule", "A named predicate or computation."),
    (
        "script",
        "A sandboxed script: guard, extension, transform, action, compute or process.",
    ),
    ("seed", "Rows installed with the app."),
    (
        "contribute",
        "Blocks added to another app's detail template.",
    ),
    ("bridge", "A paired-listing link between two entities."),
    (
        "view",
        "A named, parameterised projection of one record or query row onto an element tree, mounted with `use`.",
    ),
];

/// Render the schema.
#[must_use]
pub fn json() -> Value {
    json!({
        "version": LANGUAGE_VERSION,
        "elements": elements(),
        "declarations": declarations(),
        "effects": effects(),
        "types": types(),
    })
}

/// The schema as the committed file holds it: pretty JSON with sorted
/// keys (`serde_json` maps sort by default) and a trailing newline.
#[must_use]
pub fn text() -> String {
    let mut out = serde_json::to_string_pretty(&json()).unwrap_or_default();
    out.push('\n');
    out
}

/// The schema's spelling of a block placement.
fn placement(placement: Placement) -> &'static str {
    match placement {
        Placement::List => "list",
        Placement::Detail => "detail",
        Placement::Both => "both",
    }
}

/// One property spec: `name`, `kind`, the first config key as
/// `config_key` (empty when there is none), every key as `config_keys` when
/// there are several, `options` for enum and boolean kinds (`on`/`off`),
/// and `doc`.
fn prop(name: &str, kind: PropKind, config_keys: &[&str], doc: &str) -> Value {
    let mut spec = Map::new();
    spec.insert("name".into(), json!(name));
    spec.insert("kind".into(), json!(kind.name()));
    spec.insert(
        "config_key".into(),
        json!(config_keys.first().copied().unwrap_or("")),
    );
    if config_keys.len() > 1 {
        spec.insert("config_keys".into(), json!(config_keys));
    }
    match kind {
        PropKind::Enum(words) => {
            spec.insert("options".into(), json!(words));
        }
        PropKind::Bool => {
            spec.insert("options".into(), json!(["on", "off"]));
        }
        _ => {}
    }
    spec.insert("doc".into(), json!(doc));
    Value::Object(spec)
}

/// The `elements` object: one entry per block sugar head (its block type,
/// placement, optional subject, props in option order, slots, and doc), plus
/// the generic `block` head that takes a type and a whole config.
fn elements() -> Value {
    let mut out = Map::new();
    for row in tables::BLOCK_SUGAR {
        let mut spec = Map::new();
        spec.insert("head".into(), json!(row.keyword));
        spec.insert("block_type".into(), json!(row.block_type));
        spec.insert("placement".into(), json!(placement(row.placement)));
        if let Some(subject) = row.subject {
            spec.insert(
                "subject".into(),
                prop(
                    "subject",
                    subject.kind,
                    &[subject.config_key],
                    "The head's argument.",
                ),
            );
        }
        let props: Vec<Value> = tables::block_options(row.keyword)
            .map(|option| prop(option.word, option.kind, option.config_keys, option.doc))
            .collect();
        spec.insert("props".into(), Value::Array(props));
        if !row.slots.is_empty() {
            let slots: Vec<Value> = row
                .slots
                .iter()
                .map(|(key, shape)| json!({ "key": key, "shape": shape.name() }))
                .collect();
            spec.insert("slots".into(), Value::Array(slots));
        }
        spec.insert("gate".into(), json!(false));
        spec.insert("doc".into(), json!(row.doc));
        out.insert(row.keyword.to_owned(), Value::Object(spec));
    }
    out.insert(
        "block".to_owned(),
        json!({
            "head": "block",
            "block_type": null,
            "placement": "both",
            "subject": prop("subject", PropKind::Word, &["type"], "The block type (`custom:<id>` for an extension's)."),
            "props": [prop("config", PropKind::Json, &["config"], "The block's whole config.")],
            "gate": false,
            "doc": "Any block by its compiled type; the form every block has when no sugar covers its keys."
        }),
    );
    Value::Object(out)
}

/// The `declarations` object, keyed by head, built from [`DECLARATIONS`].
fn declarations() -> Value {
    let mut out = Map::new();
    for (head, doc) in DECLARATIONS {
        out.insert((*head).to_owned(), json!({ "head": head, "doc": doc }));
    }
    Value::Object(out)
}

/// The `effects` object: per verb, the action type or primitive slug it
/// targets and whether it carries a DAL statement.
fn effects() -> Value {
    let mut out = Map::new();
    for row in tables::EFFECTS {
        let target = match row.target {
            EffectTarget::Action { action_type } => json!({ "action_type": action_type }),
            EffectTarget::Primitive { slug } => json!({ "primitive": slug }),
        };
        out.insert(
            row.verb.to_owned(),
            json!({ "verb": row.verb, "target": target, "statement_shaped": row.statement_shaped }),
        );
    }
    Value::Object(out)
}

/// The field type words, from the `field types` contextual group; empty if
/// that group is missing.
fn types() -> Value {
    let words = CONTEXTUAL_GROUPS
        .iter()
        .find(|(group, _)| *group == "field types")
        .map(|(_, words)| *words)
        .unwrap_or_default();
    json!(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(fastyoke_monorepo)]
    const COMMITTED: &str = include_str!("../../../docs/yoke-language/schema.json");

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn schema_is_current() {
        assert_eq!(
            text().trim(),
            COMMITTED.trim(),
            "{SCHEMA_PATH} is stale; regenerate with: {REGENERATE}"
        );
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes the committed schema; run on demand only"]
    fn regenerate_schema() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/yoke-language/schema.json"
        );
        let written = std::fs::write(path, text());
        assert!(written.is_ok(), "write {path}: {written:?}");
        eprintln!("wrote {path}");
    }

    #[test]
    fn every_sugar_head_is_an_element_with_its_options_in_order() {
        let schema = json();
        for row in tables::BLOCK_SUGAR {
            let element = schema
                .pointer(&format!("/elements/{}", row.keyword))
                .and_then(Value::as_object);
            assert!(element.is_some(), "no element for {}", row.keyword);
            let names: Vec<&str> = element
                .and_then(|e| e.get("props"))
                .and_then(Value::as_array)
                .map(|props| {
                    props
                        .iter()
                        .filter_map(|p| p.get("name").and_then(Value::as_str))
                        .collect()
                })
                .unwrap_or_default();
            assert_eq!(
                names, row.options,
                "props of `{}` are out of order",
                row.keyword
            );
            assert_eq!(
                element.and_then(|e| e.get("block_type")),
                Some(&json!(row.block_type))
            );
            assert_eq!(
                element
                    .and_then(|e| e.get("subject"))
                    .is_some_and(Value::is_object),
                row.subject.is_some()
            );
        }
        assert_eq!(
            schema.pointer("/elements/block/block_type"),
            Some(&Value::Null)
        );
    }

    #[test]
    fn declarations_are_reserved_words_and_types_are_the_field_types() {
        let schema = json();
        for (head, _) in DECLARATIONS {
            assert!(
                crate::keywords::is_reserved(head) || *head == "home",
                "declaration head `{head}` is not a reserved word"
            );
            assert!(schema
                .pointer(&format!("/declarations/{head}"))
                .is_some_and(Value::is_object));
        }
        let types = schema
            .pointer("/types")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or_default();
        assert!(
            types >= 10,
            "expected the field-type vocabulary, got {types} words"
        );
        assert_eq!(schema.pointer("/types/0"), Some(&json!("text")));
    }

    #[test]
    fn every_effect_verb_is_listed() {
        let schema = json();
        for row in tables::EFFECTS {
            assert!(
                schema
                    .pointer(&format!("/effects/{}", row.verb))
                    .is_some_and(Value::is_object),
                "no effect for {}",
                row.verb
            );
        }
    }
}
