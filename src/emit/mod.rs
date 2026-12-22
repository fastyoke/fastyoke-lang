// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The emitter: the only writer of compiled JSON. It walks a bound tree
//! once and produces a [`CompiledDoc`], reporting every construct it
//! cannot lower as a `compile/*` diagnostic with the construct's span.
//!
//! The mapping from source to compiled form is fixed: guards through
//! [`crate::expr::jsonlogic`], queries and set-level predicates through
//! [`crate::expr::dal`], `do` verbs through [`crate::tables::EFFECTS`],
//! block sugar through [`crate::tables::BLOCK_SUGAR`], and the literal
//! forms (`jsonlogic { … }`, `dal { … }`, `json { … }`, `do raw { … }`,
//! `job { … }`, `raw { … }`, `engine { … }`) verbatim.

mod app;
mod entity;
mod logic;
mod page;
#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;
mod view;

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::bind::{Bound, ParamKind, Symbols};
use crate::compiled::{
    Board, Branding, Bridge, Catalog, Classification, ColorMode, CompiledDoc, Contribution, DataIo,
    Dependency, Entity, Field, Meta, Page, Query, Rule, Script, Seed, Tier, View,
};
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::expr::{self, dal, jsonlogic, Expr, Lit, Position};
use crate::walk;
use crate::{Diagnostic, Report, Span};

/// The default primary colour when `brand` is absent.
pub const DEFAULT_PRIMARY: &str = "#4f46e5";

/// Emit the compiled form of a bound tree.
///
/// # Errors
///
/// A [`Report`] naming every construct that could not be lowered; nothing
/// is emitted when any error occurred.
pub fn emit(bound: &Bound<'_>) -> Result<CompiledDoc, Report> {
    let mut emitter = Emitter::new(&bound.symbols);
    for decl in bound.root.child_nodes() {
        match decl.kind() {
            K::AppDecl => emitter.app_decl(decl),
            K::EntityDecl => emitter.entity_decl(decl),
            K::PageDecl => emitter.page_decl(decl),
            K::NavDecl => emitter.nav_decl(decl),
            K::HomeDecl => emitter.home_decl(decl),
            K::ContributeDecl => emitter.contribute_decl(decl),
            K::BridgeDecl => emitter.bridge_decl(decl),
            K::RuleDecl => emitter.rule_decl(decl),
            K::QueryDecl => emitter.query_decl(decl),
            K::ScriptDecl => emitter.script_decl(decl),
            K::UseDecl => emitter.use_decl(decl),
            K::PackageDecl => emitter.package_decl(decl),
            K::SeedDecl => emitter.seed_decl(decl),
            K::DataDecl => emitter.data_decl(decl),
            K::ViewDecl => emitter.view_decl(decl),
            _ => {}
        }
    }
    emitter.finish()
}

/// The document under construction.
struct Emitter<'a> {
    /// The binder's symbol tables, used to check that the rules, scripts,
    /// pages, queries, entities and views a declaration names exist.
    symbols: &'a Symbols,
    /// Every diagnostic reported so far. Emission keeps going after an error
    /// so one pass reports them all; [`Emitter::finish`] refuses to produce a
    /// document when this is non-empty.
    errors: Vec<Diagnostic>,
    /// The `app` declaration's metadata. Still `None` at the end means the
    /// source has no `app`, which [`Emitter::finish`] reports.
    meta: Option<Meta>,
    /// `brand …` from the app clause; [`DEFAULT_PRIMARY`] in light mode when
    /// absent.
    branding: Option<Branding>,
    /// `tier …` from the app clause; the free tier when absent.
    tier: Option<Tier>,
    /// An explicit `classification …`. When absent, [`Emitter::finish`]
    /// derives it from whether an `engine` manifest was given.
    classification: Option<Classification>,
    /// One FSM board per entity with a `workflow`, in declaration order.
    boards: Vec<Board>,
    /// `page` declarations, in declaration order.
    pages: Vec<Page>,
    /// `bridge` declarations, in declaration order.
    bridges: Vec<Bridge>,
    /// The `seed` declaration; a later `seed` replaces an earlier one.
    seed: Option<Seed>,
    /// `use extension …` mounts, in declaration order.
    extensions: Vec<crate::compiled::Extension>,
    /// `use package …` dependencies, in declaration order.
    dependencies: Vec<Dependency>,
    /// `engine { … }` from the app clause, carried verbatim.
    engine: Option<Value>,
    /// Primitive bindings: the app clause's `bindings [ … ]` verbatim, then
    /// the bindings that transitions' `do notify`, `do schedule` and
    /// binding-shaped `do raw` lines produce.
    bindings: Vec<Value>,
    /// `data <Entity> { … }` import/export hints, created by the first `data`
    /// declaration.
    data_io: Option<DataIo>,
    /// `entities[]` items, in declaration order (a workflow-only entity
    /// contributes only its board).
    entities: Vec<Entity>,
    /// `contribute` declarations, in declaration order.
    contributions: Vec<Contribution>,
    /// `nav [ … ]` page slugs; several `nav` declarations append.
    navigation: Vec<String>,
    /// `home <page>`; a later one replaces an earlier one.
    home: Option<String>,
    /// `rule` declarations, in declaration order.
    rules: Vec<Rule>,
    /// `script` declarations, in declaration order.
    scripts: Vec<Script>,
    /// `query` declarations, in declaration order.
    queries: Vec<Query>,
    /// `view` declarations, in declaration order.
    views: Vec<View>,
    /// `catalog { … }` from the app clause.
    catalog: Option<Catalog>,
    /// `recipe <name>` from the app clause: the vertical recipe the app was
    /// scaffolded from.
    recipe: Option<String>,
    /// The `app` declaration's doc comment, which becomes the document's
    /// comment.
    comment: Option<String>,
    /// `extra { … }` from the app clause: top-level keys the typed document
    /// does not model, kept verbatim.
    extra: BTreeMap<String, Value>,
    // ── the element scope: what names mean inside views and element bodies ──
    /// What the names in scope bind: a view's parameters, then each
    /// enclosing `each` variable, innermost last.
    scope_bindings: Vec<(String, ParamKind)>,
    /// The entity `this` names: a detail page's or a contribution's.
    this_entity: Option<String>,
    /// Inside a view body, where `this` and bare fields are out of scope.
    in_view: bool,
    /// The block type a `use` of a component sets for the block being
    /// emitted (`custom:<slug>.<name>`), consumed by the sugar emitter.
    block_type_override: Option<String>,
    /// Fields of the entity whose workflow is being lowered, so a named
    /// inference can take its schema from the fields it writes.
    entity_fields: Vec<Field>,
}

impl<'a> Emitter<'a> {
    /// An empty document under construction, checking names against
    /// `symbols`.
    fn new(symbols: &'a Symbols) -> Self {
        Self {
            symbols,
            errors: Vec::new(),
            meta: None,
            branding: None,
            tier: None,
            classification: None,
            boards: Vec::new(),
            pages: Vec::new(),
            bridges: Vec::new(),
            seed: None,
            extensions: Vec::new(),
            dependencies: Vec::new(),
            engine: None,
            bindings: Vec::new(),
            data_io: None,
            entities: Vec::new(),
            contributions: Vec::new(),
            navigation: Vec::new(),
            home: None,
            rules: Vec::new(),
            scripts: Vec::new(),
            queries: Vec::new(),
            views: Vec::new(),
            catalog: None,
            recipe: None,
            comment: None,
            extra: BTreeMap::new(),
            scope_bindings: Vec::new(),
            this_entity: None,
            in_view: false,
            block_type_override: None,
            entity_fields: Vec::new(),
        }
    }

    /// Close the document.
    ///
    /// Fails with every collected diagnostic when any was reported, or with a
    /// missing-app error when no `app` declaration was seen. Otherwise fills
    /// the defaults (a classification derived from `engine`, the default
    /// branding, the free tier) and stamps listing message keys with
    /// [`crate::keys::stamp_listing_keys`].
    fn finish(self) -> Result<CompiledDoc, Report> {
        let mut errors = self.errors;
        let Some(mut meta) = self.meta else {
            errors.push(Diagnostic::new(
                DiagMeta::COMPILE_MISSING_APP,
                Span::new(0, 0),
                "a document starts with `app <name> \"<title>\" { … }`",
            ));
            return Err(Report::with(errors));
        };
        if !errors.is_empty() {
            return Err(Report::with(errors));
        }
        meta.classification = self.classification.unwrap_or(if self.engine.is_some() {
            Classification::EngineBacked
        } else {
            Classification::PureDeclarative
        });
        let mut doc = CompiledDoc {
            meta,
            branding: self.branding.unwrap_or(Branding {
                primary: DEFAULT_PRIMARY.to_owned(),
                accent: None,
                mode: ColorMode::Light,
            }),
            tier: self.tier.unwrap_or(Tier::Free),
            boards: self.boards,
            pages: self.pages,
            bridges: self.bridges,
            seed: self.seed,
            extensions: self.extensions,
            engine: self.engine,
            primitive_bindings: self.bindings,
            data_io: self.data_io,
            entities: self.entities,
            contributions: self.contributions,
            navigation: self.navigation,
            home: self.home,
            rules: self.rules,
            scripts: self.scripts,
            queries: self.queries,
            views: self.views,
            catalog: self.catalog,
            recipe: self.recipe,
            comment: self.comment,
            dependencies: self.dependencies,
            extra: self.extra,
        };
        // A listing id is already on the document (`extra { listing }`).
        // Stamp catalog keys so the installed JSON can call `t(key)`.
        // A draft with no listing is left untouched: writing
        // `yoke.tenant.<slug>` here would change every 1.x document and
        // break the round-trip corpus. `message_keys` still accepts
        // `tenant.<slug>` for that draft.
        crate::keys::stamp_listing_keys(&mut doc);
        Ok(doc)
    }

    /// Record a diagnostic of kind `meta` at `span`. Emission continues, so
    /// one pass reports every problem in the source.
    fn error(&mut self, meta: &'static DiagMeta, span: Span, message: impl Into<String>) {
        self.errors.push(Diagnostic::new(meta, span, message));
    }

    // ── expressions ──────────────────────────────────────────────────

    /// The typed expression of an expression node, or `None` after
    /// reporting why it could not be built.
    fn expr(&mut self, node: &SyntaxNode) -> Option<Expr> {
        match expr::from_cst(node) {
            Ok(expr) => Some(expr),
            Err(diagnostic) => {
                self.errors.push(diagnostic);
                None
            }
        }
    }

    /// Lower an expression node for a record-local position.
    fn jsonlogic(&mut self, node: &SyntaxNode, position: Position) -> Option<Value> {
        let expr = self.expr(node)?;
        match jsonlogic::lower(&expr, position) {
            Ok(value) => Some(value),
            Err(error) => {
                self.errors.push(error.into_diagnostic(node.span()));
                None
            }
        }
    }

    /// Lower an expression node for a set-level position.
    fn dal(&mut self, node: &SyntaxNode, scope: &dal::Scope) -> Option<Value> {
        let expr = self.expr(node)?;
        self.dal_expr(&expr, node.span(), scope)
    }

    /// Lower an already-built expression for a set-level position,
    /// reporting a lowering failure at `span`.
    fn dal_expr(&mut self, expr: &Expr, span: Span, scope: &dal::Scope) -> Option<Value> {
        match dal::lower(expr, scope) {
            Ok(value) => Some(value),
            Err(error) => {
                self.errors.push(error.into_diagnostic(span));
                None
            }
        }
    }

    /// The JSON value of a literal expression node (`{ … }`, `[ … ]`, a
    /// scalar), or `None` after reporting a non-literal.
    fn json(&mut self, node: &SyntaxNode) -> Option<Value> {
        let expr = self.expr(node)?;
        match expr_to_json(&expr) {
            Ok(value) => Some(value),
            Err(what) => {
                self.error(
                    DiagMeta::COMPILE_NOT_A_LITERAL,
                    node.span(),
                    format!("{what} is not a JSON literal"),
                );
                None
            }
        }
    }

    /// The JSON object of the first `ObjectLit` child.
    fn json_object(&mut self, node: &SyntaxNode) -> Option<Map<String, Value>> {
        let object = walk::child(node, K::ObjectLit)?;
        match self.json(object)? {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }
}

/// The JSON value of a literal expression: scalars, negated numbers, lists,
/// objects, and a bare name, which stands for itself as a string (so
/// `{ ledger: Payment }` needs no quotes). Anything else names what it is
/// in the error.
pub(crate) fn expr_to_json(expr: &Expr) -> Result<Value, String> {
    match expr {
        Expr::Lit(lit) => Ok(match lit {
            Lit::Str(s) => Value::String(s.clone()),
            Lit::Int(n) => Value::from(*n),
            Lit::Float(f) => Value::from(*f),
            Lit::Bool(b) => Value::Bool(*b),
            Lit::Null => Value::Null,
        }),
        Expr::Neg(inner) => match inner.as_ref() {
            Expr::Lit(Lit::Int(n)) => n
                .checked_neg()
                .map(Value::from)
                .ok_or_else(|| "an integer below the 64-bit range".to_owned()),
            Expr::Lit(Lit::Float(f)) => Ok(Value::from(-f)),
            _ => Err("a negated expression".to_owned()),
        },
        Expr::Paren(inner) => expr_to_json(inner),
        Expr::List(items) => items
            .iter()
            .map(expr_to_json)
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Expr::Object(members) => {
            let mut map = Map::new();
            for (key, value) in members {
                map.insert(key.clone(), expr_to_json(value)?);
            }
            Ok(Value::Object(map))
        }
        Expr::Field(path) => match path.as_slice() {
            [name] => Ok(Value::String(name.clone())),
            _ => Err(format!("the path `{}`", path.join("."))),
        },
        Expr::This(_) => Err("`this`".to_owned()),
        Expr::Me => Err("`me`".to_owned()),
        _ => Err("an expression".to_owned()),
    }
}

/// A JSON object with the given entries, in one call.
pub(crate) fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in entries {
        map.insert(key.to_owned(), value);
    }
    Value::Object(map)
}

/// A JSON array of strings.
pub(crate) fn strings(items: &[String]) -> Value {
    Value::Array(items.iter().map(|s| Value::String(s.clone())).collect())
}
