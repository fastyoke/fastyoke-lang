// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The decompiler prints sugar in the image and literals outside it, and
//! the round-trip law holds on the sample app and on the `corpus/hub`
//! conformance documents.

use serde_json::json;

#[cfg(fastyoke_monorepo)]
use crate::compiled::sort_keys;
use crate::compiled::CompiledDoc;
use crate::fixtures::{compile_src, SAMPLE_APP};

fn source_of(doc: &CompiledDoc) -> String {
    crate::print(&crate::decompile(doc))
}

fn round_trip(doc: &CompiledDoc) -> Result<String, String> {
    let source = source_of(doc);
    let again = compile_src(&source)
        .map_err(|e| format!("re-compile failed:\n{e}\n--- source ---\n{source}"))?;
    let expected = doc.canonical_json().map_err(|e| e.to_string())?;
    let got = again.canonical_json().map_err(|e| e.to_string())?;
    if expected != got {
        return Err(format!(
            "round trip differs\n--- source ---\n{source}\n--- expected ---\n{}\n--- got ---\n{}",
            serde_json::to_string_pretty(&expected).unwrap_or_default(),
            serde_json::to_string_pretty(&got).unwrap_or_default()
        ));
    }
    Ok(source)
}

#[test]
fn the_spec_example_round_trips() -> Result<(), String> {
    let doc = compile_src(SAMPLE_APP)?;
    let source = round_trip(&doc)?;
    for fragment in [
        "app crm \"Sales Pipeline\" {",
        "qualify:    Contacted -> Qualified requires company",
        "disqualify: Contacted, Qualified -> Disqualified",
        "touch:      Contacted -> Contacted when turn_count < 40",
        "do spawn Opportunity from this",
        "do append Activity { lead: this, subject: \"Converted\" }",
        "do notify owner \"Lead converted\"",
        "entity Payment ledger {",
        "entity OrderBalance rollup over Payment sum amount by order",
        "list Lead columns [company, owner, mrr] size 5 search off",
        "stat \"Open leads\" = count(Lead where state != \"Converted\")",
        "list from open_leads(who: me) columns [company, mrr]",
        "related Activity where lead = this columns [subject, occurred_at]",
        "action \"Refund\" script refund inputs (amount: number required) confirm \"Refund this order?\"",
        "query open_leads(who: text) = select company, mrr from Lead where state != \"Converted\" and owner == who sort mrr desc limit 50",
        "script refund action using db write, fsm from \"scripts/refund.js\"",
        "Lead lead1 { company: \"Acme\", owner: \"sam@example.com\" } state Contacted",
        "Activity a1 { lead: lead1, subject: \"Intro call\" }",
        "weight > 10 -> \"freight\"",
        "else \"letter\"",
    ] {
        assert!(source.contains(fragment), "missing {fragment:?} in:\n{source}");
    }
    Ok(())
}

#[cfg(fastyoke_monorepo)]
#[test]
fn hub_valid_cases_round_trip() -> Result<(), String> {
    for (name, value) in crate::fixtures::hub_corpus()? {
        if !name.starts_with("valid-") {
            continue;
        }
        let doc = CompiledDoc::from_value(value).map_err(|e| format!("{name}: {e}"))?;
        round_trip(&doc).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

#[test]
fn literal_forms_print_outside_the_image() -> Result<(), String> {
    let src = "app a \"A\" {}\nentity E { workflow { initial A states A\n go: A -> A guard jsonlogic { if: [true, 1, 2] }\n again: A -> A guard jsonlogic { kind: \"related_max\", entity: \"X\" } } }\npage p list { block entity_list { entity_name: \"Lead\", fixed_filter: { a: 1 } }\n list Lead columns [company] size 5 search off\n list Lead #leads\n json { type: \"heading\", text: \"Hi\" } }";
    let doc = compile_src(src)?;
    let source = round_trip(&doc)?;
    for fragment in [
        "go:    A -> A guard jsonlogic { if: [true, 1, 2] }",
        "again: A -> A guard jsonlogic { entity: \"X\", kind: \"related_max\" }",
        "block entity_list { entity_name: \"Lead\", fixed_filter: { a: 1 } }",
        "list Lead columns [company] size 5 search off",
        "list Lead #leads",
        "json { text: \"Hi\", type: \"heading\" }",
    ] {
        assert!(
            source.contains(fragment),
            "missing {fragment:?} in:\n{source}"
        );
    }
    assert!(
        !source.contains("list Lead columns [company] size 5 search off #"),
        "no pin for an implicit id"
    );
    Ok(())
}

#[test]
fn queries_outside_the_select_image_print_as_dal() -> Result<(), String> {
    let mut doc = compile_src("app a \"A\" {}\nquery q = select * from Lead")?;
    if let Some(query) = doc.queries.first_mut() {
        query.stmt = json!({ "Select": { "from": { "Entity": { "name": "Lead" } }, "projections": ["Star"], "joins": [{ "kind": "Inner" }],
            "filter": null, "group_by": [], "having": null, "order": [], "limit": null, "offset": null } });
    }
    let source = round_trip(&doc)?;
    assert!(source.contains("query q = dal {"), "{source}");
    Ok(())
}

#[cfg(fastyoke_monorepo)]
#[test]
fn formatting_is_idempotent_and_meaning_preserving() -> Result<(), String> {
    let mut sources = vec![SAMPLE_APP.to_owned()];
    for (_, value) in crate::fixtures::hub_corpus()? {
        let doc = CompiledDoc::from_value(value).map_err(|e| e.to_string())?;
        sources.push(crate::decompile::to_source(&doc));
    }
    for src in sources {
        let once = crate::fmt(&crate::parse(&src).cst);
        let twice = crate::fmt(&crate::parse(&once).cst);
        assert_eq!(once, twice, "fmt is not idempotent on:\n{src}");
    }
    let before = compile_src(SAMPLE_APP)?
        .canonical_json()
        .map_err(|e| e.to_string())?;
    let formatted = crate::fmt(&crate::parse(SAMPLE_APP).cst);
    let after = compile_src(&formatted)?
        .canonical_json()
        .map_err(|e| e.to_string())?;
    assert_eq!(sort_keys(before), sort_keys(after));
    Ok(())
}

#[test]
fn entities_print_in_an_order_both_sequences_agree_with() -> Result<(), String> {
    // `boards[]` and `entities[]` each carry half the declaration order.
    // Where a workflow-only entity precedes a fielded one, only `boards[]`
    // knows, and the decompiler must honour it for the round trip to hold;
    // where the two sequences leave an order open (a fielded-only entity
    // against a workflow-only one) either merge compiles to the same form.
    let determined = "app o \"O\" {}\nentity A { workflow { initial X states X } }\n\
                      entity B { f: text\n workflow { initial Y states Y } }\nentity C { g: text }\n";
    let doc = compile_src(determined)?;
    let printed = source_of(&doc);
    let order: Vec<&str> = printed
        .lines()
        .filter_map(|l| l.strip_prefix("entity "))
        .filter_map(|l| l.split(' ').next())
        .collect();
    assert_eq!(order, ["A", "B", "C"]);
    round_trip(&doc)?;
    for open in [
        "app o \"O\" {}\nentity B { f: text\n workflow { initial Y states Y } }\n\
         entity A { workflow { initial X states X } }\nentity C { g: text }\n",
        "app o \"O\" {}\nentity C { g: text }\nentity A { workflow { initial X states X } }\n\
         entity B { f: text\n workflow { initial Y states Y } }\n",
    ] {
        round_trip(&compile_src(open)?)?;
    }
    Ok(())
}

#[test]
fn seed_jobs_fold_into_their_rows_only_when_that_keeps_their_order() -> Result<(), String> {
    let head = "app s \"S\" {}\nentity Company { workflow { initial A states A } }\n\
                entity Lead { workflow { initial N states N } }\n";
    // Rows in alphabetical entity order: the fold reproduces the jobs order.
    let folded = compile_src(&format!(
        "{head}seed {{\n  Company {{ n: 2 }} state A\n  Lead {{ n: 1 }} state N\n}}\n"
    ))?;
    let printed = round_trip(&folded)?;
    assert!(
        printed.contains("} state A") && !printed.contains("job {"),
        "{printed}"
    );
    // Rows out of that order: folding would reorder the jobs, so they print
    // as `job` lines and the document still round-trips.
    let unfolded = compile_src(&format!(
        "{head}seed {{\n  Lead {{ n: 1 }} state N\n  Company {{ n: 2 }} state A\n}}\n"
    ))?;
    let printed = round_trip(&unfolded)?;
    assert!(
        printed.matches("job {").count() == 2 && !printed.contains(" state "),
        "{printed}"
    );
    Ok(())
}

/// The value each option word takes in a source, for the order test.
fn option_sample(word: &str) -> &'static str {
    match word {
        "columns" | "summary" => "[title]",
        "label" => "\"L\"",
        "size" => "5",
        "search" | "updated" => "on",
        "sort" => "title desc",
        "layout" | "display" | "kind" => "x",
        "hide" => "terminal",
        "sum" => "amount",
        "state" => "Open",
        "empty" => "\"E\"",
        "confirm" => "\"C\"",
        "help" => "\"H\"",
        "on" => "Ticket",
        "permission" => "a.b",
        "visible" | "enabled" => "when amount > 0",
        "style" => "muted",
        "format" => "money USD",
        "colour" => "by state",
        "alt" | "title" => "this.title",
        _ => "?",
    }
}

#[test]
fn options_print_in_each_heads_table_order() -> Result<(), String> {
    use crate::tables::{block_sugar, BLOCK_SUGAR};
    // Order is only observable with two options or more (`chart` has one).
    for sugar in BLOCK_SUGAR.iter().filter(|s| s.options.len() > 1) {
        // Write the options in reverse; the decompiler must print them in
        // the order the table lists.
        let reversed: Vec<String> = sugar
            .options
            .iter()
            .rev()
            .map(|w| format!("{w} {}", option_sample(w)))
            .collect();
        let (head, page) = match sugar.keyword {
            "list" => ("list Ticket", "page p \"P\" list Ticket"),
            "board" => ("board Ticket", "page p \"P\" list Ticket"),
            "field" => ("field title", "page p detail Ticket"),
            "related" => ("related Note where ticket = this", "page p detail Ticket"),
            "jobs" => ("jobs", "page p detail Ticket"),
            "action" => ("action \"Do\" event close", "page p detail Ticket"),
            "text" => ("text this.title", "page p detail Ticket"),
            "each" => ("each t in Ticket", "page p \"P\" list Ticket"),
            other => return Err(format!("no sample page for `{other}`")),
        };
        // A container head needs its body after the options.
        let body = if sugar.slots.is_empty() { "" } else { " {}" };
        let src = format!(
            "app t \"T\" {{\n  tagline \"t\"\n  category \"t\"\n  icon box\n}}\n\n\
             entity Ticket {{\n  title: text\n  amount: number\n\n  workflow {{\n    initial Open\n    \
             states Open, Closed\n    terminal Closed\n\n    close: Open -> Closed\n  }}\n}}\n\n\
             entity Note {{\n  body: text\n  amount: number\n  ticket: ref Ticket\n}}\n\n\
             {page} {{\n  {head} {}{body}\n}}\n",
            reversed.join(" ")
        );
        let doc = compile_src(&src).map_err(|e| format!("`{}`: {e}", sugar.keyword))?;
        let source = round_trip(&doc)?;
        let line = source
            .lines()
            .find(|l| l.trim_start().starts_with(sugar.keyword))
            .ok_or_else(|| format!("`{}`: no block line in\n{source}", sugar.keyword))?;
        let positions: Vec<usize> = sugar
            .options
            .iter()
            .map(|w| {
                line.find(&format!(" {w} "))
                    .ok_or_else(|| format!("`{}`: `{w}` missing from `{line}`", sugar.keyword))
            })
            .collect::<Result<_, _>>()?;
        assert!(
            positions.windows(2).all(|p| matches!(p, [a, b] if a < b)),
            "`{}` prints its options out of table order: {line}",
            sugar.keyword
        );
        assert!(block_sugar(sugar.keyword).is_some());
    }
    Ok(())
}

/// A threshold prints back in the largest whole unit that says it exactly,
/// so `48h` survives a round trip as `48h` and never as `172800s`.
#[test]
fn an_sla_threshold_prints_in_the_unit_that_says_it_exactly() -> Result<(), String> {
    let head = "app s \"S\" {}\n";
    for written in ["45s", "90m", "36h", "2d"] {
        let doc = compile_src(&format!(
            "{head}entity Doc {{ workflow {{ initial A states A, B terminal B \
             state A sla {written} go: A -> B }} }}\n"
        ))?;
        let printed = round_trip(&doc)?;
        assert!(
            printed.contains(&format!("state A sla {written}")),
            "{written} printed as {printed}"
        );
    }
    Ok(())
}

/// A signed edge keeps its marker, and grouping a multi-`from` edge never
/// merges a signed row with an unsigned one.
#[test]
fn a_signed_edge_keeps_its_marker_and_never_groups_with_an_unsigned_one() -> Result<(), String> {
    let doc = compile_src(
        "app s \"S\" {}\nentity Doc { workflow { initial A states A, B, C terminal C \
         sign: A, B -> C signature\n go: A -> B } }\n",
    )?;
    let printed = round_trip(&doc)?;
    assert!(printed.contains("sign: A, B -> C signature"), "{printed}");
    assert!(printed.contains("A -> B\n"), "{printed}");
    Ok(())
}

/// `by` is an actor list and prints as `by`. It does not become a guard.
/// `invariant` uses the expression grammar that already exists and prints
/// as the invariant. `implies` is not an operator.
#[test]
fn by_is_an_actor_list_and_an_invariant_prints_as_itself() -> Result<(), String> {
    let src = r#"
app claims "Claims" {
  tagline "Who may fire."
  category "Test"
  icon zap
}

entity WarrantyClaim "Warranty claim" plural "Warranty claims" {
  decision: enum approved, denied
  invariant: text

  workflow {
    initial Submitted
    states Submitted, InReview, Approved, Denied
    terminal Approved, Denied
    invariant decision == "approved" or decision == "denied"

    review:  Submitted -> InReview by Manager
    approve: InReview -> Approved when decision == "approved" by Manager, Auditor
    deny:    InReview -> Denied aside by Manager
  }

  invariant invariant != ""
}
"#;
    let doc = compile_src(src)?;
    let board = doc
        .boards
        .iter()
        .find(|b| b.entity_name == "WarrantyClaim")
        .ok_or("board")?;
    let review = board
        .transitions
        .iter()
        .find(|t| t.event == "review")
        .ok_or("review")?;
    assert!(review.guard.is_none(), "by is not a guard");
    assert_eq!(review.actors, ["Manager"]);
    let approve = board
        .transitions
        .iter()
        .find(|t| t.event == "approve")
        .ok_or("approve")?;
    let guard =
        serde_json::to_string(approve.guard.as_ref().ok_or("guard")?).map_err(|e| e.to_string())?;
    assert!(
        !guard.contains("Manager"),
        "by is not lowered into the guard: {guard}"
    );
    assert!(
        !guard.contains("Auditor"),
        "by is not lowered into the guard: {guard}"
    );
    assert_eq!(approve.actors, ["Manager", "Auditor"]);
    let deny = board
        .transitions
        .iter()
        .find(|t| t.event == "deny")
        .ok_or("deny")?;
    assert!(deny.aside);
    assert_eq!(deny.actors, ["Manager"]);
    assert_eq!(board.invariants.len(), 1);
    let entity = doc
        .entities
        .iter()
        .find(|e| e.name == "WarrantyClaim")
        .ok_or("entity")?;
    assert!(entity.fields.iter().any(|f| f.key == "invariant"));
    assert_eq!(entity.invariants.len(), 1);

    let printed = round_trip(&doc)?;
    assert!(
        printed.contains("Submitted -> InReview by Manager"),
        "{printed}"
    );
    assert!(
        printed.contains("when decision == \"approved\" by Manager, Auditor"),
        "{printed}"
    );
    assert!(printed.contains("Denied aside by Manager"), "{printed}");
    assert!(
        printed.contains("invariant decision == \"approved\" or decision == \"denied\""),
        "{printed}"
    );
    assert!(printed.contains("invariant invariant != \"\""), "{printed}");
    assert!(!printed.contains("implies"), "{printed}");

    let illegal =
        crate::parse("entity Note { invariant Approved implies decision == \"approved\" }\n");
    let reported = illegal
        .errors
        .iter()
        .map(|d| format!("{} {}", d.code, d.message))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        reported.contains("implies"),
        "implies is outside the expression grammar:\n{reported}"
    );
    Ok(())
}

// ── round-trip regressions ───────────────────────────────────────────

/// Compile `src`, apply `edit` to its compiled JSON, and read it back.
/// Replace the value at JSON pointer `at` in `v`; a pointer that names
/// nothing leaves `v` as it was.
fn set_at(v: &mut serde_json::Value, at: &str, new: serde_json::Value) {
    if let Some(slot) = v.pointer_mut(at) {
        *slot = new;
    }
}

fn doc_with(src: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Result<CompiledDoc, String> {
    let mut value = serde_json::to_value(compile_src(src)?).map_err(|e| e.to_string())?;
    edit(&mut value);
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// A document the source cannot express must never decompile to source
/// that compiles to something else: re-compiling it has to fail.
fn refuses_to_recompile(doc: &CompiledDoc) -> Result<(), String> {
    match compile_src(&source_of(doc)) {
        Err(_) => Ok(()),
        Ok(_) => Err(format!(
            "decompiled source compiled; expected a refusal:\n{}",
            source_of(doc)
        )),
    }
}

const RT_APP: &str = "app rt \"Round trip\" {\n  category \"Test\"\n}\n\n";

#[test]
fn an_entity_with_only_an_invariant_keeps_it() -> Result<(), String> {
    let src = format!("{RT_APP}entity Note {{\n  invariant 1 == 1\n}}\n");
    round_trip(&compile_src(&src)?).map(|_| ())
}

#[test]
fn transitions_sharing_an_event_get_distinct_binding_ids() -> Result<(), String> {
    let src = format!(
        "{RT_APP}entity Order {{\n  owner: text\n\n  workflow {{\n    initial A\n    states A, B, C\n\n    go: A -> B {{\n      do notify owner \"one\"\n    }}\n    go: B -> C {{\n      do notify owner \"two\"\n    }}\n  }}\n}}\n"
    );
    let doc = compile_src(&src)?;
    let value = serde_json::to_value(&doc).map_err(|e| e.to_string())?;
    let ids: Vec<&str> = value
        .get("primitive_bindings")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| b.get("binding_id").and_then(serde_json::Value::as_str))
        .collect();
    assert_eq!(ids, ["Order.go.0", "Order.go.1"]);
    let source = round_trip(&doc)?;
    assert!(!source.contains("do raw"), "{source}");
    Ok(())
}

#[test]
fn a_state_colour_round_trips_in_either_form() -> Result<(), String> {
    for colour in ["#4f46e5", "\"#abc\"", "\"#\"", "\"red\""] {
        let src = format!("{RT_APP}entity T {{\n  workflow {{\n    initial A\n    states A\n    state A color {colour}\n  }}\n}}\n");
        round_trip(&compile_src(&src)?)?;
    }
    Ok(())
}

#[test]
fn inline_source_with_quotes_round_trips_through_a_hashed_raw_string() -> Result<(), String> {
    let src = format!("{RT_APP}script s action js \"\"\"return 1;\"\"\"\n\nentity T {{\n  workflow {{ initial A states A }}\n}}\n");
    for body in [
        "const s = \"\"\"x\"\"\";",
        "return \"x\"",
        "a \"\"\"# b \"\"\"## c",
        "\"\"\"",
        "\"",
        "#",
        "",
    ] {
        let printed = round_trip(&doc_with(&src, |v| {
            set_at(v, "/scripts/0/source", json!(body));
        })?)
        .map_err(|e| format!("{body:?}: {e}"))?;
        if body.contains("\"\"\"") && !printed.contains("js #") {
            return Err(format!("{body:?} was not fenced:\n{printed}"));
        }
    }
    Ok(())
}

#[test]
fn a_name_containing_a_backtick_round_trips_with_the_backtick_doubled() -> Result<(), String> {
    let src = format!("{RT_APP}entity T {{\n  a: text\n}}\n");
    for key in ["a`b", "`", "``", "a`", "`a"] {
        let printed = round_trip(&doc_with(&src, |v| {
            set_at(v, "/entities/0/fields/0/key", json!(key));
        })?)
        .map_err(|e| format!("{key:?}: {e}"))?;
        let quoted = format!("`{}`", key.replace('`', "``"));
        if !printed.contains(&quoted) {
            return Err(format!("{key:?} not printed as {quoted}:\n{printed}"));
        }
    }
    Ok(())
}

#[test]
fn a_money_prop_without_a_currency_is_refused_not_given_usd() -> Result<(), String> {
    let src = format!("{RT_APP}script c component props (amount: money EUR required) from \"c.tsx\"\n\nentity T {{\n  workflow {{ initial A states A }}\n}}\n");
    round_trip(&compile_src(&src)?)?;
    refuses_to_recompile(&doc_with(&src, |v| {
        if let Some(p) = v
            .pointer_mut("/scripts/0/props/0")
            .and_then(serde_json::Value::as_object_mut)
        {
            p.remove("currency");
        }
    })?)
}

#[test]
fn a_page_kind_the_language_has_no_clause_for_is_refused_not_listed() -> Result<(), String> {
    let src = format!("{RT_APP}entity T {{\n  a: text\n}}\n\npage things list T {{\n}}\n");
    round_trip(&compile_src(&src)?)?;
    for kind in ["", "board"] {
        refuses_to_recompile(&doc_with(&src, |v| {
            set_at(v, "/pages/0/kind", json!(kind));
        })?)?;
    }
    Ok(())
}

#[test]
fn mixed_db_and_sdk_grants_are_refused_not_stripped() -> Result<(), String> {
    let src = format!("{RT_APP}script s action using db read from \"s.js\"\n\nentity T {{\n  workflow {{ initial A states A }}\n}}\n");
    refuses_to_recompile(&doc_with(&src, |v| {
        set_at(v, "/scripts/0/grants", json!(["read", "sdk:write"]));
    })?)
}
#[test]
fn the_playbook_catalog_kind_round_trips() -> Result<(), String> {
    let doc = compile_src(
        "app `playbook-x` \"X\" {\n  catalog { kind playbook pricing one_time }\n}\nentity x_run { workflow { initial Scoping states Scoping, Closed close: Scoping -> Closed when all task where playbook_run_id == this are Done as \"Every task is done\" } }\n",
    )?;
    let json = doc.canonical_json().map_err(|e| e.to_string())?;
    assert_eq!(
        json.pointer("/catalog/kind"),
        Some(&json!("playbook")),
        "{json}"
    );
    let source = round_trip(&doc)?;
    assert!(source.contains("kind    playbook"), "{source}");
    assert!(
        source
            .contains("all task where playbook_run_id == this are Done as \"Every task is done\""),
        "{source}"
    );
    Ok(())
}
