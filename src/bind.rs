// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The binder, the stage between parsing and emitting: collects every
//! declared name, checks the references that make a document un-emittable,
//! and derives the implicit ids blocks and bindings carry in the compiled
//! form.
//!
//! What fails here is a *compile* error: an FSM that names a state it does
//! not declare, two entities with one name, a document without an `app`.
//! Everything that leaves the document emittable (an unreferenced page, a
//! `do update` without a `where`) is the business of the lint ruleset in
//! the `fastyoke-rules` crate and is not reported here.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::compiled::PackageBinding;
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::lexer::TokenKind;
use crate::walk::{self, Named};
use crate::{Diagnostic, Report, Span};

/// What the binder knows about one workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WorkflowInfo {
    /// States in declaration order.
    pub states: Vec<String>,
    /// The initial state.
    pub initial: Option<String>,
    /// Event names, in declaration order, deduplicated.
    pub events: Vec<String>,
}

/// What the binder knows about one entity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EntityInfo {
    /// Field keys in declaration order.
    pub fields: Vec<String>,
    /// The workflow, when the entity has one.
    pub workflow: Option<WorkflowInfo>,
}

/// What the binder knows about one query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct QueryInfo {
    /// Parameter names in declaration order.
    pub params: Vec<String>,
}

/// What a view parameter (or an `each` variable) binds: one record of an
/// entity, or one row of a declared query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParamKind {
    /// A record of the named entity.
    Entity(String),
    /// A row of the named query.
    Query(String),
}

impl ParamKind {
    /// `entity` or `query`, as the compiled form spells it.
    pub(crate) const fn kind_name(&self) -> &'static str {
        match self {
            Self::Entity(_) => "entity",
            Self::Query(_) => "query",
        }
    }

    /// The entity or query name.
    pub(crate) fn of(&self) -> &str {
        match self {
            Self::Entity(name) | Self::Query(name) => name,
        }
    }
}

/// What the binder knows about one view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ViewInfo {
    /// Parameters in declaration order, each with what it binds.
    pub params: Vec<(String, ParamKind)>,
}

/// One prop of a component, as the binder types a `use` argument against it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PropInfo {
    /// The prop name.
    pub name: String,
    /// The compiled type word (`text`, `enum`, `entity`, …).
    pub prop_type: String,
    /// The entity of an `entity` or `relationship` prop.
    pub entity: Option<String>,
    /// The options of an `enum` prop.
    pub options: Vec<String>,
    /// Whether a `use` must pass it.
    pub required: bool,
}

/// What the binder knows about one component script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ComponentInfo {
    /// Props in declaration order.
    pub props: Vec<PropInfo>,
}

/// Every declared name of a document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Symbols {
    /// Entities by name.
    pub entities: BTreeMap<String, EntityInfo>,
    /// Page slugs.
    pub pages: BTreeSet<String>,
    /// The slugs of `spa` pages: a `link` may target one only without a
    /// record argument.
    pub spa_pages: BTreeSet<String>,
    /// Queries by name.
    pub queries: BTreeMap<String, QueryInfo>,
    /// Script names.
    pub scripts: BTreeSet<String>,
    /// Rule names.
    pub rules: BTreeSet<String>,
    /// Named seed rows: row name to record id.
    pub seed_rows: BTreeMap<String, String>,
    /// Views by name.
    pub views: BTreeMap<String, ViewInfo>,
    /// Component scripts by name (they share the `use` namespace with views).
    pub components: BTreeMap<String, ComponentInfo>,
}

/// A bound tree: the root plus its symbols.
#[derive(Debug)]
pub struct Bound<'a> {
    /// The parsed tree.
    pub(crate) root: &'a SyntaxNode,
    /// Its declared names.
    pub(crate) symbols: Symbols,
}

/// Bind a parsed tree.
///
/// # Errors
///
/// A [`Report`] with `compile/missing-app`, `compile/duplicate-app`,
/// `compile/duplicate-name`, `compile/duplicate-workflow`, `compile/workflow-shape`,
/// `compile/unknown-state`, the view rows `view/unknown-view` and
/// `view/recursive-use`, or `package/unknown-interface`, when the document
/// cannot be emitted.
pub fn bind(root: &SyntaxNode) -> Result<Bound<'_>, Report> {
    bind_with(root, &[])
}

/// Bind, checking package names against `interfaces`.
///
/// # Errors
///
/// The same report as [`bind`], including `package/unknown-interface` when
/// the file names an entity or event no used package exports.
pub fn bind_with<'a>(
    root: &'a SyntaxNode,
    interfaces: &[PackageBinding],
) -> Result<Bound<'a>, Report> {
    let mut binder = Binder::default();
    binder.collect(root);
    binder.check_all_are(root);
    binder.resolve_views();
    binder.check_uses(root);
    binder.check_packages(root, interfaces);
    if binder.errors.is_empty() {
        Ok(Bound {
            root,
            symbols: binder.symbols,
        })
    } else {
        Err(Report::with(binder.errors))
    }
}

/// A view's parameters as declared, before their types are resolved
/// against the entities and queries the whole document declares.
struct PendingView {
    /// The view's name.
    name: String,
    /// Each parameter as `(name, type name)`; the type is still unresolved
    /// text (an entity or a query).
    params: Vec<(Named, Named)>,
    /// The `use` targets inside its body, for the cycle check.
    uses: Vec<Named>,
}

/// The binder's working state while it walks one document. Errors are
/// accumulated rather than returned early, so one pass reports every
/// compile error at once; [`bind_with`] turns a non-empty list into a
/// [`Report`].
#[derive(Default)]
struct Binder {
    /// The names collected so far; becomes [`Bound::symbols`] on success.
    symbols: Symbols,
    /// Compile errors found so far.
    errors: Vec<Diagnostic>,
    /// How many `app` declarations were seen (exactly one is required).
    apps: usize,
    /// Views collected in the first pass, resolved by
    /// [`Binder::resolve_views`] once every entity and query is known.
    pending_views: Vec<PendingView>,
}

impl Binder {
    /// Record a compile error.
    fn error(&mut self, meta: &'static DiagMeta, span: Span, message: impl Into<String>) {
        self.errors.push(Diagnostic::new(meta, span, message));
    }

    /// First pass: collect every top-level declaration's name into
    /// [`Symbols`], reporting duplicates, workflow shape errors and a missing
    /// or repeated `app`. Declarations whose names failed to parse are skipped;
    /// the parser has already reported them.
    fn collect(&mut self, root: &SyntaxNode) {
        for decl in root.child_nodes() {
            match decl.kind() {
                K::AppDecl => {
                    self.apps += 1;
                    if self.apps > 1 {
                        self.error(
                            DiagMeta::COMPILE_DUPLICATE_APP,
                            decl.span(),
                            "a document declares one `app`",
                        );
                    }
                }
                K::EntityDecl => self.entity(decl),
                K::PageDecl => {
                    if let Some(slug) = walk::nth_name(decl, 0) {
                        if !self.symbols.pages.insert(slug.text.clone()) {
                            self.duplicate("page", &slug);
                        }
                        if walk::child(decl, K::PageKind).is_some_and(|k| walk::has_word(k, "spa"))
                        {
                            self.symbols.spa_pages.insert(slug.text);
                        }
                    }
                }
                K::QueryDecl => self.query(decl),
                K::ScriptDecl => {
                    if let Some(name) = walk::nth_name(decl, 0) {
                        if !self.symbols.scripts.insert(name.text.clone()) {
                            self.duplicate("script", &name);
                        }
                        if walk::has_word(decl, "component") {
                            if self.pending_views.iter().any(|v| v.name == name.text) {
                                self.error(
                                    DiagMeta::SCRIPT_DUPLICATE_NAME,
                                    name.span,
                                    format!(
                                        "`{}` is already a view; views and components share the `use` namespace",
                                        name.text
                                    ),
                                );
                            }
                            self.symbols.components.insert(
                                name.text.clone(),
                                ComponentInfo {
                                    props: prop_infos(decl),
                                },
                            );
                        }
                    }
                }
                K::RuleDecl => {
                    if let Some(name) = walk::nth_name(decl, 0) {
                        if !self.symbols.rules.insert(name.text.clone()) {
                            self.duplicate("rule", &name);
                        }
                    }
                }
                K::SeedDecl => self.seed(decl),
                K::ViewDecl => self.view(decl),
                _ => {}
            }
        }
        if self.apps == 0 {
            self.error(
                DiagMeta::COMPILE_MISSING_APP,
                Span::new(0, 0),
                "a document starts with `app <name> \"<title>\" { … }`",
            );
        }
    }

    /// Report `compile/duplicate-name` for the second declaration of `name`.
    fn duplicate(&mut self, what: &str, name: &Named) {
        self.error(
            DiagMeta::COMPILE_DUPLICATE_NAME,
            name.span,
            format!("{what} `{}` is declared twice", name.text),
        );
    }

    /// Collect an entity: its field names (reporting a repeated field) and its
    /// workflow, if any. An entity has at most one `workflow` block; each one
    /// after the first is reported and not read. A repeated entity name is
    /// reported and the first declaration's info is kept.
    fn entity(&mut self, decl: &SyntaxNode) {
        let Some(name) = walk::nth_name(decl, 0) else {
            return;
        };
        let mut info = EntityInfo::default();
        for field in walk::children(decl, K::FieldDecl) {
            if let Some(key) = walk::nth_name(field, 0) {
                if info.fields.contains(&key.text) {
                    self.duplicate("field", &key);
                }
                info.fields.push(key.text);
            }
        }
        let mut workflows = walk::children(decl, K::WorkflowDecl);
        if let Some(workflow) = workflows.next() {
            info.workflow = Some(self.workflow(workflow));
        }
        for extra in workflows {
            self.error(
                DiagMeta::COMPILE_DUPLICATE_WORKFLOW,
                extra.span(),
                format!("entity `{}` declares one `workflow`", name.text),
            );
        }
        match self.symbols.entities.entry(name.text.clone()) {
            Entry::Occupied(_) => self.duplicate("entity", &name),
            Entry::Vacant(slot) => {
                slot.insert(info);
            }
        }
    }

    /// Collect a workflow and check its shape: `initial` and `states` must be
    /// present, every state named by `initial`, `terminal` or a transition
    /// (source, target or `fail` target) must be declared, states must not
    /// repeat, and no event may be declared twice from the same source state.
    fn workflow(&mut self, node: &SyntaxNode) -> WorkflowInfo {
        let mut info = WorkflowInfo::default();
        for clause in walk::children(node, K::StatesClause) {
            for state in walk::list_names(clause) {
                if info.states.contains(&state.text) {
                    self.duplicate("state", &state);
                }
                info.states.push(state.text);
            }
        }
        match walk::child(node, K::InitialClause).and_then(|c| walk::nth_name(c, 0)) {
            Some(initial) => {
                self.check_state(&info.states, &initial);
                info.initial = Some(initial.text);
            }
            None => self.error(
                DiagMeta::COMPILE_WORKFLOW_SHAPE,
                node.span(),
                "a workflow names its `initial` state",
            ),
        }
        if info.states.is_empty() {
            self.error(
                DiagMeta::COMPILE_WORKFLOW_SHAPE,
                node.span(),
                "a workflow lists its `states`",
            );
        }
        for clause in walk::children(node, K::TerminalClause) {
            for state in walk::list_names(clause) {
                self.check_state(&info.states, &state);
            }
        }
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        for transition in walk::children(node, K::TransitionDecl) {
            let heads = walk::names(transition);
            let Some(event) = heads.first() else {
                continue;
            };
            if !info.events.contains(&event.text) {
                info.events.push(event.text.clone());
            }
            let froms = walk::child(transition, K::FromList)
                .map(walk::list_names)
                .unwrap_or_default();
            for from in &froms {
                self.check_state(&info.states, from);
                if !seen.insert((event.text.clone(), from.text.clone())) {
                    self.error(
                        DiagMeta::COMPILE_DUPLICATE_TRANSITION,
                        from.span,
                        format!("`{}` from `{}` is declared twice", event.text, from.text),
                    );
                }
            }
            if let Some(to) = heads.get(1) {
                self.check_state(&info.states, to);
            }
            if let Some(fail) = walk::name_after(transition, "fail") {
                self.check_state(&info.states, &fail);
            }
        }
        info
    }

    /// `all E are S`: when `E` is declared here with a workflow, `S` must be
    /// one of its states. Another listing's entity isn't checked.
    fn check_all_are(&mut self, node: &SyntaxNode) {
        for child in node.child_nodes() {
            if child.kind() == K::AllAreExpr {
                let entity = walk::path_text(child).map(|(text, _)| text);
                let states = entity
                    .and_then(|e| self.symbols.entities.get(&e))
                    .and_then(|info| info.workflow.as_ref())
                    .map(|w| w.states.clone());
                if let (Some(states), Some(state)) = (states, walk::nth_name(child, 0)) {
                    self.check_state(&states, &state);
                }
            }
            self.check_all_are(child);
        }
    }

    /// Report `compile/unknown-state` unless `name` is one of `states`.
    fn check_state(&mut self, states: &[String], name: &Named) {
        if !states.contains(&name.text) {
            self.error(
                DiagMeta::COMPILE_UNKNOWN_STATE,
                name.span,
                format!("`{}` is not one of the workflow's states", name.text),
            );
        }
    }

    /// Collect a `query` with its parameter names.
    fn query(&mut self, decl: &SyntaxNode) {
        let Some(name) = walk::nth_name(decl, 0) else {
            return;
        };
        let params = walk::child(decl, K::ParamList)
            .map(|list| {
                walk::children(list, K::Param)
                    .filter_map(|p| walk::nth_name(p, 0))
                    .map(|n| n.text)
                    .collect()
            })
            .unwrap_or_default();
        if self
            .symbols
            .queries
            .insert(name.text.clone(), QueryInfo { params })
            .is_some()
        {
            self.duplicate("query", &name);
        }
    }

    /// `view <name> (<params>) { … }`: the name and its raw parameter
    /// types; [`Self::resolve_views`] types them once every declaration
    /// is known.
    fn view(&mut self, decl: &SyntaxNode) {
        let Some(name) = walk::nth_name(decl, 0) else {
            return;
        };
        let mut params = Vec::new();
        if let Some(list) = walk::child(decl, K::ViewParams) {
            for param in walk::children(list, K::ViewParam) {
                let (Some(pname), Some(ptype)) =
                    (walk::nth_name(param, 0), walk::nth_name(param, 1))
                else {
                    continue;
                };
                if params
                    .iter()
                    .any(|(n, _): &(Named, Named)| n.text == pname.text)
                {
                    self.duplicate("parameter", &pname);
                }
                params.push((pname, ptype));
            }
        }
        if self.pending_views.iter().any(|v| v.name == name.text) {
            self.duplicate("view", &name);
            return;
        }
        if self.symbols.components.contains_key(&name.text) {
            self.error(
                DiagMeta::SCRIPT_DUPLICATE_NAME,
                name.span,
                format!(
                    "`{}` is already a component; views and components share the `use` namespace",
                    name.text
                ),
            );
            return;
        }
        let mut uses = Vec::new();
        use_targets(decl, &mut uses);
        self.pending_views.push(PendingView {
            name: name.text,
            params,
            uses,
        });
    }

    /// Type every pending view's parameters: an entity name, else a query
    /// name; anything else is reported.
    fn resolve_views(&mut self) {
        let pending = std::mem::take(&mut self.pending_views);
        for view in &pending {
            let mut params = Vec::new();
            for (pname, ptype) in &view.params {
                let kind = if self.symbols.entities.contains_key(&ptype.text) {
                    ParamKind::Entity(ptype.text.clone())
                } else if self.symbols.queries.contains_key(&ptype.text) {
                    ParamKind::Query(ptype.text.clone())
                } else {
                    self.error(
                        DiagMeta::COMPILE_UNKNOWN_ENTITY,
                        ptype.span,
                        format!("no entity or query named `{}`", ptype.text),
                    );
                    continue;
                };
                params.push((pname.text.clone(), kind));
            }
            self.symbols
                .views
                .insert(view.name.clone(), ViewInfo { params });
        }
        self.pending_views = pending;
    }

    /// Every `use` names a declared view, and no view mounts itself
    /// through any chain of `use`s.
    fn check_uses(&mut self, root: &SyntaxNode) {
        let mut all = Vec::new();
        use_targets(root, &mut all);
        for target in &all {
            if !self.symbols.views.contains_key(&target.text)
                && !self.symbols.components.contains_key(&target.text)
            {
                self.error(
                    DiagMeta::VIEW_UNKNOWN_VIEW,
                    target.span,
                    format!("no view or component named `{}`", target.text),
                );
            }
        }
        let pending = std::mem::take(&mut self.pending_views);
        let graph: BTreeMap<&str, &[Named]> = pending
            .iter()
            .map(|v| (v.name.as_str(), v.uses.as_slice()))
            .collect();
        let mut reported = BTreeSet::new();
        let mut found = Vec::new();
        for view in &pending {
            let mut trail = vec![view.name.as_str()];
            let mut errors = Vec::new();
            cycle_from(&graph, &view.uses, &mut trail, &mut errors);
            for (span, message) in errors {
                if reported.insert((span.start, span.end)) {
                    found.push((span, message));
                }
            }
        }
        for (span, message) in found {
            self.error(DiagMeta::VIEW_RECURSIVE_USE, span, message);
        }
        self.pending_views = pending;
    }

    /// A `use package` file may name an entity or event only when a used
    /// package's interface exports it. Local entities stay local.
    fn check_packages(&mut self, root: &SyntaxNode, interfaces: &[PackageBinding]) {
        let uses = package_uses(root);
        if uses.is_empty() {
            return;
        }
        let mut effects = Vec::new();
        walk_kind(root, K::EffectStmt, &mut effects);
        for effect in effects {
            if !walk::token_after(effect, "do").is_some_and(|t| t.is_word("transition")) {
                continue;
            }
            let (Some(entity), Some(event)) =
                (walk::nth_name(effect, 0), walk::nth_name(effect, 1))
            else {
                continue;
            };
            if self.symbols.entities.contains_key(&entity.text) {
                continue;
            }
            if !exports_event(&uses, interfaces, &entity.text, &event.text) {
                self.error(
                    DiagMeta::PACKAGE_UNKNOWN_INTERFACE,
                    event.span,
                    format!("no used package exports `{}.{}`", entity.text, event.text),
                );
            }
        }
        for decl in root.child_nodes() {
            if decl.kind() == K::ContributeDecl {
                let Some(target) = walk::nth_name(decl, 0) else {
                    continue;
                };
                let Some((slug, _)) = walk::path_text(decl) else {
                    continue;
                };
                if !uses.iter().any(|u| u.slug == slug) {
                    continue;
                }
                if !exports_entity(&uses, interfaces, &slug, &target.text) {
                    self.error(
                        DiagMeta::PACKAGE_UNKNOWN_INTERFACE,
                        target.span,
                        format!(
                            "no used package exports entity `{target}`",
                            target = target.text
                        ),
                    );
                }
            }
            if decl.kind() == K::BridgeDecl {
                let Some((path, span)) = walk::path_text(decl) else {
                    continue;
                };
                let Some((slug, rest)) = split_package(&path, &uses) else {
                    continue;
                };
                let entity = rest.split('.').next().unwrap_or(rest);
                let event = rest.split_once('.').map(|(_, ev)| ev);
                let ok = match event {
                    Some(event) => exports_event(&uses, interfaces, entity, event),
                    None => exports_entity(&uses, interfaces, &slug, entity),
                };
                if !ok {
                    self.error(
                        DiagMeta::PACKAGE_UNKNOWN_INTERFACE,
                        span,
                        format!("no used package exports `{rest}`"),
                    );
                }
            }
        }
    }

    /// Collect the named rows of every `seed` declaration, mapping each row
    /// name to its record id (an explicit `id` in the row's object, or the row
    /// name itself). Unnamed rows are skipped; a repeated name is reported.
    fn seed(&mut self, decl: &SyntaxNode) {
        for row in walk::children(decl, K::SeedRow) {
            let heads = walk::names_before(row, K::ObjectLit);
            let Some(name) = heads.get(1) else {
                continue;
            };
            let id = explicit_row_id(row).unwrap_or_else(|| name.text.clone());
            if self
                .symbols
                .seed_rows
                .insert(name.text.clone(), id)
                .is_some()
            {
                self.duplicate("seed row", name);
            }
        }
    }
}

/// One `use package <slug> <version>` declaration of the document.
struct PackageUse {
    /// The package's listing slug.
    slug: String,
    /// The version text as written (a number or an unescaped string).
    version: String,
}

/// Every well-formed `use package` declaration at the top level; ones
/// missing a slug or version are skipped (the parser reported them).
fn package_uses(root: &SyntaxNode) -> Vec<PackageUse> {
    let mut out = Vec::new();
    for decl in root.child_nodes() {
        if decl.kind() != K::PackageDecl {
            continue;
        }
        let Some((slug, _)) = walk::path_text(decl) else {
            continue;
        };
        let Some(version) = version_of(decl) else {
            continue;
        };
        out.push(PackageUse { slug, version });
    }
    out
}

/// The first number or string token under `node`, as version text.
fn version_of(node: &SyntaxNode) -> Option<String> {
    walk::tokens(node).find_map(|token| match token.kind {
        TokenKind::Int | TokenKind::Float => Some(token.text.clone()),
        TokenKind::Str => Some(crate::expr::unescape(&token.text)),
        _ => None,
    })
}

/// Collect every descendant of `node` (not `node` itself) of `kind`, in
/// document order.
fn walk_kind<'a>(node: &'a SyntaxNode, kind: K, out: &mut Vec<&'a SyntaxNode>) {
    for child in node.child_nodes() {
        if child.kind() == kind {
            out.push(child);
        }
        walk_kind(child, kind, out);
    }
}

/// Whether some used package (matched by slug and version against
/// `interfaces`) exports both `entity` and the qualified event
/// `entity.event`.
fn exports_event(
    uses: &[PackageUse],
    interfaces: &[PackageBinding],
    entity: &str,
    event: &str,
) -> bool {
    let qualified = format!("{entity}.{event}");
    interfaces.iter().any(|binding| {
        uses.iter()
            .any(|u| u.slug == binding.slug && u.version == binding.version)
            && binding.interface.entities.iter().any(|name| name == entity)
            && binding
                .interface
                .events
                .iter()
                .any(|name| name == &qualified)
    })
}

/// Whether the used package `slug` (at the version the document uses)
/// exports `entity` as an entity or as a contribution point.
fn exports_entity(
    uses: &[PackageUse],
    interfaces: &[PackageBinding],
    slug: &str,
    entity: &str,
) -> bool {
    interfaces.iter().any(|binding| {
        binding.slug == slug
            && uses
                .iter()
                .any(|u| u.slug == binding.slug && u.version == binding.version)
            && (binding.interface.entities.iter().any(|name| name == entity)
                || binding
                    .interface
                    .contribution_points
                    .iter()
                    .any(|name| name == entity))
    })
}

/// The longest used package slug that is a prefix of `path`, and the rest.
fn split_package<'a>(path: &'a str, uses: &[PackageUse]) -> Option<(String, &'a str)> {
    let mut best: Option<&str> = None;
    for used in uses {
        let slug = used.slug.as_str();
        if (path == slug || path.starts_with(&format!("{slug}.")))
            && best.is_none_or(|current| slug.len() > current.len())
        {
            best = Some(slug);
        }
    }
    let slug = best?;
    let rest = path.strip_prefix(slug)?.strip_prefix('.').unwrap_or("");
    Some((slug.to_owned(), rest))
}

/// Every `use <view> (…)` element under `node`, at any depth.
fn use_targets(node: &SyntaxNode, out: &mut Vec<Named>) {
    for child in node.child_nodes() {
        if child.kind() == K::BlockDecl && walk::first_word(child).is_some_and(|t| t.is_word("use"))
        {
            if let Some(target) = walk::nth_name(child, 0) {
                out.push(target);
            }
        }
        use_targets(child, out);
    }
}

/// Walk the `use` graph from `uses` along `trail`; a target already on the
/// trail closes a cycle, reported at that `use`.
fn cycle_from<'a>(
    graph: &BTreeMap<&'a str, &'a [Named]>,
    uses: &'a [Named],
    trail: &mut Vec<&'a str>,
    errors: &mut Vec<(Span, String)>,
) {
    for target in uses {
        if trail.contains(&target.text.as_str()) {
            errors.push((
                target.span,
                format!(
                    "`{}` mounts itself through {}",
                    target.text,
                    trail.join(" → ")
                ),
            ));
            continue;
        }
        let Some(next) = graph.get(target.text.as_str()) else {
            continue;
        };
        trail.push(target.text.as_str());
        cycle_from(graph, next, trail, errors);
        trail.pop();
    }
}

/// The `id` a seed row's object literal names, when it is a string.
pub(crate) fn explicit_row_id(row: &SyntaxNode) -> Option<String> {
    let object = walk::child(row, K::ObjectLit)?;
    for member in walk::children(object, K::ObjectMember) {
        let key = walk::tokens(member).next()?;
        let key_text = if key.kind == crate::lexer::TokenKind::Str {
            crate::expr::unescape(&key.text)
        } else {
            key.name().to_owned()
        };
        if key_text == "id" {
            let value = walk::expr_child(member)?;
            if value.kind() == K::Literal {
                let token = walk::tokens(value).next()?;
                if matches!(
                    token.kind,
                    crate::lexer::TokenKind::Str | crate::lexer::TokenKind::RawStr
                ) {
                    return Some(walk::string_value(token));
                }
            }
            return None;
        }
    }
    None
}

// ── identity ─────────────────────────────────────────────────────────

/// FNV-1a over `bytes`, 32 bits: enough for ids that must be stable and
/// distinct within one page, with no dependency.
fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// The implicit id of a block: derived from the page (or contribution)
/// it sits on, its index path within the page, and its type. A pinned
/// `#id` replaces it; the decompiler prints `#id` only when the compiled
/// id differs from this.
#[must_use]
pub fn implicit_block_id(scope: &str, path: &[usize], block_type: &str) -> String {
    let path_text = path
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(".");
    let key = format!("{scope}\u{0}{path_text}\u{0}{block_type}");
    format!("{block_type}-{:08x}", fnv1a(key.as_bytes()))
}

/// The implicit id of a primitive binding: the board, the event and the
/// binding's index among the bindings of that transition.
#[must_use]
pub fn implicit_binding_id(board: &str, event: &str, index: usize) -> String {
    format!("{board}.{event}.{index}")
}

/// The implicit id of a positional seed row: the entity name, lowercased,
/// and its one-based position among the entity's rows.
#[must_use]
pub fn implicit_row_id(entity: &str, index: usize) -> String {
    format!("{}-{}", entity.to_lowercase(), index + 1)
}

/// The props a `component` script declares, typed by their words; an
/// entity-typed prop is resolved by name (the emitter checks it exists).
fn prop_infos(decl: &SyntaxNode) -> Vec<PropInfo> {
    let Some(list) = walk::child(decl, K::PropsList) else {
        return Vec::new();
    };
    walk::children(list, K::PropDecl)
        .filter_map(|prop| {
            let name = walk::nth_name(prop, 0)?;
            let mut info = PropInfo {
                name: name.text,
                required: walk::has_word(prop, "required"),
                ..PropInfo::default()
            };
            if let Some(type_ref) = walk::child(prop, K::TypeRef) {
                let head = walk::first_word(type_ref)
                    .map(|t| t.name().to_owned())
                    .unwrap_or_default();
                match head.as_str() {
                    "enum" => {
                        info.prop_type = String::from("enum");
                        info.options = walk::list_names(type_ref)
                            .into_iter()
                            .map(|n| n.text)
                            .collect();
                    }
                    "ref" => {
                        info.prop_type = String::from("relationship");
                        info.entity = walk::nth_name(type_ref, 0).map(|n| n.text);
                    }
                    simple => info.prop_type = String::from(simple),
                }
            } else if let Some(entity) = walk::nth_name(prop, 1) {
                info.prop_type = String::from("entity");
                info.entity = Some(entity.text);
            }
            Some(info)
        })
        .collect()
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    fn bind_src(src: &str) -> Result<Symbols, Vec<String>> {
        let parsed = crate::parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        match bind(&parsed.cst) {
            Ok(bound) => Ok(bound.symbols),
            Err(report) => Err(report
                .errors
                .into_iter()
                .map(|d| format!("{} {}", d.code, d.message))
                .collect()),
        }
    }

    #[test]
    fn collects_names_and_workflows() -> Result<(), Vec<String>> {
        let symbols = bind_src(
            "app x \"X\" {}\nentity Lead { company: text\n workflow { initial New states New, Done\n go: New -> Done } }\npage p list {}\nquery q(a: text) = select * from Lead\nscript s action from \"s.js\"\nrule r predicate a\nseed demo { Lead l1 { company: \"A\" } Lead l2 { id: \"custom\" } }",
        )?;
        let lead = symbols.entities.get("Lead").ok_or_else(Vec::new)?;
        assert_eq!(lead.fields, vec!["company".to_owned()]);
        let workflow = lead.workflow.clone().ok_or_else(Vec::new)?;
        assert_eq!(workflow.initial.as_deref(), Some("New"));
        assert_eq!(workflow.events, vec!["go".to_owned()]);
        assert!(symbols.pages.contains("p"));
        assert_eq!(
            symbols.queries.get("q").map(|q| q.params.clone()),
            Some(vec!["a".to_owned()])
        );
        assert!(symbols.scripts.contains("s") && symbols.rules.contains("r"));
        assert_eq!(symbols.seed_rows.get("l1").map(String::as_str), Some("l1"));
        assert_eq!(
            symbols.seed_rows.get("l2").map(String::as_str),
            Some("custom")
        );
        Ok(())
    }

    #[test]
    fn reports_what_cannot_be_emitted() {
        let cases = [
            ("entity X {}", "compile/missing-app"),
            ("app a \"A\" {}\napp b \"B\" {}", "compile/duplicate-app"),
            ("app a \"A\" {}\nentity X {}\nentity X {}", "compile/duplicate-name"),
            (
                "app a \"A\" {}\nentity X { workflow { states A go: A -> B } }",
                "compile/workflow-shape",
            ),
            (
                "app a \"A\" {}\nentity X { workflow { initial A states A go: A -> B } }",
                "compile/unknown-state",
            ),
            (
                "app a \"A\" {}\nentity X { workflow { initial A states A go: A -> A go: A -> A } }",
                "compile/duplicate-transition",
            ),
            ("app a \"A\" {}\nentity X { a: text a: text }", "compile/duplicate-name"),
        ];
        for (src, code) in cases {
            let errors = bind_src(src).err().unwrap_or_default();
            assert!(
                errors.iter().any(|e| e.starts_with(code)),
                "{src}: {errors:?}"
            );
        }
    }

    #[test]
    fn a_view_named_like_a_component_is_reported_in_either_order() {
        let entity = "app a \"A\" {}\nentity Order { customer: text }\n";
        let script = "script c component from \"c.tsx\"\n";
        let view = "view c (o: Order) {\n  text o.customer\n}\n";
        for src in [
            format!("{entity}{script}{view}"),
            format!("{entity}{view}{script}"),
        ] {
            let errors = bind_src(&src).err().unwrap_or_default();
            assert!(
                errors
                    .iter()
                    .any(|e| e.starts_with("script/duplicate-name")),
                "{src}: {errors:?}"
            );
        }
    }

    #[test]
    fn a_second_workflow_block_is_reported() {
        let src = "app a \"A\" {}\nentity X {\n  workflow { initial A states A }\n  workflow { initial B states B go: B -> C }\n}";
        let errors = bind_src(src).err().unwrap_or_default();
        assert!(
            errors.iter().any(
                |e| e.starts_with("compile/duplicate-workflow") && e.contains("one `workflow`")
            ),
            "{errors:?}"
        );
    }

    #[test]
    fn a_duplicate_entity_keeps_the_first_declaration() {
        let parsed =
            crate::parse("app a \"A\" {}\nentity X { first: text }\nentity X { second: text }");
        let mut binder = Binder::default();
        binder.collect(&parsed.cst);
        assert!(binder
            .errors
            .iter()
            .any(|d| d.code == "compile/duplicate-name"));
        let fields = binder.symbols.entities.get("X").map(|e| e.fields.clone());
        assert_eq!(fields, Some(vec!["first".to_owned()]));
    }

    #[test]
    fn an_unlisted_package_event_fails_bind() {
        let src = "app visit \"Visits\" {\n  tagline \"A visit\"\n  category \"Test\"\n  icon wrench\n}\nuse package fastyoke.hvac-core 1.2\nentity Visit {\n  name: text\n  workflow {\n    initial Open\n    states Open, Closed\n    terminal Closed\n    close: Open -> Closed {\n      do transition Job.missing\n    }\n  }\n}\n";
        let errors = bind_src(src).err().unwrap_or_default();
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("package/unknown-interface")),
            "{errors:?}"
        );
    }

    #[test]
    fn a_listed_event_binds_and_is_not_inlined() {
        let src = "app visit \"Visits\" {\n  tagline \"A visit\"\n  category \"Test\"\n  icon wrench\n}\nuse package fastyoke.hvac-core 1.2\nentity Visit {\n  name: text\n  workflow {\n    initial Open\n    states Open, Closed\n    terminal Closed\n    close: Open -> Closed {\n      do transition Job.close\n    }\n  }\n}\n";
        let binding = crate::PackageBinding {
            slug: "fastyoke.hvac-core".to_owned(),
            version: "1.2".to_owned(),
            interface: crate::PackageInterface {
                entities: vec!["Job".to_owned()],
                events: vec!["Job.close".to_owned()],
                guarantees: vec!["Job: Open -> Closed".to_owned()],
                contribution_points: vec!["Job".to_owned()],
            },
        };
        let doc = crate::compile_with(&crate::parse(src), std::slice::from_ref(&binding))
            .expect("the listed event binds");
        assert!(doc.entities.iter().all(|entity| entity.name != "Job"));
        let dep = doc.dependencies.first().expect("one dependency");
        assert_eq!(dep.slug, "fastyoke.hvac-core");
        assert_eq!(dep.version, "1.2");
        let printed = crate::print(&crate::decompile(&doc));
        assert!(printed.contains("use package fastyoke.hvac-core 1.2"));
        assert!(!printed.contains("entity Job"));
        let again = crate::compile_with(&crate::parse(&printed), &[binding]).expect("law 2");
        assert_eq!(doc.canonical_json().ok(), again.canonical_json().ok());
    }

    #[test]
    fn implicit_ids_are_stable_and_position_sensitive() {
        let a = implicit_block_id("dashboard", &[0], "entity_list");
        assert_eq!(a, implicit_block_id("dashboard", &[0], "entity_list"));
        assert_ne!(a, implicit_block_id("dashboard", &[1], "entity_list"));
        assert_ne!(a, implicit_block_id("other", &[0], "entity_list"));
        assert!(a.starts_with("entity_list-") && a.len() == "entity_list-".len() + 8);
        assert_eq!(implicit_binding_id("Lead", "convert", 0), "Lead.convert.0");
        assert_eq!(implicit_row_id("Lead", 1), "lead-2");
    }
}
