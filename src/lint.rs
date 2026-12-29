// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! `lint`: the `fastyoke-rules` ruleset run over a source. The source is
//! parsed and compiled; the compiled document becomes the ruleset's input
//! (`fastyoke_rules::from_compiled`, the adapter of record), the rules
//! run under the profile, and every finding whose subject the outline
//! names gets that item's source span, so an editor underlines the right
//! token. A source that does not compile yields the compiler's report
//! instead: the ruleset lints documents, and there is none yet.
//!
//! What only the source can say is added here: a query written as a
//! `dal { … }` literal is marked so `query/prefer-select` can fire.

use fastyoke_rules::{
    declarable_state_name, from_compiled, Profile, Report as RulesReport, Span as RuleSpan,
    Suggestion, RULESET_VERSION,
};

use crate::cst::SyntaxKind as K;
use crate::diagnostics::DiagMeta;
use crate::outline::{Outline, OutlineItem, OutlineKind};
use crate::{compile, outline, parse, walk, Parsed, Report, LANGUAGE_VERSION};

/// Lint `src` under `profile`.
///
/// # Errors
///
/// The compiler's [`Report`] when the source has syntax or compile errors.
pub fn lint(src: &str, profile: Profile) -> Result<RulesReport, Report> {
    let parsed = parse(src);
    if !parsed.errors.is_empty() {
        return Err(Report {
            language_version: LANGUAGE_VERSION.to_owned(),
            errors: parsed.errors.clone(),
        });
    }
    let doc = match compile(&parsed) {
        Ok(doc) => doc,
        // A transition that names a state the `states` list does not is a
        // compile error, so the ruleset never sees it. When that is the
        // only failure, answer with the same `fsm/unknown-state` finding
        // the ruleset would, including the `add_state` suggestion, so an
        // agent can apply it and lint again. Any other compile error stays
        // the compiler's report: there is still no document to lint.
        Err(report) if transition_unknowns_only(&parsed, &report) => {
            return Ok(unknown_state_report(&parsed, profile));
        }
        Err(report) => return Err(report),
    };
    let value = doc.canonical_json().map_err(|e| Report {
        language_version: LANGUAGE_VERSION.to_owned(),
        errors: vec![crate::Diagnostic::new(
            DiagMeta::COMPILE_SERIALIZE,
            crate::Span::new(0, 0),
            e.to_string(),
        )],
    })?;
    let items = outline(&parsed);
    let mut input = from_compiled(&value);
    mark_literal_queries(src, &items, &mut input);
    let mut report = fastyoke_rules::lint(&input, profile);
    for finding in &mut report.findings {
        if let Some(span) = span_for(&items, finding) {
            finding.span = Some(span);
        }
    }
    Ok(report)
}

/// One transition endpoint whose state is not in the workflow's `states` list.
struct UnknownEndpoint {
    /// The entity whose workflow holds the transition.
    entity: String,
    /// The transition's event name.
    event: String,
    /// `from` or `to`.
    key: &'static str,
    /// The undeclared state name, as written.
    name: String,
    /// Where the state name is written.
    span: crate::Span,
    /// Index among the workflow's expanded transitions (`from` lists expand).
    transition_index: usize,
    /// Index of the workflow among the document's boards (entities with a
    /// workflow, in source order).
    board_index: usize,
}

/// Transition endpoints the binder would reject as `compile/unknown-state`.
fn unknown_endpoints(parsed: &Parsed) -> Vec<UnknownEndpoint> {
    let mut out = Vec::new();
    let mut board_index = 0usize;
    for decl in parsed.cst.child_nodes() {
        if decl.kind() != K::EntityDecl {
            continue;
        }
        let Some(entity) = walk::nth_name(decl, 0) else {
            continue;
        };
        let Some(workflow) = walk::child(decl, K::WorkflowDecl) else {
            continue;
        };
        let declared: Vec<String> = walk::child(workflow, K::StatesClause)
            .map(walk::list_names)
            .unwrap_or_default()
            .into_iter()
            .map(|n| n.text)
            .collect();
        let mut transition_index = 0usize;
        for transition in walk::children(workflow, K::TransitionDecl) {
            let heads = walk::names(transition);
            let Some(event) = heads.first() else {
                continue;
            };
            let froms = walk::child(transition, K::FromList)
                .map(walk::list_names)
                .unwrap_or_default();
            let to = heads.get(1);
            if froms.is_empty() && to.is_none() {
                continue;
            }
            let rows = froms.len().max(1);
            for from in &froms {
                if !declared.iter().any(|s| s == &from.text) {
                    out.push(UnknownEndpoint {
                        entity: entity.text.clone(),
                        event: event.text.clone(),
                        key: "from",
                        name: from.text.clone(),
                        span: from.span,
                        transition_index,
                        board_index,
                    });
                }
            }
            if let Some(to) = to {
                if !declared.iter().any(|s| s == &to.text) {
                    // One finding on the first expanded row: every `from`
                    // shares this target, and declaring it once repairs them.
                    out.push(UnknownEndpoint {
                        entity: entity.text.clone(),
                        event: event.text.clone(),
                        key: "to",
                        name: to.text.clone(),
                        span: to.span,
                        transition_index,
                        board_index,
                    });
                }
            }
            transition_index += rows;
        }
        board_index += 1;
    }
    out
}

/// True when every compile error is an unknown state on a transition
/// endpoint, and every such endpoint is one of those errors.
fn transition_unknowns_only(parsed: &Parsed, report: &Report) -> bool {
    if report.errors.is_empty()
        || report
            .errors
            .iter()
            .any(|d| d.code != "compile/unknown-state")
    {
        return false;
    }
    let endpoints = unknown_endpoints(parsed);
    let mut error_spans: Vec<(usize, usize)> = report
        .errors
        .iter()
        .map(|d| (d.span.start, d.span.end))
        .collect();
    let mut endpoint_spans: Vec<(usize, usize)> = endpoints
        .iter()
        .map(|e| (e.span.start, e.span.end))
        .collect();
    error_spans.sort_unstable();
    endpoint_spans.sort_unstable();
    error_spans == endpoint_spans
}

/// The ruleset-shaped report for a source whose only failure is a
/// transition naming a state the workflow does not declare.
fn unknown_state_report(parsed: &Parsed, profile: Profile) -> RulesReport {
    let fix = fastyoke_rules::catalog::lookup("fsm/unknown-state").map(|m| m.fix.to_owned());
    let mut findings = Vec::new();
    for endpoint in unknown_endpoints(parsed) {
        let suggestion = declarable_state_name(&endpoint.name)
            .then(|| Suggestion::declare_state(&endpoint.entity, &endpoint.name));
        findings.push(fastyoke_rules::Finding {
            rule: "fsm/unknown-state".to_owned(),
            severity: profile.severity("fsm/unknown-state", "fsm", fastyoke_rules::Severity::Error),
            path: format!(
                "/boards/{}/transitions/{}/{}",
                endpoint.board_index, endpoint.transition_index, endpoint.key
            ),
            subject: Some(fastyoke_rules::Subject::new(
                "transition",
                format!("{}:{}", endpoint.entity, endpoint.event),
            )),
            message: format!(
                "transition '{}' references unknown state '{}' on board '{}'",
                endpoint.event, endpoint.name, endpoint.entity
            ),
            fix: fix.clone(),
            span: Some(RuleSpan {
                start: endpoint.span.start,
                end: endpoint.span.end,
            }),
            suggestion,
        });
    }
    let mut report = RulesReport {
        ruleset_version: RULESET_VERSION.to_owned(),
        profile: profile.as_str().to_owned(),
        findings,
    };
    report.normalize();
    report
}

/// A query declared as `query <name> = dal { … }` (a literal the `select`
/// sugar might express) is marked on its input.
fn mark_literal_queries(src: &str, items: &Outline, input: &mut fastyoke_rules::RuleInput) {
    for item in items.items.iter().filter(|i| i.kind == OutlineKind::Query) {
        let text = src.get(item.body.start..item.body.end).unwrap_or("");
        let literal = text
            .split_once('=')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with("dal"));
        if literal {
            if let Some(q) = input.queries.iter_mut().find(|q| q.name == item.name) {
                q.literal = true;
            }
        }
    }
}

/// The ruleset span of an outline item's head.
fn to_span(item: &OutlineItem) -> RuleSpan {
    RuleSpan {
        start: item.head.start,
        end: item.head.end,
    }
}

/// The first outline item of `kind` named `name`, restricted to items
/// whose parent is `parent` when one is given.
fn find<'a>(
    items: &'a Outline,
    kind: OutlineKind,
    name: &str,
    parent: Option<&str>,
) -> Option<&'a OutlineItem> {
    items.items.iter().find(|i| {
        i.kind == kind && i.name == name && parent.is_none_or(|p| i.parent.as_deref() == Some(p))
    })
}

/// The outline item a finding's subject names.
fn span_for(items: &Outline, finding: &fastyoke_rules::Finding) -> Option<RuleSpan> {
    let subject = finding.subject.as_ref();
    let item = match subject.map(|s| (s.kind.as_str(), s.id.as_str())) {
        // The subject id is `app`; the outline names the app item after its
        // slug, and a document has one.
        Some(("app", _)) => items.items.iter().find(|i| i.kind == OutlineKind::App),
        // The outline names a workflow item after its entity, which is
        // also its parent.
        Some(("board", entity)) => find(items, OutlineKind::Workflow, entity, Some(entity))
            .or_else(|| find(items, OutlineKind::Entity, entity, None)),
        Some(("entity", entity)) => find(items, OutlineKind::Entity, entity, None),
        Some(("state", id)) => {
            let (entity, state) = id.split_once(':')?;
            find(items, OutlineKind::State, state, Some(entity))
        }
        Some(("transition", id)) => {
            let (entity, event) = id.split_once(':')?;
            find(items, OutlineKind::Transition, event, Some(entity))
        }
        Some(("field", id)) => {
            let (entity, key) = id.split_once('.')?;
            find(items, OutlineKind::Field, key, Some(entity))
        }
        Some(("page", slug)) => find(items, OutlineKind::Page, slug, None),
        Some(("block", id)) => items
            .items
            .iter()
            .find(|i| i.kind == OutlineKind::Block && i.id.as_deref() == Some(id)),
        Some(("query", name)) => find(items, OutlineKind::Query, name, None),
        Some(("view", name)) => find(items, OutlineKind::View, name, None),
        Some(("script", name)) => find(items, OutlineKind::Script, name, None),
        Some(("nav", _)) => items.items.iter().find(|i| i.kind == OutlineKind::Nav),
        Some(("seed", _)) => items.items.iter().find(|i| i.kind == OutlineKind::Seed),
        _ => None,
    };
    let item = item.or_else(|| span_from_path(items, &finding.path))?;
    Some(to_span(item))
}

/// A fallback from the finding's JSON pointer: `/boards/<i>…` names the
/// i-th workflow, `/pages/<i>…` the i-th page, `/queries/<i>…` the i-th
/// query, `/scripts/<i>…` the i-th script, `/entities/<i>…` the i-th
/// entity, `/meta…` and `/engine` the app clause.
fn span_from_path<'a>(items: &'a Outline, path: &str) -> Option<&'a OutlineItem> {
    let mut parts = path.trim_start_matches('/').split('/');
    let head = parts.next()?;
    let index: Option<usize> = parts.next().and_then(|i| i.parse().ok());
    let kind = match head {
        "boards" => OutlineKind::Workflow,
        "pages" => OutlineKind::Page,
        "queries" => OutlineKind::Query,
        "views" => OutlineKind::View,
        "scripts" => OutlineKind::Script,
        "entities" => OutlineKind::Entity,
        "seed" => OutlineKind::Seed,
        "navigation" => OutlineKind::Nav,
        "meta" | "engine" => OutlineKind::App,
        _ => return None,
    };
    let mut of_kind = items.items.iter().filter(|i| i.kind == kind);
    match index {
        Some(i) if kind != OutlineKind::App => of_kind.nth(i),
        _ => of_kind.next(),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    #[cfg(fastyoke_monorepo)]
    const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus");

    /// A finding about `kind`/`id` with no JSON pointer to fall back on.
    fn finding_about(kind: &str, id: &str) -> fastyoke_rules::Finding {
        fastyoke_rules::Finding {
            rule: "test/rule".to_owned(),
            severity: fastyoke_rules::Severity::Warning,
            path: String::new(),
            subject: Some(fastyoke_rules::Subject::new(kind, id)),
            message: String::new(),
            fix: None,
            span: None,
            suggestion: None,
        }
    }

    #[test]
    fn workflow_and_app_findings_get_their_own_item_spans() {
        let src = "app crm \"CRM\" {}\nentity Lead {\n  workflow {\n    initial A\n    states A, B\n    go: A -> B\n  }\n}\n";
        let items = outline(&parse(src));
        let text = |span: RuleSpan| &src[span.start..span.end];
        let board = span_for(&items, &finding_about("board", "Lead")).expect("a board span");
        assert_eq!(text(board), "workflow");
        let app = span_for(&items, &finding_about("app", "app")).expect("an app span");
        assert_eq!(text(app), "app crm \"CRM\"");
    }

    #[cfg(fastyoke_monorepo)]
    fn corpus(name: &str) -> String {
        std::fs::read_to_string(format!("{CORPUS}/{name}.yoke")).expect("corpus source")
    }

    /// An `sla` a source declares reaches the ruleset: a terminal state's
    /// timer is the engine's own refusal, and the lint now says so before
    /// the schema write does.
    #[test]
    fn an_sla_on_a_terminal_state_is_linted_from_the_source() {
        let src = "app s \"S\" {}\nentity Doc { workflow { initial A states A, B terminal B \
                   state B sla 1h go: A -> B } }\n";
        let report = lint(src, Profile::Tenant).expect("lints");
        let finding = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/sla-malformed")
            .expect("the terminal state's sla is reported");
        assert!(finding.span.is_some(), "the finding carries a span");
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn infer_round_trips_and_lints_the_two_refusals() {
        let src = include_str!("../corpus/infer.yoke");
        let parsed = parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let doc = compile(&parsed).expect("the capture example compiles");
        let transition = &doc.boards[0].transitions[0];
        assert_eq!(transition.fail_state.as_deref(), Some("HumanReviewPending"));
        assert_eq!(transition.to, "Triaged");
        let action = &transition.actions[0];
        assert_eq!(action["action_type"], "INFER");
        let printed = crate::print(&crate::decompile(&doc));
        let again = compile(&parse(&printed)).expect("round trip");
        assert_eq!(doc.canonical_json().ok(), again.canonical_json().ok());

        let report = lint(src, Profile::Tenant).expect("lints");
        assert!(report
            .findings
            .iter()
            .any(|f| f.rule == "effect/infer-requires-ee"));

        let pii = src.replace("notes: longtext", "notes: longtext pii");
        let pii_report = lint(&pii, Profile::Tenant).expect("lints");
        assert!(pii_report
            .findings
            .iter()
            .any(|f| f.rule == "effect/infer-over-pii"));

        let bare = src.replace(" timeout 5s", "");
        let refused = lint(&bare, Profile::Tenant).expect_err("timeout is required");
        assert!(refused.errors.iter().any(|d| d.code == "syntax/expected"));
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn named_inference_compiles_to_the_same_action_and_prints_the_verb() {
        let src = include_str!("../corpus/named-infer.yoke");
        let parsed = parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let doc = compile(&parsed).expect("the named verb compiles");
        let action = &doc.boards[0].transitions[0].actions[0];
        assert_eq!(action["action_type"], "INFER");
        let payload = action["payload_template"]
            .as_object()
            .expect("a payload object");
        assert!(payload.get("prompt").is_none());
        assert_eq!(payload["verb"], "classify");
        assert_eq!(payload["capability"], "urgency");
        assert_eq!(payload["timeout_secs"], 5);
        assert_eq!(payload["from"][0], "notes");
        assert_eq!(payload["into"][0], "urgency");
        assert_eq!(payload["schema"][0]["name"], "urgency");
        assert_eq!(payload["schema"][0]["type"], "enum");
        let printed = crate::print(&crate::decompile(&doc));
        assert!(
            printed.contains("do classify urgency from notes into urgency timeout 5s"),
            "{printed}"
        );
        assert!(!printed.contains("do infer"), "{printed}");
        let again = compile(&parse(&printed)).expect("round trip");
        assert_eq!(doc.canonical_json().ok(), again.canonical_json().ok());

        let report = lint(src, Profile::Tenant).expect("lints");
        assert!(report
            .findings
            .iter()
            .any(|f| f.rule == "effect/infer-requires-ee"));
        let pii = src.replace("notes: longtext", "notes: longtext pii");
        let pii_report = lint(&pii, Profile::Tenant).expect("lints");
        assert!(pii_report
            .findings
            .iter()
            .any(|f| f.rule == "effect/infer-over-pii"));

        for verb in ["extract", "summarize"] {
            let source = src.replace("do classify", &format!("do {verb}"));
            let compiled = compile(&parse(&source)).expect(verb);
            let body = &compiled.boards[0].transitions[0].actions[0]["payload_template"];
            assert_eq!(body["verb"], verb);
            assert_eq!(
                compiled.boards[0].transitions[0].actions[0]["action_type"],
                "INFER"
            );
            let shown = crate::print(&crate::decompile(&compiled));
            assert!(shown.contains(&format!("do {verb} urgency")), "{shown}");
            let round = compile(&parse(&shown)).expect("round trip");
            assert_eq!(compiled.canonical_json().ok(), round.canonical_json().ok());
        }

        let overridden = src.replace(
            "do classify urgency from notes into urgency timeout 5s",
            "do classify urgency from notes schema { urgency: text } into urgency timeout 5s",
        );
        let compiled = compile(&parse(&overridden)).expect("an explicit schema compiles");
        let shown = crate::print(&crate::decompile(&compiled));
        assert!(shown.contains("schema { urgency: text }"), "{shown}");
        let round = compile(&parse(&shown)).expect("round trip");
        assert_eq!(compiled.canonical_json().ok(), round.canonical_json().ok());

        let implies = src.replace("do classify", "do implies");
        let refused = lint(&implies, Profile::Tenant).expect_err("`implies` is not a verb");
        assert!(refused
            .errors
            .iter()
            .any(|d| d.code == "syntax/closed-grammar"));
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn an_edge_workflow_round_trips_and_a_replicated_fsm_is_a_lint_error() {
        let src = include_str!("../corpus/locality.yoke");
        let parsed = parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let doc = compile(&parsed).expect("the locality example compiles");
        let job = doc
            .entities
            .iter()
            .find(|entity| entity.name == "Job")
            .expect("Job");
        let locality = job.locality.as_ref().expect("locality");
        assert_eq!(locality.place, "edge");
        assert_eq!(locality.conflict, "fsm");
        let printed = crate::print(&crate::decompile(&doc));
        let again = compile(&parse(&printed)).expect("round trip");
        assert_eq!(doc.canonical_json().ok(), again.canonical_json().ok());
        assert!(printed.contains("place edge conflict fsm"), "{printed}");
        let clean = lint(src, Profile::Tenant).expect("lints");
        assert!(
            clean
                .findings
                .iter()
                .all(|f| f.severity != fastyoke_rules::Severity::Error),
            "{:?}",
            clean.findings
        );

        let replicated = src.replace("place edge conflict fsm", "place replicated conflict fsm");
        let report = lint(&replicated, Profile::Tenant).expect("still compiles");
        assert!(report
            .findings
            .iter()
            .any(|f| f.rule == "sync/replicated-conflict"));

        let bare = "app t \"T\" {}\n\
entity Catalog \"Catalog\" plural \"Catalogs\" place edge conflict fsm {\n  \
sku: text\n}\n";
        let missing = lint(bare, Profile::Tenant).expect("compiles");
        assert!(missing
            .findings
            .iter()
            .any(|f| f.rule == "sync/fsm-needs-workflow"));
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn a_masked_field_round_trips() {
        let src = include_str!("../corpus/field-policy.yoke");
        let parsed = parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let doc = compile(&parsed).expect("the field policy example compiles");
        let ssn = doc
            .entities
            .iter()
            .flat_map(|entity| &entity.fields)
            .find(|field| field.key == "patient_ssn")
            .expect("patient_ssn");
        assert!(ssn.is_pii);
        assert_eq!(ssn.mask_except, ["ComplianceOfficer"]);
        let billing = doc
            .entities
            .iter()
            .flat_map(|entity| &entity.fields)
            .find(|field| field.key == "billing_total")
            .expect("billing_total");
        assert_eq!(billing.allow_roles, ["Dispatcher", "Admin"]);
        let printed = crate::print(&crate::decompile(&doc));
        let again = compile(&parse(&printed)).expect("round trip");
        assert_eq!(doc.canonical_json().ok(), again.canonical_json().ok());
        assert!(
            printed.contains("mask except ComplianceOfficer"),
            "{printed}"
        );
        assert!(printed.contains("allow Dispatcher, Admin"), "{printed}");
    }

    /// The ruleset's vocabularies cover the language's: every action the
    /// language compiles to is one `effect/unknown-action-type` accepts,
    /// and the `JSONLogic` operators are the same list.
    #[test]
    fn the_ruleset_knows_the_languages_vocabularies() {
        for action in crate::tables::EXISTING_ACTIONS
            .iter()
            .chain(crate::tables::NEW_ACTIONS)
        {
            assert!(
                fastyoke_rules::KNOWN_ACTION_TYPES.contains(action),
                "{action}: the ruleset does not know it"
            );
        }
        assert_eq!(
            crate::tables::JSONLOGIC_OPS,
            fastyoke_rules::KNOWN_JSONLOGIC_OPERATORS
        );
    }

    #[test]
    fn a_compile_error_is_the_compilers_report() {
        // A terminal name that is not a state is still a compile error.
        // A transition target is not: that one becomes a finding with a
        // suggestion, below.
        let err = lint(
            "app t \"T\" {}\nentity X { workflow { initial A states A terminal Gone } }",
            Profile::Tenant,
        )
        .expect_err("compile errors");
        assert!(err.errors.iter().any(|d| d.code == "compile/unknown-state"));
    }

    #[test]
    fn an_unknown_target_suggests_declaring_the_state() {
        let src = "app t \"T\" {}\nentity Job {\n  workflow {\n    initial Open\n    states Open\n    close: Open -> Closed\n  }\n}\n";
        let report = lint(src, Profile::Tenant).expect("the unknown target is a finding");
        let finding = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/unknown-state")
            .expect("fsm/unknown-state");
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        let suggestion = finding.suggestion.as_ref().expect("a mechanical repair");
        assert_eq!(suggestion.ops.len(), 1);
        let op: crate::EditOp =
            serde_json::from_value(suggestion.ops[0].clone()).expect("the op is an EditOp");
        let edited = crate::edit(&parse(src).cst, &op).expect("add_state applies");
        let next = crate::print(&edited);
        let again = lint(&next, Profile::Tenant).expect("the repaired source compiles");
        assert!(
            again.findings.iter().all(|f| f.rule != "fsm/unknown-state"),
            "the finding is gone: {:?}",
            again.findings
        );
    }

    #[test]
    fn an_orphan_state_suggests_dropping_it() {
        let src = "app t \"T\" {}\nentity Job {\n  workflow {\n    initial Open\n    states Open, Closed, Forgotten\n    terminal Closed\n    close: Open -> Closed\n  }\n}\n";
        let report = lint(src, Profile::Tenant).expect("lints");
        let finding = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/orphan-state")
            .expect("fsm/orphan-state");
        let suggestion = finding.suggestion.as_ref().expect("drop the unused state");
        let op: crate::EditOp =
            serde_json::from_value(suggestion.ops[0].clone()).expect("delete_state");
        let edited = crate::edit(&parse(src).cst, &op).expect("delete_state applies");
        let again = lint(&crate::print(&edited), Profile::Tenant).expect("still compiles");
        assert!(again.findings.iter().all(|f| f.rule != "fsm/orphan-state"));
    }

    #[test]
    fn findings_carry_the_spans_of_their_subjects() {
        let src = "app t \"T\" {}\nentity Ticket {\n  workflow {\n    initial Open\n    states Open, Cancelled, Lost\n    terminal Lost\n    cancel: Open -> Cancelled\n  }\n}\n";
        let report = lint(src, Profile::Tenant).expect("lints");
        let cancelled = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/cancelled-state")
            .expect("the reserved state");
        let span = cancelled.span.expect("a span");
        assert_eq!(&src[span.start..span.end], "Cancelled");
        let orphan = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/orphan-state")
            .expect("Lost is orphaned");
        let span = orphan.span.expect("a span");
        assert_eq!(&src[span.start..span.end], "Lost");
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn a_dal_literal_query_is_marked_and_the_sugar_is_preferred() {
        let report = lint(&corpus("queries"), Profile::Tenant).expect("lints");
        let prefer: Vec<&str> = report
            .findings
            .iter()
            .filter(|f| f.rule == "query/prefer-select")
            .filter_map(|f| f.subject.as_ref().map(|s| s.id.as_str()))
            .collect();
        assert_eq!(
            prefer,
            vec!["raw"],
            "`raw` is a plain select; `joined` needs the literal"
        );
        let raw = report
            .findings
            .iter()
            .find(|f| f.rule == "query/prefer-select")
            .unwrap();
        assert!(raw.span.is_some(), "the query declaration's span");
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn a_guarantee_compiles_decompiles_and_lints_clean() {
        let src = corpus("service-work-order");
        let parsed = parse(&src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let doc = compile(&parsed).expect("the service work order compiles");
        let back = crate::print(&crate::decompile(&doc));
        assert_eq!(
            crate::fmt(&parse(&back).cst),
            back,
            "fmt moves the decompiled source"
        );
        assert_eq!(back, src, "the example is already canonical");
        let report = lint(&src, Profile::Tenant).expect("lints");
        let rules: Vec<&str> = report.findings.iter().map(|f| f.rule.as_str()).collect();
        assert!(rules.is_empty(), "{rules:?}");
        assert_eq!(
            doc.boards.first().map(|b| b.idempotency.parts.clone()),
            Some(vec![
                "job".to_owned(),
                "event".to_owned(),
                "client_key".to_owned()
            ])
        );
    }

    #[test]
    fn enforce_actors_compiles_round_trips_and_lints_when_empty() {
        let src = "app `posts` \"Posts\" {\n  tagline \"Posts.\"\n  category \"Test\"\n  icon box\n}\n\nentity Post \"Post\" plural \"Posts\" {\n  enforce: text\n\n  workflow {\n    initial Draft\n    states Draft, Published\n    terminal Published\n    idempotency job, event, client_key\n    enforce actors\n\n    publish: Draft -> Published by Publisher\n  }\n}\n";
        let parsed = parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let doc = compile(&parsed).expect("compiles");
        let board = doc.boards.first().expect("one board");
        assert!(board.enforce_actors);
        assert_eq!(board.transitions[0].actors, ["Publisher".to_owned()]);
        assert_eq!(
            serde_json::to_value(board).expect("serializes")["enforce_actors"],
            serde_json::json!(true)
        );
        let back = crate::print(&crate::decompile(&doc));
        assert!(back.contains("    enforce actors\n"), "{back}");
        let again = compile(&parse(&back)).expect("the decompiled source compiles");
        assert!(again.boards[0].enforce_actors);
        assert_eq!(
            crate::fmt(&parse(&back).cst),
            back,
            "fmt moves the decompiled source"
        );
        let clean = lint(src, Profile::Tenant).expect("lints");
        assert!(clean
            .findings
            .iter()
            .all(|f| f.rule != "fsm/enforce-actors-empty"));

        let empty = src.replace(" by Publisher", "");
        let report = lint(&empty, Profile::Tenant).expect("lints");
        let found = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/enforce-actors-empty")
            .expect("nothing to enforce");
        assert_eq!(found.severity, fastyoke_rules::Severity::Warning);

        let off = src.replace("    enforce actors\n", "");
        let plain = compile(&parse(&off)).expect("compiles");
        assert!(!plain.boards[0].enforce_actors);
        assert!(serde_json::to_value(&plain.boards[0])
            .expect("serializes")
            .get("enforce_actors")
            .is_none());
    }

    #[test]
    fn a_missing_retry_key_is_a_suggestion_and_accepting_it_writes_the_clause() {
        let src = "app `tasks` \"Tasks\" {\n  tagline \"A task list.\"\n  category \"Test\"\n  icon box\n}\n\nentity Ticket \"Ticket\" plural \"Tickets\" {\n  workflow {\n    initial Open\n    states Open, Closed\n    terminal Closed\n\n    close: Open -> Closed\n  }\n}\n";
        let report = lint(src, Profile::Tenant).expect("lints");
        let found = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/idempotency-omitted")
            .expect("the workflow names no retry key");
        assert_eq!(found.severity, fastyoke_rules::Severity::Info);
        assert!(found.span.is_some(), "the workflow is underlined");
        let repaired = crate::print(
            &crate::edit(&parse(src).cst, &suggestion_op(found)).expect("write the key"),
        );
        assert!(
            repaired.contains("idempotency job, event, client_key"),
            "{repaired}"
        );
        let again = lint(&repaired, Profile::Tenant).expect("lints");
        assert!(again
            .findings
            .iter()
            .all(|f| f.rule != "fsm/idempotency-omitted"));
        let named = src.replace(
            "    terminal Closed\n",
            "    terminal Closed\n    idempotency job\n",
        );
        let kept = lint(&named, Profile::Tenant).expect("lints");
        assert!(kept
            .findings
            .iter()
            .all(|f| f.rule != "fsm/idempotency-omitted"));
    }

    #[test]
    fn an_unstable_idempotency_atom_lints_and_does_not_form_a_key() {
        let src = "app `tasks` \"Tasks\" {\n  tagline \"A task list.\"\n  category \"Test\"\n  icon box\n}\n\nentity Ticket \"Ticket\" plural \"Tickets\" {\n  opened_on: date\n\n  workflow {\n    initial Open\n    states Open, Closed\n    terminal Closed\n    idempotency job, event_timestamp\n\n    close: Open -> Closed\n  }\n}\n";
        let parsed = parse(src);
        let doc = compile(&parsed).expect("the clause still compiles");
        assert_eq!(
            doc.boards.first().map(|b| b.idempotency.parts.as_slice()),
            Some(["job".to_owned(), "event_timestamp".to_owned()].as_slice())
        );
        let parts = doc
            .boards
            .first()
            .map(|b| b.idempotency.parts.clone())
            .unwrap_or_default();
        assert!(!fastyoke_rules::idempotency_forms_key(
            &parts,
            &[("opened_on", "date")]
        ));
        let report = lint(src, Profile::Tenant).expect("lints");
        let found = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/idempotency-unstable")
            .expect("the timestamp is not a key");
        let repaired =
            crate::print(&crate::edit(&parsed.cst, &suggestion_op(found)).expect("drop the atom"));
        let again = lint(&repaired, Profile::Tenant).expect("lints");
        assert!(again
            .findings
            .iter()
            .all(|f| f.rule != "fsm/idempotency-unstable"));
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn guarantee_repairs_are_suggestions_an_agent_can_apply() {
        let src = corpus("service-work-order");
        let gap = src.replace("    dispatch: Dispatched -> EnRoute\n", "");
        let gapped = lint(&gap, Profile::Tenant).expect("the gap still lints");
        let missing = gapped
            .findings
            .iter()
            .find(|f| f.rule == "fsm/guarantee-gap")
            .expect("the missing spine edge");
        assert_eq!(missing.severity, fastyoke_rules::Severity::Error);
        let op = suggestion_op(missing);
        let repaired =
            crate::print(&crate::edit(&parse(&gap).cst, &op).expect("the insert applies"));
        let again = lint(&repaired, Profile::Tenant).expect("lints");
        assert!(again.findings.iter().all(|f| f.rule != "fsm/guarantee-gap"));

        let skip = src.clone().replace(
            "    dispatch: Dispatched -> EnRoute\n",
            "    dispatch: Dispatched -> EnRoute\n    skip: Dispatched -> OnSite\n",
        );
        let skipped = lint(&skip, Profile::Tenant).expect("lints");
        let jump = skipped
            .findings
            .iter()
            .find(|f| f.rule == "fsm/guarantee-skip")
            .expect("the forward jump");
        assert_eq!(
            jump.suggestion.as_ref().expect("retarget").ops,
            vec![serde_json::json!({
                "op": "repoint_transition",
                "board": "ServiceWorkOrder",
                "event": "skip",
                "to": "EnRoute"
            })]
        );
        let retargeted = crate::print(
            &crate::edit(&parse(&skip).cst, &suggestion_op(jump)).expect("the retarget applies"),
        );
        let after_skip = lint(&retargeted, Profile::Tenant).expect("lints");
        assert!(after_skip
            .findings
            .iter()
            .all(|f| f.rule != "fsm/guarantee-skip"));

        let back = src.replace(
            "    arrive:   EnRoute -> OnSite\n",
            "    arrive:   EnRoute -> OnSite\n    return: OnSite -> EnRoute\n",
        );
        let backward = lint(&back, Profile::Tenant).expect("lints");
        let moved = backward
            .findings
            .iter()
            .find(|f| f.rule == "fsm/guarantee-back")
            .expect("the backward edge");
        assert!(
            moved.suggestion.is_none(),
            "aside or deletion are both repairs"
        );

        let stuck = src.replace("    release:  PartsHold -> OnSite aside\n", "");
        let report = lint(&stuck, Profile::Tenant).expect("lints");
        let dead = report
            .findings
            .iter()
            .find(|f| f.rule == "fsm/no-path-to-terminal")
            .expect("PartsHold cannot finish");
        assert_eq!(dead.severity, fastyoke_rules::Severity::Error);
        let without_spine = stuck.replace(
            "    guarantee Dispatched -> EnRoute -> OnSite -> Invoiced -> Closed\n",
            "",
        );
        let without = lint(&without_spine, Profile::Tenant).expect("lints");
        assert!(
            without
                .findings
                .iter()
                .all(|f| f.rule != "fsm/no-path-to-terminal"),
            "without a guarantee the existing dead-end warning is the one that fires"
        );
    }

    fn suggestion_op(finding: &fastyoke_rules::Finding) -> crate::edit::EditOp {
        let value = finding
            .suggestion
            .as_ref()
            .and_then(|s| s.ops.first())
            .cloned()
            .expect("one op");
        serde_json::from_value(value).expect("the op is an EditOp")
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn every_corpus_source_lints() {
        for entry in std::fs::read_dir(CORPUS)
            .expect("corpus")
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "yoke") {
                let src = std::fs::read_to_string(&path).expect("read");
                // `every-guard-form` and friends compile; a source that does
                // not is the compiler's business, reported the same way.
                let _ = lint(&src, Profile::Cli);
            }
        }
    }
}
