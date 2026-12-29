// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Parser tests: declarations, logic, data and queries, and the
//! closed-grammar rejections. Every fixture must print back byte for byte.

use super::parse;
use crate::cst::{SyntaxKind as K, SyntaxNode};

pub(crate) use crate::fixtures::SAMPLE_APP;

fn count_kind(node: &SyntaxNode, kind: K) -> usize {
    let own = usize::from(node.kind() == kind);
    own + node
        .child_nodes()
        .map(|n| count_kind(n, kind))
        .sum::<usize>()
}

fn assert_clean(src: &str) -> SyntaxNode {
    let (tree, diags) = parse(src);
    assert_eq!(tree.print(), src, "tree must print its source");
    let index = crate::lexer::LineIndex::new(src);
    let located: Vec<String> = diags
        .iter()
        .map(|d| {
            let (line, col) = index.line_col(d.span.start);
            format!("{line}:{col} {} {}", d.code, d.message)
        })
        .collect();
    assert!(
        diags.is_empty(),
        "unexpected diagnostics:\n{}",
        located.join("\n")
    );
    tree
}

fn codes(src: &str) -> Vec<String> {
    let (tree, diags) = parse(src);
    assert_eq!(
        tree.print(),
        src,
        "tree must print its source even when invalid"
    );
    diags.into_iter().map(|d| d.code).collect()
}

#[test]
fn the_spec_example_parses_cleanly() {
    let tree = assert_clean(SAMPLE_APP);
    assert_eq!(count_kind(&tree, K::AppDecl), 1);
    assert_eq!(count_kind(&tree, K::EntityDecl), 3);
    assert_eq!(count_kind(&tree, K::RollupClause), 1);
    assert_eq!(count_kind(&tree, K::FieldDecl), 8);
    assert_eq!(count_kind(&tree, K::WorkflowDecl), 1);
    assert_eq!(count_kind(&tree, K::TransitionDecl), 5);
    assert_eq!(count_kind(&tree, K::GuardClause), 2);
    assert_eq!(count_kind(&tree, K::EffectStmt), 3);
    assert_eq!(count_kind(&tree, K::PageDecl), 2);
    assert_eq!(count_kind(&tree, K::BlockDecl), 12);
    assert_eq!(count_kind(&tree, K::GenericBlock), 1);
    assert_eq!(count_kind(&tree, K::NavDecl), 1);
    assert_eq!(count_kind(&tree, K::HomeDecl), 1);
    assert_eq!(count_kind(&tree, K::ContributeDecl), 1);
    assert_eq!(count_kind(&tree, K::RuleDecl), 1);
    assert_eq!(count_kind(&tree, K::DecisionRow), 2);
    assert_eq!(count_kind(&tree, K::QueryDecl), 1);
    assert_eq!(count_kind(&tree, K::SelectBody), 1);
    assert_eq!(count_kind(&tree, K::ScriptDecl), 1);
    assert_eq!(count_kind(&tree, K::GrantList), 1);
    assert_eq!(count_kind(&tree, K::SeedDecl), 1);
    assert_eq!(count_kind(&tree, K::SeedRow), 3);
    assert_eq!(count_kind(&tree, K::Error), 0);
}

#[test]
fn every_field_type_and_modifier() {
    let tree = assert_clean(
        "entity X {\n  a: text required pii hidden label \"A\" help \"help\"\n  b: longtext\n  c: number\n  d: money EUR\n  e: boolean\n  f: date\n  g: datetime\n  h: file\n  i: json\n  j: enum one, two, three\n  k: ref Y\n  l: ref Y on delete cascade\n  m: computed number = a + 1\n  n: computed text = rule r\n  o: computed text = script s\n  p: text validate p like \"%@%\" \"must be an email\"\n}\n",
    );
    assert_eq!(count_kind(&tree, K::FieldDecl), 16);
    assert_eq!(count_kind(&tree, K::Modifier), 6);
}

#[test]
fn workflow_guard_forms_and_effects() {
    let tree = assert_clean(
        "entity T {\n  workflow {\n    initial A\n    states A, B, C\n    terminal C\n    go: A -> B requires x, y\n    back: B -> A when x > 1 and not y\n    lit: A -> C guard jsonlogic { \"!!\": [{ \"var\": \"x\" }] }\n    again: B -> B\n    fin: B -> C {\n      do update Order set paid = true, balance = 0 where id = this.order\n      do delete Draft where owner = me\n      do transition Order.close where id = this.order\n      do webhook \"billing\"\n      do run script post\n      do algorithm tour_scheduler\n      do recompute OrderBalance\n      do schedule \"0 9 * * 1\" { script: reminder }\n    }\n  }\n}\n",
    );
    assert_eq!(count_kind(&tree, K::TransitionDecl), 5);
    assert_eq!(count_kind(&tree, K::GuardClause), 3);
    assert_eq!(count_kind(&tree, K::EffectStmt), 8);
    assert_eq!(count_kind(&tree, K::Assignment), 2);
    assert_eq!(count_kind(&tree, K::WhereClause), 3);
}

#[test]
fn pages_of_every_kind() {
    let tree = assert_clean(
        "page a list {\n  board Lead #main summary [company] label \"Pipeline\"\n  list Lead #leads columns [a, b] size 10 search on sort mrr desc layout table\n  field company label \"Company\"\n  chart \"Won\" from won_by_month(months: 6) kind bar\n  chart \"Open\" = count(Lead)\n  block custom:pos_checkout #pay { entity: \"pos_transaction\" }\n}\npage b detail Lead {\n  section \"S\" #s { field a  jobs label \"Timeline\" }\n  related Activity #acts where lead = this columns [subject] sum minutes state task_lifecycle\n  action \"Go\" #go event go confirm \"Sure?\" permission leads.write visible when owner = me\n}\npage c custom fastyoke.yoke-ledger-ui \"/\" {}\nnav [a, b]\nhome a\n",
    );
    assert_eq!(count_kind(&tree, K::PageDecl), 3);
    assert_eq!(count_kind(&tree, K::PageKind), 3);
    assert_eq!(count_kind(&tree, K::IdPin), 6);
    assert_eq!(count_kind(&tree, K::BlockArg), 16);
    assert_eq!(count_kind(&tree, K::ArgList), 1);
    assert_eq!(count_kind(&tree, K::GenericBlock), 1);
}

#[test]
fn logic_and_data_declarations() {
    let tree = assert_clean(
        "rule ok predicate owner is not null and count(Evidence where finding = this) >= 1\nrule tier decision (weight, zone) {\n  weight > 10 and zone == \"EU\" -> \"freight\"\n  else \"parcel\"\n}\nscript g guard using db read js \"\"\"\nexport function evaluateGuard(ctx) { return true; }\n\"\"\"\nscript p process using db read, write, fsm from \"scripts/p.js\"\nuse extension fastyoke.yoke-ledger-ui at page fin path \"/\"\nuse extension fastyoke.other\nseed starter requires acme.order-tracker from \"seed.json\"\nseed demo {\n  Lead { company: \"Positional\" } state New\n  Lead named { company: \"Named\", tags: [\"a\", \"b\"], nested: { x: 1 } }\n}\ndata Lead {\n  upsert email\n  hide [ssn, dob]\n  filter \"Open\" \"state != Converted\"\n}\nbridge Customer with fastyoke.field-service.WorkOrder via crm_customer_id view history\n",
    );
    assert_eq!(count_kind(&tree, K::RuleDecl), 2);
    assert_eq!(count_kind(&tree, K::ScriptDecl), 2);
    assert_eq!(count_kind(&tree, K::UseDecl), 2);
    assert_eq!(count_kind(&tree, K::PackageDecl), 0);
    assert_eq!(count_kind(&tree, K::SeedDecl), 2);
    assert_eq!(count_kind(&tree, K::SeedRow), 2);
    assert_eq!(count_kind(&tree, K::DataField), 3);
    assert_eq!(count_kind(&tree, K::BridgeDecl), 1);
    assert_eq!(count_kind(&tree, K::AggExpr), 1);
}

#[test]
fn queries_in_every_shape() {
    let tree = assert_clean(
        "query a = select * from Lead\nquery b(who: text, n: number) = select company, count(*), sum(mrr) from Lead where owner = who and mrr > n by company having count(*) > 1 sort company asc, mrr desc limit 10 offset 20\nquery c = select id from event_log where job_id in (select id from jobs where state = \"Open\") or exists (select id from Lead where owner = me)\nquery d = dal { \"Select\": { \"from\": { \"Entity\": { \"name\": \"Lead\" } } } }\nquery e = select lower(company) from Lead where company_ref.name like \"A%\" and x in [1, 2, 3] and y is null\n",
    );
    assert_eq!(count_kind(&tree, K::QueryDecl), 5);
    assert_eq!(count_kind(&tree, K::ParamList), 1);
    assert_eq!(count_kind(&tree, K::Param), 2);
    assert_eq!(count_kind(&tree, K::Projection), 7);
    assert_eq!(count_kind(&tree, K::SubqueryExpr), 2);
    assert_eq!(count_kind(&tree, K::ExistsExpr), 1);
    assert_eq!(count_kind(&tree, K::InExpr), 2);
    assert_eq!(count_kind(&tree, K::IsNullExpr), 1);
    assert_eq!(count_kind(&tree, K::DalLiteral), 1);
    assert_eq!(count_kind(&tree, K::CallExpr), 1);
    assert_eq!(count_kind(&tree, K::OrderItem), 2);
}

#[test]
fn expression_precedence_nests_as_expected() {
    let tree = assert_clean("rule r predicate a or b and not c == 1 + 2 * -3\n");
    // or( a, and( b, not( ==( c, +( 1, *( 2, -3 ) ) ) ) ) )
    assert_eq!(count_kind(&tree, K::BinaryExpr), 5);
    assert_eq!(count_kind(&tree, K::UnaryExpr), 2);
    let rule = tree.child_nodes().next();
    let top = rule.and_then(|r| r.child_nodes().last());
    assert!(top.is_some_and(|n| n.kind() == K::BinaryExpr));
    let top_words: Vec<String> = top
        .map(|n| {
            n.children()
                .iter()
                .filter_map(|c| match c {
                    crate::cst::Element::Token(t) => Some(t.text.clone()),
                    crate::cst::Element::Node(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(top_words, vec!["or"]);
}

#[test]
fn recovery_wraps_junk_and_keeps_neighbours() {
    let src = "entity A {}\n%%% what is this { nested } junk\nentity B {}\n";
    let (tree, diags) = parse(src);
    assert_eq!(tree.print(), src);
    assert_eq!(count_kind(&tree, K::EntityDecl), 2);
    assert_eq!(count_kind(&tree, K::Error), 1);
    assert!(diags
        .iter()
        .any(|d| d.code == "syntax/unexpected-character"));
    assert!(diags.iter().any(|d| d.code == "syntax/unexpected-token"));
}

#[test]
fn junk_inside_a_body_is_localized() {
    let src = "entity A {\n  a: text\n  ??? \n  b: text\n}\n";
    let (tree, diags) = parse(src);
    assert_eq!(tree.print(), src);
    assert_eq!(count_kind(&tree, K::FieldDecl), 2);
    assert!(count_kind(&tree, K::Error) >= 1);
    assert!(diags.iter().all(|d| d.code.starts_with("syntax/")));
}

#[test]
fn missing_pieces_are_reported_without_losing_bytes() {
    for src in [
        "app crm {\n}\n",
        "entity X {\n  a:\n}\n",
        "entity X { workflow { go: A -> } }\n",
        "page p { list Lead }\n",
        "query q = \n",
        "script s action\n",
    ] {
        let codes = codes(src);
        assert!(
            codes.iter().any(|c| c == "syntax/expected"),
            "{src:?} -> {codes:?}"
        );
    }
}

#[test]
fn r2_rejects_imperative_constructs_everywhere() {
    for (src, expect_in_expr) in [
        ("if x { }\n", false),
        ("for lead in leads { }\n", false),
        ("while true { }\n", false),
        ("fn helper() { }\n", false),
        ("let x = 1\n", false),
        ("return 1\n", false),
        ("import \"x\"\n", false),
        ("include \"x.yoke\"\n", false),
        ("rule r predicate frobnicate(x)\n", true),
        (
            "entity T { workflow { initial A states A go: A -> A { do frobnicate X } } }\n",
            true,
        ),
        (
            "entity T { workflow { initial A states A go: A -> A when if x then y } }\n",
            true,
        ),
    ] {
        let codes = codes(src);
        assert!(
            codes.iter().any(|c| c == "syntax/closed-grammar"),
            "{src:?} should be a closed-grammar rejection (expr={expect_in_expr}), got {codes:?}"
        );
    }
}

#[test]
fn allowed_calls_are_not_rejected() {
    assert_clean("rule r predicate lower(a) == upper(b) and coalesce(c, d) != length(e) and substr(f, 0, 2) == \"ab\"\n");
    assert_clean("rule r predicate count(Lead) > 0 and sum(Payment.amount where order = this) > 100 and avg(X.y) < min(X.y) + max(X.y)\n");
}

#[test]
fn backticks_escape_reserved_names_in_expressions() {
    let tree = assert_clean("rule r predicate `sort` > 1 and `where` == `select`\n");
    assert_eq!(count_kind(&tree, K::FieldRef), 3);
}

#[test]
fn the_block_option_table_names_every_option_word() {
    let mut parsed: Vec<&str> = super::page::OPTIONS.to_vec();
    let mut table: Vec<&str> = crate::tables::BLOCK_OPTIONS
        .iter()
        .map(|o| o.word)
        .collect();
    parsed.sort_unstable();
    table.sort_unstable();
    table.dedup();
    assert_eq!(
        parsed, table,
        "parser OPTIONS and tables::BLOCK_OPTIONS differ"
    );
}

#[test]
fn home_is_a_valid_page_name_and_view_is_reserved() {
    assert_clean("page home \"Home\" list {\n}\n\nhome home\n");
    let diags = codes("page view \"V\" list {\n}\n");
    assert_eq!(
        diags.first().map(String::as_str),
        Some("syntax/expected"),
        "`view` is reserved: {diags:?}"
    );
}

#[cfg(fastyoke_monorepo)]
#[test]
fn views_and_elements_parse_cleanly() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/corpus/every-element-sugar.yoke"
    ))
    .unwrap_or_default();
    let tree = assert_clean(&src);
    assert_eq!(count_kind(&tree, K::ViewDecl), 2);
    assert_eq!(count_kind(&tree, K::ViewParam), 2);
    assert_eq!(count_kind(&tree, K::ElementGate), 3);
    assert_eq!(count_kind(&tree, K::SetExpr), 4);
    assert_eq!(count_kind(&tree, K::UseArgs), 5);
    assert_eq!(count_kind(&tree, K::UseArg), 5);
}

#[test]
fn view_syntax_errors_name_their_position() {
    // column outside columns; tab outside tabs.
    let diags = codes("view v (l: Lead) {\n  column { text l.a }\n  tab \"T\" { text l.a }\n}\n");
    assert_eq!(
        diags,
        vec![
            "syntax/unexpected-token".to_owned(),
            "syntax/unexpected-token".to_owned()
        ]
    );
    // a `columns` body holds only columns.
    let diags = codes("view v (l: Lead) {\n  columns { text l.a }\n}\n");
    assert_eq!(diags, vec!["syntax/unexpected-token".to_owned()]);
    // params are required.
    let diags = codes("view v () {\n}\n");
    assert_eq!(diags, vec!["syntax/expected".to_owned()]);
    // the gate is trailing, never before the body.
    let diags = codes("view v (l: Lead) {\n  card when l.a { }\n}\n");
    assert!(!diags.is_empty(), "{diags:?}");
}

#[test]
fn a_columns_element_after_a_list_is_not_its_option() {
    let tree = assert_clean(
        "page p list {\n  list Lead columns [a]\n  columns {\n    column { text \"a\" }\n  }\n  list Lead\n  columns #grid {\n    column {}\n  }\n}\n",
    );
    // two lists, two `columns`, two `column`s, one `text`
    assert_eq!(count_kind(&tree, K::BlockDecl), 7);
    assert_eq!(count_kind(&tree, K::BlockArg), 1);
}

/// `state <Name> [color …] [sla …]` decorates; `signature` marks the edge.
/// Both read as ordinary identifiers elsewhere — `state`, `color`, `sla`
/// and `signature` are contextual, so a field may still be called any of
/// them.
#[test]
fn state_decorations_and_the_signature_marker_parse() {
    let tree = assert_clean(
        "entity T {\n  color: text\n  sla: number\n  signature: text\n  workflow {\n    \
         initial A\n    states A, B\n    terminal B\n    \
         state A color #ff8800\n    \
         state B color \"#00ff88\" sla 30m {\n      do webhook \"late\"\n    }\n    \
         go: A -> B requires color signature\n  }\n}\n",
    );
    assert_eq!(count_kind(&tree, K::StateDecl), 2);
    assert_eq!(count_kind(&tree, K::SlaClause), 1);
    assert_eq!(count_kind(&tree, K::TransitionDecl), 1);
    assert_eq!(count_kind(&tree, K::FieldDecl), 3);
}

#[cfg(fastyoke_monorepo)]
#[test]
fn aliases_compile_and_decompile() {
    let src = include_str!("../../corpus/workflow-aliases.yoke");
    let parsed = crate::parse(src);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(crate::print(&parsed.cst), src);
    let doc = crate::compile(&parsed).expect("compile");
    let board = doc
        .boards
        .iter()
        .find(|b| b.entity_name == "Project")
        .expect("board");
    assert_eq!(
        board.state_labels.get("InProduction").map(String::as_str),
        Some("In the shop")
    );
    assert_eq!(board.state_labels.len(), 4);
    let printed = crate::print(&crate::decompile(&doc));
    let again = crate::compile(&crate::parse(&printed)).expect("recompile");
    let board2 = again
        .boards
        .iter()
        .find(|b| b.entity_name == "Project")
        .expect("board");
    assert_eq!(board2.state_labels, board.state_labels);
}

#[test]
fn an_alias_for_an_unknown_state_is_rejected() {
    let src = r#"app demo "Demo" {
  tagline "t"
  category "c"
  icon box
  tier free
}
entity Project "Project" plural "Projects" {
  title: text
  workflow {
    initial Inquiry
    states Inquiry, Booked
    aliases {
      Missing "Nowhere"
    }
  }
}
"#;
    let parsed = crate::parse(src);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let err = crate::compile(&parsed).expect_err("unknown state");
    assert!(
        err.errors
            .iter()
            .any(|d| d.code == "workflow/unknown-alias"),
        "{err:?}"
    );
}

#[test]
fn a_guard_condition_takes_a_label() {
    let tree = assert_clean(
        "app t \"T\" {}\nentity L { workflow { initial A states A, B go: A -> B when count(N where l == this) >= 1 as \"A note\" and sum(P.amount) > 0 as \"Paid\" and x } }\n",
    );
    assert_eq!(count_kind(&tree, K::LabeledExpr), 2);
}

#[test]
fn as_needs_a_string_and_stays_a_field_name_elsewhere() {
    assert!(!codes("app t \"T\" {}\nentity L { workflow { initial A states A go: A -> A when count(N) >= 1 as label } }\n").is_empty());
    let tree = assert_clean("app t \"T\" {}\nentity L { as: text workflow { initial A states A go: A -> A when as == \"x\" } }\n");
    assert_eq!(count_kind(&tree, K::LabeledExpr), 0);
}

#[test]
fn all_are_parses_with_and_without_where_and_a_label() {
    let tree = assert_clean(
        "app t \"T\" {}\nentity L { workflow { initial A states A, B go: A -> B when all Permit where run == this are Approved as \"Permits\" and all Task are Done } }\n",
    );
    assert_eq!(count_kind(&tree, K::AllAreExpr), 2);
    assert_eq!(count_kind(&tree, K::LabeledExpr), 1);
}

#[test]
fn all_stays_a_field_name_before_an_operator() {
    let tree = assert_clean(
        "app t \"T\" {}\nentity L { all: number workflow { initial A states A go: A -> A when all == 1 and all and x } }\n",
    );
    assert_eq!(count_kind(&tree, K::AllAreExpr), 0);
}

#[test]
fn all_without_are_is_a_syntax_error() {
    assert!(!codes("app t \"T\" {}\nentity L { workflow { initial A states A go: A -> A when all Permit where x == 1 } }\n").is_empty());
}
