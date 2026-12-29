// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Printers for names, expressions, selects and JSON literals.

// Source generation appends many small formatted pieces; `write!` would
// only trade the allocation for a `Result` to ignore.
#![allow(clippy::format_push_string)]

use std::collections::BTreeSet;

use serde_json::Value;

use crate::expr::{is_ident, quote, AggTarget, Expr, Lit, Proj, Select};
use crate::keywords::is_reserved;

/// A name as source: bare when it is identifier-shaped and not reserved,
/// backtick-quoted otherwise.
pub(crate) fn ident(name: &str) -> String {
    if is_ident(name) && !is_reserved(name) {
        name.to_owned()
    } else {
        backticked(name)
    }
}

/// `name` in backticks, each backtick inside doubled so the lexer reads it
/// back as one (`` a`b `` becomes ```` `a``b` ````).
pub(crate) fn backticked(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// The app's name as source: a bare identifier for `fastyoke.<name>`,
/// the slug backticked otherwise (the empty slug included).
pub(crate) fn app_slug(slug: &str) -> String {
    match slug.strip_prefix("fastyoke.") {
        Some(rest) if is_ident(rest) && !is_reserved(rest) && !rest.contains('.') => {
            rest.to_owned()
        }
        _ => backticked(slug),
    }
}

/// A dotted path as source.
pub(crate) fn path(segments: &[String]) -> String {
    segments
        .iter()
        .map(|s| ident(s))
        .collect::<Vec<_>>()
        .join(".")
}

/// A floating-point literal that lexes back as a float.
pub(crate) fn float(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

/// A colour: a `#rrggbb` token when it is one, a string otherwise.
pub(crate) fn color(c: &str) -> String {
    let hex = c.strip_prefix('#').unwrap_or("");
    if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        c.to_owned()
    } else {
        quote(c)
    }
}

/// A literal as source.
fn lit(lit: &Lit) -> String {
    match lit {
        Lit::Str(s) => quote(s),
        Lit::Int(n) => n.to_string(),
        Lit::Float(f) => float(*f),
        Lit::Bool(b) => b.to_string(),
        Lit::Null => "null".to_owned(),
    }
}

/// An expression as source. The lifts parenthesise where precedence
/// needs it, so this prints operators plainly.
pub(crate) fn expr(e: &Expr) -> String {
    match e {
        Expr::Lit(l) => lit(l),
        Expr::Field(p) => path(p),
        Expr::This(p) => {
            if p.is_empty() {
                "this".to_owned()
            } else {
                format!("this.{}", path(p))
            }
        }
        Expr::Me => "me".to_owned(),
        Expr::Paren(inner) => format!("({})", expr(inner)),
        Expr::Not(inner) => format!("not {}", expr(inner)),
        Expr::Neg(inner) => format!("-{}", expr(inner)),
        Expr::Binary(op, lhs, rhs) => format!("{} {} {}", expr(lhs), op.symbol(), expr(rhs)),
        Expr::IsNull {
            expr: inner,
            negated,
        } => {
            format!(
                "{} is {}null",
                expr(inner),
                if *negated { "not " } else { "" }
            )
        }
        Expr::In { expr: inner, list } => format!("{} in [{}]", expr(inner), items(list)),
        Expr::InSubquery {
            expr: inner,
            select: s,
        } => format!("{} in ({})", expr(inner), select(s)),
        Expr::Exists(s) => format!("exists ({})", select(s)),
        Expr::Labeled { expr: inner, label } => {
            format!("{} as {}", expr(inner), lit(&Lit::Str(label.clone())))
        }
        Expr::AllAre {
            entity,
            filter,
            state,
        } => {
            let entity = path(std::slice::from_ref(entity));
            let state = path(std::slice::from_ref(state));
            match filter {
                Some(predicate) => format!("all {entity} where {} are {state}", expr(predicate)),
                None => format!("all {entity} are {state}"),
            }
        }
        Expr::Subquery(s) => format!("({})", select(s)),
        Expr::Call(func, args) => format!("{}({})", func.name(), items(args)),
        Expr::Agg {
            func,
            target,
            filter,
        } => {
            let target = match target {
                AggTarget::Star => "*".to_owned(),
                AggTarget::Path(p) => path(p),
            };
            match filter {
                Some(predicate) => format!("{}({target} where {})", func.name(), expr(predicate)),
                None => format!("{}({target})", func.name()),
            }
        }
        Expr::List(list) => format!("[{}]", items(list)),
        Expr::Object(members) => {
            if members.is_empty() {
                "{}".to_owned()
            } else {
                let body: Vec<String> = members
                    .iter()
                    .map(|(k, v)| format!("{}: {}", key(k), expr(v)))
                    .collect();
                format!("{{ {} }}", body.join(", "))
            }
        }
    }
}

/// Comma-separated expressions.
fn items(list: &[Expr]) -> String {
    list.iter().map(expr).collect::<Vec<_>>().join(", ")
}

/// An object key: bare when identifier-shaped (reserved words are fine
/// as keys), quoted otherwise.
pub(crate) fn key(k: &str) -> String {
    if is_ident(k) {
        k.to_owned()
    } else {
        quote(k)
    }
}

/// A select body as source.
pub(crate) fn select(s: &Select) -> String {
    let projections: Vec<String> = s
        .projections
        .iter()
        .map(|p| match p {
            Proj::Star => "*".to_owned(),
            Proj::Agg(func, AggTarget::Star) => format!("{}(*)", func.name()),
            Proj::Agg(func, AggTarget::Path(p)) => format!("{}({})", func.name(), path(p)),
            Proj::Expr(e) => expr(e),
        })
        .collect();
    let mut out = format!("select {} from {}", projections.join(", "), ident(&s.from));
    if let Some(filter) = &s.filter {
        out.push_str(&format!(" where {}", expr(filter)));
    }
    if !s.group_by.is_empty() {
        out.push_str(&format!(
            " by {}",
            s.group_by
                .iter()
                .map(|g| ident(g))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(having) = &s.having {
        out.push_str(&format!(" having {}", expr(having)));
    }
    if !s.order.is_empty() {
        let items: Vec<String> = s
            .order
            .iter()
            .map(|(field, dir)| {
                let dir = match dir {
                    crate::expr::Dir::Asc => "asc",
                    crate::expr::Dir::Desc => "desc",
                };
                format!("{} {dir}", ident(field))
            })
            .collect();
        out.push_str(&format!(" sort {}", items.join(", ")));
    }
    if let Some(limit) = s.limit {
        out.push_str(&format!(" limit {limit}"));
    }
    if let Some(offset) = s.offset {
        out.push_str(&format!(" offset {offset}"));
    }
    out
}

/// The app clause's `bindings [ … ]` line.
pub(crate) fn bindings_line(list: &[&Value]) -> String {
    format!("bindings {}", bindings_list(list))
}

/// A `bindings` list literal, in the given order.
pub(crate) fn bindings_list(list: &[&Value]) -> String {
    json(&Value::Array(list.iter().map(|b| (*b).clone()).collect()))
}

/// A JSON value as a source literal.
pub(crate) fn json(value: &Value) -> String {
    json_with_refs(value, &BTreeSet::new())
}

/// A JSON value as a source literal, printing a string that names one of
/// `refs` as a bare identifier (a seed row reference).
pub(crate) fn json_with_refs(value: &Value, refs: &BTreeSet<String>) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n
            .as_f64()
            .filter(|_| n.is_f64())
            .map_or_else(|| n.to_string(), float),
        Value::String(s) => {
            if refs.contains(s) && is_ident(s) && !is_reserved(s) {
                s.clone()
            } else {
                quote(s)
            }
        }
        Value::Array(list) => format!(
            "[{}]",
            list.iter()
                .map(|v| json_with_refs(v, refs))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(map) => {
            if map.is_empty() {
                "{}".to_owned()
            } else {
                let body: Vec<String> = map
                    .iter()
                    .map(|(k, v)| format!("{}: {}", key(k), json_with_refs(v, refs)))
                    .collect();
                format!("{{ {} }}", body.join(", "))
            }
        }
    }
}

/// A JSON object minus some keys, as a source literal.
pub(crate) fn json_without(value: &Value, drop: &[&str]) -> String {
    match value {
        Value::Object(map) => {
            let mut kept = serde_json::Map::new();
            for (k, v) in map {
                if !drop.contains(&k.as_str()) {
                    kept.insert(k.clone(), v.clone());
                }
            }
            json(&Value::Object(kept))
        }
        other => json(other),
    }
}
