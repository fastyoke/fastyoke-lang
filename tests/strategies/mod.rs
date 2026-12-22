// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Proptest strategies for the laws: random bytes and
//! token soup for totality, random well-formed documents for the round
//! trip, random edit sequences for preservation.

// A source generator appends formatted pieces; the allocation lints do
// not make test data clearer.
#![allow(clippy::format_push_string, clippy::format_collect)]

use proptest::prelude::*;

use fastyoke_lang::EditOp;

const WORDS: &[&str] = &[
    "app",
    "entity",
    "page",
    "nav",
    "home",
    "workflow",
    "initial",
    "states",
    "terminal",
    "requires",
    "when",
    "guard",
    "do",
    "and",
    "or",
    "not",
    "in",
    "like",
    "is",
    "null",
    "true",
    "false",
    "this",
    "me",
    "where",
    "from",
    "select",
    "sort",
    "limit",
    "list",
    "board",
    "field",
    "related",
    "jobs",
    "action",
    "stat",
    "chart",
    "block",
    "json",
    "seed",
    "query",
    "script",
    "rule",
    "use",
    "data",
    "contribute",
    "bridge",
    "raw",
    "if",
    "for",
    "Lead",
    "company",
    "owner",
    "x",
    "y",
    "lead-detail",
    "`sort`",
    "#4f46e5",
    "#pin",
    "90d",
    "\"str\"",
    "\"\"\"raw\"\"\"",
    "1",
    "2.5",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ",",
    ":",
    "=",
    "==",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "+",
    "-",
    "*",
    "/",
    ".",
    "->",
    "//c",
    "/*c*/",
];

/// A sequence of grammar tokens with random separators: the shapes a
/// parser is most likely to trip on.
pub(crate) fn token_soup() -> impl Strategy<Value = String> {
    prop::collection::vec(
        (
            prop::sample::select(WORDS),
            prop::sample::select(&[" ", "\n", "  ", "\n\n", ""][..]),
        ),
        0..40,
    )
    .prop_map(|pairs| {
        pairs
            .into_iter()
            .map(|(w, sep)| format!("{w}{sep}"))
            .collect()
    })
}

fn name(prefix: &'static str, n: usize) -> impl Strategy<Value = String> {
    (0..n).prop_map(move |i| format!("{prefix}{i}"))
}

fn state_names() -> impl Strategy<Value = Vec<String>> {
    (2usize..5).prop_map(|n| (0..n).map(|i| format!("S{i}")).collect())
}

fn field_type() -> impl Strategy<Value = String> {
    prop::sample::select(
        &[
            "text",
            "longtext",
            "number",
            "boolean",
            "date",
            "datetime",
            "file",
            "json",
            "money USD",
            "enum a, b",
            "text required",
            "text pii",
            "number hidden",
            "text label \"L\"",
            "number validate f0 > 0 \"m\"",
        ][..],
    )
    .prop_map(str::to_owned)
}

fn guard(fields: usize) -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        name("f", fields).prop_map(|f| format!(" requires {f}")),
        name("f", fields).prop_map(|f| format!(" when {f} > 1")),
        name("f", fields).prop_map(|f| format!(" when {f} == \"x\" and not {f}")),
        name("f", fields)
            .prop_map(|f| format!(" when count(Note where lead == this) >= 1 and {f} is not null")),
    ]
}

fn effect(entities: usize) -> impl Strategy<Value = String> {
    prop_oneof![
        name("E", entities).prop_map(|e| format!("do spawn {e} from this")),
        name("E", entities).prop_map(|e| format!("do append {e} {{ owner: this, note: \"n\" }}")),
        Just("do notify f0 \"hello\"".to_owned()),
        Just("do webhook \"hook\"".to_owned()),
        name("E", entities).prop_map(|e| format!("do update {e} set f0 = 1 where f0 == 0")),
    ]
}

/// The effects an `sla` block accepts: engine actions only, since a breach
/// is swept rather than fired by a transition a binding could trigger on.
fn sla_effect(entities: usize) -> impl Strategy<Value = String> {
    prop_oneof![
        Just("do webhook \"hook\"".to_owned()),
        name("E", entities).prop_map(|e| format!("do spawn {e} from this")),
        name("E", entities).prop_map(|e| format!("do update {e} set f0 = 1 where f0 == 0")),
    ]
}

/// `state <S0> [color …] [sla … [{ do … }]]` — the decoration of the first
/// state, which `state_names` never makes terminal.
fn state_decoration(states: &[String], entities: usize) -> impl Strategy<Value = String> {
    let first = states.first().cloned().unwrap_or_default();
    (0usize..4, sla_effect(entities)).prop_map(move |(shape, effect)| match shape {
        1 => format!("    state {first} color #4f46e5\n"),
        2 => format!("    state {first} sla 30m\n"),
        3 => format!("    state {first} color \"#4f46e5\" sla 2d {{\n      {effect}\n    }}\n"),
        _ => String::new(),
    })
}

fn transition(
    states: Vec<String>,
    fields: usize,
    entities: usize,
    index: usize,
) -> impl Strategy<Value = String> {
    let n = states.len();
    (
        0..n,
        0..n,
        guard(fields),
        prop::collection::vec(effect(entities), 0..3),
        any::<bool>(),
    )
        .prop_map(move |(from, to, guard, effects, signature)| {
            let from = states.get(from).cloned().unwrap_or_default();
            let to = states.get(to).cloned().unwrap_or_default();
            let signature = if signature { " signature" } else { "" };
            let mut line = format!("    ev{index}: {from} -> {to}{guard}{signature}");
            if !effects.is_empty() {
                line.push_str(" {\n");
                for e in effects {
                    line.push_str(&format!("      {e}\n"));
                }
                line.push_str("    }");
            }
            line
        })
}

fn entity(index: usize, entities: usize) -> impl Strategy<Value = String> {
    (
        prop::collection::vec(field_type(), 1..4),
        state_names(),
        0usize..3,
        any::<bool>(),
    )
        .prop_flat_map(move |(fields, states, transitions, ledger)| {
            let field_count = fields.len();
            let states_for = states.clone();
            (
                Just(fields),
                Just(states.clone()),
                Just(ledger),
                (0..transitions)
                    .map(|i| transition(states_for.clone(), field_count, entities, i))
                    .collect::<Vec<_>>(),
                state_decoration(&states, entities),
            )
        })
        .prop_map(move |(fields, states, ledger, transitions, decoration)| {
            let mut out = format!(
                "entity E{index}{} {{\n",
                if ledger { " ledger" } else { "" }
            );
            for (i, ty) in fields.iter().enumerate() {
                out.push_str(&format!("  f{i}: {ty}\n"));
            }
            out.push_str("\n  workflow {\n");
            out.push_str(&format!(
                "    initial {}\n",
                states.first().cloned().unwrap_or_default()
            ));
            out.push_str(&format!("    states {}\n", states.join(", ")));
            out.push_str(&format!(
                "    terminal {}\n",
                states.last().cloned().unwrap_or_default()
            ));
            out.push_str(&decoration);
            for t in transitions {
                out.push_str(&t);
                out.push('\n');
            }
            out.push_str("  }\n}\n");
            out
        })
}

fn block(entities: usize) -> impl Strategy<Value = String> {
    prop_oneof![
        name("E", entities).prop_map(|e| format!("  list {e} columns [f0] size 5 search off")),
        name("E", entities).prop_map(|e| format!("  board {e} summary [f0]")),
        name("E", entities).prop_map(|e| format!("  stat \"n\" = count({e} where f0 == \"x\")")),
        Just("  block heading { text: \"Hi\", level: 1 }".to_owned()),
        Just("  json { type: \"paragraph\", text: \"p\" }".to_owned()),
        name("E", entities).prop_map(|e| format!("  list {e} #pinned columns [f0]")),
        // view elements on a page (view design §5)
        Just("  text \"hi\" style muted".to_owned()),
        Just("  image \"u\" alt \"a\" when true".to_owned()),
        Just("  card title \"T\" {\n    text \"x\" format number\n  } when true".to_owned()),
        Just("  columns {\n    column {\n      text \"a\"\n    }\n    column {}\n  }".to_owned()),
        Just("  tabs {\n    tab \"A\" {\n      badge \"b\" colour by enum\n    }\n  }".to_owned()),
        name("E", entities).prop_map(|e| {
            format!("  each x in {e} where f0 != \"z\" sort f0 desc limit 2 layout grid {{\n    text x.f0 style strong\n    badge x.f0 colour by state when x.f0 != null\n  }}")
        }),
    ]
}

fn page(index: usize, entities: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(block(entities), 0..4).prop_map(move |blocks| {
        let mut out = format!("page p{index} \"Page {index}\" list {{\n");
        for b in blocks {
            out.push_str(&b);
            out.push('\n');
        }
        out.push_str("}\n");
        out
    })
}

/// A random well-formed document: it compiles by construction, so it is
/// a valid input to the round-trip law.
pub(crate) fn document() -> impl Strategy<Value = String> {
    (1usize..4, 0usize..3, any::<bool>(), any::<bool>(), any::<bool>()).prop_flat_map(|(entities, pages, seed, query, view)| {
        (
            (0..entities).map(|i| entity(i, entities)).collect::<Vec<_>>(),
            (0..pages).map(|i| page(i, entities)).collect::<Vec<_>>(),
            Just(seed),
            Just(query),
            Just(view),
        )
            .prop_map(move |(entities_src, pages_src, seed, query, view)| {
                let mut out = String::from("app random \"Random\" {\n  tagline \"r\"\n  category \"Test\"\n  icon dice\n}\n\n");
                for e in &entities_src {
                    out.push_str(e);
                    out.push('\n');
                }
                for p in &pages_src {
                    out.push_str(p);
                    out.push('\n');
                }
                if view {
                    // A view over the first entity, mounted per row of an `each`
                    // on its own page and for `this` on a detail page.
                    out.push_str("view v0 (e: E0) {\n  card title e.f0 {\n    text \"F: \" + e.f0 style muted\n    badge e.f0 colour by state\n  } when e.f0 != null\n}\n\n");
                    out.push_str("page pv \"V\" list {\n  each x in E0 limit 3 layout list {\n    use v0 (x)\n  }\n}\n\npage pd detail E0 {\n  use v0 (this)\n}\n\n");
                }
                if pages > 0 || view {
                    let mut slugs: Vec<String> = (0..pages).map(|i| format!("p{i}")).collect();
                    if view {
                        slugs.push("pv".to_owned());
                        slugs.push("pd".to_owned());
                    }
                    let home = slugs.first().cloned().unwrap_or_default();
                    out.push_str(&format!("nav [{}]\nhome {home}\n\n", slugs.join(", ")));
                }
                if query {
                    out.push_str("query q(who: text) = select f0 from E0 where f0 == who sort f0 desc limit 5\n\n");
                }
                if seed {
                    out.push_str("seed demo {\n  E0 first { f0: \"a\" } state S0\n  E0 { f0: \"b\" }\n}\n");
                }
                out
            })
    })
}

/// A random edit op over the names a document of [`document`] uses.
/// Ops that miss their target are fine: the law only speaks about ops
/// that apply.
#[allow(clippy::too_many_lines)]
pub(crate) fn edit_op() -> impl Strategy<Value = EditOp> {
    let board = || name("E", 3);
    let state = || name("S", 5);
    let event = || name("ev", 3);
    let page = || name("p", 3);
    let field = || name("f", 3);
    prop_oneof![
        (board(), name("N", 3), prop::option::of(state()))
            .prop_map(|(board, name, after)| EditOp::AddState { board, name, after }),
        (board(), state(), name("R", 3)).prop_map(|(board, from, to)| EditOp::RenameState {
            board,
            from,
            to
        }),
        (board(), state()).prop_map(|(board, name)| EditOp::DeleteState { board, name }),
        (
            board(),
            name("ev", 6),
            prop::collection::vec(state(), 1..3),
            state()
        )
            .prop_map(|(board, event, from, to)| EditOp::AddTransition {
                board,
                event,
                from,
                to,
                after: None
            }),
        (board(), event(), state()).prop_map(|(board, event, to)| EditOp::RepointTransition {
            board,
            event,
            from: None,
            to: Some(to)
        }),
        (board(), event()).prop_map(|(board, event)| EditOp::DeleteTransition { board, event }),
        (board(), event()).prop_map(|(board, event)| EditOp::SetGuard {
            board,
            event,
            guard: fastyoke_lang::edit::GuardOp::Requires {
                fields: vec!["f0".to_owned()]
            }
        }),
        (board(), event()).prop_map(|(board, event)| EditOp::SetGuard {
            board,
            event,
            guard: fastyoke_lang::edit::GuardOp::Clear
        }),
        (board(), event()).prop_map(|(board, event)| EditOp::AddEffect {
            board,
            event,
            line: "do webhook \"w\"".to_owned()
        }),
        (board(), event(), 0usize..3).prop_map(|(board, event, index)| EditOp::RemoveEffect {
            board,
            event,
            index
        }),
        (board(), event(), 0usize..3, 0usize..3).prop_map(|(board, event, from, to)| {
            EditOp::MoveEffect {
                board,
                event,
                from,
                to,
            }
        }),
        name("scr", 3).prop_map(|name| EditOp::AddScript {
            name,
            kind: "process".to_owned(),
            grants: vec!["read".to_owned()],
            source: "export function run(input) { return input; }".to_owned(),
        }),
        name("New", 3).prop_map(|name| EditOp::AddEntity { name, after: None }),
        (board(), name("Renamed", 3)).prop_map(|(from, to)| EditOp::RenameEntity { from, to }),
        board().prop_map(|name| EditOp::DeleteEntity { name }),
        (board(), name("g", 3)).prop_map(|(entity, field)| EditOp::AddField {
            entity,
            line: format!("{field}: text"),
            after: None
        }),
        (board(), field(), name("rf", 3)).prop_map(|(entity, from, to)| EditOp::RenameField {
            entity,
            from,
            to,
            boards: vec![],
        }),
        (board(), field()).prop_map(|(entity, name)| EditOp::DeleteField {
            entity,
            name,
            boards: vec![],
        }),
        (name("q", 3), prop::option::of(board())).prop_map(|(slug, entity)| EditOp::AddPage {
            slug,
            kind: "list".to_owned(),
            title: None,
            entity
        }),
        (page(), prop::option::of(page()))
            .prop_map(|(slug, before)| EditOp::MovePage { slug, before }),
        page().prop_map(|slug| EditOp::DeletePage { slug }),
        (page(), prop::option::of(0usize..4)).prop_map(|(page, index)| EditOp::AddBlock {
            page,
            line: "jobs".to_owned(),
            index
        }),
        (page(), 0usize..4).prop_map(|(page, index)| EditOp::SetBlockConfigKey {
            page,
            index,
            key: "k".to_owned(),
            value: serde_json::json!(1)
        }),
        (page(), 0usize..4, 0usize..4).prop_map(|(page, from, to)| EditOp::MoveBlock {
            page,
            from,
            to
        }),
        (page(), 0usize..4).prop_map(|(page, index)| EditOp::DeleteBlock { page, index }),
        prop::collection::vec(page(), 0..3).prop_map(|slugs| EditOp::SetNav { slugs }),
        Just(EditOp::AddSeedRow {
            line: "E0 extra { f0: \"z\" }".to_owned()
        }),
        Just(EditOp::AddQuery {
            source: "query added = select * from E0".to_owned()
        }),
        Just(EditOp::RenameQuery {
            from: "q".to_owned(),
            to: "renamed".to_owned()
        }),
        Just(EditOp::DeleteQuery {
            name: "q".to_owned()
        }),
        // The canvas vocabulary. `AddWorkflow` also targets
        // the entities `AddEntity` may have added earlier in a sequence,
        // since every generated entity already has a workflow.
        (prop_oneof![name("E", 3), name("New", 3)], state())
            .prop_map(|(entity, initial)| EditOp::AddWorkflow { entity, initial }),
        (board(), state()).prop_map(|(board, state)| EditOp::SetInitial { board, state }),
        (board(), state(), any::<bool>()).prop_map(|(board, state, terminal)| {
            EditOp::SetTerminal {
                board,
                state,
                terminal,
            }
        }),
        (board(), event(), name("renamed", 3)).prop_map(|(board, event, new_event)| {
            EditOp::RenameTransition {
                board,
                event,
                from: None,
                new_event,
            }
        }),
        (
            board(),
            prop::option::of(Just("Thing".to_owned())),
            prop::option::of(Just("Things".to_owned()))
        )
            .prop_map(|(entity, singular, plural)| EditOp::SetAliases {
                entity,
                singular,
                plural
            }),
        prop::sample::select(vec![
            ("name", serde_json::json!("N")),
            ("slug", serde_json::json!("acme.x")),
            ("slug", serde_json::json!("fastyoke.crm")),
            ("version", serde_json::json!(7)),
            ("version", serde_json::json!(1)),
            ("tagline", serde_json::json!("t2")),
            ("tagline", serde_json::Value::Null),
            ("category", serde_json::json!("c")),
            ("icon", serde_json::json!("box")),
            ("icon", serde_json::json!("")),
            ("industries", serde_json::json!(["a", "b"])),
            ("authors", serde_json::json!([])),
            (
                "tier",
                serde_json::json!({ "kind": "paid", "stripe_price": "PRICE_X" })
            ),
            (
                "brand",
                serde_json::json!({ "primary": "#010203", "accent": "#040506", "mode": "system" })
            ),
            ("classification", serde_json::json!("engine_backed")),
        ])
        .prop_map(|(key, value)| EditOp::SetAppField {
            key: key.to_owned(),
            value
        }),
        (
            page(),
            prop::collection::vec(
                prop::sample::select(vec![
                    serde_json::json!({
                        "id": "x", "type": "entity_job_list", "config": { "schema_id": "" }
                    }),
                    serde_json::json!({ "type": "heading", "config": { "text": "Hi" } }),
                ]),
                0..3
            )
        )
            .prop_map(|(slug, blocks)| EditOp::SetPageBlocks { slug, blocks }),
        name("c", 3).prop_map(|slug| EditOp::AddCustomPage {
            slug,
            title: "T".to_owned(),
            ext_id: "acme.x".to_owned(),
            path: "/x".to_owned()
        }),
        (page(), prop::sample::select(vec!["", "T"])).prop_map(|(slug, title)| {
            EditOp::SetPageTitle {
                slug,
                title: title.to_owned(),
            }
        }),
        // Element-grained ops (tree-editor plan, Task 3).
        (
            page(),
            prop::collection::vec(0usize..3, 0..2),
            prop::option::of(0usize..3)
        )
            .prop_map(|(scope, parent, index)| EditOp::AddElement {
                scope,
                parent,
                index,
                line: "field company".to_owned(),
            },),
        (
            page(),
            prop::collection::vec(0usize..3, 1..3),
            prop::collection::vec(0usize..3, 1..3),
        )
            .prop_map(|(scope, from, to)| EditOp::MoveElement { scope, from, to }),
        (page(), prop::collection::vec(0usize..3, 1..3))
            .prop_map(|(scope, path)| EditOp::DeleteElement { scope, path }),
        (
            page(),
            prop::collection::vec(0usize..3, 1..3),
            prop::sample::select(vec![
                ("label", serde_json::json!("L")),
                ("label", serde_json::Value::Null),
                ("page_size", serde_json::json!(7)),
                ("columns", serde_json::json!(["company"])),
                ("default_sort_field", serde_json::json!("company")),
                ("text", serde_json::json!("Hello")),
                ("level", serde_json::json!(2)),
                ("layout", serde_json::json!("table")),
            ]),
            any::<bool>(),
        )
            .prop_map(
                |(scope, path, (key, value), convert)| EditOp::SetElementProp {
                    scope,
                    path,
                    key: key.to_owned(),
                    value,
                    convert,
                }
            ),
        (page(), prop::collection::vec(0usize..3, 1..3)).prop_map(|(scope, path)| {
            EditOp::WrapElement {
                scope,
                path,
                head: "section \"Group\"".to_owned(),
            }
        }),
        (page(), prop::collection::vec(0usize..3, 1..3))
            .prop_map(|(scope, path)| EditOp::UnwrapElement { scope, path }),
        (
            page(),
            prop::collection::vec(0usize..3, 1..3),
            name("pin", 3)
        )
            .prop_map(|(scope, path, id)| EditOp::PinElementId { scope, path, id },),
        (page(), prop::collection::vec(0usize..3, 1..3)).prop_map(|(scope, path)| {
            EditOp::Batch {
                ops: vec![
                    EditOp::PinElementId {
                        scope: scope.clone(),
                        path: path.clone(),
                        id: "b1".to_owned(),
                    },
                    EditOp::DeleteElement { scope, path },
                ],
            }
        }),
    ]
}

/// A random document plus a random sequence of ops to apply to it.
pub(crate) fn edits() -> impl Strategy<Value = (String, Vec<EditOp>)> {
    (document(), prop::collection::vec(edit_op(), 1..6))
}
