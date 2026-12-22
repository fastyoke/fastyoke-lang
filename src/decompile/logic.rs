// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `rules[]`, `queries[]`, `scripts[]`, `extensions[]`, `data_io`, `seed`.

// Source generation appends many small formatted pieces; `write!` would
// only trade the allocation for a `Result` to ignore.
#![allow(clippy::format_push_string)]

use std::collections::BTreeSet;

use serde_json::Value;

use super::print::{expr, ident, json, json_with_refs, json_without, path, select};
use super::Writer;
use crate::bind::implicit_row_id;
use crate::compiled::CompiledDoc;
use crate::expr::{dal, jsonlogic, quote, raw_quote};

/// Print each `rule`: a predicate or decision table as sugar when its
/// body lifts, `rule <name> json { kind, body }` otherwise.
pub(super) fn rules(w: &mut Writer, doc: &CompiledDoc) {
    for rule in &doc.rules {
        w.blank();
        w.doc(rule.comment.as_ref());
        let name = ident(&rule.name);
        match rule.kind.as_str() {
            "predicate" => {
                if let Some(body) = jsonlogic::lift(&rule.body) {
                    w.line(format!("rule {name} predicate {}", expr(&body)));
                    continue;
                }
            }
            "decision" if decision_table(w, &name, &rule.body).is_some() => {
                continue;
            }
            _ => {}
        }
        let literal = serde_json::json!({ "kind": rule.kind, "body": rule.body });
        w.line(format!("rule {name} json {}", json(&literal)));
    }
}

/// `rule <name> decision (<params>) { … }` when every row lifts.
fn decision_table(w: &mut Writer, name: &str, body: &Value) -> Option<()> {
    let map = body.as_object()?;
    if map.len() != 3 {
        return None;
    }
    let params: Vec<String> = map
        .get("params")?
        .as_array()?
        .iter()
        .map(|p| p.as_str().map(ident))
        .collect::<Option<Vec<_>>>()?;
    let mut lines = Vec::new();
    for row in map.get("rows")?.as_array()? {
        let row = row.as_object()?;
        if row.len() != 2 {
            return None;
        }
        let when = jsonlogic::lift(row.get("when")?)?;
        let then = jsonlogic::lift(row.get("then")?)?;
        lines.push(format!("{} -> {}", expr(&when), expr(&then)));
    }
    let otherwise = jsonlogic::lift(map.get("else")?)?;
    w.open(format!("rule {name} decision ({})", params.join(", ")));
    for line in lines {
        w.line(line);
    }
    w.line(format!("else {}", expr(&otherwise)));
    w.close();
    Some(())
}

/// Print each `query`: the `select` sugar when the statement lifts,
/// `dal { … }` otherwise.
pub(super) fn queries(w: &mut Writer, doc: &CompiledDoc) {
    for query in &doc.queries {
        w.blank();
        w.doc(query.comment.as_ref());
        let mut head = format!("query {}", ident(&query.name));
        if !query.params.is_empty() {
            let params: Vec<String> = query
                .params
                .iter()
                .map(|p| format!("{}: {}", ident(&p.name), ident(&p.param_type)))
                .collect();
            head.push_str(&format!("({})", params.join(", ")));
        }
        match dal::lift_select(&query.stmt) {
            Some(lifted) => w.line(format!("{head} = {}", select(&lifted))),
            None => w.line(format!("{head} = dal {}", json(&query.stmt))),
        }
    }
}

/// Print each `script`. Grants print as `using sdk` when every grant is
/// `sdk:`-prefixed and `using db` otherwise; inline source prints as a
/// raw string, else `from "<path>"` (`from ""` when there is neither).
pub(super) fn scripts(w: &mut Writer, doc: &CompiledDoc) {
    for script in &doc.scripts {
        w.blank();
        w.doc(script.comment.as_ref());
        // The kind is a fixed word of the grammar (`guard` among them), never quoted.
        let mut line = format!("script {} {}", ident(&script.name), script.kind);
        if !script.props.is_empty() {
            let props: Vec<String> = script.props.iter().map(prop_decl).collect();
            line.push_str(&format!(" props ({})", props.join(", ")));
        }
        if !script.grants.is_empty() {
            line.push_str(&grant_clause(&script.grants));
        }
        match (&script.source, &script.path) {
            (Some(source), _) => line.push_str(&format!(" js {}", raw_quote(source))),
            (None, Some(path)) => line.push_str(&format!(" from {}", quote(path))),
            (None, None) => line.push_str(" from \"\""),
        }
        w.line(line);
    }
}

/// ` using sdk …` when every grant is an `sdk:` grant, ` using db …` when
/// none is. A list that mixes the two has no source form (a script takes
/// one clause), so it prints with the `sdk:` prefixes kept, which the parser
/// rejects at this spot instead of silently dropping the prefixes.
pub(super) fn grant_clause(grants: &[String]) -> String {
    let sdk = grants.iter().filter(|g| g.starts_with("sdk:")).count();
    if sdk == grants.len() {
        let words: Vec<&str> = grants
            .iter()
            .map(|g| g.strip_prefix("sdk:").unwrap_or(g))
            .collect();
        format!(" using sdk {}", words.join(", "))
    } else {
        format!(" using db {}", grants.join(", "))
    }
}

/// Print each `use extension`: `at page <page> path "…"` when the mount
/// is exactly that shape, nothing for a null mount, `mount { … }`
/// otherwise.
pub(super) fn extensions(w: &mut Writer, doc: &CompiledDoc) {
    for extension in &doc.extensions {
        w.blank();
        let mut line = format!("use extension {}", extension.extension_id);
        match &extension.mount_at {
            Value::Null => {}
            Value::Object(map)
                if map.len() == 2
                    && map.get("page").is_some_and(Value::is_string)
                    && map.get("path").is_some_and(Value::is_string) =>
            {
                let page = map.get("page").and_then(Value::as_str).unwrap_or_default();
                let path = map.get("path").and_then(Value::as_str).unwrap_or_default();
                line.push_str(&format!(" at page {} path {}", ident(page), quote(path)));
            }
            other => line.push_str(&format!(" mount {}", json(other))),
        }
        w.line(line);
    }
}

/// Print each `use package <slug> <version>` dependency.
pub(super) fn packages(w: &mut Writer, doc: &CompiledDoc) {
    for dep in &doc.dependencies {
        w.blank();
        let segments: Vec<String> = dep.slug.split('.').map(str::to_owned).collect();
        w.line(format!(
            "use package {} {}",
            path(&segments),
            package_version(&dep.version)
        ));
    }
}

/// `1` and `1.2` print bare. Anything else, including `1.2.3`, is a string.
fn package_version(version: &str) -> String {
    let bare = version.chars().all(|c| c.is_ascii_digit())
        || version.split_once('.').is_some_and(|(major, minor)| {
            !major.is_empty()
                && !minor.is_empty()
                && !minor.contains('.')
                && major.chars().all(|c| c.is_ascii_digit())
                && minor.chars().all(|c| c.is_ascii_digit())
        });
    if bare {
        version.to_owned()
    } else {
        quote(version)
    }
}

/// Print one `data <Entity> { … }` block per entity with import/export
/// hints.
pub(super) fn data(w: &mut Writer, doc: &CompiledDoc) {
    let Some(data_io) = &doc.data_io else {
        return;
    };
    for (entity, hints) in &data_io.per_entity {
        w.blank();
        w.open(format!("data {}", ident(entity)));
        if let Some(key) = &hints.upsert_default_key {
            w.line(format!("upsert {}", ident(key)));
        }
        if !hints.hidden_export_fields.is_empty() {
            let fields: Vec<String> = hints
                .hidden_export_fields
                .iter()
                .map(|f| ident(f))
                .collect();
            w.line(format!("hide [{}]", fields.join(", ")));
        }
        for filter in &hints.export_quick_filters {
            w.line(format!(
                "filter {} {}",
                quote(&filter.label),
                quote(&filter.filter)
            ));
        }
        w.close();
    }
}

/// Print the `seed` declaration: each row with its id pinned only when it
/// differs from the implicit one, a row's job folded into
/// `state <State>` when folding is lossless, and every other job as a
/// `job { … }` line.
pub(super) fn seed(w: &mut Writer, doc: &CompiledDoc) {
    let Some(seed) = &doc.seed else {
        return;
    };
    w.blank();
    let mut head = "seed".to_owned();
    if let Some(class) = &seed.class {
        head.push_str(&format!(" {class}"));
    }
    if let Some(slug) = &seed.depends_on {
        head.push_str(&format!(" requires {slug}"));
    }
    if seed.entities.is_empty() && seed.jobs.is_empty() {
        match &seed.path {
            Some(path) => w.line(format!("{head} from {}", quote(path))),
            None => w.line(format!("{head} {{}}")),
        }
        return;
    }
    let ids: BTreeSet<String> = seed
        .entities
        .values()
        .flatten()
        .filter_map(|row| row.get("id")?.as_str().map(str::to_owned))
        .collect();
    // A row's `state` folds the job that stands for it. The compiler emits
    // folded jobs in row order ahead of the `job` lines, so folding is only
    // lossless when the jobs to fold are exactly the first ones, in the
    // order the rows print; otherwise every job prints as a `job` line.
    let mut folded_jobs: Vec<usize> = Vec::new();
    for (entity, rows) in &seed.entities {
        for row in rows {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                if let Some((job_index, _)) = folded_job(seed, entity, id, &folded_jobs) {
                    folded_jobs.push(job_index);
                }
            }
        }
    }
    let fold = folded_jobs.iter().enumerate().all(|(n, index)| *index == n);
    if !fold {
        folded_jobs.clear();
    }
    let mut claimed: Vec<usize> = Vec::new();
    w.open(head);
    for (entity, rows) in &seed.entities {
        for (index, row) in rows.iter().enumerate() {
            let id = row.get("id").and_then(Value::as_str);
            let mut line = ident(entity);
            let drop: &[&str] = match id {
                Some(id) if id == implicit_row_id(entity, index) => &["id"],
                Some(id) => {
                    line.push_str(&format!(" {}", ident(id)));
                    &["id"]
                }
                None => &[],
            };
            line.push_str(&format!(" {}", json_without_refs(row, drop, &ids)));
            if let (true, Some(id)) = (fold, id) {
                if let Some((job_index, state)) = folded_job(seed, entity, id, &claimed) {
                    claimed.push(job_index);
                    line.push_str(&format!(" state {}", ident(&state)));
                }
            }
            w.line(line);
        }
    }
    for (index, job) in seed.jobs.iter().enumerate() {
        if !claimed.contains(&index) {
            w.line(format!("job {}", json(job)));
        }
    }
    w.close();
}

/// The first unclaimed job in the canonical shape for row `id` of
/// `entity`: `(job index, state)`.
fn folded_job(
    seed: &crate::compiled::Seed,
    entity: &str,
    id: &str,
    claimed: &[usize],
) -> Option<(usize, String)> {
    seed.jobs.iter().enumerate().find_map(|(index, job)| {
        if claimed.contains(&index) {
            return None;
        }
        let map = job.as_object()?;
        if map.len() != 4
            || map.get("id")?.as_str()? != format!("{id}-job")
            || map.get("schema_name")?.as_str()? != entity
            || map.get("context_record_id")?.as_str()? != id
        {
            return None;
        }
        Some((index, map.get("current_state")?.as_str()?.to_owned()))
    })
}

/// A row object minus `drop`, with row references printed bare.
fn json_without_refs(row: &Value, drop: &[&str], refs: &BTreeSet<String>) -> String {
    match row {
        Value::Object(map) => {
            let mut kept = serde_json::Map::new();
            for (k, v) in map {
                if !drop.contains(&k.as_str()) {
                    kept.insert(k.clone(), v.clone());
                }
            }
            json_with_refs(&Value::Object(kept), refs)
        }
        other => json_without(other, drop),
    }
}

/// `<name>: <type> [required] [label "…"]` of a component prop.
pub(crate) fn prop_decl(prop: &crate::compiled::ScriptProp) -> String {
    let mut out = format!("{}: ", ident(&prop.name));
    match prop.prop_type.as_str() {
        "entity" => out.push_str(&ident(prop.entity.as_deref().unwrap_or_default())),
        "relationship" => {
            out.push_str("ref ");
            out.push_str(&ident(prop.entity.as_deref().unwrap_or_default()));
        }
        "enum" => {
            out.push_str("enum ");
            let options: Vec<String> = prop.options.iter().map(|o| ident(o)).collect();
            out.push_str(&options.join(", "));
        }
        // Source always names the currency. A document without one has no
        // source form, so the printer writes `money ""`, which the parser
        // rejects at this spot, rather than inventing a currency.
        "money" => {
            out.push_str("money ");
            match prop.currency.as_deref() {
                Some(currency) => out.push_str(&ident(currency)),
                None => out.push_str("\"\""),
            }
        }
        simple => out.push_str(simple),
    }
    if prop.required {
        out.push_str(" required");
    }
    if let Some(label) = &prop.label {
        out.push_str(&format!(" label {}", quote(label)));
    }
    out
}
