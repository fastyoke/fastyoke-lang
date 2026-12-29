// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! `view … { … }` and the element grammar's heads: the kernel
//! containers as sugar (`card`, `columns`, `tabs`), the value
//! leaves (`text`, `badge`, `image`, `link`), the server-resolved `each`,
//! the `use` mount, and the trailing `when` gate every element may carry.
//!
//! Scope rules: inside a view only
//! `<param>.<field>` reaches data (`this` and bare fields are
//! `view/unbound-name`), an `each` variable binds its row for the body,
//! and a `use` argument must be a binding of the parameter's kind
//! (`view/arg-type`) — `this` on a detail page or a contribution only.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::{object, Emitter};
use crate::bind::{ComponentInfo, ParamKind, PropInfo};
use crate::compiled::{View, ViewParam};
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::expr::{dal, jsonlogic, Dir, Expr, Position, Proj, Select};
use crate::lexer::TokenKind;
use crate::walk::{self, Named};
use crate::Span;

/// One `<option> <value>` after an element's subject (the page emitter's).
type Arg<'a> = super::page::Arg<'a>;

impl Emitter<'_> {
    /// `view <name> (<params>) { <element>* }`
    pub(super) fn view_decl(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        let Some(info) = self.symbols.views.get(&name.text).cloned() else {
            return;
        };
        let params = info
            .params
            .iter()
            .map(|(pname, kind)| ViewParam {
                name: pname.clone(),
                kind: kind.kind_name().to_owned(),
                of: kind.of().to_owned(),
            })
            .collect();
        let scope = format!("view:{}", name.text);
        let outer = std::mem::replace(&mut self.scope_bindings, info.params.clone());
        let was_in_view = std::mem::replace(&mut self.in_view, true);
        let mut path = Vec::new();
        let root = self.blocks(&scope, node, &mut path);
        self.in_view = was_in_view;
        self.scope_bindings = outer;
        self.views.push(View {
            name: name.text,
            params,
            root,
            comment: walk::doc_comment(node),
        });
    }

    /// The set-level scope: every name bound here is a record binding, so
    /// `<name>.<field>` lowers to `{"Param": "name.field"}` while a bare
    /// name stays a column of the set.
    pub(super) fn binding_scope(&self) -> dal::Scope {
        dal::Scope::with_records(self.scope_bindings.iter().map(|(name, _)| name.clone()))
    }

    /// The kind of the innermost binding named `name` (an `each` variable
    /// shadows a parameter of the same name), or `None` when it is not in
    /// scope.
    fn binding_kind(&self, name: &str) -> Option<&ParamKind> {
        self.scope_bindings
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, kind)| kind)
    }

    /// Detail-placed sugar inside a view binds to the view's one entity
    /// parameter; with none or several there is nothing to bind to.
    pub(super) fn check_placement_in_view(&mut self, head: &str, node: &SyntaxNode) {
        if !self.in_view || !matches!(head, "section" | "related" | "jobs") {
            return;
        }
        let entities = self
            .scope_bindings
            .iter()
            .filter(|(_, kind)| matches!(kind, ParamKind::Entity(_)))
            .count();
        if entities != 1 {
            self.error(
                DiagMeta::PAGE_BLOCK_PLACEMENT,
                node.span(),
                format!("`{head}` inside a view needs exactly one entity parameter to bind to"),
            );
        }
    }

    /// The trailing `when <expr>` of an element → `visible_when`.
    ///
    /// An element gets one gate. When `config` already has a
    /// `visible_when` (an action's `visible when …` option, or a key in a
    /// `block`/`json` literal), the trailing gate is reported rather than
    /// silently replacing it.
    pub(super) fn gate(
        &mut self,
        node: &SyntaxNode,
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        if let Some(gate) = walk::child(node, K::ElementGate) {
            if config.contains_key("visible_when") {
                self.error(
                    DiagMeta::COMPILE_BLOCK_OPTION,
                    gate.span(),
                    "this element already sets `visible_when`; give it one gate, either the trailing `when` or the option",
                );
                return None;
            }
            let expr = walk::expr_child(gate)?;
            let value = self.browser_gate(expr)?;
            config.insert("visible_when".to_owned(), value);
        }
        Some(())
    }

    /// A browser gate over the element's scope.
    pub(super) fn browser_gate(&mut self, node: &SyntaxNode) -> Option<Value> {
        let expr = self.expr(node)?;
        if !self.check_browser_paths(&expr, node.span()) {
            return None;
        }
        match jsonlogic::lower(&expr, Position::BrowserGate) {
            Ok(value) => Some(value),
            Err(error) => {
                self.errors.push(error.into_diagnostic(node.span()));
                None
            }
        }
    }

    /// A browser value over the element's scope.
    pub(super) fn value_expr(&mut self, node: &SyntaxNode) -> Option<Value> {
        let expr = self.expr(node)?;
        if !self.check_browser_paths(&expr, node.span()) {
            return None;
        }
        match jsonlogic::lower(&expr, Position::BrowserValue) {
            Ok(value) => Some(value),
            Err(error) => {
                self.errors.push(error.into_diagnostic(node.span()));
                None
            }
        }
    }

    /// Every name a browser-evaluated expression reaches must be in
    /// scope, and none may traverse a `ref` (the row does not carry the
    /// referenced record).
    fn check_browser_paths(&mut self, expr: &Expr, span: Span) -> bool {
        let mut problems: Vec<(&'static DiagMeta, String)> = Vec::new();
        let in_view = self.in_view;
        let has_this = self.this_entity.is_some();
        walk_paths(expr, &mut |path, is_this| {
            if is_this {
                if in_view {
                    problems.push((
                        DiagMeta::VIEW_UNBOUND_NAME,
                        "`this` is not in scope inside a view; name a parameter (`lead.company`)"
                            .to_owned(),
                    ));
                } else if !has_this {
                    problems.push((
                        DiagMeta::VIEW_UNBOUND_NAME,
                        "`this` needs a detail page or a contribution".to_owned(),
                    ));
                }
                return;
            }
            let bound = path
                .first()
                .is_some_and(|head| self.binding_kind(head).is_some());
            match (path.len(), bound) {
                (1, _) if in_view => problems.push((
                    DiagMeta::VIEW_UNBOUND_NAME,
                    format!("`{}` is not in scope inside a view; name a parameter (`<param>.{}`)", path.join("."), path.join(".")),
                )),
                (0 | 1, _) | (2, true) => {}
                (2, false) if in_view => problems.push((
                    DiagMeta::VIEW_UNBOUND_NAME,
                    format!("`{}` is not a parameter or an `each` variable of this view", path.join(".")),
                )),
                _ => problems.push((
                    DiagMeta::VIEW_REF_TRAVERSAL_IN_BROWSER,
                    format!("`{}` traverses a `ref`; the row does not carry the referenced record — use `each` with a `where`, or a query with a join", path.join(".")),
                )),
            }
        });
        let ok = problems.is_empty();
        for (code, message) in problems {
            self.error(code, span, message);
        }
        ok
    }

    /// One element head's config (the page emitter dispatches here).
    pub(super) fn element_block(
        &mut self,
        head: &str,
        scope: &str,
        node: &SyntaxNode,
        path: &mut Vec<usize>,
        args: &[Arg<'_>],
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        match head {
            "card" => {
                self.apply_args(args, config, "card")?;
                let children = self.blocks(scope, node, path);
                config.insert("children".to_owned(), Value::Array(children));
            }
            "columns" => {
                let columns = self.slot_bodies(scope, node, "column", path, |_, _| None);
                config.insert("columns".to_owned(), Value::Array(columns));
            }
            "tabs" => {
                let tabs = self.slot_bodies(scope, node, "tab", path, |index, item| {
                    let (label, _) = walk::first_string(item)?;
                    Some(object(vec![
                        ("id", Value::String(format!("tab-{}", index + 1))),
                        ("label", Value::String(label)),
                    ]))
                });
                config.insert("tabs".to_owned(), Value::Array(tabs));
            }
            "text" | "badge" | "image" => {
                let subject = walk::expr_child(node)?;
                let value = self.value_expr(subject)?;
                let key = if head == "image" { "src" } else { "value" };
                config.insert(key.to_owned(), value);
                self.apply_args(args, config, head)?;
            }
            "link" => self.link_block(node, config)?,
            "each" => self.each_block(scope, node, path, args, config)?,
            "use" => self.use_block(node, config)?,
            _ => return None,
        }
        Some(())
    }

    /// The bodies of a container's slot items (`column { … }` under
    /// `columns`, `tab "…" { … }` under `tabs`): `wrap` builds the item's
    /// own object (`None` for a bare array of children), and the children
    /// take the paths `[…, item, child]`.
    fn slot_bodies(
        &mut self,
        scope: &str,
        node: &SyntaxNode,
        item_head: &str,
        path: &mut Vec<usize>,
        wrap: impl Fn(usize, &SyntaxNode) -> Option<Value>,
    ) -> Vec<Value> {
        let items: Vec<&SyntaxNode> = node
            .child_nodes()
            .filter(|n| {
                n.kind() == K::BlockDecl
                    && walk::first_word(n).is_some_and(|t| t.is_word(item_head))
            })
            .collect();
        let mut out = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            path.push(index);
            let children = self.blocks(scope, item, path);
            path.pop();
            match wrap(index, item) {
                Some(Value::Object(mut map)) => {
                    map.insert("children".to_owned(), Value::Array(children));
                    out.push(Value::Object(map));
                }
                _ => out.push(Value::Array(children)),
            }
        }
        out
    }

    /// `link <label> to <page> (<record>)`
    fn link_block(&mut self, node: &SyntaxNode, config: &mut Map<String, Value>) -> Option<()> {
        let subject = walk::expr_child(node)?;
        let label = self.value_expr(subject)?;
        config.insert("label".to_owned(), label);
        let page = walk::name_after(node, "to")?;
        self.check_page(&page);
        let is_spa = self.symbols.spa_pages.contains(&page.text);
        config.insert("page".to_owned(), Value::String(page.text));
        let args = walk::child(node, K::UseArgs)?;
        let mut refs = walk::children(args, K::UseArg);
        if let Some(arg) = refs.next() {
            if is_spa {
                self.error(
                    DiagMeta::PAGE_SPA_IN_DETAIL_NAV,
                    arg.span(),
                    "an `spa` page is not a detail template; link to it without a record",
                );
                return None;
            }
            let record = self.use_arg_ref(arg, None)?;
            config.insert("record".to_owned(), record);
        }
        if let Some(extra) = refs.next() {
            self.error(
                DiagMeta::VIEW_ARITY,
                extra.span(),
                "a link opens one record; pass one argument",
            );
            return None;
        }
        Some(())
    }

    /// `each <var> in <set> [layout …] [columns […]] { … }`
    fn each_block(
        &mut self,
        scope: &str,
        node: &SyntaxNode,
        path: &mut Vec<usize>,
        args: &[Arg<'_>],
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        let var = walk::nth_name(node, 0)?;
        config.insert("var".to_owned(), Value::String(var.text.clone()));
        let set = walk::child(node, K::SetExpr)?;
        let kind = self.set_source(set, config)?;
        self.apply_args(args, config, "each")?;
        self.scope_bindings.push((var.text, kind));
        let children = self.blocks(scope, node, path);
        self.scope_bindings.pop();
        config.insert("children".to_owned(), Value::Array(children));
        Some(())
    }

    /// The set an `each` iterates: an entity with an optional `where`,
    /// `sort` and `limit` (a `select *` statement with the names in scope
    /// as parameters, and `param_paths` for the scalars the client sends),
    /// or a declared query with its arguments.
    fn set_source(
        &mut self,
        set: &SyntaxNode,
        config: &mut Map<String, Value>,
    ) -> Option<ParamKind> {
        let name = walk::nth_name(set, 0)?;
        if walk::child(set, K::ArgList).is_some() || self.symbols.queries.contains_key(&name.text) {
            if !self.symbols.queries.contains_key(&name.text) {
                self.error(
                    DiagMeta::COMPILE_UNKNOWN_QUERY,
                    name.span,
                    format!("no query named `{}`", name.text),
                );
                return None;
            }
            self.query_reference(set, config)?;
            let mut paths = BTreeSet::new();
            if let Some(args) = config.get("args") {
                param_paths(args, &mut paths);
            }
            config.insert("param_paths".to_owned(), strings_of(&paths));
            return Some(ParamKind::Query(name.text));
        }
        if !self.symbols.entities.contains_key(&name.text) {
            let code = if self.binding_kind(&name.text).is_some() {
                DiagMeta::VIEW_EACH_OVER_RECORD_LOCAL
            } else {
                DiagMeta::COMPILE_UNKNOWN_ENTITY
            };
            self.error(
                code,
                name.span,
                format!(
                    "`{}` is not an entity or a query; `each` iterates a set the server resolves",
                    name.text
                ),
            );
            return None;
        }
        let filter = match walk::child(set, K::WhereClause).and_then(walk::expr_child) {
            Some(predicate) => Some(self.expr(predicate)?),
            None => None,
        };
        let order = walk::child(set, K::OrderClause)
            .and_then(|clause| walk::child(clause, K::OrderItem))
            .and_then(|item| {
                let field = walk::nth_name(item, 0)?.text;
                let dir = if walk::has_word(item, "desc") {
                    Dir::Desc
                } else {
                    Dir::Asc
                };
                Some((field, dir))
            })
            .into_iter()
            .collect();
        // A row count past `u32` is reported, as in a `select`'s `limit`,
        // rather than dropped (which would leave the set unlimited).
        let limit = match walk::child(set, K::LimitClause).and_then(walk::first_int) {
            Some(token) => {
                let Ok(limit) = token.text.parse::<u32>() else {
                    self.error(
                        DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                        token.span,
                        format!("`{}` is not a valid row count", token.text),
                    );
                    return None;
                };
                Some(limit)
            }
            None => None,
        };
        let select = Select {
            projections: vec![Proj::Star],
            from: name.text.clone(),
            filter,
            group_by: Vec::new(),
            having: None,
            order,
            limit,
            offset: None,
        };
        let scope = self.binding_scope();
        let source = match dal::lower_select(&select, &scope) {
            Ok(value) => value,
            Err(error) => {
                self.errors.push(error.into_diagnostic(set.span()));
                return None;
            }
        };
        let mut paths = BTreeSet::new();
        param_paths(&source, &mut paths);
        config.insert("source".to_owned(), source);
        config.insert("param_paths".to_owned(), strings_of(&paths));
        Some(ParamKind::Entity(name.text))
    }

    /// `use <view> (<args>)` → `{"view", "args": {param: ref}}`
    fn use_block(&mut self, node: &SyntaxNode, config: &mut Map<String, Value>) -> Option<()> {
        let target = walk::nth_name(node, 0)?;
        if let Some(component) = self.symbols.components.get(&target.text).cloned() {
            return self.component_use(node, config, &target, &component);
        }
        // An unknown view was reported by the binder.
        let info = self.symbols.views.get(&target.text).cloned()?;
        config.insert("view".to_owned(), Value::String(target.text.clone()));
        let list = walk::child(node, K::UseArgs)?;
        let args: Vec<&SyntaxNode> = walk::children(list, K::UseArg).collect();
        if args.len() != info.params.len() {
            self.error(
                DiagMeta::VIEW_ARITY,
                list.span(),
                format!(
                    "`{}` takes {} argument{}, {} given",
                    target.text,
                    info.params.len(),
                    if info.params.len() == 1 { "" } else { "s" },
                    args.len()
                ),
            );
            return None;
        }
        let mut out = Map::new();
        for (index, arg) in args.iter().enumerate() {
            let names = walk::names(arg);
            let is_named = names.len() == 2 || (names.len() == 1 && walk::has_word(arg, "this"));
            let param = if is_named {
                let pname = names.first()?;
                let Some(param) = info.params.iter().find(|(n, _)| *n == pname.text) else {
                    self.error(
                        DiagMeta::VIEW_ARITY,
                        pname.span,
                        format!("`{}` has no parameter `{}`", target.text, pname.text),
                    );
                    return None;
                };
                param.clone()
            } else {
                info.params.get(index)?.clone()
            };
            let value = self.use_arg_ref(arg, Some(&param.1))?;
            out.insert(param.0, value);
        }
        config.insert("args".to_owned(), Value::Object(out));
        Some(())
    }

    /// `use <component> (<args>)` → the `custom:<slug>.<name>` block the
    /// app's extension manifest declares, its config the props by name
    /// (one config key per prop): a record argument is a `{"Param": …}`
    /// reference the host resolves; a literal is itself.
    fn component_use(
        &mut self,
        node: &SyntaxNode,
        config: &mut Map<String, Value>,
        target: &Named,
        component: &ComponentInfo,
    ) -> Option<()> {
        let slug = self.app_short_slug();
        self.block_type_override = Some(format!("custom:{slug}.{}", target.text));
        let list = walk::child(node, K::UseArgs)?;
        let args: Vec<&SyntaxNode> = walk::children(list, K::UseArg).collect();
        let mut seen: Vec<String> = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let arg_names = walk::names(arg);
            let is_named =
                arg_names.len() == 2 || (arg_names.len() == 1 && !Self::is_bare_value(arg));
            let prop = if is_named {
                let pname = arg_names.first()?;
                let Some(prop) = component.props.iter().find(|p| p.name == pname.text) else {
                    self.error(
                        DiagMeta::VIEW_ARITY,
                        pname.span,
                        format!("`{}` has no prop `{}`", target.text, pname.text),
                    );
                    return None;
                };
                prop.clone()
            } else {
                let Some(prop) = component.props.get(index) else {
                    self.error(
                        DiagMeta::VIEW_ARITY,
                        arg.span(),
                        format!(
                            "`{}` takes {} prop{}, {} given",
                            target.text,
                            component.props.len(),
                            if component.props.len() == 1 { "" } else { "s" },
                            args.len()
                        ),
                    );
                    return None;
                };
                prop.clone()
            };
            if seen.contains(&prop.name) {
                self.error(
                    DiagMeta::VIEW_ARITY,
                    arg.span(),
                    format!("`{}` is given twice", prop.name),
                );
                return None;
            }
            let value = self.component_arg(arg, is_named, &prop)?;
            seen.push(prop.name.clone());
            config.insert(prop.name, value);
        }
        for prop in &component.props {
            if prop.required && !seen.contains(&prop.name) {
                self.error(
                    DiagMeta::VIEW_ARITY,
                    list.span(),
                    format!("`{}` needs `{}`", target.text, prop.name),
                );
                return None;
            }
        }
        Some(())
    }

    /// Whether a one-name argument is a bare value (`x`) rather than the
    /// `name:` of a `name: <literal>` pair.
    fn is_bare_value(arg: &SyntaxNode) -> bool {
        !walk::tokens(arg).any(|t| t.is_punct(":"))
    }

    /// One component argument against its prop: a record reference for an
    /// entity-typed prop, a literal of the prop's type otherwise.
    fn component_arg(&mut self, arg: &SyntaxNode, named: bool, prop: &PropInfo) -> Option<Value> {
        let value_token = walk::tokens(arg)
            .filter(|t| !t.is_punct(":") && !t.is_punct(","))
            .nth(usize::from(named))
            .or_else(|| walk::tokens(arg).last());
        let arg_names = walk::names(arg);
        let value_name = if named {
            arg_names.get(1)
        } else {
            arg_names.first()
        };
        let span = arg.span();
        match prop.prop_type.as_str() {
            "entity" | "relationship" => {
                let expected = ParamKind::Entity(prop.entity.clone().unwrap_or_default());
                if let Some(entity) = &prop.entity {
                    if !self.symbols.entities.contains_key(entity) {
                        self.error(
                            DiagMeta::COMPILE_UNKNOWN_ENTITY,
                            span,
                            format!("no entity named `{entity}`"),
                        );
                        return None;
                    }
                }
                self.use_arg_ref(arg, Some(&expected))
            }
            "enum" => {
                let word = value_name.map(|n| n.text.clone()).or_else(|| {
                    value_token
                        .filter(|t| t.kind == TokenKind::Str)
                        .map(walk::string_value)
                })?;
                if !prop.options.contains(&word) {
                    self.error(
                        DiagMeta::VIEW_ARG_TYPE,
                        span,
                        format!("`{}` takes one of {}", prop.name, prop.options.join(", ")),
                    );
                    return None;
                }
                Some(Value::String(word))
            }
            "boolean" => match value_token.map(crate::lexer::Token::name) {
                Some("true") => Some(Value::Bool(true)),
                Some("false") => Some(Value::Bool(false)),
                _ => {
                    self.error(
                        DiagMeta::VIEW_ARG_TYPE,
                        span,
                        format!("`{}` takes `true` or `false`", prop.name),
                    );
                    None
                }
            },
            "number" | "money" => {
                let number = value_token
                    .filter(|t| matches!(t.kind, TokenKind::Int | TokenKind::Float))
                    .and_then(|t| serde_json::from_str::<Value>(&t.text).ok());
                if number.is_none() {
                    self.error(
                        DiagMeta::VIEW_ARG_TYPE,
                        span,
                        format!("`{}` takes a number", prop.name),
                    );
                }
                number
            }
            _ => {
                if let Some(token) = value_token.filter(|t| t.kind == TokenKind::Str) {
                    return Some(Value::String(walk::string_value(token)));
                }
                if walk::has_word(arg, "this") || value_name.is_some() {
                    // A record where a scalar is wanted: the field is the
                    // author's to name; refuse rather than guess.
                    self.error(
                        DiagMeta::VIEW_ARG_TYPE,
                        span,
                        format!("`{}` takes a {} literal", prop.name, prop.prop_type),
                    );
                    return None;
                }
                value_token.and_then(|t| serde_json::from_str::<Value>(&t.text).ok())
            }
        }
    }

    /// `pos` for `fastyoke.pos`, the slug verbatim otherwise: the app part
    /// of a component's `custom:<slug>.<name>` block type.
    fn app_short_slug(&self) -> String {
        let slug = self
            .meta
            .as_ref()
            .map(|m| m.slug.as_str())
            .unwrap_or_default();
        slug.strip_prefix("fastyoke.").unwrap_or(slug).to_owned()
    }

    /// The reference a `use`/`link` argument names: `this` on a detail page
    /// or a contribution, else a binding in scope, of `expected`'s kind.
    fn use_arg_ref(&mut self, arg: &SyntaxNode, expected: Option<&ParamKind>) -> Option<Value> {
        let names = walk::names(arg);
        let value: Named = match (names.as_slice(), walk::has_word(arg, "this")) {
            ([_, value], _) | ([value], false) => value.clone(),
            (_, true) => {
                return self.this_ref(arg.span(), expected);
            }
            _ => return None,
        };
        let Some(kind) = self.binding_kind(&value.text).cloned() else {
            self.error(
                DiagMeta::VIEW_UNBOUND_NAME,
                value.span,
                format!(
                    "`{}` is not a parameter or an `each` variable in scope",
                    value.text
                ),
            );
            return None;
        };
        if let Some(expected) = expected {
            if *expected != kind {
                self.error(
                    DiagMeta::VIEW_ARG_TYPE,
                    value.span,
                    format!(
                        "`{}` is a {} of `{}`; a {} of `{}` is needed",
                        value.text,
                        kind.kind_name(),
                        kind.of(),
                        expected.kind_name(),
                        expected.of()
                    ),
                );
                return None;
            }
        }
        Some(param_ref(&value.text))
    }

    /// `this` as a `use` argument: a `{"Param": "this"}` reference.
    ///
    /// `this` is out of scope inside a view, and needs a detail page or a
    /// contribution to name an entity. When `expected` is given, the entity
    /// must be that parameter's.
    fn this_ref(&mut self, span: Span, expected: Option<&ParamKind>) -> Option<Value> {
        if self.in_view {
            self.error(
                DiagMeta::VIEW_UNBOUND_NAME,
                span,
                "`this` is not in scope inside a view; pass a parameter",
            );
            return None;
        }
        let Some(entity) = self.this_entity.clone() else {
            self.error(
                DiagMeta::VIEW_ARG_TYPE,
                span,
                "`this` needs a detail page or a contribution",
            );
            return None;
        };
        if let Some(expected) = expected {
            if *expected != ParamKind::Entity(entity.clone()) {
                self.error(
                    DiagMeta::VIEW_ARG_TYPE,
                    span,
                    format!(
                        "`this` is a `{entity}`; a {} of `{}` is needed",
                        expected.kind_name(),
                        expected.of()
                    ),
                );
                return None;
            }
        }
        Some(param_ref("this"))
    }
}

/// `{"Param": name}`: a reference the host resolves against the bindings
/// in scope when it renders the element.
fn param_ref(name: &str) -> Value {
    object(vec![("Param", Value::String(name.to_owned()))])
}

/// A set of paths as a JSON array of strings, in sorted order.
fn strings_of(paths: &BTreeSet<String>) -> Value {
    Value::Array(paths.iter().map(|p| Value::String(p.clone())).collect())
}

/// Every `{"Param": "<p>.<f>"}` under `value`.
fn param_paths(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let (1, Some(Value::String(name))) = (map.len(), map.get("Param")) {
                if name.contains('.') && !name.starts_with("this.") {
                    out.insert(name.clone());
                }
            }
            for inner in map.values() {
                param_paths(inner, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                param_paths(item, out);
            }
        }
        _ => {}
    }
}

/// Visit every field path (`is_this` false) and `this` path (`is_this`
/// true) of a record-local expression; set-level parts are the DAL's.
fn walk_paths(expr: &Expr, visit: &mut dyn FnMut(&[String], bool)) {
    match expr {
        Expr::Field(path) => visit(path, false),
        Expr::This(path) => visit(path, true),
        Expr::Paren(inner) | Expr::Not(inner) | Expr::Neg(inner) => walk_paths(inner, visit),
        Expr::Binary(_, lhs, rhs) => {
            walk_paths(lhs, visit);
            walk_paths(rhs, visit);
        }
        Expr::IsNull { expr, .. } | Expr::Labeled { expr, .. } => walk_paths(expr, visit),
        Expr::In { expr, list } => {
            walk_paths(expr, visit);
            for item in list {
                walk_paths(item, visit);
            }
        }
        Expr::Call(_, args) | Expr::List(args) => {
            for item in args {
                walk_paths(item, visit);
            }
        }
        Expr::Object(members) => {
            for (_, item) in members {
                walk_paths(item, visit);
            }
        }
        Expr::Lit(_)
        | Expr::Me
        | Expr::InSubquery { .. }
        | Expr::Exists(_)
        | Expr::Subquery(_)
        | Expr::Agg { .. }
        | Expr::AllAre { .. } => {}
    }
}
