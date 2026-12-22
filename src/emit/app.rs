// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `app … { … }` → `meta`, `branding`, `tier`, `catalog`, `engine`.

use serde_json::Value;

use super::Emitter;
use crate::compiled::{
    Branding, Catalog, Classification, ColorMode, Meta, Pricing, Tier, DEFAULT_SPEC_VERSION,
};
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::lexer::TokenKind;
use crate::walk;

impl Emitter<'_> {
    /// `app <name> "<title>" { <field>* [catalog { … }] }` → [`Meta`], plus
    /// the app-level settings its fields carry (tier, branding, engine,
    /// extra keys, bindings, recipe, catalog) and the declaration's doc
    /// comment.
    ///
    /// A bare name becomes the slug `fastyoke.<name>`; a dotted or backticked
    /// name is the slug verbatim. A missing title is the empty string.
    /// Without a name nothing is recorded, and [`Emitter::finish`] reports
    /// the missing app.
    pub(super) fn app_decl(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        // A bare name is a first-party slug under `fastyoke.`; a dotted or
        // backticked name is the slug verbatim (`app \`projects\` …` is an
        // app whose slug really is `projects`).
        let verbatim = name.text.contains('.')
            || walk::children(node, K::Name)
                .next()
                .and_then(|n| walk::tokens(n).next())
                .is_some_and(|t| t.text.starts_with('`'));
        let slug = if verbatim {
            name.text.clone()
        } else {
            format!("fastyoke.{}", name.text)
        };
        let title = walk::first_string(node).map(|(s, _)| s).unwrap_or_default();
        let mut meta = Meta {
            slug,
            name: title,
            tagline: String::new(),
            category: String::new(),
            industries: Vec::new(),
            icon: String::new(),
            classification: Classification::PureDeclarative,
            authors: Vec::new(),
            version: 1,
            spec_version: DEFAULT_SPEC_VERSION.to_owned(),
        };
        for field in walk::children(node, K::AppField) {
            self.app_field(field, &mut meta);
        }
        if let Some(catalog) = walk::child(node, K::CatalogClause) {
            self.catalog(catalog);
        }
        self.comment = walk::doc_comment(node);
        self.meta = Some(meta);
    }

    /// One field of the app body, written into `meta` or onto the emitter.
    /// Unknown heads are ignored. A `version` outside 32 bits and a trial
    /// length that is not a number of days are reported; an unknown
    /// `classification` word leaves the classification to be derived.
    fn app_field(&mut self, field: &SyntaxNode, meta: &mut Meta) {
        let Some(head) = walk::first_word(field) else {
            return;
        };
        let head_text = head.name().to_owned();
        match head_text.as_str() {
            "tagline" => {
                meta.tagline = walk::first_string(field)
                    .map(|(s, _)| s)
                    .unwrap_or_default();
            }
            "category" => {
                meta.category = walk::first_string(field)
                    .map(|(s, _)| s)
                    .unwrap_or_default();
            }
            "icon" => meta.icon = walk::nth_name(field, 0).map(|n| n.text).unwrap_or_default(),
            "recipe" => self.recipe = walk::nth_name(field, 0).map(|n| n.text),
            "authors" | "industries" => {
                let list = self.string_list(field);
                if head_text == "authors" {
                    meta.authors = list;
                } else {
                    meta.industries = list;
                }
            }
            "tier" => self.tier = self.tier_value(field),
            "brand" => self.branding = Some(brand_value(field)),
            "spec" => {
                if let Some(token) = walk::tokens(field)
                    .find(|t| matches!(t.kind, TokenKind::Int | TokenKind::Float))
                {
                    meta.spec_version.clone_from(&token.text);
                }
            }
            "version" => {
                if let Some(token) = walk::first_int(field) {
                    match token.text.parse::<u32>() {
                        Ok(version) => meta.version = version,
                        Err(_) => self.error(
                            DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                            token.span,
                            "`version` is a 32-bit revision number",
                        ),
                    }
                }
            }
            "classification" => {
                self.classification =
                    walk::token_after(field, "classification").and_then(|t| match t.name() {
                        "pure_declarative" => Some(Classification::PureDeclarative),
                        "engine_backed" => Some(Classification::EngineBacked),
                        _ => None,
                    });
            }
            "engine" => self.engine = self.json_object(field).map(Value::Object),
            "extra" => {
                if let Some(map) = self.json_object(field) {
                    self.extra.extend(map);
                }
            }
            "bindings" => {
                if let Some(list) = walk::child(field, K::ListLit) {
                    if let Some(Value::Array(items)) = self.json(list) {
                        self.bindings.extend(items);
                    }
                }
            }
            _ => {}
        }
    }

    /// The strings of the field's list literal; anything else is reported.
    fn string_list(&mut self, field: &SyntaxNode) -> Vec<String> {
        let Some(list) = walk::child(field, K::ListLit) else {
            return Vec::new();
        };
        match self.json(list) {
            Some(Value::Array(items)) => {
                let mut out = Vec::new();
                for item in items {
                    match item {
                        Value::String(s) => out.push(s),
                        other => self.error(
                            DiagMeta::COMPILE_APP_FIELD,
                            list.span(),
                            format!("expected a list of strings, found {other}"),
                        ),
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    /// `free | pro_trial <days> | paid <price>`
    fn tier_value(&mut self, field: &SyntaxNode) -> Option<Tier> {
        if walk::has_word(field, "free") {
            return Some(Tier::Free);
        }
        if walk::has_word(field, "pro_trial") {
            let token = walk::token_after(field, "pro_trial")?;
            let digits: String = token
                .text
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(days) = digits.parse::<u32>() {
                return Some(Tier::ProTrial { days });
            }
            self.error(
                DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                token.span,
                "a trial length is a number of days",
            );
            return None;
        }
        if walk::has_word(field, "paid") {
            return Some(Tier::Paid {
                stripe_price: walk::nth_name(field, 0)?.text,
            });
        }
        None
    }

    /// `catalog { … }` → [`Catalog`]: each recognised field sets its key, and
    /// fields that are not written stay at their defaults.
    fn catalog(&mut self, node: &SyntaxNode) {
        let mut catalog = Catalog::default();
        for field in walk::children(node, K::CatalogField) {
            let Some(head) = walk::first_word(field) else {
                continue;
            };
            match head.name() {
                "kind" => {
                    catalog.kind = walk::token_after(field, "kind").map(|t| t.name().to_owned());
                }
                "visibility" => {
                    catalog.visibility =
                        walk::token_after(field, "visibility").map(|t| t.name().to_owned());
                }
                "pricing" => {
                    let kind = walk::token_after(field, "pricing")
                        .map(|t| t.name().to_owned())
                        .unwrap_or_default();
                    catalog.pricing = Some(Pricing {
                        kind,
                        price: walk::nth_name(field, 0).map(|n| n.text),
                    });
                }
                "version" => catalog.version = walk::first_string(field).map(|(s, _)| s),
                "launch" => catalog.launch_url = walk::first_string(field).map(|(s, _)| s),
                "owned" => {
                    catalog.owned_schemas = walk::list_names(field)
                        .into_iter()
                        .map(|n| n.text)
                        .collect();
                }
                "requires" => {
                    catalog.requires = walk::children(field, K::Path)
                        .map(|path| {
                            walk::path_segments(path)
                                .iter()
                                .map(|s| s.text.as_str())
                                .collect::<Vec<_>>()
                                .join(".")
                        })
                        .collect();
                }
                "cap" => catalog.free_cap = self.json_object(field).map(Value::Object),
                _ => {}
            }
        }
        self.catalog = Some(catalog);
    }
}

/// `primary <colour> [accent <colour>] [mode light|dark|system]`
fn brand_value(field: &SyntaxNode) -> Branding {
    let colour = |t: &crate::lexer::Token| match t.kind {
        TokenKind::Str => walk::string_value(t),
        _ => t.text.clone(),
    };
    let primary = walk::token_after(field, "primary")
        .map_or_else(|| super::DEFAULT_PRIMARY.to_owned(), colour);
    let accent = walk::token_after(field, "accent").map(colour);
    let mode = match walk::token_after(field, "mode").map(|t| t.name().to_owned()) {
        Some(mode) if mode == "dark" => ColorMode::Dark,
        Some(mode) if mode == "system" => ColorMode::System,
        _ => ColorMode::Light,
    };
    Branding {
        primary,
        accent,
        mode,
    }
}
