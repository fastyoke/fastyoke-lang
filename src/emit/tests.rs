// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The sample app compiles to the pinned shapes, and every
//! construct the emitter cannot lower is a `compile/*` error with a span.

use serde_json::{json, Value};

use crate::compiled::CompiledDoc;
use crate::fixtures::{compile_src, SAMPLE_APP};

fn errors_of(src: &str) -> Vec<(String, crate::Span)> {
    match crate::compile(&crate::parse(src)) {
        Ok(_) => Vec::new(),
        Err(report) => report
            .errors
            .into_iter()
            .map(|d| (d.code, d.span))
            .collect(),
    }
}

fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

const APP: &str = "app t \"T\" {}\n";

#[test]
fn the_spec_example_compiles_to_the_pinned_shapes() -> Result<(), String> {
    let doc = compile_src(SAMPLE_APP)?;
    let qualify = doc
        .boards
        .first()
        .and_then(|b| b.transitions.get(1))
        .ok_or("no qualify")?;
    assert_eq!(
        to_value(qualify),
        json!({
            "event": "qualify", "from": "Contacted", "to": "Qualified",
            "guard": { "kind": "json_logic", "!!": [{ "var": "company" }] }
        })
    );
    let open_leads = doc.queries.first().ok_or("no query")?;
    assert_eq!(
        to_value(open_leads),
        json!({ "name": "open_leads", "params": [{ "name": "who", "type": "text" }],
          "stmt": { "Select": {
            "from": { "Entity": { "name": "Lead" } },
            "projections": [ { "Col": { "source": 0, "path": { "TopLevel": "company" } } },
                             { "Col": { "source": 0, "path": { "TopLevel": "mrr" } } } ],
            "joins": [], "group_by": [], "having": null,
            "filter": { "BinOp": [ "And",
              { "BinOp": [ "Ne", { "Col": { "source": 0, "path": { "TopLevel": "state" } } }, { "Literal": { "String": "Converted" } } ] },
              { "BinOp": [ "Eq", { "Col": { "source": 0, "path": { "TopLevel": "owner" } } }, { "Param": "who" } ] } ] },
            "order": [ [ { "source": 0, "path": { "TopLevel": "mrr" } }, "Desc" ] ],
            "limit": 50, "offset": null } } })
    );
    let payment = doc.entities.get(1).ok_or("no Payment")?;
    assert_eq!(
        to_value(payment),
        json!({ "name": "Payment", "kind": "ledger",
          "fields": [ { "key": "amount", "type": "money", "currency": "USD" },
                      { "key": "method", "type": "enum", "options": ["cash", "card", "ach"] },
                      { "key": "order",  "type": "relationship", "entity": "Order" } ] })
    );
    Ok(())
}

#[test]
fn the_spec_example_effects_pages_and_seed() -> Result<(), String> {
    let doc = compile_src(SAMPLE_APP)?;
    let board = doc.boards.first().ok_or("no board")?;
    assert_eq!(board.transitions.len(), 6, "disqualify has two sources");
    let convert = board
        .transitions
        .iter()
        .find(|t| t.event == "convert")
        .ok_or("no convert")?;
    assert_eq!(
        convert.actions,
        vec![
            json!({ "action_type": "BATCH_SPAWN", "payload_template": { "schema_id": "", "schema_name": "Opportunity", "from": "this" } }),
            json!({ "action_type": "DAL_EXEC", "payload_template": { "Insert": { "into": { "name": "Activity" },
                "rows": [[ ["lead", { "Param": "this" }], ["subject", { "Literal": { "String": "Converted" } }] ]] } } }),
        ]
    );
    assert_eq!(
        doc.primitive_bindings,
        vec![
            json!({ "binding_id": "Lead.convert.0", "primitive": "fastyoke.notifier",
            "trigger": { "kind": "on_transition", "board": "Lead", "event": "convert" },
            "config": { "channel": "email", "to": ["{{owner}}"], "body_template": "Lead converted" } })
        ]
    );
    let touch = board
        .transitions
        .iter()
        .find(|t| t.event == "touch")
        .ok_or("no touch")?;
    assert_eq!(
        touch.guard,
        Some(json!({ "kind": "json_logic", "<": [{ "var": "turn_count" }, 40] }))
    );
    assert_eq!(doc.meta.slug, "fastyoke.crm");
    assert_eq!(doc.meta.spec_version, "1.1");
    assert_eq!(to_value(&doc.tier), json!({ "kind": "free" }));
    assert_eq!(
        to_value(&doc.branding),
        json!({ "primary": "#4f46e5", "accent": null, "mode": "system" })
    );
    let dashboard = doc.pages.first().ok_or("no page")?;
    let types: Vec<&str> = dashboard
        .blocks
        .iter()
        .filter_map(|b| b.get("type")?.as_str())
        .collect();
    assert_eq!(types, ["job_list", "entity_list", "stat", "entity_list"]);
    assert_eq!(doc.navigation, vec!["dashboard", "lead-detail"]);
    assert_eq!(doc.home.as_deref(), Some("dashboard"));
    assert_eq!(doc.contributions.len(), 1);
    assert_eq!(doc.rules.first().map(|r| r.kind.as_str()), Some("decision"));
    assert_eq!(
        doc.scripts.first().map(|s| s.grants.clone()),
        Some(vec!["write".to_owned(), "fsm".to_owned()])
    );
    let seed = doc.seed.as_ref().ok_or("no seed")?;
    assert_eq!(seed.class.as_deref(), Some("demo"));
    assert_eq!(
        seed.entities.get("Activity"),
        Some(&vec![
            json!({ "id": "a1", "lead": "lead1", "subject": "Intro call" })
        ])
    );
    assert_eq!(seed.jobs.len(), 2);
    assert_eq!(
        seed.jobs.first(),
        Some(
            &json!({ "id": "lead1-job", "schema_name": "Lead", "current_state": "Contacted", "context_record_id": "lead1" })
        )
    );
    Ok(())
}

#[test]
fn unknown_state_reports_the_token_span() {
    let src = "app t \"T\" {}\nentity X { workflow { initial New states New, Done\n go: New -> Nowhere } }";
    let errors = errors_of(src);
    let (code, span) = errors.first().cloned().unwrap_or_default();
    assert_eq!(code, "compile/unknown-state");
    assert_eq!(src.get(span.start..span.end), Some("Nowhere"));
}

#[test]
fn implicit_ids_are_stable_and_position_sensitive() -> Result<(), String> {
    let a = compile_src(&format!(
        "{APP}page p list {{ list Lead\n stat \"n\" = count(Lead) }}"
    ))?;
    let b = compile_src(&format!(
        "{APP}page p list {{ list Lead\n stat \"n\" = count(Lead) }}"
    ))?;
    let moved = compile_src(&format!(
        "{APP}page p list {{ stat \"n\" = count(Lead)\n list Lead }}"
    ))?;
    let pinned = compile_src(&format!(
        "{APP}page p list {{ stat \"n\" = count(Lead)\n list Lead #leads }}"
    ))?;
    let id = |doc: &CompiledDoc, index: usize| -> Option<String> {
        doc.pages
            .first()?
            .blocks
            .get(index)?
            .get("id")?
            .as_str()
            .map(str::to_owned)
    };
    assert_eq!(id(&a, 0), id(&b, 0), "same source, same id");
    assert_ne!(id(&a, 0), id(&moved, 1), "a moved block gets another id");
    assert_eq!(
        id(&pinned, 1).as_deref(),
        Some("leads"),
        "a pinned block keeps its id"
    );
    Ok(())
}

#[test]
fn the_ledger_and_inventory_builtins_are_read_only() {
    for word in [
        "gl_journal_entries",
        "gl_journal_lines",
        "inventory_movements",
        "inventory_stock",
    ] {
        for effect in [
            format!("do update {word} set x = 1"),
            format!("do delete {word} where id == \"x\""),
        ] {
            let errors = errors_of(&format!(
                "{APP}entity Lead {{ workflow {{ initial A states A go: A -> A {{ {effect} }} }} }}"
            ));
            assert_eq!(
                errors.first().map(|(c, _)| c.as_str()),
                Some("compile/select-on-write-target-builtin"),
                "{effect}"
            );
        }
    }
}

#[test]
fn update_without_where_compiles_but_builtins_are_read_only() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}entity Lead {{ owner: text workflow {{ initial A states A go: A -> A {{ do update Lead set owner = \"x\" }} }} }}"
    ))?;
    let action = doc
        .boards
        .first()
        .and_then(|b| b.transitions.first())
        .and_then(|t| t.actions.first())
        .ok_or("no action")?;
    assert_eq!(
        action,
        &json!({ "action_type": "DAL_EXEC", "payload_template": { "Update": { "target": { "name": "Lead" },
            "set": [["owner", { "Literal": { "String": "x" } }]], "filter": null } } })
    );
    let errors = errors_of(&format!(
        "{APP}entity Lead {{ workflow {{ initial A states A go: A -> A {{ do update jobs set x = 1 }} }} }}"
    ));
    assert_eq!(
        errors.first().map(|(c, _)| c.as_str()),
        Some("compile/select-on-write-target-builtin")
    );
    Ok(())
}

#[test]
fn every_unresolved_reference_is_a_compile_error() {
    let cases = [
        (format!("{APP}nav [nowhere]"), "compile/unknown-page"),
        (format!("{APP}home nowhere"), "compile/unknown-page"),
        (format!("{APP}page p list {{ list from nope }}"), "compile/unknown-query"),
        (format!("{APP}query q(a: text) = select * from L\npage p list {{ list from q }}"), "compile/param-unbound"),
        (format!("{APP}query q = select * from L\npage p list {{ list from q(x: 1) }}"), "compile/param-unknown"),
        (format!("{APP}page p detail L {{ action \"x\" script nope }}"), "compile/unknown-script"),
        (format!("{APP}page p detail Nope {{}}"), "compile/unknown-entity"),
        (format!("{APP}entity L {{ workflow {{ initial A states A go: A -> A {{ do transition L.nope }} }} }}"), "compile/unknown-event"),
        (format!("{APP}page p detail L {{ related X where a == b }}"), "compile/related-where-shape"),
        (format!("{APP}page p detail L {{ action \"x\" event go visible when count(X) > 1 }}"), "compile/set-expression-in-browser-position"),
        (format!("{APP}page p list {{ board L search on }}"), "compile/block-option"),
        (format!("{APP}entity L {{ workflow {{ initial A states A go: A -> A when true }} }}"), "compile/guard-shape"),
        (format!("{APP}entity L {{ workflow {{ initial A states A go: A -> A when a like \"x\" }} }}"), "compile/not-in-jsonlogic"),
        (format!("{APP}entity L {{ workflow {{ initial A states A go: A -> A {{ do notify 1 \"m\" }} }} }}"), "compile/notify-recipient"),
        (format!("{APP}entity L {{ workflow {{ initial A states A go: A -> A {{ do raw {{ nope: 1 }} }} }} }}"), "compile/effect-shape"),
        (format!("{APP}seed demo {{ L a {{ x: this }} }}"), "compile/seed-value"),
        (format!("{APP}entity L {{ workflow {{ initial A states A }} }}\nseed demo {{ L a {{}} state Nope }}"), "compile/unknown-state"),
        (format!("{APP}entity L {{ a: computed money USD = 1 }}"), "compile/computed-type"),
        (format!("{APP}entity L {{ n: sequence scoped by nope }}"), "compile/sequence-scope"),
        (format!("{APP}entity L {{ n: sequence scoped by n }}"), "compile/sequence-scope"),
        (format!("{APP}entity L {{ n: sequence required }}"), "compile/sequence-modifier"),
        (format!("{APP}entity L {{ n: sequence validate n > 0 \"positive\" }}"), "compile/sequence-modifier"),
    ];
    for (src, code) in cases {
        let errors = errors_of(&src);
        assert!(errors.iter().any(|(c, _)| c == code), "{src}: {errors:?}");
    }
}

#[test]
fn effects_and_bindings_take_their_table_shapes() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}script s action from \"s.js\"\nentity L {{ workflow {{ initial A states A\n go: A -> A {{
            do delete L where a == 1
            do transition L.go where b == 2
            do spawn L
            do webhook \"hook\"
            do run script s
            do algorithm tsp_route
            do recompute Balance
            do notify \"ops@example.com\" \"hi\"
            do notify me \"me\"
            do schedule \"0 * * * *\" {{ fire: {{ kind: \"transition\" }} }}
            do raw {{ action_type: \"CUSTOM\", payload_template: {{ a: 1 }} }}
            do raw {{ primitive: \"fastyoke.sla_timer\", config: {{}} }}
        }} }} }}"
    ))?;
    let transition = doc
        .boards
        .first()
        .and_then(|b| b.transitions.first())
        .ok_or("no transition")?;
    let types: Vec<&str> = transition
        .actions
        .iter()
        .filter_map(|a| a.get("action_type")?.as_str())
        .collect();
    assert_eq!(
        types,
        [
            "DAL_EXEC",
            "DAL_EXEC",
            "BATCH_SPAWN",
            "WEBHOOK",
            "WASM_EXECUTE",
            "ALGORITHM_EXECUTE",
            "ROLLUP_RECOMPUTE",
            "CUSTOM"
        ]
    );
    assert_eq!(
        transition.actions.get(1),
        Some(
            &json!({ "action_type": "DAL_EXEC", "payload_template": { "FsmFire": { "entity": "L", "id": null, "event": "go", "payload": null,
            "where": { "BinOp": ["Eq", { "Col": { "source": 0, "path": { "TopLevel": "b" } } }, { "Literal": { "Integer": 2 } }] } } } })
        )
    );
    let ids: Vec<&str> = doc
        .primitive_bindings
        .iter()
        .filter_map(|b| b.get("binding_id")?.as_str())
        .collect();
    assert_eq!(ids, ["L.go.0", "L.go.1", "L.go.2", "L.go.3"]);
    assert_eq!(
        doc.primitive_bindings
            .get(1)
            .and_then(|b| b.pointer("/config/to")),
        Some(&json!(["{{me}}"]))
    );
    assert_eq!(
        doc.primitive_bindings.get(2).and_then(|b| b.get("trigger")),
        Some(&json!({ "kind": "on_schedule", "cron": "0 * * * *" }))
    );
    assert_eq!(
        doc.primitive_bindings.get(3).and_then(|b| b.get("trigger")),
        Some(&json!({ "kind": "on_transition", "board": "L", "event": "go" }))
    );
    Ok(())
}

#[test]
fn app_clause_fields_land_in_meta_branding_tier_and_catalog() -> Result<(), String> {
    let doc = compile_src(
        "/// The app.\napp `acme.tools` \"Tools\" {\n tagline \"t\" category \"c\" icon wrench industries [\"a\", \"b\"] authors [\"me\"]\n tier pro_trial 30d brand primary \"indigo\" accent #112233 mode dark spec 1.1 version 4 classification engine_backed recipe field-service\n engine { tables: [] } extra { future_x: true } bindings [{ primitive: \"p\", trigger: { kind: \"on_schedule\", cron: \"* * * * *\" }, config: {} }]\n catalog { kind app visibility public pricing recurring PRICE_X version \"1.0.1\" launch \"https://x\" owned [a, b] cap { jobs: 10 } }\n}",
    )?;
    assert_eq!(
        to_value(&doc.meta),
        json!({ "slug": "acme.tools", "name": "Tools", "tagline": "t", "category": "c", "industries": ["a", "b"], "icon": "wrench",
            "classification": "engine_backed", "authors": ["me"], "version": 4, "spec_version": "1.1" })
    );
    assert_eq!(
        to_value(&doc.tier),
        json!({ "kind": "pro_trial", "days": 30 })
    );
    assert_eq!(
        to_value(&doc.branding),
        json!({ "primary": "indigo", "accent": "#112233", "mode": "dark" })
    );
    assert_eq!(doc.recipe.as_deref(), Some("field-service"));
    assert_eq!(doc.engine, Some(json!({ "tables": [] })));
    assert_eq!(doc.extra.get("future_x"), Some(&json!(true)));
    assert_eq!(doc.primitive_bindings.len(), 1);
    assert_eq!(doc.comment.as_deref(), Some("The app."));
    assert_eq!(
        to_value(&doc.catalog),
        json!({ "kind": "app", "visibility": "public", "pricing": { "kind": "recurring", "price": "PRICE_X" },
            "free_cap": { "jobs": 10 }, "owned_schemas": ["a", "b"], "launch_url": "https://x", "version": "1.0.1" })
    );
    Ok(())
}

#[test]
fn logic_and_data_declarations_compile() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}rule hot predicate mrr > 100\nrule tier decision (w) {{ w > 10 -> \"a\" else \"b\" }}\nrule raw json {{ kind: \"custom\", body: {{ x: 1 }} }}
query q = dal {{ Select: {{ from: {{ Entity: {{ name: Lead }} }} }} }}
script inline compute using db read js \"\"\"export function run() {{}}\"\"\"
use extension acme.widget at page p path \"/w\"\nuse extension acme.other mount {{ slot: \"side\" }}\nuse extension acme.bare
page p list {{}}
data Lead {{ upsert email hide [ssn] filter \"Open\" \"status == 'open'\" }}
bridge Order from acme.ledger.Payment via order view history
seed starter requires acme.base {{ Lead {{ company: \"A\" }} job {{ id: \"j\", schema_name: \"Lead\", current_state: \"New\", context_record_id: \"lead-1\" }} }}"
    ))?;
    assert_eq!(
        to_value(&doc.rules),
        json!([
            { "name": "hot", "kind": "predicate", "body": { ">": [{ "var": "mrr" }, 100] } },
            { "name": "tier", "kind": "decision", "body": { "params": ["w"], "rows": [{ "when": { ">": [{ "var": "w" }, 10] }, "then": "a" }], "else": "b" } },
            { "name": "raw", "kind": "custom", "body": { "x": 1 } }
        ])
    );
    assert_eq!(
        doc.queries.first().map(|q| q.stmt.clone()),
        Some(json!({ "Select": { "from": { "Entity": { "name": "Lead" } } } }))
    );
    assert_eq!(
        to_value(&doc.scripts),
        json!([{ "name": "inline", "kind": "compute", "grants": ["read"], "source": "export function run() {}", "bundle_hash": null }])
    );
    assert_eq!(
        to_value(&doc.extensions),
        json!([
            { "extension_id": "acme.widget", "mount_at": { "page": "p", "path": "/w" } },
            { "extension_id": "acme.other", "mount_at": { "slot": "side" } },
            { "extension_id": "acme.bare", "mount_at": null }
        ])
    );
    assert_eq!(
        to_value(&doc.data_io),
        json!({ "per_entity": { "Lead": { "upsert_default_key": "email", "hidden_export_fields": ["ssn"],
        "export_quick_filters": [{ "label": "Open", "filter": "status == 'open'" }] } } })
    );
    assert_eq!(
        to_value(&doc.bridges),
        json!([{ "direction": "incoming", "paired_entity": "Payment", "link_field": "order", "view": "history",
        "entity": "Order", "paired_app": "acme.ledger" }])
    );
    assert_eq!(
        to_value(&doc.seed),
        json!({ "entities": { "Lead": [{ "id": "lead-1", "company": "A" }] },
        "jobs": [{ "id": "j", "schema_name": "Lead", "current_state": "New", "context_record_id": "lead-1" }], "class": "starter", "depends_on": "acme.base" })
    );
    Ok(())
}

#[test]
fn a_seed_row_named_after_its_literal_is_a_state_not_a_row_name() -> Result<(), String> {
    let src = "app s \"S\" {}\nentity Lead { workflow { initial New states New, Won } }\n\
               seed {\n  Lead { name: \"Sam\" } state New\n  Lead ann { name: \"Ann\" } state Won\n}\n";
    let doc = compile_src(src)?;
    let seed = doc.seed.as_ref().ok_or("no seed")?;
    let ids: Vec<&str> = seed
        .entities
        .get("Lead")
        .ok_or("no Lead rows")?
        .iter()
        .filter_map(|row| row.get("id")?.as_str())
        .collect();
    assert_eq!(ids, ["lead-1", "ann"]);
    let jobs: Vec<Value> = seed.jobs.clone();
    assert_eq!(
        jobs,
        [
            json!({"id": "lead-1-job", "schema_name": "Lead", "current_state": "New", "context_record_id": "lead-1"}),
            json!({"id": "ann-job", "schema_name": "Lead", "current_state": "Won", "context_record_id": "ann"}),
        ]
    );
    Ok(())
}

#[test]
fn a_backticked_app_name_is_the_slug_verbatim() -> Result<(), String> {
    assert_eq!(compile_src("app crm \"C\" {}")?.meta.slug, "fastyoke.crm");
    assert_eq!(
        compile_src("app `projects` \"P\" {}")?.meta.slug,
        "projects"
    );
    assert_eq!(
        compile_src("app `acme.crm` \"C\" {}")?.meta.slug,
        "acme.crm"
    );
    Ok(())
}

#[test]
fn a_bare_entity_keeps_its_item_and_a_workflow_only_one_does_not() -> Result<(), String> {
    let doc = compile_src(
        "app e \"E\" {}\nentity Customer {}\nentity Lead { workflow { initial New states New } }\n",
    )?;
    let names: Vec<&str> = doc.entities.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Customer"]);
    assert!(doc
        .entities
        .first()
        .is_some_and(|e| e.fields.is_empty() && e.kind.is_none()));
    assert_eq!(doc.boards.len(), 1);
    Ok(())
}

#[test]
fn a_catalog_price_constant_is_optional() -> Result<(), String> {
    let doc = compile_src("app a \"A\" { catalog { pricing one_time\n version \"1.0.0\" } }")?;
    let catalog = doc.catalog.as_ref().ok_or("no catalog")?;
    let pricing = catalog.pricing.as_ref().ok_or("no pricing")?;
    assert_eq!(
        (pricing.kind.as_str(), pricing.price.as_deref()),
        ("one_time", None)
    );
    assert_eq!(catalog.version.as_deref(), Some("1.0.0"));
    let priced = compile_src("app a \"A\" { catalog { pricing recurring PRICE_X } }")?;
    let price = priced.catalog.and_then(|c| c.pricing).and_then(|p| p.price);
    assert_eq!(price.as_deref(), Some("PRICE_X"));
    Ok(())
}

/// A sequence compiles to a number the platform issues, and its scope — when
/// it has one — is the only thing that distinguishes the two forms.
///
/// The unscoped form deliberately writes **no** `sequence` key rather than a
/// null one: a document says what it has, and a null scope would decompile
/// into a `scoped by` clause with nothing to name.
#[test]
fn a_sequence_carries_its_scope_and_nothing_else() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}entity Item {{ batch: text\n ordinal: sequence\n per_batch: sequence scoped by batch }}"
    ))?;
    let fields = &doc.entities.first().ok_or("no entity")?.fields;
    let plain = fields
        .iter()
        .find(|f| f.key == "ordinal")
        .ok_or("no ordinal")?;
    assert_eq!(plain.field_type, "sequence");
    assert!(
        plain.sequence.is_none(),
        "an unscoped sequence writes no key"
    );
    assert_eq!(
        to_value(plain),
        json!({ "key": "ordinal", "type": "sequence" })
    );

    let scoped = fields
        .iter()
        .find(|f| f.key == "per_batch")
        .ok_or("no per_batch")?;
    assert_eq!(
        to_value(scoped),
        json!({ "key": "per_batch", "type": "sequence", "sequence": { "scope": "batch" } })
    );
    Ok(())
}

/// The modifiers a sequence *does* admit are the ones that describe it
/// rather than police it.
#[test]
fn a_sequence_still_takes_the_presentation_modifiers() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}entity Item {{ ordinal: sequence label \"Ordinal\" help \"Issued on receipt\" hidden }}"
    ))?;
    let field = doc
        .entities
        .first()
        .and_then(|e| e.fields.first())
        .ok_or("no field")?;
    assert_eq!(field.label.as_deref(), Some("Ordinal"));
    assert_eq!(field.help.as_deref(), Some("Issued on receipt"));
    assert!(field.hidden);
    Ok(())
}

/// `readonly` compiles to a flag on the field, composes with the other
/// modifiers, and decompiles back to the same word.
#[test]
fn readonly_compiles_and_round_trips() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}entity Lead {{ score: number readonly label \"Score\"  note: text }}"
    ))?;
    let fields = &doc.entities.first().ok_or("no entity")?.fields;
    let score = fields.iter().find(|f| f.key == "score").ok_or("no score")?;
    let note = fields.iter().find(|f| f.key == "note").ok_or("no note")?;
    assert!(score.readonly);
    assert_eq!(score.label.as_deref(), Some("Score"));
    assert!(!note.readonly);
    let printed = crate::print(&crate::decompile(&doc));
    assert!(printed.contains("score: number readonly"), "{printed}");
    Ok(())
}

// ── views: the binder's and the emitter's rows ──

const VIEW_APP: &str = "app t \"T\" {}\nentity Lead { company: text  owner: text  boss: ref Lead }\nentity Activity { lead: ref Lead  subject: text }\nquery open_leads(who: text) = select company from Lead where owner == who\n";

fn view_errors(rest: &str) -> Vec<String> {
    errors_of(&format!("{VIEW_APP}{rest}"))
        .into_iter()
        .map(|(code, _)| code)
        .collect()
}

#[test]
fn views_compile_to_the_pinned_shapes() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{VIEW_APP}view lead-card (lead: Lead) {{\n  card title lead.company {{\n    text \"Owner: \" + lead.owner style muted when lead.owner != null\n    each a in Activity where lead == lead.id sort subject asc limit 3 {{\n      badge a.subject colour by state\n    }}\n    link \"Open\" to lead-detail (lead)\n  }}\n}}\npage lead-detail detail Lead {{\n  use lead-card (this)\n}}\npage dash \"D\" list {{\n  each row in open_leads(who: me) layout list {{\n    text row.company\n  }}\n}}\n"
    ))?;
    let view = doc.views.first().ok_or("no view")?;
    assert_eq!(
        to_value(&view.params),
        json!([{ "name": "lead", "kind": "entity", "of": "Lead" }])
    );
    let card = view.root.first().ok_or("no card")?;
    assert_eq!(card.pointer("/type"), Some(&json!("card")));
    assert_eq!(
        card.pointer("/config/title"),
        Some(&json!({ "var": "lead.company" }))
    );
    let text = card.pointer("/config/children/0/config").ok_or("no text")?;
    assert_eq!(
        text.get("value"),
        Some(&json!({ "cat": ["Owner: ", { "var": "lead.owner" }] }))
    );
    assert_eq!(text.get("style"), Some(&json!("muted")));
    assert_eq!(
        text.get("visible_when"),
        Some(&json!({ "!=": [{ "var": "lead.owner" }, null] }))
    );
    let each = card.pointer("/config/children/1/config").ok_or("no each")?;
    assert_eq!(each.get("var"), Some(&json!("a")));
    assert_eq!(each.get("param_paths"), Some(&json!(["lead.id"])));
    assert_eq!(
        each.pointer("/source/Select/filter"),
        Some(
            &json!({ "BinOp": ["Eq", { "Col": { "source": 0, "path": { "TopLevel": "lead" } } }, { "Param": "lead.id" }] })
        )
    );
    assert_eq!(each.pointer("/source/Select/limit"), Some(&json!(3)));
    let link = card.pointer("/config/children/2/config").ok_or("no link")?;
    assert_eq!(link.get("page"), Some(&json!("lead-detail")));
    assert_eq!(link.get("record"), Some(&json!({ "Param": "lead" })));
    let mount = doc
        .pages
        .first()
        .and_then(|p| p.blocks.first())
        .ok_or("no mount")?;
    assert_eq!(mount.pointer("/type"), Some(&json!("view")));
    assert_eq!(
        mount.pointer("/config/args"),
        Some(&json!({ "lead": { "Param": "this" } }))
    );
    let query_each = doc
        .pages
        .get(1)
        .and_then(|p| p.blocks.first())
        .ok_or("no each")?;
    assert_eq!(
        query_each.pointer("/config/query"),
        Some(&json!("open_leads"))
    );
    assert_eq!(
        query_each.pointer("/config/args/who"),
        Some(&json!({ "Param": "me" }))
    );
    Ok(())
}

#[test]
fn view_rows_report_what_the_scope_forbids() {
    let cases = [
        ("page p detail Lead {\n  use nope (this)\n}\n", "view/unknown-view"),
        ("view a (l: Lead) {\n  use b (l)\n}\nview b (l: Lead) {\n  use a (l)\n}\n", "view/recursive-use"),
        ("view a (l: Lead) {\n  text l.company\n}\npage p detail Lead {\n  use a (this, this)\n}\n", "view/arity"),
        ("view a (l: Lead) {\n  text l.company\n}\npage p detail Lead {\n  use a (nope: this)\n}\n", "view/arity"),
        ("view a (l: Lead) {\n  text l.company\n}\npage p detail Activity {\n  use a (this)\n}\n", "view/arg-type"),
        ("view a (r: open_leads) {\n  text r.company\n}\npage p detail Lead {\n  use a (this)\n}\n", "view/arg-type"),
        ("view a (l: Lead) {\n  text company\n}\n", "view/unbound-name"),
        ("view a (l: Lead) {\n  text this.company\n}\n", "view/unbound-name"),
        ("view a (l: Lead) {\n  text other.company\n}\n", "view/unbound-name"),
        ("view a (l: Lead) {\n  text l.boss.company\n}\n", "view/ref-traversal-in-browser"),
        ("view a (l: Lead) {\n  each x in l {\n    text x.company\n  }\n}\n", "view/each-over-record-local"),
        ("view a (l: Lead, m: Lead) {\n  related Activity where lead = this\n}\n", "page/block-placement"),
        ("view a (l: Nope) {\n  text l.company\n}\n", "compile/unknown-entity"),
        ("page p list {\n  use a (this)\n}\nview a (l: Lead) {\n  text l.company\n}\n", "view/arg-type"),
    ];
    for (src, code) in cases {
        let codes = view_errors(src);
        assert!(
            codes.iter().any(|c| c == code),
            "{src}: expected {code}, got {codes:?}"
        );
    }
    assert_eq!(
        view_errors("view a (l: Lead) {\n  text l.company style muted\n  card title l.owner {\n    badge l.company colour by enum\n  }\n}\npage p detail Lead {\n  use a (this)\n}\n"),
        Vec::<String>::new()
    );
}

const COMPONENT_APP: &str = "app pos \"POS\" {\n  tagline \"t\"\n  category \"Retail\"\n}\n\nentity Order {\n  customer: text\n  total: number\n\n  workflow {\n    initial Open\n    states Open, Paid\n    terminal Paid\n\n    pay: Open -> Paid\n  }\n}\n\n";

fn component_errors(rest: &str) -> Vec<String> {
    errors_of(&format!("{COMPONENT_APP}{rest}"))
        .into_iter()
        .map(|(code, _)| code)
        .collect()
}

#[test]
fn a_component_mount_compiles_to_the_custom_block_with_its_props() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{COMPONENT_APP}script checkout component props (order: Order, terminal: text required, mode: enum compact, full, dense: boolean, days: number) using sdk write, fsm from \"components/Checkout.tsx\"\n\npage order-detail detail Order {{\n  use checkout (order: this, terminal: \"front\", mode: compact, dense: true, days: 7)\n}}\n"
    ))?;
    let script = doc.scripts.first().ok_or("no script")?;
    assert_eq!(script.kind, "component");
    assert_eq!(script.grants, vec!["sdk:write", "sdk:fsm"]);
    assert_eq!(
        to_value(&script.props),
        json!([
            { "name": "order", "type": "entity", "entity": "Order" },
            { "name": "terminal", "type": "text", "required": true },
            { "name": "mode", "type": "enum", "options": ["compact", "full"] },
            { "name": "dense", "type": "boolean" },
            { "name": "days", "type": "number" }
        ])
    );
    let block = doc
        .pages
        .first()
        .and_then(|p| p.blocks.first())
        .ok_or("no block")?;
    assert_eq!(block.get("type"), Some(&json!("custom:pos.checkout")));
    assert_eq!(
        block.get("config"),
        Some(
            &json!({ "order": { "Param": "this" }, "terminal": "front", "mode": "compact", "dense": true, "days": 7 })
        )
    );
    Ok(())
}

#[test]
fn component_rows_report_what_the_grammar_and_the_scope_forbid() {
    let cases = [
        ("script c component using db read from \"c.tsx\"\n", "script/grant-kind"),
        ("script c compute using sdk read from \"c.js\"\n", "script/grant-kind"),
        ("script c compute props (a: text) from \"c.js\"\n", "script/grant-kind"),
        ("script c component from \"c.tsx\"\nview c (o: Order) {\n  text o.customer\n}\n", "script/duplicate-name"),
        ("script c component props (order: Order) from \"c.tsx\"\npage p detail Order {\n  use c (this, this)\n}\n", "view/arity"),
        ("script c component props (order: Order) from \"c.tsx\"\npage p detail Order {\n  use c (nope: this)\n}\n", "view/arity"),
        ("script c component props (t: text required) from \"c.tsx\"\npage p detail Order {\n  use c ()\n}\n", "view/arity"),
        ("script c component props (m: enum a, b) from \"c.tsx\"\npage p detail Order {\n  use c (m: zed)\n}\n", "view/arg-type"),
        ("script c component props (n: number) from \"c.tsx\"\npage p detail Order {\n  use c (n: \"x\")\n}\n", "view/arg-type"),
        ("script c component props (o: Order) from \"c.tsx\"\npage p list {\n  use c (this)\n}\n", "view/arg-type"),
        ("script c component props (o: Nope) from \"c.tsx\"\npage p detail Order {\n  use c (this)\n}\n", "compile/unknown-entity"),
    ];
    for (src, code) in cases {
        let codes = component_errors(src);
        assert!(
            codes.iter().any(|c| c == code),
            "{src}: expected {code}, got {codes:?}"
        );
    }
    let inline = crate::parse(&format!(
        "{COMPONENT_APP}script c component js \"\"\"x\"\"\"\n"
    ));
    assert!(
        inline
            .errors
            .iter()
            .any(|d| d.code == "syntax/component-inline"),
        "{:?}",
        inline.errors
    );
}

#[test]
fn an_spa_page_compiles_to_its_directory_and_grant() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{COMPONENT_APP}page console \"Console\" spa from \"console\" using sdk write, fsm {{}}\n\npage kiosk spa from \"./kiosk/\" {{}}\n\nview run-card (order: Order) {{\n  link \"Open\" to console ()\n}}\n\nnav [console, kiosk]\nhome console\n"
    ))?;
    let console = doc.pages.first().ok_or("no page")?;
    assert_eq!(console.kind, "spa");
    assert_eq!(console.spa_dir.as_deref(), Some("console/"));
    assert_eq!(console.grant, vec!["sdk:write", "sdk:fsm"]);
    assert!(console.ext_id.is_none() && console.ext_page_path.is_none());
    assert!(console.spa_files.is_empty());
    let kiosk = doc.pages.get(1).ok_or("no kiosk")?;
    assert_eq!(kiosk.spa_dir.as_deref(), Some("kiosk/"));
    assert!(kiosk.grant.is_empty());
    let json = to_value(kiosk);
    assert!(json.get("grant").is_none() && json.get("spa_files").is_none());
    assert_eq!(doc.home.as_deref(), Some("console"));
    Ok(())
}

#[test]
fn spa_page_rows_report_what_the_grammar_forbids() {
    let cases = [
        (
            "page c spa from \"c/\" {\n  text \"x\"\n}\n",
            "page/spa-body",
        ),
        ("page c spa from \"../c/\" {}\n", "page/spa-dir-shape"),
        ("page c spa from \"/c/\" {}\n", "page/spa-dir-shape"),
        (
            "page c spa from \"c/\" {}\npage d spa from \"c\" {}\n",
            "page/spa-dir-shape",
        ),
        (
            "page c spa from \"c/\" using db read {}\n",
            "script/grant-kind",
        ),
        (
            "page c spa from \"c/\" {}\npage o detail Order {\n  link \"Open\" to c (this)\n}\n",
            "page/spa-in-detail-nav",
        ),
    ];
    for (src, code) in cases {
        let codes = component_errors(src);
        assert!(
            codes.iter().any(|c| c == code),
            "{src}: expected {code}, got {codes:?}"
        );
    }
}

#[test]
fn state_color_sla_and_signature_compile() -> Result<(), String> {
    let src = r#"
app controlled "Controlled documents" {}
entity Document "Document" plural "Documents" {
  owner: text
  approver: text
  workflow {
    initial Draft
    states Draft, InReview, Approved
    terminal Approved
    state InReview color #f59e0b sla 48h {
      do webhook "review-overdue"
    }
    approve: InReview -> Approved requires approver signature
  }
}
"#;
    let doc = compile_src(src)?;
    let board = doc.boards.first().ok_or("no board")?;
    let review = board
        .states
        .iter()
        .find(|s| s.name == "InReview")
        .ok_or("InReview")?;
    assert_eq!(review.color.as_deref(), Some("#f59e0b"));
    let sla = review.sla.as_ref().ok_or("sla")?;
    assert_eq!(sla.threshold_secs, 48 * 3600);
    assert_eq!(sla.actions.len(), 1);
    let approve = board
        .transitions
        .iter()
        .find(|t| t.event == "approve")
        .ok_or("approve")?;
    assert!(approve.requires_signature);
    let printed = crate::print(&crate::decompile(&doc));
    let again = compile_src(&printed)?;
    assert_eq!(
        doc.canonical_json().map_err(|e| e.to_string())?,
        again.canonical_json().map_err(|e| e.to_string())?
    );
    Ok(())
}

#[test]
fn decorating_an_unknown_state_is_an_error() {
    let src = r#"
app t "T" {}
entity Item "Item" plural "Items" {
  workflow {
    initial Draft
    states Draft, Done
    state Missing color #000000
    go: Draft -> Done
  }
}
"#;
    let codes: Vec<String> = errors_of(src).into_iter().map(|(c, _)| c).collect();
    assert!(
        codes.iter().any(|c| c == "compile/unknown-state"),
        "{codes:?}"
    );
}

const HELPDESK: &str = r#"app helpdesk "Helpdesk" {
  tagline "Support tickets"
}
entity Ticket "Ticket" plural "Tickets" {
  subject: text label "Subject"
  status:  enum paid, open
  workflow {
    initial InProgress
    states InProgress, Done
  }
}
seed {
  Ticket t1 { subject: "Secret seed subject" } state InProgress
}
"#;

fn strings_of(src: &str, listing: &str) -> Result<crate::keys::MessageKeys, String> {
    let doc = compile_src(src)?;
    Ok(crate::keys::message_keys(&doc, listing))
}

#[test]
fn field_label_key_uses_the_listing() -> Result<(), String> {
    let keys = strings_of(HELPDESK, "fastyoke.helpdesk")?;
    let hit = keys
        .strings
        .iter()
        .find(|s| s.key == "yoke.fastyoke.helpdesk.entity.Ticket.field.subject.label")
        .ok_or("missing subject label")?;
    assert_eq!(hit.value, "Subject");
    Ok(())
}

#[test]
fn enum_option_key_humanizes_and_keeps_the_stored_value() -> Result<(), String> {
    let doc = compile_src(HELPDESK)?;
    let keys = crate::keys::message_keys(&doc, "fastyoke.helpdesk");
    let hit = keys
        .strings
        .iter()
        .find(|s| s.key == "yoke.fastyoke.helpdesk.entity.Ticket.field.status.option.paid")
        .ok_or("missing paid option")?;
    assert_eq!(hit.value, "Paid");
    let stored = doc
        .entities
        .iter()
        .find(|e| e.name == "Ticket")
        .and_then(|e| e.fields.iter().find(|f| f.key == "status"))
        .ok_or("missing status field")?;
    assert!(stored.options.iter().any(|o| o == "paid"));
    Ok(())
}

#[test]
fn state_key_humanizes_the_identifier() -> Result<(), String> {
    let keys = strings_of(HELPDESK, "fastyoke.helpdesk")?;
    let hit = keys
        .strings
        .iter()
        .find(|s| s.key == "yoke.fastyoke.helpdesk.entity.Ticket.state.InProgress")
        .ok_or("missing state")?;
    assert_eq!(hit.value, "In progress");
    Ok(())
}

#[test]
fn seed_row_values_are_not_keys() -> Result<(), String> {
    let keys = strings_of(HELPDESK, "fastyoke.helpdesk")?;
    assert!(keys
        .strings
        .iter()
        .all(|s| s.value != "Secret seed subject" && !s.key.contains("t1")));
    Ok(())
}

#[test]
fn decompile_omits_message_key_and_round_trips() -> Result<(), String> {
    let src = "app helpdesk \"Helpdesk\" {\n  extra { listing: \"fastyoke.helpdesk\" }\n}\nentity Ticket {\n  subject: text label \"Subject\"\n}\n";
    let doc = compile_src(src)?;
    let printed = crate::print(&crate::decompile(&doc));
    assert!(
        !printed.contains("message_key"),
        "decompile printed the key:\n{printed}"
    );
    let again = compile_src(&printed)?;
    let expected = doc.canonical_json().map_err(|e| e.to_string())?;
    let got = again.canonical_json().map_err(|e| e.to_string())?;
    assert_eq!(expected, got);
    let key = doc
        .entities
        .iter()
        .find(|e| e.name == "Ticket")
        .and_then(|e| e.fields.iter().find(|f| f.key == "subject"))
        .and_then(|f| f.message_key.clone())
        .ok_or("compile did not stamp the field key")?;
    assert_eq!(
        key,
        "yoke.fastyoke.helpdesk.entity.Ticket.field.subject.label"
    );
    Ok(())
}

#[test]
fn a_draft_without_a_listing_is_not_stamped() -> Result<(), String> {
    let doc = compile_src(HELPDESK)?;
    assert!(doc
        .entities
        .iter()
        .flat_map(|e| &e.fields)
        .all(|f| f.message_key.is_none()));
    let keys = crate::keys::message_keys(&doc, "tenant.fastyoke.helpdesk");
    assert!(keys.strings.iter().any(|s| {
        s.key == "yoke.tenant.fastyoke.helpdesk.entity.Ticket.field.subject.label"
            && s.value == "Subject"
    }));
    Ok(())
}

#[test]
fn an_unanchored_block_warns() -> Result<(), String> {
    let src = "app t \"T\" {}\nentity Ticket {\n  subject: text\n  workflow { initial Open states Open }\n}\npage d \"Detail\" detail Ticket {\n  section \"Details\" {\n    field subject\n  }\n}\n";
    let doc = compile_src(src)?;
    let keys = crate::keys::message_keys(&doc, "fastyoke.t");
    assert!(
        keys.warnings
            .iter()
            .any(|d| d.code == "compile/unstable-message-key"),
        "expected an unstable-anchor warning, got {:?}",
        keys.warnings
    );
    assert!(keys.strings.iter().any(|s| s.key.contains("ordinal-")));
    Ok(())
}

#[test]
fn shared_anchors_use_the_pinned_id_and_tabs_use_the_child_block() -> Result<(), String> {
    let src = "\
app t \"T\" {}
entity Job {
  name: text
  workflow { initial Open states Open }
}
page jobs \"Jobs\" list {
  list Job #l1 label \"All jobs\"
  board Job #j1 label \"Board\"
}
page tabs \"Tabs\" list {
  block tab_container #t1 { tabs: [{ blocks: [{ config: { label: \"Jobs\", schema_name: \"job_lifecycle\" }, id: \"jb\", type: \"job_list\" }], label: \"Board\" }, { blocks: [{ config: { entity_name: \"Job\", label: \"Rows\" }, id: \"jt\", type: \"entity_list\" }], label: \"Table\" }] }
}
";
    let doc = compile_src(src)?;
    let keys = crate::keys::message_keys(&doc, "fastyoke.t");
    assert!(keys.warnings.is_empty(), "warnings: {:?}", keys.warnings);
    let values: std::collections::BTreeMap<_, _> = keys
        .strings
        .iter()
        .map(|row| (row.key.as_str(), row.value.as_str()))
        .collect();
    assert_eq!(
        values.get("yoke.fastyoke.t.page.jobs.l1.label"),
        Some(&"All jobs")
    );
    assert_eq!(
        values.get("yoke.fastyoke.t.page.jobs.j1.label"),
        Some(&"Board")
    );
    assert_eq!(
        values.get("yoke.fastyoke.t.page.tabs.tab-jb.label"),
        Some(&"Board")
    );
    assert_eq!(
        values.get("yoke.fastyoke.t.page.tabs.tab-jt.label"),
        Some(&"Table")
    );
    assert_eq!(
        values.get("yoke.fastyoke.t.page.tabs.job_lifecycle.label"),
        Some(&"Jobs")
    );
    assert_eq!(
        values.get("yoke.fastyoke.t.page.tabs.Job.label"),
        Some(&"Rows")
    );
    assert!(keys.strings.iter().all(|row| !row.key.contains("ordinal-")));
    Ok(())
}

#[test]
fn a_component_type_does_not_leak_into_the_next_block() -> Result<(), String> {
    // `when` with no expression: the parser reports it, and the gate's
    // `?` exits without an emitter error. Emit the tree anyway to see
    // that the component's block type stays with its own block.
    let src = format!(
        "{COMPONENT_APP}script checkout component props (order: Order) from \"c.tsx\"\n\npage order-detail detail Order {{\n  section \"s\" {{\n    use checkout (order: this) when\n  }}\n  text \"after\"\n}}\n"
    );
    let parsed = crate::parse(&src);
    let bound = crate::bind::bind_with(&parsed.cst, &[]).map_err(|r| format!("{:?}", r.errors))?;
    let mut emitter = super::Emitter::new(&bound.symbols);
    for decl in bound.root.child_nodes() {
        if decl.kind() == crate::cst::SyntaxKind::PageDecl {
            emitter.page_decl(decl);
        }
    }
    let blocks = &emitter.pages.first().ok_or("no page")?.blocks;
    let types: Vec<Value> = blocks
        .iter()
        .filter_map(|b| b.get("type").cloned())
        .collect();
    assert!(
        !types
            .iter()
            .any(|t| t.as_str().is_some_and(|s| s.starts_with("custom:"))),
        "no emitted block may carry the dropped component's type: {types:?}"
    );
    assert!(emitter.block_type_override.is_none());
    Ok(())
}

#[test]
fn a_block_size_past_u64_is_reported_not_dropped() {
    let src = "app t \"T\" {}\nentity Lead {\n  company: text\n}\npage p list {\n  list Lead size 99999999999999999999999\n}\n";
    let errors = errors_of(src);
    let start = src.find("9999").unwrap_or(0);
    assert_eq!(
        errors,
        vec![(
            "compile/int-out-of-range".to_owned(),
            crate::Span::new(start, start + 23)
        )]
    );
}

/// A trailing `when` on a `json` block lands in its `config.visible_when`,
/// as on a `block`, instead of being dropped; an element given two gates
/// (an option or literal key plus a trailing `when`) is reported.
#[test]
fn a_json_block_takes_its_trailing_gate_and_two_gates_are_reported() -> Result<(), String> {
    let app = "app g \"G\" {\n  category \"Test\"\n}\n\nentity Order {\n  amount: number\n}\n\npage dash list Order {\n";
    let doc = compile_src(&format!(
        "{app}  json {{ \"type\": \"heading\", \"config\": {{ \"text\": \"Hi\" }} }} when amount > 0\n  json {{ \"type\": \"divider\" }} when amount > 1\n}}\n"
    ))?;
    let value = serde_json::to_value(&doc).map_err(|e| e.to_string())?;
    let blocks = &value["pages"][0]["blocks"];
    assert_eq!(blocks[0]["config"]["text"], "Hi");
    assert_eq!(
        blocks[0]["config"]["visible_when"],
        json!({ ">": [{ "var": "amount" }, 0] })
    );
    assert_eq!(
        blocks[1]["config"]["visible_when"],
        json!({ ">": [{ "var": "amount" }, 1] })
    );
    for twice in [
        "  json { \"type\": \"heading\", \"config\": { \"visible_when\": true } } when amount > 0\n",
        "  block heading { text: \"Hi\", visible_when: true } when amount > 0\n",
        "  action \"Win\" event win visible when amount > 0 when amount > 1\n",
        "  json { \"type\": \"heading\", \"config\": 3 } when amount > 0\n",
    ] {
        let err = compile_src(&format!("{app}{twice}}}\n"))
            .err()
            .unwrap_or_default();
        assert!(err.contains("compile/block-option"), "{twice}: {err}");
    }
    Ok(())
}

/// An `each … limit` past `u32` is reported like a `select`'s, instead of
/// compiling to an unlimited set.
#[test]
fn an_each_limit_past_u32_is_reported_not_dropped() -> Result<(), String> {
    let src = |limit: &str| {
        format!(
            "app g \"G\" {{\n  category \"Test\"\n}}\n\nentity Order {{\n  amount: number\n}}\n\npage dash list Order {{\n  each o in Order limit {limit} {{\n    text \"x\"\n  }}\n}}\n"
        )
    };
    let doc = compile_src(&src("5"))?;
    let value = serde_json::to_value(&doc).map_err(|e| e.to_string())?;
    assert!(
        value["pages"].to_string().contains("\"limit\":5"),
        "{}",
        value["pages"]
    );
    let err = compile_src(&src("99999999999")).err().unwrap_or_default();
    assert!(err.contains("compile/int-out-of-range"), "{err}");
    assert!(
        err.contains("`99999999999` is not a valid row count"),
        "{err}"
    );
    Ok(())
}

#[test]
fn a_labeled_multi_condition_guard_compiles_to_related_all() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}entity N {{ l: text }}\nentity L {{ workflow {{ initial A states A, B go: A -> B when count(N where l == this) >= 2 as \"Two notes\" and count(jobs where context_record_id == this) >= 1 }} }}"
    ))?;
    let guard = doc
        .boards
        .iter()
        .find(|b| b.entity_name == "L")
        .and_then(|b| b.transitions.first())
        .and_then(|t| t.guard.clone())
        .ok_or("no guard")?;
    assert_eq!(guard["kind"], "related_all");
    assert_eq!(guard["clauses"][0]["label"], "Two notes");
    assert_eq!(guard["clauses"][1]["source"], json!({ "builtin": "Jobs" }));
    Ok(())
}

#[test]
fn a_label_in_a_page_gate_is_refused() {
    let errors = errors_of(&format!(
        "{APP}entity L {{ x: number }}\npage p detail L {{ action \"x\" event go visible when x > 1 as \"big\" }}"
    ));
    assert!(
        errors.iter().any(|(c, _)| c == "compile/label-position"),
        "{errors:?}"
    );
}

#[test]
fn a_gate_over_another_entitys_lifecycle_compiles() -> Result<(), String> {
    let doc = compile_src(&format!(
        "{APP}entity Permit {{ run: text\n workflow {{ initial Pending states Pending, Approved approve: Pending -> Approved }} }}\n\
         entity BudgetLine {{ run: text amount: number }}\n\
         entity Run {{ name: text\n workflow {{ initial Planning states Planning, Executing\n\
         start: Planning -> Executing when count(jobs where current_state != \"Approved\" and context_record_id in (select id from Permit where run == this)) == 0 as \"Every permit is approved\" and count(BudgetLine where run == this) >= 1 as \"The budget has a line\" }} }}"
    ))?;
    let guard = doc
        .boards
        .iter()
        .find(|b| b.entity_name == "Run")
        .and_then(|b| b.transitions.first())
        .and_then(|t| t.guard.clone())
        .ok_or("no guard")?;
    assert_eq!(guard["kind"], "related_all");
    assert_eq!(guard["clauses"][0]["label"], "Every permit is approved");
    assert_eq!(
        guard["clauses"][1]["source"],
        json!({ "entity": "BudgetLine" })
    );
    Ok(())
}

#[test]
fn all_are_names_a_state_of_a_local_workflow() {
    let src = "app t \"T\" {}\nentity P { run: text workflow { initial Pending states Pending, Approved go: Pending -> Approved } }\nentity R { workflow { initial A states A, B go: A -> B when all P where run == this are Aproved } }";
    let errors = errors_of(src);
    let (code, span) = errors.first().cloned().unwrap_or_default();
    assert_eq!(code, "compile/unknown-state");
    assert_eq!(src.get(span.start..span.end), Some("Aproved"));

    // A known state compiles; another listing's entity isn't checked.
    let ok = "app t \"T\" {}\nentity P { run: text workflow { initial Pending states Pending, Approved go: Pending -> Approved } }\nentity R { workflow { initial A states A, B go: A -> B when all P where run == this are Approved and all task are Done } }";
    assert!(errors_of(ok).is_empty(), "{:?}", errors_of(ok));
}
