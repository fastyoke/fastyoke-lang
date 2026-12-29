// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Every op on a fixture with comments and odd spacing.
//! Each case checks both halves of the formatting-preservation guarantee:
//! the printed text differs from the original only inside the op's
//! splices, and the edited source compiles to the structural edit of the
//! original document.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{apply, plan, EditOp, GuardOp, Splice};
use crate::bind::implicit_block_id;
use crate::compiled::{
    guard, Board, CompiledDoc, Entity, Locality, Page, State, Transition, UiAliases,
};
use crate::expr::jsonlogic;
use crate::fixtures::compile_src;

pub(crate) const FIXTURE: &str = r#"app crm "CRM" {
  tagline "t"   // odd spacing kept
  category "Sales"
}

/// Leads.
entity Lead "Lead" plural "Leads" {
  company:  text required   // trailing
  email: text pii

  workflow {
    initial New
    states  New, Contacted, Qualified, Converted
    terminal Converted

    contact:  New -> Contacted
    qualify:  Contacted -> Qualified   requires company
    convert:  Qualified -> Converted {
      do spawn Opportunity from this
      do notify owner "Converted"
    }
  }
}

entity Activity {
  lead: ref Lead
  subject: text
}

page dashboard "Dashboard" list {
  board Lead summary [company]
  list  Lead columns [company, email]
  block heading { text: "Hi" }
  list from open_leads(who: me)
}

page lead-detail detail Lead {
  section "Details" { field company }
  related Activity where lead = this
}

page extra list {}

nav [dashboard, lead-detail]
home dashboard

query open_leads(who: text) = select company from Lead where owner == who

query stale = select * from Lead

script refund action from "scripts/refund.js" using db write

seed demo {
  Lead lead1 { company: "Acme" } state New
}
"#;

/// One case: ops applied in order, the expected text, and whether the
/// structural check applies (ops whose meaning is a line of source are
/// checked through the expected text alone).
pub(crate) struct Case {
    pub name: &'static str,
    pub ops: Vec<EditOp>,
    pub after: String,
    pub structural: bool,
}

/// An app-clause binding: a rollup onto `entity`, created-record trigger.
fn binding(id: &str, entity: &str) -> Value {
    json!({
        "binding_id": id,
        "config": { "n": 1 },
        "primitive": "fastyoke.aggregator",
        "trigger": { "entity": entity, "kind": "on_record_create" },
    })
}

const BINDING_B: &str = r#"bindings [{ binding_id: "b", config: { n: 1 }, primitive: "fastyoke.aggregator", trigger: { entity: "Activity", kind: "on_record_create" } }]"#;
const BINDINGS_BA: &str = r#"bindings [{ binding_id: "b", config: { n: 1 }, primitive: "fastyoke.aggregator", trigger: { entity: "Activity", kind: "on_record_create" } }, { binding_id: "a", config: { n: 1 }, primitive: "fastyoke.aggregator", trigger: { entity: "Lead", kind: "on_record_create" } }]"#;

fn s(v: &str) -> String {
    v.to_owned()
}

fn r(from: &str, to: &str) -> String {
    assert!(FIXTURE.contains(from), "fixture lacks {from:?}");
    FIXTURE.replace(from, to)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn cases() -> Vec<Case> {
    let s = |v: &str| v.to_owned();
    vec![
        Case {
            name: "add-state",
            ops: vec![EditOp::AddState { board: s("Lead"), name: s("Lost"), after: None }],
            after: r("states  New, Contacted, Qualified, Converted", "states  New, Contacted, Qualified, Converted, Lost"),
            structural: true,
        },
        Case {
            name: "add-state-after",
            ops: vec![EditOp::AddState { board: s("Lead"), name: s("Lost"), after: Some(s("New")) }],
            after: r("states  New, Contacted, Qualified, Converted", "states  New, Lost, Contacted, Qualified, Converted"),
            structural: true,
        },
        Case {
            name: "rename-state",
            ops: vec![EditOp::RenameState { board: s("Lead"), from: s("Qualified"), to: s("Won") }],
            after: r("states  New, Contacted, Qualified, Converted", "states  New, Contacted, Won, Converted")
                .replace("qualify:  Contacted -> Qualified   requires company", "qualify:  Contacted -> Won   requires company")
                .replace("convert:  Qualified -> Converted {", "convert:  Won -> Converted {"),
            structural: true,
        },
        Case {
            name: "delete-transition-then-state",
            ops: vec![
                EditOp::DeleteTransition { board: s("Lead"), event: s("convert") },
                EditOp::DeleteState { board: s("Lead"), name: s("Converted") },
            ],
            after: r(
                "    states  New, Contacted, Qualified, Converted\n    terminal Converted\n",
                "    states  New, Contacted, Qualified\n",
            )
            .replace(
                "    convert:  Qualified -> Converted {\n      do spawn Opportunity from this\n      do notify owner \"Converted\"\n    }\n",
                "",
            ),
            structural: true,
        },
        Case {
            name: "add-transition",
            ops: vec![EditOp::AddTransition {
                board: s("Lead"),
                event: s("lose"),
                from: vec![s("Contacted"), s("Qualified")],
                to: s("Converted"),
                after: Some(s("qualify")),
            }],
            after: r(
                "    qualify:  Contacted -> Qualified   requires company\n",
                "    qualify:  Contacted -> Qualified   requires company\n    lose: Contacted, Qualified -> Converted\n",
            ),
            structural: true,
        },
        Case {
            name: "repoint-transition",
            ops: vec![EditOp::RepointTransition {
                board: s("Lead"),
                event: s("contact"),
                from: Some(vec![s("New"), s("Qualified")]),
                to: Some(s("Qualified")),
            }],
            after: r("contact:  New -> Contacted", "contact:  New, Qualified -> Qualified"),
            structural: true,
        },
        Case {
            name: "set-guard-when",
            ops: vec![EditOp::SetGuard {
                board: s("Lead"),
                event: s("qualify"),
                guard: GuardOp::When { expr: s("company != null") },
            }],
            after: r("qualify:  Contacted -> Qualified   requires company", "qualify:  Contacted -> Qualified   when company != null"),
            structural: false,
        },
        Case {
            name: "set-guard-requires",
            ops: vec![EditOp::SetGuard {
                board: s("Lead"),
                event: s("contact"),
                guard: GuardOp::Requires { fields: vec![s("company"), s("email")] },
            }],
            after: r("contact:  New -> Contacted", "contact:  New -> Contacted requires company, email"),
            structural: true,
        },
        Case {
            name: "clear-guard",
            ops: vec![EditOp::SetGuard { board: s("Lead"), event: s("qualify"), guard: GuardOp::Clear }],
            after: r("qualify:  Contacted -> Qualified   requires company", "qualify:  Contacted -> Qualified"),
            structural: true,
        },
        Case {
            name: "add-effect-to-block",
            ops: vec![EditOp::AddEffect { board: s("Lead"), event: s("convert"), line: s("notify me \"x\"") }],
            after: r("      do notify owner \"Converted\"\n", "      do notify owner \"Converted\"\n      do notify me \"x\"\n"),
            structural: false,
        },
        Case {
            name: "add-effect-opens-block",
            ops: vec![EditOp::AddEffect { board: s("Lead"), event: s("contact"), line: s("do spawn Activity") }],
            after: r("    contact:  New -> Contacted\n", "    contact:  New -> Contacted {\n      do spawn Activity\n    }\n"),
            structural: false,
        },
        Case {
            name: "remove-effect",
            ops: vec![EditOp::RemoveEffect { board: s("Lead"), event: s("convert"), index: 0 }],
            after: r("      do spawn Opportunity from this\n", ""),
            structural: true,
        },
        Case {
            name: "add-entity",
            ops: vec![EditOp::AddEntity { name: s("Company"), after: None }],
            after: r("entity Activity {\n  lead: ref Lead\n  subject: text\n}\n", "entity Activity {\n  lead: ref Lead\n  subject: text\n}\n\nentity Company {}\n"),
            structural: true,
        },
        Case {
            name: "rename-entity",
            ops: vec![EditOp::RenameEntity { from: s("Lead"), to: s("Prospect") }],
            after: r("entity Lead \"Lead\"", "entity Prospect \"Lead\"")
                .replace("lead: ref Lead", "lead: ref Prospect")
                .replace("board Lead summary", "board Prospect summary")
                .replace("list  Lead columns", "list  Prospect columns")
                .replace("detail Lead {", "detail Prospect {")
                .replace("from Lead where", "from Prospect where")
                .replace("select * from Lead", "select * from Prospect")
                .replace("  Lead lead1 {", "  Prospect lead1 {"),
            structural: false,
        },
        Case {
            name: "delete-entity",
            ops: vec![EditOp::DeleteEntity { name: s("Activity") }],
            after: r("\n\nentity Activity {\n  lead: ref Lead\n  subject: text\n}", ""),
            structural: true,
        },
        Case {
            name: "add-field-after",
            ops: vec![EditOp::AddField { entity: s("Lead"), line: s("owner: text"), after: Some(s("company")) }],
            after: r("  company:  text required   // trailing\n", "  company:  text required   // trailing\n  owner: text\n"),
            structural: false,
        },
        Case {
            name: "add-field-last",
            ops: vec![EditOp::AddField { entity: s("Activity"), line: s("note: longtext"), after: None }],
            after: r("  subject: text\n}", "  subject: text\n  note: longtext\n}"),
            structural: false,
        },
        Case {
            name: "rename-field",
            ops: vec![EditOp::RenameField {
                entity: s("Lead"),
                from: s("company"),
                to: s("org"),
                boards: vec![],
            }],
            after: r("  company:  text required", "  org:  text required")
                .replace("requires company", "requires org")
                .replace("board Lead summary [company]", "board Lead summary [org]")
                .replace("list  Lead columns [company, email]", "list  Lead columns [org, email]")
                .replace("field company", "field org")
                .replace("select company from Lead", "select org from Lead")
                .replace("Lead lead1 { company:", "Lead lead1 { org:"),
            structural: false,
        },
        Case {
            name: "delete-field",
            ops: vec![EditOp::DeleteField {
                entity: s("Activity"),
                name: s("subject"),
                boards: vec![],
            }],
            after: r("  lead: ref Lead\n  subject: text\n}", "  lead: ref Lead\n}"),
            structural: false,
        },
        Case {
            name: "add-page",
            ops: vec![EditOp::AddPage {
                slug: s("reports"),
                kind: s("list"),
                title: Some(s("Reports")),
                entity: None,
            }],
            after: r("page extra list {}\n", "page extra list {}\n\npage reports \"Reports\" list {}\n"),
            structural: false,
        },
        Case {
            name: "add-page-entity",
            ops: vec![EditOp::AddPage {
                slug: s("leads"),
                kind: s("list"),
                title: None,
                entity: Some(s("Lead")),
            }],
            after: r("page extra list {}\n", "page extra list {}\n\npage leads list Lead {}\n"),
            structural: false,
        },
        Case {
            name: "move-page",
            ops: vec![EditOp::MovePage { slug: s("lead-detail"), before: Some(s("dashboard")) }],
            after: r(
                "page dashboard \"Dashboard\" list {\n  board Lead summary [company]\n  list  Lead columns [company, email]\n  block heading { text: \"Hi\" }\n  list from open_leads(who: me)\n}\n\npage lead-detail detail Lead {\n  section \"Details\" { field company }\n  related Activity where lead = this\n}\n",
                "page lead-detail detail Lead {\n  section \"Details\" { field company }\n  related Activity where lead = this\n}\n\npage dashboard \"Dashboard\" list {\n  board Lead summary [company]\n  list  Lead columns [company, email]\n  block heading { text: \"Hi\" }\n  list from open_leads(who: me)\n}\n",
            ),
            structural: true,
        },
        Case {
            name: "move-page-last",
            ops: vec![EditOp::MovePage { slug: s("dashboard"), before: None }],
            after: r(
                "page dashboard \"Dashboard\" list {\n  board Lead summary [company]\n  list  Lead columns [company, email]\n  block heading { text: \"Hi\" }\n  list from open_leads(who: me)\n}\n\npage lead-detail detail Lead {\n  section \"Details\" { field company }\n  related Activity where lead = this\n}\n\npage extra list {}\n",
                "page lead-detail detail Lead {\n  section \"Details\" { field company }\n  related Activity where lead = this\n}\n\npage extra list {}\n\npage dashboard \"Dashboard\" list {\n  board Lead summary [company]\n  list  Lead columns [company, email]\n  block heading { text: \"Hi\" }\n  list from open_leads(who: me)\n}\n",
            ),
            structural: true,
        },
        Case {
            name: "delete-page",
            ops: vec![EditOp::DeletePage { slug: s("extra") }],
            after: r("\n\npage extra list {}", ""),
            structural: true,
        },
        Case {
            name: "add-block-append",
            ops: vec![EditOp::AddBlock { page: s("dashboard"), line: s("stat \"n\" = count(Lead)"), index: None }],
            after: r("  list from open_leads(who: me)\n", "  list from open_leads(who: me)\n  stat \"n\" = count(Lead)\n"),
            structural: false,
        },
        Case {
            name: "add-block-first",
            ops: vec![EditOp::AddBlock { page: s("dashboard"), line: s("jobs"), index: Some(0) }],
            after: r("  board Lead summary [company]\n", "  jobs\n  board Lead summary [company]\n"),
            structural: false,
        },
        Case {
            name: "add-block-into-empty-page",
            ops: vec![EditOp::AddBlock { page: s("extra"), line: s("jobs"), index: None }],
            after: r("page extra list {}", "page extra list {\n  jobs\n}"),
            structural: false,
        },
        Case {
            name: "set-block-config-key",
            ops: vec![
                EditOp::SetBlockConfigKey { page: s("dashboard"), index: 2, key: s("text"), value: json!("Hello") },
                EditOp::SetBlockConfigKey { page: s("dashboard"), index: 2, key: s("level"), value: json!(2) },
            ],
            after: r("block heading { text: \"Hi\" }", "block heading { text: \"Hello\", level: 2 }"),
            structural: true,
        },
        Case {
            name: "move-block",
            ops: vec![EditOp::MoveBlock { page: s("dashboard"), from: 2, to: 0 }],
            after: r(
                "  board Lead summary [company]\n  list  Lead columns [company, email]\n  block heading { text: \"Hi\" }\n",
                "  block heading { text: \"Hi\" }\n  board Lead summary [company]\n  list  Lead columns [company, email]\n",
            ),
            structural: true,
        },
        Case {
            name: "delete-block",
            ops: vec![EditOp::DeleteBlock { page: s("dashboard"), index: 1 }],
            after: r("  list  Lead columns [company, email]\n", ""),
            structural: true,
        },
        Case {
            name: "set-nav",
            ops: vec![EditOp::SetNav { slugs: vec![s("lead-detail"), s("dashboard")] }],
            after: r("nav [dashboard, lead-detail]", "nav [lead-detail, dashboard]"),
            structural: true,
        },
        Case {
            name: "add-seed-row",
            ops: vec![EditOp::AddSeedRow { line: s("Lead lead2 { company: \"Globex\" }") }],
            after: r("  Lead lead1 { company: \"Acme\" } state New\n", "  Lead lead1 { company: \"Acme\" } state New\n  Lead lead2 { company: \"Globex\" }\n"),
            structural: false,
        },
        Case {
            name: "add-query",
            ops: vec![EditOp::AddQuery { source: s("query hot = select company from Lead") }],
            after: r("query stale = select * from Lead\n", "query stale = select * from Lead\n\nquery hot = select company from Lead\n"),
            structural: false,
        },
        Case {
            name: "rename-query",
            ops: vec![EditOp::RenameQuery { from: s("open_leads"), to: s("leads_by_owner") }],
            after: r("query open_leads(who: text)", "query leads_by_owner(who: text)")
                .replace("list from open_leads(who: me)", "list from leads_by_owner(who: me)"),
            structural: true,
        },
        Case {
            name: "delete-query",
            ops: vec![EditOp::DeleteQuery { name: s("stale") }],
            after: r("\n\nquery stale = select * from Lead", ""),
            structural: true,
        },
        Case {
            name: "set-script-grants",
            ops: vec![EditOp::SetScriptGrants { script: s("refund"), grants: vec![s("read"), s("fsm")] }],
            after: r("using db write", "using db read, fsm"),
            structural: true,
        },
        Case {
            name: "clear-then-set-script-grants",
            ops: vec![
                EditOp::SetScriptGrants { script: s("refund"), grants: Vec::new() },
                EditOp::SetScriptGrants { script: s("refund"), grants: vec![s("write")] },
            ],
            after: FIXTURE.to_owned(),
            structural: true,
        },
        // ── the canvas vocabulary ────────────────────────────────────
        Case {
            name: "add-workflow",
            ops: vec![EditOp::AddWorkflow { entity: s("Activity"), initial: s("Open") }],
            after: r(
                "  lead: ref Lead\n  subject: text\n}",
                "  lead: ref Lead\n  subject: text\n\n  workflow {\n    initial Open\n    states Open\n  }\n}",
            ),
            structural: true,
        },
        Case {
            name: "set-initial",
            ops: vec![EditOp::SetInitial { board: s("Lead"), state: s("Contacted") }],
            after: r("    initial New\n", "    initial Contacted\n"),
            structural: true,
        },
        Case {
            name: "set-idempotency",
            ops: vec![EditOp::SetIdempotency {
                board: s("Lead"),
                event: None,
                parts: vec![s("job"), s("event"), s("client_key")],
            }],
            after: r(
                "    terminal Converted\n",
                "    terminal Converted\n    idempotency job, event, client_key\n",
            ),
            structural: true,
        },
        Case {
            name: "set-guarantee",
            ops: vec![EditOp::SetGuarantee {
                board: s("Lead"),
                states: vec![s("New"), s("Contacted"), s("Converted")],
            }],
            after: r(
                "    terminal Converted\n",
                "    terminal Converted\n    guarantee New -> Contacted -> Converted\n",
            ),
            structural: true,
        },
        Case {
            name: "toggle-aside",
            ops: vec![EditOp::ToggleAside {
                board: s("Lead"),
                event: s("convert"),
                aside: true,
            }],
            after: r("Qualified -> Converted {", "Qualified -> Converted aside {"),
            structural: true,
        },
        Case {
            name: "set-place",
            ops: vec![EditOp::SetPlace {
                entity: s("Lead"),
                place: s("edge"),
                conflict: s("fsm"),
            }],
            after: r(
                "entity Lead \"Lead\" plural \"Leads\" {",
                "entity Lead \"Lead\" plural \"Leads\" place edge conflict fsm {",
            ),
            structural: true,
        },
        Case {
            name: "clear-place",
            ops: vec![
                EditOp::SetPlace {
                    entity: s("Lead"),
                    place: s("edge"),
                    conflict: s("fsm"),
                },
                EditOp::SetPlace {
                    entity: s("Lead"),
                    place: s(""),
                    conflict: s(""),
                },
            ],
            after: FIXTURE.to_owned(),
            structural: true,
        },
        Case {
            name: "set-place-replicated-fsm",
            ops: vec![EditOp::SetPlace {
                entity: s("Lead"),
                place: s("replicated"),
                conflict: s("fsm"),
            }],
            after: r(
                "plural \"Leads\" {",
                "plural \"Leads\" place replicated conflict fsm {",
            ),
            structural: true,
        },
        Case {
            name: "set-mask",
            ops: vec![EditOp::SetMask {
                entity: s("Lead"),
                field: s("email"),
                roles: vec![s("ComplianceOfficer")],
            }],
            after: r(
                "  email: text pii\n",
                "  email: text pii mask except ComplianceOfficer\n",
            ),
            structural: true,
        },
        Case {
            name: "replace-mask",
            ops: vec![
                EditOp::SetMask {
                    entity: s("Lead"),
                    field: s("email"),
                    roles: vec![s("ComplianceOfficer")],
                },
                EditOp::SetMask {
                    entity: s("Lead"),
                    field: s("email"),
                    roles: vec![s("Auditor"), s("Admin")],
                },
            ],
            after: r(
                "  email: text pii\n",
                "  email: text pii mask except Auditor, Admin\n",
            ),
            structural: true,
        },
        Case {
            name: "set-allow",
            ops: vec![EditOp::SetAllow {
                entity: s("Lead"),
                field: s("company"),
                roles: vec![s("Dispatcher"), s("Admin")],
            }],
            after: r(
                "  company:  text required   // trailing\n",
                "  company:  text required allow Dispatcher, Admin   // trailing\n",
            ),
            structural: true,
        },
        Case {
            name: "clear-mask-and-allow",
            ops: vec![
                EditOp::SetMask {
                    entity: s("Lead"),
                    field: s("email"),
                    roles: vec![s("ComplianceOfficer")],
                },
                EditOp::SetAllow {
                    entity: s("Lead"),
                    field: s("company"),
                    roles: vec![s("Dispatcher")],
                },
                EditOp::SetMask {
                    entity: s("Lead"),
                    field: s("email"),
                    roles: vec![],
                },
                EditOp::SetAllow {
                    entity: s("Lead"),
                    field: s("company"),
                    roles: vec![],
                },
            ],
            after: FIXTURE.to_owned(),
            structural: true,
        },
        Case {
            name: "set-fail",
            ops: vec![EditOp::SetFail {
                board: s("Lead"),
                event: s("qualify"),
                state: s("Converted"),
            }],
            after: r(
                "qualify:  Contacted -> Qualified   requires company",
                "qualify:  Contacted -> Qualified fail Converted   requires company",
            ),
            structural: true,
        },
        Case {
            name: "clear-fail",
            ops: vec![
                EditOp::SetFail {
                    board: s("Lead"),
                    event: s("qualify"),
                    state: s("Converted"),
                },
                EditOp::SetFail {
                    board: s("Lead"),
                    event: s("qualify"),
                    state: s(""),
                },
            ],
            after: FIXTURE.to_owned(),
            structural: true,
        },
        Case {
            name: "set-terminal",
            ops: vec![EditOp::SetTerminal { board: s("Lead"), state: s("Qualified"), terminal: true }],
            after: r("terminal Converted", "terminal Converted, Qualified"),
            structural: true,
        },
        Case {
            name: "unset-terminal",
            ops: vec![EditOp::SetTerminal { board: s("Lead"), state: s("Converted"), terminal: false }],
            after: r("    terminal Converted\n", ""),
            structural: true,
        },
        Case {
            name: "rename-transition",
            ops: vec![EditOp::RenameTransition {
                board: s("Lead"),
                event: s("qualify"),
                from: None,
                new_event: s("qualify_lead"),
            }],
            after: r("qualify:  Contacted", "qualify_lead:  Contacted"),
            structural: true,
        },
        Case {
            name: "set-aliases",
            ops: vec![EditOp::SetAliases {
                entity: s("Lead"),
                singular: Some(s("Prospect")),
                plural: Some(s("Prospects")),
            }],
            after: r(
                "entity Lead \"Lead\" plural \"Leads\" {",
                "entity Lead \"Prospect\" plural \"Prospects\" {",
            ),
            structural: true,
        },
        Case {
            name: "clear-aliases",
            ops: vec![EditOp::SetAliases { entity: s("Lead"), singular: None, plural: None }],
            after: r("entity Lead \"Lead\" plural \"Leads\" {", "entity Lead {"),
            structural: true,
        },
        Case {
            name: "set-app-field",
            ops: vec![EditOp::SetAppField { key: s("tagline"), value: json!("Track leads") }],
            after: r(
                "  tagline \"t\"   // odd spacing kept",
                "  tagline \"Track leads\"   // odd spacing kept",
            ),
            structural: true,
        },
        Case {
            name: "set-app-field-new",
            ops: vec![EditOp::SetAppField { key: s("icon"), value: json!("users") }],
            after: r("  category \"Sales\"\n", "  category \"Sales\"\n  icon users\n"),
            structural: true,
        },
        Case {
            name: "set-app-field-name",
            ops: vec![EditOp::SetAppField { key: s("name"), value: json!("Customer Hub") }],
            after: r("app crm \"CRM\" {", "app crm \"Customer Hub\" {"),
            structural: true,
        },
        Case {
            name: "set-app-field-tier",
            ops: vec![EditOp::SetAppField {
                key: s("tier"),
                value: json!({ "kind": "pro_trial", "days": 14 }),
            }],
            after: r("  category \"Sales\"\n", "  category \"Sales\"\n  tier pro_trial 14d\n"),
            structural: true,
        },
        Case {
            name: "set-app-field-brand",
            ops: vec![EditOp::SetAppField {
                key: s("brand"),
                value: json!({ "primary": "#112233", "accent": null, "mode": "dark" }),
            }],
            after: r(
                "  category \"Sales\"\n",
                "  category \"Sales\"\n  brand primary #112233 mode dark\n",
            ),
            structural: true,
        },
        Case {
            name: "set-app-field-slug",
            ops: vec![EditOp::SetAppField { key: s("slug"), value: json!("acme.crm") }],
            after: r("app crm \"CRM\" {", "app `acme.crm` \"CRM\" {"),
            structural: true,
        },
        Case {
            name: "set-app-field-version",
            ops: vec![EditOp::SetAppField { key: s("version"), value: json!(3) }],
            after: r("  category \"Sales\"\n", "  category \"Sales\"\n  version 3\n"),
            structural: true,
        },
        Case {
            name: "set-page-blocks-implicit",
            ops: vec![EditOp::SetPageBlocks {
                slug: s("extra"),
                blocks: vec![
                    json!({ "type": "heading", "config": { "text": "Hi" } }),
                    json!({ "type": "entity_job_list", "config": { "schema_id": "" } }),
                ],
            }],
            after: r(
                "page extra list {}",
                "page extra list {\n  block heading { text: \"Hi\" }\n  jobs\n}",
            ),
            structural: true,
        },
        Case {
            name: "set-page-blocks",
            ops: vec![EditOp::SetPageBlocks {
                slug: s("extra"),
                blocks: vec![
                    json!({
                        "id": implicit_block_id("extra", &[0], "entity_job_list"),
                        "type": "entity_job_list",
                        "config": { "schema_id": "" },
                    }),
                    json!({
                        "id": implicit_block_id("extra", &[1], "heading"),
                        "type": "heading",
                        "config": { "text": "Hi" },
                    }),
                ],
            }],
            after: r(
                "page extra list {}",
                "page extra list {\n  jobs\n  block heading { text: \"Hi\" }\n}",
            ),
            structural: true,
        },
        Case {
            name: "component-declaration-edits",
            ops: vec![
                EditOp::AddComponent {
                    name: s("pad"),
                    props: vec![],
                    grant: vec![],
                    path: s("components/Pad.tsx"),
                },
                EditOp::SetComponentProps {
                    name: s("pad"),
                    props: vec![json!({ "name": "label", "type": "text", "required": true })],
                },
                EditOp::SetComponentGrant {
                    name: s("pad"),
                    grant: vec![s("sdk:read")],
                },
                EditOp::SetComponentPath {
                    name: s("pad"),
                    path: s("components/SignaturePad.tsx"),
                },
                EditOp::RenameComponent {
                    from: s("pad"),
                    to: s("signature-pad"),
                },
            ],
            after: r(
                "script refund action from \"scripts/refund.js\" using db write\n",
                "script refund action from \"scripts/refund.js\" using db write\n\nscript signature-pad component props (label: text required) using sdk read from \"components/SignaturePad.tsx\"\n",
            ),
            structural: false,
        },
        Case {
            name: "component-mount-follows-rename-and-use-arg",
            ops: vec![
                EditOp::AddComponent {
                    name: s("card"),
                    props: vec![
                        json!({ "name": "lead", "type": "entity", "entity": "Lead" }),
                        json!({ "name": "mode", "type": "enum", "options": ["compact", "full"] }),
                    ],
                    grant: vec![s("sdk:write"), s("sdk:fsm")],
                    path: s("components/Card.tsx"),
                },
                EditOp::AddElement {
                    scope: s("lead-detail"),
                    parent: vec![],
                    index: None,
                    line: s("use card (lead: this, mode: compact)"),
                },
                EditOp::SetUseArg {
                    scope: s("lead-detail"),
                    path: vec![2],
                    name: s("mode"),
                    value: s("full"),
                },
                EditOp::RenameComponent {
                    from: s("card"),
                    to: s("lead-card"),
                },
                EditOp::SetComponentGrant {
                    name: s("lead-card"),
                    grant: vec![],
                },
            ],
            after: r(
                "  related Activity where lead = this\n}\n",
                "  related Activity where lead = this\n  use lead-card (lead: this, mode: full)\n}\n",
            )
            .replace(
                "script refund action from \"scripts/refund.js\" using db write\n",
                "script refund action from \"scripts/refund.js\" using db write\n\nscript lead-card component props (lead: Lead, mode: enum compact, full) from \"components/Card.tsx\"\n",
            ),
            structural: false,
        },
        Case {
            name: "spa-page-edits",
            ops: vec![
                EditOp::AddSpaPage {
                    slug: s("console"),
                    title: s("Console"),
                    dir: s("console"),
                    grant: vec![s("sdk:read")],
                },
                EditOp::SetSpaDir {
                    slug: s("console"),
                    dir: s("./driver/"),
                },
                EditOp::SetPageGrant {
                    slug: s("console"),
                    grant: vec![s("sdk:write"), s("sdk:fsm")],
                },
                EditOp::SetPageGrant {
                    slug: s("console"),
                    grant: vec![],
                },
            ],
            after: r(
                "page extra list {}\n",
                "page extra list {}\n\npage console \"Console\" spa from \"driver/\" {}\n",
            ),
            structural: false,
        },
        Case {
            name: "view-declaration-edits",
            ops: vec![
                EditOp::AddView {
                    name: s("lead-card"),
                    params: vec![s("lead: Lead")],
                    body: s("text lead.company\n"),
                },
                EditOp::AddElement {
                    scope: s("lead-detail"),
                    parent: vec![],
                    index: None,
                    line: s("use lead-card (this)"),
                },
                EditOp::RenameView {
                    from: s("lead-card"),
                    to: s("card"),
                },
                EditOp::AddView {
                    name: s("spare"),
                    params: vec![s("lead: Lead")],
                    body: String::new(),
                },
                EditOp::DeleteView { name: s("spare") },
            ],
            after: r(
                "  related Activity where lead = this\n}\n",
                "  related Activity where lead = this\n  use card (this)\n}\n",
            )
            .replace(
                "entity Activity {\n  lead: ref Lead\n  subject: text\n}\n",
                "entity Activity {\n  lead: ref Lead\n  subject: text\n}\n\nview card (lead: Lead) {\n  text lead.company\n}\n",
            ),
            structural: false,
        },
        Case {
            name: "add-custom-page",
            ops: vec![EditOp::AddCustomPage {
                slug: s("portal"),
                title: s("Portal"),
                ext_id: s("acme.portal"),
                path: s("/portal"),
            }],
            after: r(
                "page extra list {}\n",
                "page extra list {}\n\npage portal \"Portal\" custom acme.portal \"/portal\" {}\n",
            ),
            structural: true,
        },
        Case {
            name: "set-page-title",
            ops: vec![EditOp::SetPageTitle { slug: s("dashboard"), title: s("Home") }],
            after: r("page dashboard \"Dashboard\" list {", "page dashboard \"Home\" list {"),
            structural: true,
        },
        Case {
            name: "set-page-title-new",
            ops: vec![EditOp::SetPageTitle { slug: s("extra"), title: s("Extra") }],
            after: r("page extra list {}", "page extra \"Extra\" list {}"),
            structural: true,
        },
        Case {
            name: "set-bindings-new",
            ops: vec![EditOp::SetBindings { bindings: vec![binding("b", "Activity")] }],
            after: r(
                "  category \"Sales\"\n",
                &format!("  category \"Sales\"\n  {BINDING_B}\n"),
            ),
            structural: false,
        },
        Case {
            name: "set-bindings-keeps-order",
            ops: vec![EditOp::SetBindings {
                bindings: vec![binding("b", "Activity"), binding("a", "Lead")],
            }],
            after: r(
                "  category \"Sales\"\n",
                &format!("  category \"Sales\"\n  {BINDINGS_BA}\n"),
            ),
            structural: false,
        },
        Case {
            name: "set-bindings-replace",
            ops: vec![
                EditOp::SetBindings { bindings: vec![binding("a", "Lead")] },
                EditOp::SetBindings { bindings: vec![binding("b", "Activity")] },
            ],
            after: r(
                "  category \"Sales\"\n",
                &format!("  category \"Sales\"\n  {BINDING_B}\n"),
            ),
            structural: false,
        },
        Case {
            name: "set-bindings-empty-removes",
            ops: vec![
                EditOp::SetBindings { bindings: vec![binding("a", "Lead")] },
                EditOp::SetBindings { bindings: vec![] },
            ],
            after: FIXTURE.to_owned(),
            structural: false,
        },
    ]
}

/// `src` with every splice's original bytes cut out.
fn outside_before(src: &str, splices: &[Splice]) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for splice in splices {
        out.push_str(src.get(cursor..splice.span.start).unwrap_or_default());
        cursor = splice.span.end;
    }
    out.push_str(src.get(cursor..).unwrap_or_default());
    out
}

/// `edited` with every splice's inserted text cut out.
fn outside_after(edited: &str, src_len: usize, splices: &[Splice]) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    let mut shift: isize = 0;
    for splice in splices {
        let start =
            usize::try_from(isize::try_from(splice.span.start).unwrap_or(0) + shift).unwrap_or(0);
        out.push_str(edited.get(cursor..start).unwrap_or_default());
        cursor = start + splice.text.len();
        shift += isize::try_from(splice.text.len()).unwrap_or(0)
            - isize::try_from(splice.span.len()).unwrap_or(0);
    }
    out.push_str(edited.get(cursor..).unwrap_or_default());
    let _ = src_len;
    out
}

fn assign_field_roles(
    doc: &mut CompiledDoc,
    entity: &str,
    field: &str,
    mask: bool,
    roles: &[String],
) -> Result<(), String> {
    let entity = doc
        .entities
        .iter_mut()
        .find(|e| e.name == entity)
        .ok_or("entity")?;
    let field = entity
        .fields
        .iter_mut()
        .find(|f| f.key == field)
        .ok_or("field")?;
    if mask {
        field.mask_except = roles.to_vec();
    } else {
        field.allow_roles = roles.to_vec();
    }
    Ok(())
}

/// The structural edit on the compiled document, for the ops whose
/// meaning is a change of the document rather than a line of source.
#[allow(clippy::too_many_lines)]
fn apply_structural(doc: &mut CompiledDoc, op: &EditOp) -> Result<(), String> {
    let board_of = |doc: &mut CompiledDoc, name: &str| -> Result<usize, String> {
        doc.boards
            .iter()
            .position(|b| b.entity_name == name)
            .ok_or_else(|| format!("board {name}"))
    };
    match op {
        EditOp::AddState { board, name, after } => {
            let i = board_of(doc, board)?;
            let states = &mut doc.boards.get_mut(i).ok_or("board")?.states;
            let at = match after {
                Some(after) => {
                    states
                        .iter()
                        .position(|s| &s.name == after)
                        .ok_or("after")?
                        + 1
                }
                None => states.len(),
            };
            states.insert(
                at,
                State {
                    name: name.clone(),
                    is_initial: false,
                    color: None,
                    sla: None,
                },
            );
        }
        EditOp::RenameState { board, from, to } => {
            let i = board_of(doc, board)?;
            let b = doc.boards.get_mut(i).ok_or("board")?;
            for state in &mut b.states {
                if &state.name == from {
                    state.name.clone_from(to);
                }
            }
            for t in &mut b.transitions {
                if &t.from == from {
                    t.from.clone_from(to);
                }
                if &t.to == from {
                    t.to.clone_from(to);
                }
            }
            for s in &mut b.terminal_states {
                if s == from {
                    s.clone_from(to);
                }
            }
            if let Some(label) = b.state_labels.remove(from) {
                b.state_labels.insert(to.clone(), label);
            }
            if let Some(seed) = &mut doc.seed {
                for job in &mut seed.jobs {
                    if job.get("schema_name").and_then(Value::as_str) == Some(board)
                        && job.get("current_state").and_then(Value::as_str) == Some(from)
                    {
                        if let Some(map) = job.as_object_mut() {
                            map.insert("current_state".to_owned(), Value::String(to.clone()));
                        }
                    }
                }
            }
        }
        EditOp::DeleteState { board, name } => {
            let i = board_of(doc, board)?;
            let b = doc.boards.get_mut(i).ok_or("board")?;
            b.states.retain(|s| &s.name != name);
            b.terminal_states.retain(|s| s != name);
            b.state_labels.remove(name);
        }
        EditOp::AddTransition {
            board,
            event,
            from,
            to,
            after,
        } => {
            let i = board_of(doc, board)?;
            let b = doc.boards.get_mut(i).ok_or("board")?;
            let at = match after {
                Some(after) => {
                    b.transitions
                        .iter()
                        .rposition(|t| &t.event == after)
                        .ok_or("after")?
                        + 1
                }
                None => b.transitions.len(),
            };
            for (k, f) in from.iter().enumerate() {
                b.transitions.insert(
                    at + k,
                    Transition {
                        event: event.clone(),
                        from: f.clone(),
                        to: to.clone(),
                        fail_state: None,
                        guard: None,
                        actions: Vec::new(),
                        requires_signature: false,
                        aside: false,
                        idempotency: None,
                        actors: Vec::new(),
                    },
                );
            }
        }
        EditOp::RepointTransition {
            board,
            event,
            from,
            to,
        } => {
            let i = board_of(doc, board)?;
            let b = doc.boards.get_mut(i).ok_or("board")?;
            let position = b
                .transitions
                .iter()
                .position(|t| &t.event == event)
                .ok_or("event")?;
            let template = b.transitions.get(position).cloned().ok_or("event")?;
            let count = b.transitions.iter().filter(|t| &t.event == event).count();
            let froms: Vec<String> = match from {
                Some(from) => from.clone(),
                None => b
                    .transitions
                    .iter()
                    .filter(|t| &t.event == event)
                    .map(|t| t.from.clone())
                    .collect(),
            };
            b.transitions.drain(position..position + count);
            for (k, f) in froms.iter().enumerate() {
                b.transitions.insert(
                    position + k,
                    Transition {
                        from: f.clone(),
                        to: to.clone().unwrap_or_else(|| template.to.clone()),
                        ..template.clone()
                    },
                );
            }
        }
        EditOp::DeleteTransition { board, event } => {
            let i = board_of(doc, board)?;
            doc.boards
                .get_mut(i)
                .ok_or("board")?
                .transitions
                .retain(|t| &t.event != event);
            doc.primitive_bindings.retain(|b| {
                let trigger = b.get("trigger");
                trigger.and_then(|t| t.get("board")).and_then(Value::as_str) != Some(board)
                    || trigger.and_then(|t| t.get("event")).and_then(Value::as_str) != Some(event)
            });
        }
        EditOp::SetGuard {
            board,
            event,
            guard: op_guard,
        } => {
            let i = board_of(doc, board)?;
            let value = match op_guard {
                GuardOp::Requires { fields } => {
                    Some(guard::tag(jsonlogic::lower_requires(fields)).map_err(|_| "guard")?)
                }
                GuardOp::Clear => None,
                GuardOp::When { .. } => return Err("when is checked through the text".to_owned()),
            };
            for t in &mut doc.boards.get_mut(i).ok_or("board")?.transitions {
                if &t.event == event {
                    t.guard.clone_from(&value);
                }
            }
        }
        EditOp::RemoveEffect {
            board,
            event,
            index,
        } => {
            let i = board_of(doc, board)?;
            for t in &mut doc.boards.get_mut(i).ok_or("board")?.transitions {
                if &t.event == event && *index < t.actions.len() {
                    t.actions.remove(*index);
                }
            }
        }
        EditOp::AddEntity { name, after } => {
            let entity = Entity {
                name: name.clone(),
                kind: None,
                fields: Vec::new(),
                rollup: None,
                locality: None,
                invariants: Vec::new(),
                comment: None,
                message_key: None,
            };
            let at = after
                .as_ref()
                .and_then(|a| doc.entities.iter().position(|e| &e.name == a))
                .map_or(doc.entities.len(), |p| p + 1);
            doc.entities.insert(at, entity);
        }
        EditOp::DeleteEntity { name } => {
            doc.entities.retain(|e| &e.name != name);
            doc.boards.retain(|b| &b.entity_name != name);
        }
        EditOp::MovePage { slug, before } => {
            let position = doc
                .pages
                .iter()
                .position(|p| &p.slug == slug)
                .ok_or("page")?;
            let page = doc.pages.remove(position);
            let at = match before {
                Some(before) => doc
                    .pages
                    .iter()
                    .position(|p| &p.slug == before)
                    .ok_or("before")?,
                None => doc.pages.len(),
            };
            doc.pages.insert(at, page);
        }
        EditOp::DeletePage { slug } => doc.pages.retain(|p| &p.slug != slug),
        EditOp::SetBlockConfigKey {
            page,
            index,
            key,
            value,
        } => {
            let p = doc
                .pages
                .iter_mut()
                .find(|p| &p.slug == page)
                .ok_or("page")?;
            let block = p.blocks.get_mut(*index).ok_or("block")?;
            let config = block
                .get_mut("config")
                .and_then(Value::as_object_mut)
                .ok_or("config")?;
            config.insert(key.clone(), value.clone());
        }
        EditOp::MoveBlock { page, from, to } => {
            let p = doc
                .pages
                .iter_mut()
                .find(|p| &p.slug == page)
                .ok_or("page")?;
            let old_ids: Vec<(usize, String)> = implicit_ids(&p.slug, &p.blocks);
            let block = p.blocks.remove(*from);
            let at = (*to).min(p.blocks.len());
            p.blocks.insert(at, block);
            reindex(&p.slug, &mut p.blocks, &old_ids);
        }
        EditOp::DeleteBlock { page, index } => {
            let p = doc
                .pages
                .iter_mut()
                .find(|p| &p.slug == page)
                .ok_or("page")?;
            let old_ids: Vec<(usize, String)> = implicit_ids(&p.slug, &p.blocks);
            p.blocks.remove(*index);
            reindex(&p.slug, &mut p.blocks, &old_ids);
        }
        EditOp::SetNav { slugs } => doc.navigation.clone_from(slugs),
        EditOp::RenameQuery { from, to } => {
            for q in &mut doc.queries {
                if &q.name == from {
                    q.name.clone_from(to);
                }
            }
            for p in &mut doc.pages {
                for block in &mut p.blocks {
                    if let Some(config) = block.get_mut("config").and_then(Value::as_object_mut) {
                        if config.get("query").and_then(Value::as_str) == Some(from) {
                            config.insert("query".to_owned(), Value::String(to.clone()));
                        }
                    }
                }
            }
        }
        EditOp::DeleteQuery { name } => doc.queries.retain(|q| &q.name != name),
        EditOp::SetScriptGrants { script, grants } => {
            for s in &mut doc.scripts {
                if &s.name == script {
                    s.grants.clone_from(grants);
                }
            }
        }
        EditOp::AddWorkflow { entity, initial } => {
            let position = doc
                .entities
                .iter()
                .position(|e| &e.name == entity)
                .ok_or("entity")?;
            let at = doc
                .boards
                .iter()
                .filter(|b| {
                    doc.entities
                        .iter()
                        .position(|e| e.name == b.entity_name)
                        .is_some_and(|p| p < position)
                })
                .count();
            doc.boards.insert(
                at,
                Board {
                    entity_name: entity.clone(),
                    ui_aliases: UiAliases {
                        singular: entity.clone(),
                        plural: format!("{entity}s"),
                    },
                    states: vec![State {
                        name: initial.clone(),
                        is_initial: true,
                        color: None,
                        sla: None,
                    }],
                    transitions: Vec::new(),
                    terminal_states: Vec::new(),
                    state_labels: BTreeMap::new(),
                    guarantee: Vec::new(),
                    idempotency: crate::compiled::Idempotency::default(),
                    invariants: Vec::new(),
                    enforce_actors: false,
                },
            );
        }
        EditOp::SetInitial { board, state } => {
            let i = board_of(doc, board)?;
            for s in &mut doc.boards.get_mut(i).ok_or("board")?.states {
                s.is_initial = &s.name == state;
            }
        }
        EditOp::SetGuarantee { board, states } => {
            let i = board_of(doc, board)?;
            doc.boards
                .get_mut(i)
                .ok_or("board")?
                .guarantee
                .clone_from(states);
        }
        EditOp::SetIdempotency {
            board,
            event,
            parts,
        } => {
            let i = board_of(doc, board)?;
            let b = doc.boards.get_mut(i).ok_or("board")?;
            let key = crate::compiled::Idempotency {
                parts: parts.clone(),
            };
            match event {
                Some(event) => {
                    for t in &mut b.transitions {
                        if &t.event == event {
                            t.idempotency = (!key.parts.is_empty()).then(|| key.clone());
                        }
                    }
                }
                None => b.idempotency = key,
            }
        }
        EditOp::ToggleAside {
            board,
            event,
            aside,
        } => {
            let i = board_of(doc, board)?;
            for t in &mut doc.boards.get_mut(i).ok_or("board")?.transitions {
                if &t.event == event {
                    t.aside = *aside;
                }
            }
        }
        EditOp::SetPlace {
            entity,
            place,
            conflict,
        } => {
            let entity = doc
                .entities
                .iter_mut()
                .find(|e| &e.name == entity)
                .ok_or("entity")?;
            entity.locality = if place.is_empty() {
                None
            } else {
                Some(Locality {
                    place: place.clone(),
                    conflict: conflict.clone(),
                })
            };
        }
        EditOp::SetMask {
            entity,
            field,
            roles,
        } => assign_field_roles(doc, entity, field, true, roles)?,
        EditOp::SetAllow {
            entity,
            field,
            roles,
        } => assign_field_roles(doc, entity, field, false, roles)?,
        EditOp::SetFail {
            board,
            event,
            state,
        } => {
            let i = board_of(doc, board)?;
            let mut seen = false;
            for transition in &mut doc.boards.get_mut(i).ok_or("board")?.transitions {
                if &transition.event == event {
                    transition.fail_state = (!state.is_empty()).then(|| state.clone());
                    seen = true;
                }
            }
            if !seen {
                return Err("transition".into());
            }
        }
        EditOp::SetTerminal {
            board,
            state,
            terminal,
        } => {
            let i = board_of(doc, board)?;
            let b = doc.boards.get_mut(i).ok_or("board")?;
            if *terminal {
                if !b.terminal_states.contains(state) {
                    b.terminal_states.push(state.clone());
                }
            } else {
                b.terminal_states.retain(|s| s != state);
            }
        }
        EditOp::RenameTransition {
            board,
            event,
            from,
            new_event,
        } => {
            let i = board_of(doc, board)?;
            for t in &mut doc.boards.get_mut(i).ok_or("board")?.transitions {
                if &t.event == event && from.as_ref().is_none_or(|from| from.contains(&t.from)) {
                    t.event.clone_from(new_event);
                }
            }
            if from.is_none() {
                for binding in &mut doc.primitive_bindings {
                    let Some(trigger) = binding.get_mut("trigger").and_then(Value::as_object_mut)
                    else {
                        continue;
                    };
                    if trigger.get("board").and_then(Value::as_str) == Some(board)
                        && trigger.get("event").and_then(Value::as_str) == Some(event)
                    {
                        trigger.insert("event".to_owned(), Value::String(new_event.clone()));
                    }
                }
            }
        }
        EditOp::SetAliases {
            entity,
            singular,
            plural,
        } => {
            if let Some(b) = doc.boards.iter_mut().find(|b| &b.entity_name == entity) {
                b.ui_aliases = UiAliases {
                    singular: singular.clone().unwrap_or_else(|| entity.clone()),
                    plural: plural.clone().unwrap_or_else(|| format!("{entity}s")),
                };
            }
        }
        EditOp::SetAppField { key, value } => {
            let strings = |v: &Value| -> Result<Vec<String>, String> {
                v.as_array()
                    .ok_or("list")?
                    .iter()
                    .map(|s| {
                        s.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| "string".to_owned())
                    })
                    .collect()
            };
            match (key.as_str(), value) {
                ("name", Value::String(s)) => doc.meta.name.clone_from(s),
                ("slug", Value::String(s)) => doc.meta.slug.clone_from(s),
                ("version", v) => {
                    doc.meta.version = v
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or("a revision number")?;
                }
                ("tagline", Value::String(s)) => doc.meta.tagline.clone_from(s),
                ("category", Value::String(s)) => doc.meta.category.clone_from(s),
                ("icon", Value::String(s)) => doc.meta.icon.clone_from(s),
                ("industries", v) => doc.meta.industries = strings(v)?,
                ("authors", v) => doc.meta.authors = strings(v)?,
                ("tier", v) => {
                    doc.tier = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                }
                ("brand", v) => {
                    doc.branding = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                }
                ("classification", v) => {
                    doc.meta.classification =
                        serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                }
                _ => {
                    return Err(format!(
                        "app field {key} = {value} is checked through the text"
                    ))
                }
            }
        }
        EditOp::SetPageBlocks { slug, blocks } => {
            let p = doc
                .pages
                .iter_mut()
                .find(|p| &p.slug == slug)
                .ok_or("page")?;
            p.blocks = super::ops::with_implicit_ids(slug, blocks);
        }
        EditOp::AddCustomPage {
            slug,
            title,
            ext_id,
            path,
        } => doc.pages.push(Page {
            slug: slug.clone(),
            kind: "custom".to_owned(),
            entity_name: None,
            blocks: Vec::new(),
            ext_id: Some(ext_id.clone()),
            ext_page_path: Some(path.clone()),
            spa_dir: None,
            grant: Vec::new(),
            spa_files: std::collections::BTreeMap::new(),
            title: Some(title.clone()),
            message_key: None,
            comment: None,
        }),
        EditOp::SetPageTitle { slug, title } => {
            let p = doc
                .pages
                .iter_mut()
                .find(|p| &p.slug == slug)
                .ok_or("page")?;
            p.title = (!title.is_empty()).then(|| title.clone());
        }
        other => return Err(format!("{other:?} is checked through the text")),
    }
    Ok(())
}

/// `(index, implicit id)` for every block whose id is its implicit one.
fn implicit_ids(slug: &str, blocks: &[Value]) -> Vec<(usize, String)> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let id = b.get("id")?.as_str()?;
            let block_type = b.get("type")?.as_str()?;
            (id == implicit_block_id(slug, &[i], block_type)).then(|| (i, id.to_owned()))
        })
        .collect()
}

/// Give every block that carried an implicit id the implicit id of its
/// new position.
fn reindex(slug: &str, blocks: &mut [Value], old_ids: &[(usize, String)]) {
    for (i, block) in blocks.iter_mut().enumerate() {
        let Some(block_type) = block.get("type").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let was_implicit = block
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| old_ids.iter().any(|(_, old)| old == id));
        if was_implicit {
            if let Some(map) = block.as_object_mut() {
                map.insert(
                    "id".to_owned(),
                    Value::String(implicit_block_id(slug, &[i], &block_type)),
                );
            }
        }
    }
}

#[test]
fn every_op_preserves_everything_outside_its_spans() -> Result<(), String> {
    for case in cases() {
        let mut text = FIXTURE.to_owned();
        let mut doc = compile_src(FIXTURE).map_err(|e| format!("{}: fixture: {e}", case.name))?;
        for op in &case.ops {
            let tree = crate::parse(&text).cst;
            let splices = plan(&tree, op).map_err(|e| format!("{}: {op:?}: {e}", case.name))?;
            let edited =
                crate::print(&crate::edit(&tree, op).map_err(|e| format!("{}: {e}", case.name))?);
            assert_eq!(
                edited,
                apply(&text, &splices),
                "{}: edit applies its own plan",
                case.name
            );
            assert_eq!(
                outside_before(&text, &splices),
                outside_after(&edited, text.len(), &splices),
                "{}: bytes outside the spans changed",
                case.name
            );
            if case.structural {
                apply_structural(&mut doc, op).map_err(|e| format!("{}: {e}", case.name))?;
            }
            text = edited;
        }
        assert_eq!(text, case.after, "{}: expected text", case.name);
        let compiled = compile_src(&text)
            .map_err(|e| format!("{}: after does not compile: {e}", case.name))?;
        if case.structural {
            assert_eq!(
                compiled.canonical_json().map_err(|e| e.to_string())?,
                doc.canonical_json().map_err(|e| e.to_string())?,
                "{}: structural edit",
                case.name
            );
        }
    }
    Ok(())
}

/// A workflow `aliases` clause names states. Renaming a state rewrites the
/// alias ident and moves the compiled label; deleting one drops that entry,
/// and deleting the last entry drops the clause. Law 3 still holds.
#[test]
#[allow(clippy::too_many_lines)]
fn rename_and_delete_rewrite_stage_aliases() -> Result<(), String> {
    const SRC: &str = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

entity Project "Project" plural "Projects" {
  title: text

  workflow {
    initial Inquiry
    states Inquiry, Booked, InProduction, Lost
    terminal Lost
    aliases {
      InProduction "In the shop"
      Lost "Abandoned"
    }

    book: Inquiry -> Booked
    make: Booked -> InProduction
  }
}
"#;
    const RENAMED: &str = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

entity Project "Project" plural "Projects" {
  title: text

  workflow {
    initial Inquiry
    states Inquiry, Booked, InShop, Lost
    terminal Lost
    aliases {
      InShop "In the shop"
      Lost "Abandoned"
    }

    book: Inquiry -> Booked
    make: Booked -> InShop
  }
}
"#;
    const DROPPED: &str = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

entity Project "Project" plural "Projects" {
  title: text

  workflow {
    initial Inquiry
    states Inquiry, Booked, InShop
    aliases {
      InShop "In the shop"
    }

    book: Inquiry -> Booked
    make: Booked -> InShop
  }
}
"#;
    const ONLY: &str = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

entity Project "Project" plural "Projects" {
  title: text

  workflow {
    initial Inquiry
    states Inquiry, Lost
    aliases {
      Lost "Abandoned"
    }
  }
}
"#;
    const CLEARED: &str = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

entity Project "Project" plural "Projects" {
  title: text

  workflow {
    initial Inquiry
    states Inquiry
  }
}
"#;

    fn law3(text: &str, doc: &mut CompiledDoc, op: &EditOp, after: &str) -> Result<String, String> {
        let tree = crate::parse(text).cst;
        let splices = plan(&tree, op).map_err(|e| format!("{op:?}: {e}"))?;
        let edited = crate::print(&crate::edit(&tree, op).map_err(|e| e.to_string())?);
        assert_eq!(edited, apply(text, &splices), "edit applies its own plan");
        assert_eq!(
            outside_before(text, &splices),
            outside_after(&edited, text.len(), &splices),
            "bytes outside the spans changed"
        );
        apply_structural(doc, op)?;
        assert_eq!(edited, after, "expected text");
        let compiled = compile_src(&edited).map_err(|e| format!("after does not compile: {e}"))?;
        assert_eq!(
            compiled.canonical_json().map_err(|e| e.to_string())?,
            doc.canonical_json().map_err(|e| e.to_string())?,
            "structural edit"
        );
        Ok(edited)
    }

    let mut doc = compile_src(SRC).map_err(|e| format!("fixture: {e}"))?;
    let renamed = law3(
        SRC,
        &mut doc,
        &EditOp::RenameState {
            board: s("Project"),
            from: s("InProduction"),
            to: s("InShop"),
        },
        RENAMED,
    )?;
    let board = doc
        .boards
        .iter()
        .find(|b| b.entity_name == "Project")
        .ok_or("board")?;
    assert_eq!(
        board.state_labels.get("InShop").map(String::as_str),
        Some("In the shop")
    );
    assert!(
        !board.state_labels.contains_key("InProduction"),
        "the old id kept a label"
    );
    law3(
        &renamed,
        &mut doc,
        &EditOp::DeleteState {
            board: s("Project"),
            name: s("Lost"),
        },
        DROPPED,
    )?;
    assert_eq!(
        doc.boards
            .iter()
            .find(|b| b.entity_name == "Project")
            .and_then(|b| b.state_labels.get("InShop"))
            .map(String::as_str),
        Some("In the shop")
    );
    assert!(
        !doc.boards
            .iter()
            .find(|b| b.entity_name == "Project")
            .is_some_and(|b| b.state_labels.contains_key("Lost")),
        "the deleted state kept a label"
    );

    let mut doc = compile_src(ONLY).map_err(|e| format!("fixture: {e}"))?;
    let cleared = law3(
        ONLY,
        &mut doc,
        &EditOp::DeleteState {
            board: s("Project"),
            name: s("Lost"),
        },
        CLEARED,
    )?;
    assert!(
        !cleared.contains("aliases"),
        "the emptied aliases clause stayed:\n{cleared}"
    );
    assert!(
        doc.boards
            .iter()
            .find(|b| b.entity_name == "Project")
            .is_some_and(|b| b.state_labels.is_empty()),
        "the last label stayed"
    );
    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn edits_that_cannot_apply_say_why() {
    let tree = crate::parse(FIXTURE).cst;
    let cases: Vec<(EditOp, &str)> = vec![
        (
            EditOp::SetBindings {
                bindings: vec![json!({
                    "binding_id": "x",
                    "primitive": "fastyoke.field_mutator",
                    "trigger": { "kind": "on_transition", "board": "Lead", "event": "convert" },
                    "config": {},
                })],
            },
            "attached to transition `Lead.convert`",
        ),
        (
            EditOp::SetBindings {
                bindings: vec![json!({ "binding_id": "x", "config": {} })],
            },
            "is not a binding",
        ),
        (
            EditOp::DeleteState {
                board: "Lead".into(),
                name: "New".into(),
            },
            "initial",
        ),
        (
            EditOp::DeleteField {
                entity: "Lead".into(),
                name: "company".into(),
                boards: vec![],
            },
            "still used",
        ),
        (
            EditOp::DeleteField {
                entity: "Lead".into(),
                name: "nope".into(),
                boards: vec![],
            },
            "not found",
        ),
        (
            EditOp::RenameField {
                entity: "Lead".into(),
                from: "nope".into(),
                to: "other".into(),
                boards: vec![],
            },
            "not found",
        ),
        (
            EditOp::DeleteState {
                board: "Lead".into(),
                name: "Converted".into(),
            },
            "used by transition",
        ),
        (
            EditOp::AddState {
                board: "Lead".into(),
                name: "New".into(),
                after: None,
            },
            "already",
        ),
        (
            EditOp::AddState {
                board: "Nope".into(),
                name: "X".into(),
                after: None,
            },
            "not found",
        ),
        (
            EditOp::DeleteTransition {
                board: "Lead".into(),
                event: "nope".into(),
            },
            "not found",
        ),
        (
            EditOp::SetBlockConfigKey {
                page: "dashboard".into(),
                index: 0,
                key: "x".into(),
                value: json!(1),
            },
            "sugar block",
        ),
        (
            EditOp::AddEntity {
                name: "Lead".into(),
                after: None,
            },
            "exists",
        ),
        (
            EditOp::AddPage {
                slug: "dashboard".into(),
                kind: "list".into(),
                title: None,
                entity: None,
            },
            "exists",
        ),
        (
            EditOp::AddField {
                entity: "Lead".into(),
                line: "broken: :".into(),
                after: None,
            },
            "does not parse",
        ),
        (
            EditOp::AddWorkflow {
                entity: "Lead".into(),
                initial: "New".into(),
            },
            "already has a workflow",
        ),
        (
            EditOp::SetInitial {
                board: "Lead".into(),
                state: "Nope".into(),
            },
            "not found",
        ),
        (
            EditOp::SetTerminal {
                board: "Lead".into(),
                state: "Nope".into(),
                terminal: true,
            },
            "not found",
        ),
        (
            EditOp::RenameTransition {
                board: "Lead".into(),
                event: "qualify".into(),
                from: None,
                new_event: "convert".into(),
            },
            "exists",
        ),
        (
            EditOp::RenameTransition {
                board: "Lead".into(),
                event: "qualify".into(),
                from: Some(vec!["New".into()]),
                new_event: "x".into(),
            },
            "not found",
        ),
        (
            EditOp::SetAppField {
                key: "colour".into(),
                value: json!("red"),
            },
            "cannot be edited",
        ),
        (
            EditOp::SetAppField {
                key: "tier".into(),
                value: json!("gold"),
            },
            "takes a tier",
        ),
        (
            EditOp::SetAppField {
                key: "name".into(),
                value: Value::Null,
            },
            "is a string",
        ),
        (
            EditOp::AddCustomPage {
                slug: "dashboard".into(),
                title: "T".into(),
                ext_id: "acme.x".into(),
                path: "/x".into(),
            },
            "exists",
        ),
    ];
    for (op, expected) in cases {
        let error = crate::edit(&tree, &op)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(error.contains(expected), "{op:?}: {error}");
    }
}

#[test]
fn crlf_sources_keep_their_newlines() -> Result<(), String> {
    let src = "app a \"A\" {}\r\nentity L {\r\n  a: text\r\n  workflow {\r\n    initial A\r\n    states A\r\n  }\r\n}\r\n";
    let tree = crate::parse(src).cst;
    let edited = crate::print(
        &crate::edit(
            &tree,
            &EditOp::AddField {
                entity: "L".into(),
                line: "b: text".into(),
                after: None,
            },
        )
        .map_err(|e| e.to_string())?,
    );
    assert_eq!(edited, "app a \"A\" {}\r\nentity L {\r\n  a: text\r\n  b: text\r\n  workflow {\r\n    initial A\r\n    states A\r\n  }\r\n}\r\n");
    let edited = crate::print(
        &crate::edit(
            &tree,
            &EditOp::AddTransition {
                board: "L".into(),
                event: "go".into(),
                from: vec!["A".into()],
                to: "A".into(),
                after: None,
            },
        )
        .map_err(|e| e.to_string())?,
    );
    assert!(
        edited.contains("    states A\r\n    go: A -> A\r\n"),
        "{edited:?}"
    );
    Ok(())
}

#[test]
fn rename_entity_follows_a_bridge_paired_with_this_app() -> Result<(), String> {
    let src = "app crm \"CRM\" {\n  tagline \"t\"\n  category \"c\"\n}\n\nentity Order {\n  workflow {\n    initial New\n    states New\n  }\n}\n\nbridge Order with Order via order_id view history\nbridge Order from acme.ledger.Order via order_id view create\n";
    let tree = crate::parse(src).cst;
    let edited = crate::print(
        &crate::edit(
            &tree,
            &EditOp::RenameEntity {
                from: "Order".into(),
                to: "Sale".into(),
            },
        )
        .map_err(|e| e.to_string())?,
    );
    // A bare paired name is this app's entity and follows; a listing-
    // qualified one names another app's entity and stays.
    assert!(
        edited.contains("bridge Sale with Sale via order_id view history"),
        "{edited}"
    );
    assert!(
        edited.contains("bridge Sale from acme.ledger.Order via order_id view create"),
        "{edited}"
    );
    Ok(())
}

#[test]
fn placeholders_for_missing_wiring_read_back_as_absent() -> Result<(), String> {
    // `_` and `""` are what the decompiler writes for a custom page without
    // an extension and a bridge without a subject; compiling them must not
    // invent wiring the document never had.
    let src = "app crm \"CRM\" {\n  tagline \"t\"\n  category \"c\"\n}\n\nentity Order {\n  workflow {\n    initial New\n    states New\n  }\n}\n\npage dash custom _ \"\" {}\n\nbridge _ with Order via order_id view history\n";
    let doc = crate::compile(&crate::parse(src)).map_err(|r| format!("{r:?}"))?;
    let page = doc.pages.first().ok_or("a page")?;
    assert_eq!(page.kind, "custom");
    assert_eq!(page.ext_id, None);
    assert_eq!(page.ext_page_path, None);
    let bridge = doc.bridges.first().ok_or("a bridge")?;
    assert_eq!(bridge.entity, None);
    assert_eq!(bridge.paired_entity, "Order");
    // And the round trip is stable.
    let again = crate::print(&crate::decompile(&doc));
    let doc2 = crate::compile(&crate::parse(&again)).map_err(|r| format!("{r:?}"))?;
    assert_eq!(doc2, doc);
    Ok(())
}

#[test]
fn ops_serialize_as_tagged_json() -> Result<(), String> {
    let op = EditOp::SetGuard {
        board: "Lead".into(),
        event: "qualify".into(),
        guard: GuardOp::Requires {
            fields: vec!["company".into()],
        },
    };
    let json = serde_json::to_value(&op).map_err(|e| e.to_string())?;
    assert_eq!(
        json,
        json!({ "op": "set_guard", "board": "Lead", "event": "qualify", "guard": { "kind": "requires", "fields": ["company"] } })
    );
    let back: EditOp = serde_json::from_value(json).map_err(|e| e.to_string())?;
    assert_eq!(back, op);
    Ok(())
}

#[cfg(fastyoke_monorepo)]
#[test]
#[ignore = "writes corpus/edits/*.json; run on demand"]
fn regenerate_edit_fixtures() -> Result<(), String> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus/edits");
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let all = cases()
        .into_iter()
        .map(|c| (FIXTURE, c))
        .chain(element_cases().into_iter().map(|c| (ELEMENT_FIXTURE, c)));
    for (before, case) in all {
        let fixture =
            json!({ "name": case.name, "ops": case.ops, "before": before, "after": case.after });
        let path = format!("{dir}/{}.json", case.name);
        let text = serde_json::to_string_pretty(&fixture).map_err(|e| e.to_string())?;
        std::fs::write(&path, format!("{text}\n")).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

/// A rename is only done when nothing still says the old name — the
/// fixture's guard, board, list, detail field, query and seed row all name
/// `company`, and the compiled document is where a missed one shows up.
#[test]
#[allow(clippy::expect_used)]
fn rename_field_leaves_no_trace_of_the_old_name() {
    let tree = crate::parse(FIXTURE).cst;
    let op = EditOp::RenameField {
        entity: "Lead".into(),
        from: "company".into(),
        to: "org".into(),
        boards: vec![],
    };
    let edited = crate::print(&crate::edit(&tree, &op).expect("edit applies"));
    let doc = compile_src(&edited).expect("the renamed source compiles");
    let json = doc.canonical_json().expect("canonical json").to_string();
    assert!(
        !json.contains("\"company\""),
        "the compiled document still names `company`:\n{json}"
    );
    assert!(
        json.contains("\"org\""),
        "the new name is not in the document"
    );
}

/// A board whose name is not an entity belongs to a schema the source
/// cannot resolve (a listing's `bid_lifecycle` for entity `bid`). Renaming
/// a field it lists is refused until the caller says whose board it is —
/// the alternative is to leave a summary naming a field that is gone.
#[test]
#[allow(clippy::expect_used)]
fn a_board_the_source_cannot_attribute_needs_the_caller() {
    const SRC: &str = "app shop \"Shop\" {\n  tagline \"t\"\n}\n\nentity bid \"Bid\" {\n  scope: text\n  total: number\n}\n\npage p \"P\" list {\n  board bid_lifecycle #j1 summary [scope, total]\n}\n";
    let tree = crate::parse(SRC).cst;

    let blind = EditOp::RenameField {
        entity: "bid".into(),
        from: "total".into(),
        to: "amount".into(),
        boards: vec![],
    };
    let err = crate::edit(&tree, &blind).expect_err("refuses an unattributed board");
    let message = err.to_string();
    assert!(
        message.contains("bid_lifecycle") && message.contains("boards"),
        "the refusal must name the board and the way out: {message}"
    );

    let told = EditOp::RenameField {
        entity: "bid".into(),
        from: "total".into(),
        to: "amount".into(),
        boards: vec!["bid_lifecycle".into()],
    };
    let edited = crate::print(&crate::edit(&tree, &told).expect("applies once told"));
    assert!(
        edited.contains("summary [scope, amount]"),
        "the board summary is rewritten:\n{edited}"
    );
    assert!(
        !edited.contains("total"),
        "no trace of the old name:\n{edited}"
    );
}

#[cfg(fastyoke_monorepo)]
/// Replacing a shipped listing's app-clause bindings with themselves is a
/// no-op, byte for byte: `SetBindings` prints the decompiler's list
/// literal and keeps an aligned key's padding.
#[test]
#[allow(clippy::expect_used, clippy::panic)]
fn set_bindings_with_a_sources_own_bindings_changes_nothing() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../backend/assets/yokes");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).expect("listing sources") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("yoke") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read");
        let doc = compile_src(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let orphans: Vec<Value> = crate::decompile::Bindings::of(&doc)
            .orphans
            .into_iter()
            .cloned()
            .collect();
        let tree = crate::parse(&src).cst;
        let op = EditOp::SetBindings { bindings: orphans };
        let splices = plan(&tree, &op).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(apply(&src, &splices), src, "{}", path.display());
        checked += 1;
    }
    assert!(checked > 20, "only {checked} sources found");
}

// ── element addressing ───────────────────────────────────────────────

fn head_word(node: &crate::cst::SyntaxNode) -> String {
    crate::walk::first_word(node)
        .map(|t| t.name().to_owned())
        .unwrap_or_default()
}

#[test]
fn element_at_walks_sugar_bodies_and_refuses_generic_interiors() {
    let src = r#"app t "T" {
  tagline "t"
  category "t"
  icon box
}

entity Lead {
  company: text
}

page lead-detail detail Lead {
  section "Details" {
    field company
    section "Inner" { field company label "Again" }
  }
  block columns { children: [[{ type: "heading", config: { text: "x" } }]] }
  related Lead where company = this
}

contribute to Lead {
  section "From another app" { field company }
}
"#;
    let parsed = crate::parse(src);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let printed = parsed.cst.print();
    let planner = super::ops::Planner::new(&parsed.cst, &printed);

    let at = |scope: &str, path: &[usize]| planner.element_at(scope, path).map(head_word);
    assert_eq!(at("lead-detail", &[0]).as_deref(), Ok("section"));
    assert_eq!(at("lead-detail", &[0, 0]).as_deref(), Ok("field"));
    assert_eq!(at("lead-detail", &[0, 1]).as_deref(), Ok("section"));
    assert_eq!(at("lead-detail", &[0, 1, 0]).as_deref(), Ok("field"));
    assert_eq!(at("lead-detail", &[1]).as_deref(), Ok("block"));
    assert_eq!(at("lead-detail", &[2]).as_deref(), Ok("related"));
    assert_eq!(at("contribute:Lead", &[0, 0]).as_deref(), Ok("field"));

    let not_found = |scope: &str, path: &[usize]| match planner.element_at(scope, path) {
        Err(super::EditError::NotFound(what)) => what,
        other => format!("unexpected: {other:?}"),
    };
    assert_eq!(
        not_found("lead-detail", &[0, 5]),
        "element 0.5 of `lead-detail`"
    );
    assert_eq!(not_found("lead-detail", &[9]), "element 9 of `lead-detail`");
    assert_eq!(not_found("nope", &[0]), "page `nope`");
    assert_eq!(
        not_found("contribute:Other", &[0]),
        "contribution to `Other`"
    );
    assert_eq!(not_found("view:v", &[0]), "view `v`");
    assert_eq!(
        not_found("lead-detail", &[]),
        "an empty path into `lead-detail`"
    );

    // A generic block's JSON children are one item.
    match planner.element_at("lead-detail", &[1, 0, 0]) {
        Err(super::EditError::Unsupported(what)) => {
            assert_eq!(
                what,
                "element 1.0 of `lead-detail` (inside a generic block)"
            );
        }
        other => unreachable!("expected Unsupported, got {other:?}"),
    }
    // A leaf sugar block has no body to descend into either.
    match planner.element_at("lead-detail", &[2, 0]) {
        Err(super::EditError::Unsupported(_)) => {}
        other => unreachable!("expected Unsupported, got {other:?}"),
    }
}

/// Drop every id the compiler filled, keeping the pinned one.
fn strip(block: &mut Value) {
    if let Some(map) = block.as_object_mut() {
        if map.get("id").and_then(Value::as_str) != Some("pinned") {
            map.remove("id");
        }
        if let Some(config) = map.get_mut("config").and_then(Value::as_object_mut) {
            for key in ["children", "tabs", "detail", "master"] {
                if let Some(v) = config.get_mut(key) {
                    strip_value(v);
                }
            }
        }
    }
}
fn strip_value(v: &mut Value) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(strip_value),
        Value::Object(map) if map.contains_key("type") => strip(v),
        Value::Object(map) => {
            if let Some(children) = map.get_mut("children") {
                strip_value(children);
            }
        }
        _ => {}
    }
}

#[test]
fn nested_ids_agree_between_the_compiler_and_the_edit_ops() -> Result<(), String> {
    let src = r#"app t "T" {
  tagline "t"
  category "t"
  icon box
}

entity Lead {
  company: text
}

page ws "Workspace" list Lead {
  list Lead
  block columns { count: 2, children: [[{ type: "heading", config: { text: "a" } }], [{ type: "tabs", config: { tabs: [{ label: "T", children: [{ type: "paragraph", config: { text: "b" } }, { id: "pinned", type: "paragraph", config: { text: "c" } }] }] } }]] }
}
"#;
    let doc = compile_src(src)?;
    let page = doc.pages.first().ok_or("no page")?;
    let compiled = &page.blocks;
    // Strip every id the compiler filled (keep the pinned one) and let the
    // edit ops fill them back: the results must be identical.
    let mut stripped = compiled.clone();
    stripped.iter_mut().for_each(strip);
    let filled = super::ops::with_implicit_ids("ws", &stripped);
    assert_eq!(&filled, compiled);
    let ids = crate::layout::all_ids(compiled);
    assert_eq!(ids.len(), 6, "{ids:?}");
    assert!(ids.iter().any(|id| id == "pinned"));
    assert_eq!(
        compiled
            .get(1)
            .and_then(|b| b.pointer("/config/children/1/0/config/tabs/0/children/0/id"))
            .and_then(Value::as_str),
        Some(implicit_block_id("ws", &[1, 1, 0, 0, 0], "paragraph").as_str())
    );
    // Decompiling prints the filled ids into the literal; recompiling keeps them.
    let source = crate::print(&crate::decompile(&doc));
    let again = compile_src(&source)?;
    assert_eq!(
        again.canonical_json().map_err(|e| e.to_string())?,
        doc.canonical_json().map_err(|e| e.to_string())?
    );
    Ok(())
}

// ── element-grained ops ──────────────────────────────────────────────

/// A source with nested sections, a trailing comment and odd spacing, for
/// the element fixtures (`corpus/edits/element-*.json`).
pub(crate) const ELEMENT_FIXTURE: &str = r#"app crm "CRM" {
  tagline "t"
  category "Sales"
}

entity Lead "Lead" plural "Leads" {
  company: text required
  email: text pii
  amount: number

  workflow {
    initial New
    states New, Won
    terminal Won

    win: New -> Won
  }
}

entity Activity {
  lead: ref Lead
  subject: text
}

page dashboard "Dashboard" list Lead {
  board Lead summary [company] label "Pipeline"   // trailing
  list  Lead columns [company, email] size 20 sort company desc
  block heading { text: "Hi", level: 1 }
}

page lead-detail detail Lead {
  section "Details" {
    field company
    section "Contact" {
      field email label "Email"
    }
  }
  related Activity where lead = this columns [subject]
  jobs
}

nav [dashboard, lead-detail]
home dashboard
"#;

fn er(from: &str, to: &str) -> String {
    assert!(
        ELEMENT_FIXTURE.contains(from),
        "element fixture lacks {from:?}"
    );
    ELEMENT_FIXTURE.replace(from, to)
}

const CONTACT_NESTED: &str =
    "    section \"Contact\" {\n      field email label \"Email\"\n    }\n";
const RELATED_LINE: &str = "  related Activity where lead = this columns [subject]\n";

#[allow(clippy::too_many_lines)]
pub(crate) fn element_cases() -> Vec<Case> {
    let s = |v: &str| v.to_owned();
    let p = |v: &[usize]| v.to_vec();
    vec![
        Case {
            name: "element-add-into-section",
            ops: vec![EditOp::AddElement { scope: s("lead-detail"), parent: p(&[0, 1]), index: None, line: s("field amount") }],
            after: er("      field email label \"Email\"\n", "      field email label \"Email\"\n      field amount\n"),
            structural: false,
        },
        Case {
            name: "element-add-first-top",
            ops: vec![EditOp::AddElement { scope: s("dashboard"), parent: p(&[]), index: Some(0), line: s("jobs") }],
            after: er("  board Lead summary [company]", "  jobs\n  board Lead summary [company]"),
            structural: false,
        },
        Case {
            name: "element-add-multiline",
            ops: vec![EditOp::AddElement { scope: s("lead-detail"), parent: p(&[]), index: None, line: s("section \"Group\" {\n  field company\n}") }],
            after: er("  jobs\n}", "  jobs\n  section \"Group\" {\n    field company\n  }\n}"),
            structural: false,
        },
        Case {
            name: "element-move-out-of-section",
            ops: vec![EditOp::MoveElement { scope: s("lead-detail"), from: p(&[0, 1]), to: p(&[1]) }],
            after: er(CONTACT_NESTED, "").replace(RELATED_LINE, &format!("  section \"Contact\" {{\n    field email label \"Email\"\n  }}\n{RELATED_LINE}")),
            structural: true,
        },
        Case {
            name: "element-move-into-section",
            ops: vec![EditOp::MoveElement { scope: s("lead-detail"), from: p(&[1]), to: p(&[0, 0]) }],
            after: er(RELATED_LINE, "").replace("    field company\n", "    related Activity where lead = this columns [subject]\n    field company\n"),
            structural: true,
        },
        Case {
            name: "element-move-same-parent",
            ops: vec![EditOp::MoveElement { scope: s("dashboard"), from: p(&[2]), to: p(&[0]) }],
            after: er(
                "  board Lead summary [company] label \"Pipeline\"   // trailing\n  list  Lead columns [company, email] size 20 sort company desc\n  block heading { text: \"Hi\", level: 1 }\n",
                "  block heading { text: \"Hi\", level: 1 }\n  board Lead summary [company] label \"Pipeline\"   // trailing\n  list  Lead columns [company, email] size 20 sort company desc\n",
            ),
            structural: true,
        },
        Case {
            name: "element-move-into-later-container",
            // `[0, 1]` is the `Contact` section as the tree stands now; once
            // `field company` is cut it would be `[0, 0]`.
            ops: vec![EditOp::MoveElement { scope: s("lead-detail"), from: p(&[0, 0]), to: p(&[0, 1, 0]) }],
            after: er("    field company\n", "").replace("      field email", "      field company\n      field email"),
            structural: true,
        },
        Case {
            name: "element-gate-add-after-body",
            ops: vec![EditOp::SetElementGate { scope: s("lead-detail"), path: p(&[0, 1]), expr: Some(s(" amount > 0 ")) }],
            after: er("      field email label \"Email\"\n    }\n", "      field email label \"Email\"\n    } when amount > 0\n"),
            structural: false,
        },
        Case {
            name: "element-gate-add-replace-remove",
            ops: vec![
                EditOp::SetElementGate { scope: s("lead-detail"), path: p(&[2]), expr: Some(s("amount > 0")) },
                EditOp::SetElementGate { scope: s("lead-detail"), path: p(&[2]), expr: Some(s("amount > 10")) },
            ],
            after: er("  jobs\n", "  jobs when amount > 10\n"),
            structural: false,
        },
        Case {
            name: "element-gate-remove",
            ops: vec![
                EditOp::SetElementGate { scope: s("lead-detail"), path: p(&[2]), expr: Some(s("amount > 0")) },
                EditOp::SetElementGate { scope: s("lead-detail"), path: p(&[2]), expr: None },
                EditOp::SetElementGate { scope: s("lead-detail"), path: p(&[2]), expr: None },
            ],
            after: ELEMENT_FIXTURE.to_owned(),
            structural: false,
        },
        Case {
            name: "element-delete-nested",
            ops: vec![EditOp::DeleteElement { scope: s("lead-detail"), path: p(&[0, 1, 0]) }],
            after: er("      field email label \"Email\"\n", ""),
            structural: true,
        },
        Case {
            name: "element-delete-section",
            ops: vec![EditOp::DeleteElement { scope: s("lead-detail"), path: p(&[0]) }],
            after: er("  section \"Details\" {\n    field company\n    section \"Contact\" {\n      field email label \"Email\"\n    }\n  }\n", ""),
            structural: true,
        },
        Case {
            name: "element-set-prop-replace",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[1]), key: s("page_size"), value: json!(5), convert: false }],
            after: er("size 20", "size 5"),
            structural: true,
        },
        Case {
            name: "element-set-prop-insert-canonical",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[1]), key: s("label"), value: json!("Leads"), convert: false }],
            after: er("columns [company, email] size 20", "columns [company, email] label \"Leads\" size 20"),
            structural: true,
        },
        Case {
            name: "element-set-prop-append",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[1]), key: s("layout"), value: json!("table"), convert: false }],
            after: er("sort company desc\n", "sort company desc layout table\n"),
            structural: true,
        },
        Case {
            name: "element-set-prop-remove",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[0]), key: s("label"), value: Value::Null, convert: false }],
            after: er("summary [company] label \"Pipeline\"   // trailing", "summary [company]   // trailing"),
            structural: true,
        },
        Case {
            name: "element-set-prop-sort-dir",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[1]), key: s("default_sort_dir"), value: json!("asc"), convert: false }],
            after: er("sort company desc", "sort company asc"),
            structural: true,
        },
        Case {
            name: "element-set-prop-subject",
            ops: vec![EditOp::SetElementProp { scope: s("lead-detail"), path: p(&[0]), key: s("label"), value: json!("Info"), convert: false }],
            after: er("section \"Details\" {", "section \"Info\" {"),
            structural: true,
        },
        Case {
            name: "element-set-prop-generic-remove",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[2]), key: s("level"), value: Value::Null, convert: false }],
            after: er("block heading { text: \"Hi\", level: 1 }", "block heading { text: \"Hi\" }"),
            structural: true,
        },
        Case {
            name: "element-set-prop-convert",
            ops: vec![EditOp::SetElementProp { scope: s("dashboard"), path: p(&[1]), key: s("fixed_filter"), value: json!({ "field": "owner", "value": "me" }), convert: true }],
            after: er(
                "list  Lead columns [company, email] size 20 sort company desc",
                "block entity_list { columns: [\"company\", \"email\"], default_sort_dir: \"desc\", default_sort_field: \"company\", entity_name: \"Lead\", fixed_filter: { field: \"owner\", value: \"me\" }, page_size: 20 }",
            ),
            structural: true,
        },
        Case {
            name: "element-wrap",
            ops: vec![EditOp::WrapElement { scope: s("lead-detail"), path: p(&[1]), head: s("section \"Activity\"") }],
            after: er(RELATED_LINE, "  section \"Activity\" {\n    related Activity where lead = this columns [subject]\n  }\n"),
            structural: true,
        },
        Case {
            name: "element-unwrap",
            ops: vec![EditOp::UnwrapElement { scope: s("lead-detail"), path: p(&[0, 1]) }],
            after: er(CONTACT_NESTED, "    field email label \"Email\"\n"),
            structural: true,
        },
        Case {
            name: "element-pin",
            ops: vec![EditOp::PinElementId { scope: s("dashboard"), path: p(&[1]), id: s("leads") }],
            after: er("list  Lead columns", "list  Lead #leads columns"),
            structural: true,
        },
        Case {
            name: "element-pin-nested-section",
            ops: vec![EditOp::PinElementId { scope: s("lead-detail"), path: p(&[0, 1]), id: s("contact") }],
            after: er("section \"Contact\" {", "section \"Contact\" #contact {"),
            structural: true,
        },
        Case {
            name: "element-batch",
            ops: vec![EditOp::Batch { ops: vec![
                EditOp::PinElementId { scope: s("dashboard"), path: p(&[0]), id: s("pipeline") },
                EditOp::DeleteElement { scope: s("dashboard"), path: p(&[2]) },
            ] }],
            after: er("board Lead summary", "board Lead #pipeline summary").replace("  block heading { text: \"Hi\", level: 1 }\n", ""),
            structural: true,
        },
        Case {
            name: "replace-body-section",
            ops: vec![EditOp::ReplaceBody { scope: s("lead-detail"), parent: p(&[0]), text: s("field company label \"Company\"\nsection \"More\" {\n  field amount\n}") }],
            after: er(
                "  section \"Details\" {\n    field company\n    section \"Contact\" {\n      field email label \"Email\"\n    }\n  }\n",
                "  section \"Details\" {\n    field company label \"Company\"\n    section \"More\" {\n      field amount\n    }\n  }\n",
            ),
            structural: false,
        },
        Case {
            name: "replace-body-page",
            ops: vec![EditOp::ReplaceBody { scope: s("dashboard"), parent: p(&[]), text: s("  jobs\n  list Lead columns [company]\n") }],
            after: er(
                "  board Lead summary [company] label \"Pipeline\"   // trailing\n  list  Lead columns [company, email] size 20 sort company desc\n  block heading { text: \"Hi\", level: 1 }\n",
                "  jobs\n  list Lead columns [company]\n",
            ),
            structural: false,
        },
        Case {
            name: "replace-body-empty",
            ops: vec![EditOp::ReplaceBody { scope: s("lead-detail"), parent: p(&[0, 1]), text: s("") }],
            after: er(CONTACT_NESTED, "    section \"Contact\" {\n    }\n"),
            structural: false,
        },
        Case {
            name: "element-extract-view",
            ops: vec![EditOp::ExtractView { scope: s("lead-detail"), path: p(&[1]), name: s("lead-activity") }],
            after: er(RELATED_LINE, "  use lead-activity (this)\n").replace(
                "  subject: text\n}\n",
                "  subject: text\n}\n\nview lead-activity (lead: Lead) {\n  related Activity where lead = this columns [subject]\n}\n",
            ),
            structural: false,
        },
        Case {
            name: "element-extract-view-section",
            ops: vec![EditOp::ExtractView { scope: s("lead-detail"), path: p(&[0]), name: s("lead-details") }],
            after: er(
                "  section \"Details\" {\n    field company\n    section \"Contact\" {\n      field email label \"Email\"\n    }\n  }\n",
                "  use lead-details (this)\n",
            )
            .replace(
                "  subject: text\n}\n",
                "  subject: text\n}\n\nview lead-details (lead: Lead) {\n  section \"Details\" {\n    field company\n    section \"Contact\" {\n      field email label \"Email\"\n    }\n  }\n}\n",
            ),
            structural: false,
        },
        Case {
            name: "element-extract-then-inline-view",
            ops: vec![
                EditOp::ExtractView { scope: s("lead-detail"), path: p(&[1]), name: s("lead-activity") },
                EditOp::InlineView { scope: s("lead-detail"), path: p(&[1]) },
            ],
            after: ELEMENT_FIXTURE.to_owned(),
            structural: false,
        },
    ]
}

/// Every `(path, implicit id)` at any depth whose id is the implicit one.
fn implicit_ids_deep(scope: &str, blocks: &[Value]) -> Vec<String> {
    fn walk(scope: &str, blocks: &[Value], path: &mut Vec<usize>, out: &mut Vec<String>) {
        for (i, block) in blocks.iter().enumerate() {
            path.push(i);
            let id = block.get("id").and_then(Value::as_str).unwrap_or_default();
            let block_type = block
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if id == implicit_block_id(scope, path, block_type) {
                out.push(id.to_owned());
            }
            if let Some(children) = block.pointer("/config/children").and_then(Value::as_array) {
                walk(scope, children, path, out);
            }
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(scope, blocks, &mut Vec::new(), &mut out);
    out
}

/// Give every block that carried an implicit id the implicit id of its
/// new position, at any depth.
fn reindex_deep(scope: &str, blocks: &mut [Value], old_ids: &[String]) {
    fn walk(scope: &str, blocks: &mut [Value], path: &mut Vec<usize>, old_ids: &[String]) {
        for (i, block) in blocks.iter_mut().enumerate() {
            path.push(i);
            let block_type = block
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let was_implicit = block
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| old_ids.iter().any(|old| old == id));
            if was_implicit {
                if let Some(map) = block.as_object_mut() {
                    map.insert(
                        "id".to_owned(),
                        Value::String(implicit_block_id(scope, path, &block_type)),
                    );
                }
            }
            if let Some(children) = block
                .pointer_mut("/config/children")
                .and_then(Value::as_array_mut)
            {
                walk(scope, children, path, old_ids);
            }
            path.pop();
        }
    }
    walk(scope, blocks, &mut Vec::new(), old_ids);
}

/// The block list an index path's parent names, descending through
/// `config.children`.
fn blocks_at_mut<'b>(
    blocks: &'b mut Vec<Value>,
    parent: &[usize],
) -> Result<&'b mut Vec<Value>, String> {
    let mut current = blocks;
    for index in parent {
        current = current
            .get_mut(*index)
            .ok_or("parent")?
            .pointer_mut("/config/children")
            .and_then(Value::as_array_mut)
            .ok_or("parent has no children")?;
    }
    Ok(current)
}

/// The structural meaning of an element op over a scope's blocks.
fn apply_element_structural(
    scope: &str,
    blocks: &mut Vec<Value>,
    op: &EditOp,
) -> Result<(), String> {
    match op {
        EditOp::MoveElement { from, to, .. } => {
            let (&fi, fparent) = from.split_last().ok_or("from")?;
            let block = blocks_at_mut(blocks, fparent)?.remove(fi);
            // `to`'s parent names the container before the move: a later
            // sibling of `from` (or its subtree) shifts up by one after the cut.
            let (&ti, tparent) = to.split_last().ok_or("to")?;
            let mut tparent = tparent.to_vec();
            if tparent.len() > fparent.len() && tparent.starts_with(fparent) {
                if let Some(step) = tparent.get_mut(fparent.len()).filter(|i| **i > fi) {
                    *step -= 1;
                }
            }
            let target = blocks_at_mut(blocks, &tparent)?;
            let at = ti.min(target.len());
            target.insert(at, block);
        }
        EditOp::DeleteElement { path, .. } => {
            let (&i, parent) = path.split_last().ok_or("path")?;
            blocks_at_mut(blocks, parent)?.remove(i);
        }
        EditOp::SetElementProp {
            path, key, value, ..
        } => {
            let (&i, parent) = path.split_last().ok_or("path")?;
            let block = blocks_at_mut(blocks, parent)?.get_mut(i).ok_or("block")?;
            let config = block
                .get_mut("config")
                .and_then(Value::as_object_mut)
                .ok_or("config")?;
            if value.is_null() {
                config.remove(key);
            } else {
                config.insert(key.clone(), value.clone());
            }
        }
        EditOp::WrapElement { path, head, .. } => {
            let (&i, parent) = path.split_last().ok_or("path")?;
            let list = blocks_at_mut(blocks, parent)?;
            let block = list.remove(i);
            let label = head
                .split_once('"')
                .and_then(|(_, rest)| rest.rsplit_once('"'))
                .map(|(l, _)| l)
                .unwrap_or_default();
            let id = implicit_block_id(scope, path, "section");
            list.insert(i, json!({ "id": id, "type": "section", "config": { "label": label, "children": [block] } }));
        }
        EditOp::UnwrapElement { path, .. } => {
            let (&i, parent) = path.split_last().ok_or("path")?;
            let list = blocks_at_mut(blocks, parent)?;
            let container = list.remove(i);
            let children = container
                .pointer("/config/children")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (k, child) in children.into_iter().enumerate() {
                list.insert(i + k, child);
            }
        }
        EditOp::PinElementId { path, id, .. } => {
            let (&i, parent) = path.split_last().ok_or("path")?;
            let block = blocks_at_mut(blocks, parent)?.get_mut(i).ok_or("block")?;
            block
                .as_object_mut()
                .ok_or("block")?
                .insert("id".to_owned(), Value::String(id.clone()));
        }
        EditOp::Batch { ops } => {
            for op in ops {
                apply_element_structural(scope, blocks, op)?;
            }
            return Ok(());
        }
        other => return Err(format!("{other:?} is checked through the text")),
    }
    Ok(())
}

fn element_scope(op: &EditOp) -> Option<&str> {
    match op {
        EditOp::MoveElement { scope, .. }
        | EditOp::DeleteElement { scope, .. }
        | EditOp::SetElementProp { scope, .. }
        | EditOp::WrapElement { scope, .. }
        | EditOp::UnwrapElement { scope, .. }
        | EditOp::PinElementId { scope, .. } => Some(scope),
        EditOp::Batch { ops } => ops.first().and_then(element_scope),
        _ => None,
    }
}

#[test]
fn every_element_op_preserves_everything_outside_its_spans() -> Result<(), String> {
    for case in element_cases() {
        let mut text = ELEMENT_FIXTURE.to_owned();
        let mut doc =
            compile_src(ELEMENT_FIXTURE).map_err(|e| format!("{}: fixture: {e}", case.name))?;
        for op in &case.ops {
            let tree = crate::parse(&text).cst;
            let splices = plan(&tree, op).map_err(|e| format!("{}: {op:?}: {e}", case.name))?;
            let edited =
                crate::print(&crate::edit(&tree, op).map_err(|e| format!("{}: {e}", case.name))?);
            assert_eq!(
                edited,
                apply(&text, &splices),
                "{}: edit applies its own plan",
                case.name
            );
            assert_eq!(
                outside_before(&text, &splices),
                outside_after(&edited, text.len(), &splices),
                "{}: bytes outside the spans changed",
                case.name
            );
            if case.structural {
                let scope = element_scope(op).ok_or_else(|| format!("{}: no scope", case.name))?;
                let page = doc
                    .pages
                    .iter_mut()
                    .find(|p| p.slug == scope)
                    .ok_or("page")?;
                let old_ids = implicit_ids_deep(scope, &page.blocks);
                apply_element_structural(scope, &mut page.blocks, op)
                    .map_err(|e| format!("{}: {e}", case.name))?;
                reindex_deep(scope, &mut page.blocks, &old_ids);
            }
            text = edited;
        }
        assert_eq!(text, case.after, "{}: expected text", case.name);
        let compiled = compile_src(&text)
            .map_err(|e| format!("{}: after does not compile: {e}", case.name))?;
        if case.structural {
            assert_eq!(
                compiled.canonical_json().map_err(|e| e.to_string())?,
                doc.canonical_json().map_err(|e| e.to_string())?,
                "{}: structural edit",
                case.name
            );
        }
    }
    Ok(())
}

#[test]
fn element_edits_that_cannot_apply_say_why() {
    let tree = crate::parse(ELEMENT_FIXTURE).cst;
    let s = |v: &str| v.to_owned();
    let cases: Vec<(EditOp, &str)> = vec![
        (
            EditOp::SetElementProp { scope: s("dashboard"), path: vec![1], key: s("fixed_filter"), value: json!({}), convert: false },
            "`fixed_filter` has no option word on this head; convert the element to `block <type> { … }` to set it",
        ),
        (
            EditOp::SetElementProp { scope: s("dashboard"), path: vec![1], key: s("page_size"), value: json!("many"), convert: false },
            "`page_size` takes a number",
        ),
        (
            EditOp::SetElementProp { scope: s("lead-detail"), path: vec![2], key: s("default_sort_dir"), value: json!("asc"), convert: false },
            "`default_sort_dir` has no option word on this head; convert the element to `block <type> { … }` to set it",
        ),
        (
            EditOp::SetElementProp { scope: s("lead-detail"), path: vec![1], key: s("sort_dir"), value: json!("asc"), convert: false },
            "set `sort_field` before `sort_dir`",
        ),
        (
            EditOp::MoveElement { scope: s("lead-detail"), from: vec![0], to: vec![0, 1, 0] },
            "cannot move element 0 of `lead-detail` into itself",
        ),
        (
            EditOp::MoveElement { scope: s("lead-detail"), from: vec![1], to: vec![2, 0] },
            "element 2 of `lead-detail` (it has no body to hold elements) cannot be edited this way",
        ),
        (
            EditOp::UnwrapElement { scope: s("lead-detail"), path: vec![1] },
            "element 1 of `lead-detail` (not a container) cannot be edited this way",
        ),
        (
            EditOp::WrapElement { scope: s("lead-detail"), path: vec![1], head: s("list Lead") },
            "`list` is not a container head",
        ),
        (
            EditOp::PinElementId { scope: s("dashboard"), path: vec![0], id: s("not an id") },
            "`not an id` is not an id",
        ),
        (
            EditOp::DeleteElement { scope: s("lead-detail"), path: vec![0, 9] },
            "element 0.9 of `lead-detail` not found",
        ),
        (
            EditOp::Batch { ops: vec![
                EditOp::PinElementId { scope: s("dashboard"), path: vec![0], id: s("ok") },
                EditOp::DeleteElement { scope: s("dashboard"), path: vec![9] },
            ] },
            "element 9 of `dashboard` not found",
        ),
    ];
    for (op, message) in cases {
        let error = plan(&tree, &op).err().map(|e| e.to_string());
        assert_eq!(error.as_deref(), Some(message), "{op:?}");
    }
    // A failing batch leaves nothing behind: the plan is all or nothing.
    let batch = EditOp::Batch {
        ops: vec![
            EditOp::PinElementId {
                scope: s("dashboard"),
                path: vec![0],
                id: s("ok"),
            },
            EditOp::DeleteElement {
                scope: s("dashboard"),
                path: vec![9],
            },
        ],
    };
    assert!(crate::edit(&tree, &batch).is_err());
    let empty = EditOp::Batch { ops: vec![] };
    assert_eq!(plan(&tree, &empty).map(|s| s.len()), Ok(0));
}

#[test]
fn a_moved_element_keeps_its_pin_and_a_batch_is_one_splice() -> Result<(), String> {
    let pinned = ELEMENT_FIXTURE.replace("list  Lead columns", "list  Lead #leads columns");
    let tree = crate::parse(&pinned).cst;
    let op = EditOp::MoveElement {
        scope: "dashboard".into(),
        from: vec![1],
        to: vec![0],
    };
    let edited = crate::print(&crate::edit(&tree, &op).map_err(|e| e.to_string())?);
    assert!(edited.contains(
        "  list  Lead #leads columns [company, email] size 20 sort company desc\n  board Lead"
    ));
    let doc = compile_src(&edited)?;
    let ids: Vec<&str> = doc
        .pages
        .first()
        .ok_or("page")?
        .blocks
        .iter()
        .filter_map(|b| b.get("id")?.as_str())
        .collect();
    assert_eq!(ids.first().copied(), Some("leads"));
    assert_eq!(
        ids.get(1).copied(),
        Some(implicit_block_id("dashboard", &[1], "job_list").as_str())
    );

    let batch = EditOp::Batch {
        ops: vec![
            EditOp::PinElementId {
                scope: "dashboard".into(),
                path: vec![0],
                id: "a".into(),
            },
            EditOp::PinElementId {
                scope: "dashboard".into(),
                path: vec![2],
                id: "c".into(),
            },
        ],
    };
    let splices = plan(&tree, &batch).map_err(|e| e.to_string())?;
    assert_eq!(splices.len(), 1, "{splices:?}");
    let text = apply(&pinned, &splices);
    assert!(
        text.contains("board Lead #a summary") && text.contains("block heading #c {"),
        "{text}"
    );
    Ok(())
}

/// A detail page with value elements and a list page with an `each`: the
/// view ops' parameter inference (a subtree's free bindings become the
/// view's parameters) and the argument substitution on the way back.
const VIEW_FIXTURE: &str = r#"app crm "CRM" {
  tagline "t"
  category "Sales"
}

entity Lead "Lead" plural "Leads" {
  company: text required
  owner: text

  workflow {
    initial New
    states New, Won
    terminal Won

    win: New -> Won
  }
}

entity Activity {
  lead: ref Lead
  subject: text
}

page dashboard "Dashboard" list Lead {
  each lead in Lead sort company asc limit 10 {
    card title lead.company {
      text lead.owner style muted
    }
  }
}

page lead-detail detail Lead {
  card title this.company {
    text this.owner style muted
    each activity in Activity where lead == this {
      text activity.subject
    }
  }
}

nav [dashboard, lead-detail]
home dashboard
"#;

fn apply_ops(src: &str, ops: &[EditOp]) -> Result<String, String> {
    let mut text = src.to_owned();
    for op in ops {
        let tree = crate::parse(&text).cst;
        let splices = plan(&tree, op).map_err(|e| format!("{op:?}: {e}"))?;
        text = apply(&text, &splices);
    }
    compile_src(&text).map_err(|e| format!("after does not compile: {e}\n{text}"))?;
    Ok(text)
}

#[test]
fn extract_view_renames_this_to_the_entity_parameter() -> Result<(), String> {
    let s = |v: &str| v.to_owned();
    let text = apply_ops(
        VIEW_FIXTURE,
        &[EditOp::ExtractView {
            scope: s("lead-detail"),
            path: vec![0],
            name: s("lead-card"),
        }],
    )?;
    assert!(
        text.contains(
            "view lead-card (lead: Lead) {\n  card title lead.company {\n    text lead.owner style muted\n    each activity in Activity where lead == lead.id {\n      text activity.subject\n    }\n  }\n}\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("page lead-detail detail Lead {\n  use lead-card (this)\n}"),
        "{text}"
    );
    // The declaration lands after the last entity, before the pages.
    let view_at = text.find("view lead-card").ok_or("view")?;
    assert!(view_at < text.find("page dashboard").ok_or("page")?);
    Ok(())
}

#[test]
fn extract_view_takes_the_enclosing_each_variable_as_a_parameter() -> Result<(), String> {
    let s = |v: &str| v.to_owned();
    let text = apply_ops(
        VIEW_FIXTURE,
        &[EditOp::ExtractView {
            scope: s("dashboard"),
            path: vec![0, 0],
            name: s("lead-row"),
        }],
    )?;
    assert!(
        text.contains("view lead-row (lead: Lead) {\n  card title lead.company {\n    text lead.owner style muted\n  }\n}\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "  each lead in Lead sort company asc limit 10 {\n    use lead-row (lead)\n  }"
        ),
        "{text}"
    );
    Ok(())
}

#[test]
fn inline_view_substitutes_the_arguments_and_deletes_the_view() -> Result<(), String> {
    let s = |v: &str| v.to_owned();
    for (scope, path) in [("lead-detail", vec![0]), ("dashboard", vec![0, 0])] {
        let text = apply_ops(
            VIEW_FIXTURE,
            &[
                EditOp::ExtractView {
                    scope: s(scope),
                    path: path.clone(),
                    name: s("v"),
                },
                EditOp::InlineView {
                    scope: s(scope),
                    path,
                },
            ],
        )?;
        assert_eq!(
            text, VIEW_FIXTURE,
            "{scope}: extract then inline is the identity"
        );
    }
    Ok(())
}

#[test]
fn inline_view_is_refused_while_the_view_has_other_uses() -> Result<(), String> {
    let s = |v: &str| v.to_owned();
    let text = apply_ops(
        VIEW_FIXTURE,
        &[EditOp::ExtractView {
            scope: s("dashboard"),
            path: vec![0, 0],
            name: s("lead-row"),
        }],
    )?;
    let text = text.replace(
        "  card title this.company {",
        "  use lead-row (this)\n  card title this.company {",
    );
    let tree = crate::parse(&text).cst;
    let err = plan(
        &tree,
        &EditOp::InlineView {
            scope: s("dashboard"),
            path: vec![0, 0],
        },
    )
    .err()
    .ok_or("inline should be refused")?;
    assert_eq!(
        err.to_string(),
        "view `lead-row` is used elsewhere; inline its other uses first"
    );
    let err = plan(
        &tree,
        &EditOp::InlineView {
            scope: s("lead-detail"),
            path: vec![1],
        },
    )
    .err()
    .ok_or("a card is not a use")?;
    assert!(err.to_string().contains("not a `use`"), "{err}");
    let err = plan(
        &tree,
        &EditOp::ExtractView {
            scope: s("dashboard"),
            path: vec![0],
            name: s("lead-row"),
        },
    )
    .err()
    .ok_or("a taken name is refused")?;
    assert_eq!(err.to_string(), "a view named `lead-row` already exists");
    Ok(())
}

#[test]
fn replace_body_reports_syntax_errors_relative_to_the_text() -> Result<(), String> {
    let tree = crate::parse(ELEMENT_FIXTURE).cst;
    let text = "field company\nsection \"Open {\n";
    let op = EditOp::ReplaceBody {
        scope: "lead-detail".to_owned(),
        parent: vec![0],
        text: text.to_owned(),
    };
    let err = plan(&tree, &op)
        .err()
        .ok_or("a malformed body is refused")?;
    let super::EditError::Syntax(diagnostics) = err else {
        return Err(format!("expected a syntax error, got {err}"));
    };
    assert!(!diagnostics.is_empty());
    assert!(
        diagnostics.iter().all(|d| d.span.end <= text.len()),
        "{diagnostics:?}"
    );
    let body = super::body_text(&tree, "lead-detail", &[0]).map_err(|e| e.to_string())?;
    assert_eq!(
        body,
        "field company\nsection \"Contact\" {\n  field email label \"Email\"\n}"
    );
    assert!(
        super::body_text(&tree, "dashboard", &[2]).is_err(),
        "a generic block has no body"
    );
    Ok(())
}

/// A mounted component or view cannot be deleted; the refusal names the
/// scope that mounts it, so the author knows which uses to remove first.
#[test]
fn deleting_a_mounted_declaration_is_refused_naming_the_use() -> Result<(), String> {
    let s = |t: &str| t.to_owned();
    let ops = [
        EditOp::AddComponent {
            name: s("card"),
            props: vec![json!({ "name": "lead", "type": "entity", "entity": "Lead" })],
            grant: vec![],
            path: s("components/Card.tsx"),
        },
        EditOp::AddView {
            name: s("row"),
            params: vec![s("lead: Lead")],
            body: s("text lead.company"),
        },
        EditOp::AddElement {
            scope: s("lead-detail"),
            parent: vec![],
            index: None,
            line: s("use card (this)"),
        },
        EditOp::AddElement {
            scope: s("lead-detail"),
            parent: vec![],
            index: None,
            line: s("use row (this)"),
        },
    ];
    let mut text = FIXTURE.to_owned();
    for op in &ops {
        let tree = crate::parse(&text).cst;
        text = crate::print(&crate::edit(&tree, op).map_err(|e| e.to_string())?);
    }
    let tree = crate::parse(&text).cst;
    for (op, what) in [
        (
            EditOp::DeleteComponent { name: s("card") },
            "component `card`",
        ),
        (EditOp::DeleteView { name: s("row") }, "view `row`"),
    ] {
        let err = crate::edit(&tree, &op).err().ok_or("expected a refusal")?;
        let message = err.to_string();
        assert!(
            message.contains(what) && message.contains("page lead-detail"),
            "{message}"
        );
    }
    let err = crate::edit(
        &tree,
        &EditOp::AddComponent {
            name: s("row"),
            props: vec![],
            grant: vec![],
            path: s("x.tsx"),
        },
    )
    .err()
    .ok_or("a view's name is taken")?;
    assert!(err.to_string().contains("already"), "{err}");
    Ok(())
}

const PIPELINE: &str = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

script Reprice process using db read js """
export function run(input) { return input; }
"""

entity Order {
  workflow {
    initial New
    states New, Paid
    pay: New -> Paid {
      do webhook "a"
      do notify me "m"
      do webhook "c"
    }
  }
}
"#;

fn edited(src: &str, op: &EditOp) -> String {
    let tree = crate::parse(src).cst;
    crate::print(&crate::edit(&tree, op).unwrap_or_else(|e| panic!("{e}")))
}

#[test]
fn move_effect_reorders_to_the_final_index() {
    let src = edited(
        PIPELINE,
        &EditOp::MoveEffect {
            board: s("Order"),
            event: s("pay"),
            from: 0,
            to: 2,
        },
    );
    let effects = super::transition_effects(&crate::parse(&src).cst, "Order", "pay").unwrap();
    assert_eq!(
        effects.iter().map(|e| e.line.as_str()).collect::<Vec<_>>(),
        vec!["do notify me \"m\"", "do webhook \"c\"", "do webhook \"a\""]
    );
    assert_eq!(effects[0].verb, "notify");
}

#[test]
fn move_effect_same_index_and_past_the_end_leave_the_file() {
    let tree = crate::parse(PIPELINE).cst;
    let same = EditOp::MoveEffect {
        board: s("Order"),
        event: s("pay"),
        from: 1,
        to: 1,
    };
    assert_eq!(crate::print(&crate::edit(&tree, &same).unwrap()), PIPELINE);
    let bad = EditOp::MoveEffect {
        board: s("Order"),
        event: s("pay"),
        from: 0,
        to: 3,
    };
    assert!(crate::edit(&tree, &bad).is_err());
    assert_eq!(crate::print(&tree), PIPELINE);
}

#[test]
fn add_script_inserts_a_process_declaration_and_fences_a_delimiter() {
    let src = edited(
        PIPELINE,
        &EditOp::AddScript {
            name: s("Pack"),
            kind: s("process"),
            grants: vec![s("read"), s("write")],
            source: s("export function run(input) { return input; }"),
        },
    );
    assert!(src.contains(
        "script Pack process using db read, write js \"\"\"export function run(input) { return input; }\"\"\""
    ));
    let tree = crate::parse(PIPELINE).cst;
    let delimited = EditOp::AddScript {
        name: s("Pack"),
        kind: s("process"),
        grants: vec![],
        source: s("export function run() { return \"\"\"x\"\"\"; }"),
    };
    let fenced = edited(PIPELINE, &delimited);
    assert!(fenced.contains(
        "script Pack process js #\"\"\"export function run() { return \"\"\"x\"\"\"; }\"\"\"#"
    ));
    let compiled = crate::compile(&crate::parse(&fenced)).map_err(|e| format!("{e:?}"));
    let source = compiled
        .as_ref()
        .ok()
        .and_then(|doc| doc.scripts.iter().find(|sc| sc.name == "Pack"))
        .and_then(|sc| sc.source.clone());
    assert_eq!(
        source.as_deref(),
        Some("export function run() { return \"\"\"x\"\"\"; }"),
        "{compiled:?}"
    );
    let mixed = EditOp::AddScript {
        name: s("Pack"),
        kind: s("process"),
        grants: vec![s("read"), s("sdk:write")],
        source: s("export function run() { return 1; }"),
    };
    assert!(crate::edit(&tree, &mixed).is_err());
    let duplicate = EditOp::AddScript {
        name: s("Reprice"),
        kind: s("process"),
        grants: vec![],
        source: s("export function run() { return 1; }"),
    };
    assert!(crate::edit(&tree, &duplicate).is_err());
    let reserved = EditOp::AddScript {
        name: s("do"),
        kind: s("process"),
        grants: vec![],
        source: s("export function run() { return 1; }"),
    };
    assert!(crate::edit(&tree, &reserved).is_err());
}

#[test]
fn algorithm_and_script_round_trip() {
    let src = r#"app demo "Demo" {
  tagline "t"
  category "c"
}

script Reprice process js """
export function run(input) { return input; }
"""

entity Order {
  workflow {
    initial New
    states New, Paid
    pay: New -> Paid {
      do algorithm vrptw
      do run script Reprice
    }
  }
}
"#;
    let doc = crate::fixtures::compile_src(src).expect("compiles");
    let printed = crate::print(&crate::decompile(&doc));
    assert!(printed.contains("do algorithm vrptw"), "{printed}");
    assert!(printed.contains("do run script Reprice"), "{printed}");
    let again = crate::fixtures::compile_src(&printed).expect("recompiles");
    assert_eq!(
        doc.canonical_json().unwrap(),
        again.canonical_json().unwrap()
    );
}

#[test]
fn transition_effects_keep_notify_between_actions() {
    let effects = super::transition_effects(&crate::parse(PIPELINE).cst, "Order", "pay").unwrap();
    assert_eq!(
        effects
            .iter()
            .map(|e| (e.index, e.verb.as_str()))
            .collect::<Vec<_>>(),
        vec![(0, "webhook"), (1, "notify"), (2, "webhook")]
    );
}

#[test]
fn place_mask_and_fail_refuse_unknown_names() {
    let tree = crate::parse(FIXTURE).cst;
    let err = plan(
        &tree,
        &EditOp::SetPlace {
            entity: "Lead".to_owned(),
            place: "cloud".to_owned(),
            conflict: "lww".to_owned(),
        },
    )
    .expect_err("an unknown place is refused");
    assert_eq!(err.to_string(), "place is `edge` or `replicated`");
    let err = plan(
        &tree,
        &EditOp::SetPlace {
            entity: "Lead".to_owned(),
            place: "edge".to_owned(),
            conflict: "merge".to_owned(),
        },
    )
    .expect_err("an unknown conflict is refused");
    assert_eq!(err.to_string(), "conflict is `lww`, `fsm`, or `reject`");
    let err = plan(
        &tree,
        &EditOp::SetMask {
            entity: "Lead".to_owned(),
            field: "email".to_owned(),
            roles: vec!["A,B".to_owned()],
        },
    )
    .expect_err("a comma is not one role name");
    assert_eq!(err.to_string(), "a role name is one identifier");
    let err = plan(
        &tree,
        &EditOp::SetAllow {
            entity: "Lead".to_owned(),
            field: "missing".to_owned(),
            roles: vec!["Admin".to_owned()],
        },
    )
    .expect_err("an unknown field is refused");
    assert_eq!(err.to_string(), "field `missing` of `Lead` not found");
    let err = plan(
        &tree,
        &EditOp::SetFail {
            board: "Lead".to_owned(),
            event: "qualify".to_owned(),
            state: "Missing".to_owned(),
        },
    )
    .expect_err("an unknown failure state is refused");
    assert_eq!(err.to_string(), "state `Missing` of `Lead` not found");
}

/// A gate takes one expression; an `action` keeps its gate in its
/// `visible when` option, so a trailing `when` is refused. A `json` block
/// takes one like any block.
#[test]
fn element_gates_that_cannot_apply_say_why() -> Result<(), String> {
    let src = ELEMENT_FIXTURE.replace(
        "  block heading { text: \"Hi\", level: 1 }\n",
        "  json { \"type\": \"heading\", \"config\": { \"text\": \"Hi\" } }\n  action \"Win\" event win\n",
    );
    let tree = crate::parse(&src).cst;
    let gate = |path: Vec<usize>, expr: &str| EditOp::SetElementGate {
        scope: s("dashboard"),
        path,
        expr: Some(s(expr)),
    };
    let message = |op: &EditOp| plan(&tree, op).err().map(|e| e.to_string());
    assert!(matches!(
        plan(&tree, &gate(vec![0], "amount >")),
        Err(super::EditError::Syntax(_))
    ));
    let gated = crate::edit(&tree, &gate(vec![2], "amount > 0")).map_err(|e| e.to_string())?;
    let source = crate::print(&gated);
    assert!(
        source.contains("} } when amount > 0\n"),
        "the gate follows the literal:\n{source}"
    );
    assert_eq!(
        message(&gate(vec![3], "amount > 0")).as_deref(),
        Some("a `when` gate on an `action` (set its `visible_when` property) cannot be edited this way")
    );
    Ok(())
}

/// Renaming to a name another declaration already has is refused; renaming
/// to the same name succeeds and changes nothing.
#[test]
fn renames_refuse_a_taken_name_and_accept_their_own() -> Result<(), String> {
    let tree = crate::parse(FIXTURE).cst;
    let taken = [
        (
            EditOp::RenameEntity {
                from: s("Lead"),
                to: s("Activity"),
            },
            "entity `Activity` exists",
        ),
        (
            EditOp::RenameQuery {
                from: s("stale"),
                to: s("open_leads"),
            },
            "query `open_leads` exists",
        ),
        (
            EditOp::RenameState {
                board: s("Lead"),
                from: s("New"),
                to: s("Contacted"),
            },
            "state `Contacted` of `Lead` exists",
        ),
    ];
    for (op, expected) in taken {
        let error = plan(&tree, &op).err().map(|e| e.to_string());
        assert!(
            error.as_deref().is_some_and(|m| m.contains(expected)),
            "{op:?}: {error:?}"
        );
    }
    let with_views = format!(
        "{FIXTURE}\nview row (lead: Lead) {{\n  text lead.company\n}}\n\nscript card component from \"components/Card.tsx\"\n"
    );
    let tree = crate::parse(&with_views).cst;
    assert!(crate::parse(&with_views).errors.is_empty());
    let same = [
        EditOp::RenameEntity {
            from: s("Lead"),
            to: s("Lead"),
        },
        EditOp::RenameQuery {
            from: s("stale"),
            to: s("stale"),
        },
        EditOp::RenameState {
            board: s("Lead"),
            from: s("New"),
            to: s("New"),
        },
        EditOp::RenameView {
            from: s("row"),
            to: s("row"),
        },
        EditOp::RenameComponent {
            from: s("card"),
            to: s("card"),
        },
    ];
    for op in same {
        let splices = plan(&tree, &op).map_err(|e| format!("{op:?}: {e}"))?;
        assert_eq!(apply(&with_views, &splices), with_views, "{op:?}");
    }
    Ok(())
}

/// The refusal names the index that is out of range, `from` or `to`.
#[test]
fn move_effect_names_the_index_past_the_end() {
    let tree = crate::parse(PIPELINE).cst;
    let op = |from, to| EditOp::MoveEffect {
        board: s("Order"),
        event: s("pay"),
        from,
        to,
    };
    let message = |op: &EditOp| plan(&tree, op).err().map(|e| e.to_string());
    assert!(message(&op(0, 3)).is_some_and(|m| m.contains("effect 3 of `pay`")));
    assert!(message(&op(5, 0)).is_some_and(|m| m.contains("effect 5 of `pay`")));
}

/// A view body keeps its own nesting under the declaration.
#[test]
fn add_view_keeps_the_body_nesting() {
    let src = edited(
        FIXTURE,
        &EditOp::AddView {
            name: s("lead-card"),
            params: vec![s("lead: Lead")],
            body: s("    card {\n      text lead.company\n    }\n"),
        },
    );
    assert!(
        src.contains("view lead-card (lead: Lead) {\n  card {\n    text lead.company\n  }\n}\n"),
        "{src}"
    );
}

#[test]
fn deleting_a_field_clears_its_seed_values_and_names_its_real_uses() {
    let app = |page: &str, rows: &str| {
        format!(
            "app t \"T\" {{\n  tagline \"t\"\n  category \"t\"\n  icon box\n}}\n\nentity lease \"Lease\" {{\n  code: text\n  notice: number\n  rent: number\n}}\n\nentity unit \"Unit\" {{\n  code: text\n  notice: text\n}}\n{page}\nseed demo {{\n{rows}}}\n"
        )
    };
    let op = |name: &str| EditOp::DeleteField {
        entity: "lease".to_owned(),
        name: name.to_owned(),
        boards: Vec::new(),
    };
    let rows = "  lease { code: \"A\", notice: 90, rent: 5 }\n  lease {\n    code: \"B\",\n    notice: 30,\n    rent: 7\n  }\n  unit { code: \"U\", notice: \"kept\" }\n";
    let src = app("", rows);
    let cut = |name: &str| {
        let out = apply(&src, &plan(&crate::parse(&src).cst, &op(name)).unwrap());
        compile_src(&out).unwrap();
        out
    };
    let middle = cut("notice");
    assert!(
        middle.contains("lease { code: \"A\", rent: 5 }"),
        "{middle}"
    );
    assert!(middle.contains("code: \"B\",\n    rent: 7\n"), "{middle}");
    assert!(
        middle.contains("notice: \"kept\""),
        "another entity's field stays: {middle}"
    );
    let last = cut("rent");
    assert!(last.contains("lease { code: \"A\", notice: 90 }"), "{last}");
    assert!(last.contains("notice: 30\n  }"), "{last}");
    assert!(cut("code").contains("lease { notice: 90, rent: 5 }"));

    let shown = app(
        "\npage leases \"Leases\" list {\n  list lease columns [code, notice]\n}\n",
        rows,
    );
    let tree = crate::parse(&shown).cst;
    assert_eq!(
        super::field_uses(&tree, "lease", "notice", &[]),
        ["page `leases`"]
    );
    assert!(super::field_uses(&tree, "lease", "rent", &[]).is_empty());
    let refused = plan(&tree, &op("notice")).unwrap_err().to_string();
    assert!(refused.contains("still used by page `leases`"), "{refused}");
}
