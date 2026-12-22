// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `meta`, `branding`, `tier`, `catalog`, `engine` → `app … { … }`.

// Source generation appends many small formatted pieces; `write!` would
// only trade the allocation for a `Result` to ignore.
#![allow(clippy::format_push_string)]

use serde_json::Value;

use super::print::{app_slug, bindings_line, color, ident, json};
use super::Writer;
use crate::compiled::{Classification, ColorMode, CompiledDoc, Tier, DEFAULT_SPEC_VERSION};
use crate::expr::quote;

/// Print the `app` declaration: its doc comment, slug and title, then
/// `tagline`, `category`, `tier` and `brand` always, and `icon`,
/// `industries`, `authors`, `spec`, `version`, `classification`,
/// `recipe`, `engine`, `extra`, the orphan bindings and `catalog` only
/// when they differ from what the emitter assumes when they are absent.
pub(super) fn app(w: &mut Writer, doc: &CompiledDoc, orphan_bindings: &[&Value]) {
    let meta = &doc.meta;
    w.doc(doc.comment.as_ref());
    w.open(format!(
        "app {} {}",
        app_slug(&meta.slug),
        quote(&meta.name)
    ));
    w.line(format!("tagline {}", quote(&meta.tagline)));
    w.line(format!("category {}", quote(&meta.category)));
    if !meta.icon.is_empty() {
        w.line(format!("icon {}", ident(&meta.icon)));
    }
    if !meta.industries.is_empty() {
        w.line(format!("industries {}", string_list(&meta.industries)));
    }
    if !meta.authors.is_empty() {
        w.line(format!("authors {}", string_list(&meta.authors)));
    }
    w.line(match &doc.tier {
        Tier::Free => "tier free".to_owned(),
        Tier::ProTrial { days } => format!("tier pro_trial {days}d"),
        Tier::Paid { stripe_price } => format!("tier paid {}", ident(stripe_price)),
    });
    let mut brand = format!("brand primary {}", color(&doc.branding.primary));
    if let Some(accent) = &doc.branding.accent {
        brand.push_str(&format!(" accent {}", color(accent)));
    }
    match doc.branding.mode {
        ColorMode::Light => {}
        ColorMode::Dark => brand.push_str(" mode dark"),
        ColorMode::System => brand.push_str(" mode system"),
    }
    w.line(brand);
    if meta.spec_version != DEFAULT_SPEC_VERSION {
        w.line(format!("spec {}", meta.spec_version));
    }
    if meta.version != 1 {
        w.line(format!("version {}", meta.version));
    }
    let derived = if doc.engine.is_some() {
        Classification::EngineBacked
    } else {
        Classification::PureDeclarative
    };
    if meta.classification != derived {
        w.line(match meta.classification {
            Classification::PureDeclarative => "classification pure_declarative",
            Classification::EngineBacked => "classification engine_backed",
        });
    }
    if let Some(recipe) = &doc.recipe {
        w.line(format!("recipe {}", ident(recipe)));
    }
    if let Some(engine) = &doc.engine {
        w.line(format!("engine {}", json(engine)));
    }
    if !doc.extra.is_empty() {
        let extra: serde_json::Map<String, Value> = doc
            .extra
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        w.line(format!("extra {}", json(&Value::Object(extra))));
    }
    if !orphan_bindings.is_empty() {
        w.line(bindings_line(orphan_bindings));
    }
    if let Some(catalog) = &doc.catalog {
        w.open("catalog");
        // `kind`, `visibility` and the pricing model are fixed words of the
        // grammar (`app` among them), never quoted identifiers.
        if let Some(kind) = &catalog.kind {
            w.line(format!("kind {kind}"));
        }
        if let Some(visibility) = &catalog.visibility {
            w.line(format!("visibility {visibility}"));
        }
        if let Some(pricing) = &catalog.pricing {
            match &pricing.price {
                Some(price) => w.line(format!("pricing {} {}", pricing.kind, ident(price))),
                None => w.line(format!("pricing {}", pricing.kind)),
            }
        }
        if let Some(version) = &catalog.version {
            w.line(format!("version {}", quote(version)));
        }
        if let Some(launch) = &catalog.launch_url {
            w.line(format!("launch {}", quote(launch)));
        }
        if !catalog.owned_schemas.is_empty() {
            let names: Vec<String> = catalog.owned_schemas.iter().map(|s| ident(s)).collect();
            w.line(format!("owned [{}]", names.join(", ")));
        }
        if !catalog.requires.is_empty() {
            // Listing slugs print verbatim: a dotted path of identifiers.
            w.line(format!("requires [{}]", catalog.requires.join(", ")));
        }
        if let Some(cap) = &catalog.free_cap {
            w.line(format!("cap {}", json(cap)));
        }
        w.close();
    }
    w.close();
}

/// `["a", "b"]`: a list of quoted strings.
fn string_list(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| quote(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
