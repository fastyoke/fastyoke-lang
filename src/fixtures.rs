// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Shared test fixtures.

/// A worked sample app (a small sales pipeline): entities with
/// workflows, a ledger, pages and seeds (with `nav` naming the two pages it
/// declares).
pub(crate) const SAMPLE_APP: &str = r#"app crm "Sales Pipeline" {
  tagline  "Your pipeline, customers, and support at a glance."
  category "Sales"
  icon     users
  tier     free
  brand    primary #4f46e5 mode system
  spec     1.1
}

entity Lead "Lead" plural "Leads" {
  company: text required
  email:   text pii
  mrr:     money USD
  owner:   text
  company_ref: ref Company on delete nullify

  workflow {
    initial New
    states  New, Contacted, Qualified, Converted, Disqualified
    terminal Converted, Disqualified

    contact:    New -> Contacted
    qualify:    Contacted -> Qualified   requires company
    disqualify: Contacted, Qualified -> Disqualified
    convert:    Qualified -> Converted {
      do spawn Opportunity from this
      do append Activity { lead: this, subject: "Converted" }
      do notify owner "Lead converted"
    }
    touch:      Contacted -> Contacted   when turn_count < 40
  }
}

entity Payment ledger {
  amount: money USD
  method: enum cash, card, ach
  order:  ref Order
}

entity OrderBalance rollup over Payment sum amount by order

page dashboard "Dashboard" list {
  board Lead summary [company, owner]
  list  Lead columns [company, owner, mrr] size 5 search off
  stat  "Open leads" = count(Lead where state != "Converted")
  list  from open_leads(who: me) columns [company, mrr]
}

page lead-detail detail Lead {
  section "Details" { field company  field email  field owner }
  related Activity where lead = this columns [subject, occurred_at]
  jobs
  action "Convert" event convert
  action "Refund"  script refund inputs (amount: number required) confirm "Refund this order?"
}

nav  [dashboard, lead-detail]
home dashboard

contribute to Order when installed fastyoke.yoke-ledger {
  block ledger_panel { ledger: Payment, types: [sale, refund] }
}

rule shipping_tier decision (weight) {
  weight > 10 -> "freight"
  weight > 2  -> "parcel"
  else           "letter"
}

query open_leads(who: text) =
  select company, mrr from Lead
  where state != "Converted" and owner = who
  sort mrr desc limit 50

script refund action from "scripts/refund.js" using db write, fsm

seed demo {
  Lead lead1 { company: "Acme", owner: "sam@example.com" } state Contacted
  Lead lead2 { company: "Globex" }                        state New
  Activity a1 { lead: lead1, subject: "Intro call" }
}
"#;

/// Compile source, rendering any report as one string.
pub(crate) fn compile_src(src: &str) -> Result<crate::compiled::CompiledDoc, String> {
    crate::compile(&crate::parse(src)).map_err(|report| {
        report
            .errors
            .iter()
            .map(|d| format!("{} {} @{}..{}", d.code, d.message, d.span.start, d.span.end))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

#[cfg(fastyoke_monorepo)]
use serde_json::Value;

#[cfg(fastyoke_monorepo)]
/// Every hub conformance case, `(file name, the `doc` object)`.
pub(crate) fn hub_corpus() -> Result<Vec<(String, Value)>, String> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus/hub");
    let mut cases = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{dir}: {e}"))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
            let case: Value = serde_json::from_str(&text).map_err(|e| format!("{path:?}: {e}"))?;
            let doc = case
                .get("doc")
                .cloned()
                .ok_or_else(|| format!("{path:?}: no doc"))?;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            cases.push((name, doc));
        }
    }
    cases.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(cases)
}
