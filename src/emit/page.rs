// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `page … { … }`, blocks, `nav`, `home`, `contribute`, `bridge`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{object, strings, Emitter};
use crate::bind::implicit_block_id;
use crate::compiled::{Bridge, Contribution, Page};
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::expr::{dal, BinOp, Expr};
use crate::lexer::TokenKind;
use crate::tables;
use crate::walk::{self, Named};
use crate::Span;

/// One `<option> <value>` after a block's subject.
pub(super) struct Arg<'a> {
    /// The option word (`columns`, `sort`, `label`, …).
    pub(super) word: String,
    /// Where the option word is, for diagnostics.
    pub(super) span: Span,
    /// The whole option node, from which its value is read.
    pub(super) node: &'a SyntaxNode,
}

impl Emitter<'_> {
    /// `page <slug> ["<title>"] <kind> { <block>* }` → a [`Page`].
    ///
    /// The kinds are `list <Entity>` (`list_page`), `detail <Entity>`
    /// (`detail_template`, the entity checked, and `this` bound to it in the
    /// body), `custom <ext> "<path>"`, `spa from "<dir>" [using sdk …]` and
    /// `dashboard`. An `spa` or `dashboard` page with a block body is
    /// reported. With no kind clause the page's kind is empty.
    pub(super) fn page_decl(&mut self, node: &SyntaxNode) {
        let Some(slug) = walk::nth_name(node, 0) else {
            return;
        };
        let title = walk::first_string(node).map(|(s, _)| s);
        let mut page = Page {
            slug: slug.text.clone(),
            kind: String::new(),
            entity_name: None,
            blocks: Vec::new(),
            ext_id: None,
            ext_page_path: None,
            spa_dir: None,
            grant: Vec::new(),
            spa_files: BTreeMap::new(),
            title,
            message_key: None,
            comment: walk::doc_comment(node),
        };
        if let Some(kind) = walk::child(node, K::PageKind) {
            if walk::has_word(kind, "list") {
                page.kind = String::from("list_page");
                page.entity_name = walk::nth_name(kind, 0).map(|n| n.text);
            } else if walk::has_word(kind, "detail") {
                page.kind = String::from("detail_template");
                if let Some(entity) = walk::nth_name(kind, 0) {
                    if !self.symbols.entities.contains_key(&entity.text) {
                        self.error(
                            DiagMeta::COMPILE_UNKNOWN_ENTITY,
                            entity.span,
                            format!("no entity named `{}`", entity.text),
                        );
                    }
                    page.entity_name = Some(entity.text);
                }
            } else if walk::has_word(kind, "custom") {
                page.kind = String::from("custom");
                // `_` and `""` are what the decompiler writes for wiring the
                // document did not have; they read back as absent, so a
                // page's missing extension survives the round trip and the
                // Studio can still flag it.
                page.ext_id = walk::path_text(kind).map(|(s, _)| s).filter(|s| s != "_");
                page.ext_page_path = walk::first_string(kind)
                    .map(|(s, _)| s)
                    .filter(|s| !s.is_empty());
            } else if walk::has_word(kind, "spa") {
                page.kind = String::from("spa");
                page.spa_dir = self.spa_dir(kind);
                page.grant = self.page_grant(kind);
            } else if walk::has_word(kind, "dashboard") {
                page.kind = String::from("dashboard");
            }
        }
        if page.kind == "spa" {
            let first = node
                .child_nodes()
                .find(|n| matches!(n.kind(), K::BlockDecl | K::GenericBlock | K::JsonBlock));
            if let Some(first) = first {
                self.error(
                    DiagMeta::PAGE_SPA_BODY,
                    first.span(),
                    "an `spa` page has no body: its screens are the directory's React",
                );
            }
        }
        if page.kind == "dashboard" {
            let first = node
                .child_nodes()
                .find(|n| matches!(n.kind(), K::BlockDecl | K::GenericBlock | K::JsonBlock));
            if let Some(first) = first {
                self.error(
                    DiagMeta::PAGE_DASHBOARD_BODY,
                    first.span(),
                    "a `dashboard` page has no block body yet: widgets are authored in the page designer",
                );
            }
        }
        let mut path = Vec::new();
        self.this_entity = if page.kind == "detail_template" {
            page.entity_name.clone()
        } else {
            None
        };
        page.blocks = self.blocks(&slug.text, node, &mut path);
        self.this_entity = None;
        self.pages.push(page);
    }

    /// The directory of `spa from "<dir>"`: relative, inside the source's
    /// folder, with a trailing `/`; one page per directory.
    fn spa_dir(&mut self, kind: &SyntaxNode) -> Option<String> {
        let (raw, span) = walk::first_string(kind)?;
        let trimmed = raw.trim().trim_start_matches("./");
        let escapes = trimmed.is_empty()
            || trimmed.starts_with('/')
            || trimmed.contains('\\')
            || trimmed.split('/').any(|seg| seg == "..");
        if escapes {
            self.error(
                DiagMeta::PAGE_SPA_DIR_SHAPE,
                span,
                "an SPA directory is relative to the source and stays inside it (`console/`)",
            );
            return None;
        }
        let dir = format!("{}/", trimmed.trim_end_matches('/'));
        if self
            .pages
            .iter()
            .any(|p| p.spa_dir.as_deref() == Some(dir.as_str()))
        {
            self.error(
                DiagMeta::PAGE_SPA_DIR_SHAPE,
                span,
                format!("`{dir}` is already another page's SPA directory"),
            );
            return None;
        }
        Some(dir)
    }

    /// An SPA page's grant: `using sdk …` words, `sdk:`-prefixed; `using db`
    /// is a script's and is refused.
    fn page_grant(&mut self, kind: &SyntaxNode) -> Vec<String> {
        let Some(list) = walk::child(kind, K::GrantList) else {
            return Vec::new();
        };
        if !walk::has_word(list, "sdk") {
            self.error(
                DiagMeta::SCRIPT_GRANT_KIND,
                list.span(),
                "an `spa` page's grant is `using sdk …`; `using db` is for guards, actions, computes and processes",
            );
            return Vec::new();
        }
        walk::tokens(list)
            .filter(|t| matches!(t.name(), "read" | "write" | "fsm" | "files" | "forms"))
            .map(|t| format!("sdk:{}", t.name()))
            .collect()
    }

    /// `nav [<page>, …]`: each slug is checked against the declared pages
    /// and appended to the navigation.
    pub(super) fn nav_decl(&mut self, node: &SyntaxNode) {
        for slug in walk::list_names(node) {
            self.check_page(&slug);
            self.navigation.push(slug.text);
        }
    }

    /// `home <page>`: the landing page, checked against the declared pages.
    pub(super) fn home_decl(&mut self, node: &SyntaxNode) {
        if let Some(slug) = walk::nth_name(node, 0) {
            self.check_page(&slug);
            self.home = Some(slug.text);
        }
    }

    /// Report `slug` when no `page` declaration has it.
    pub(super) fn check_page(&mut self, slug: &Named) {
        if !self.symbols.pages.contains(&slug.text) {
            self.error(
                DiagMeta::COMPILE_UNKNOWN_PAGE,
                slug.span,
                format!("no page named `{}`", slug.text),
            );
        }
    }

    /// `contribute to <Entity> [when installed <app>] { <block>* }` → a
    /// [`Contribution`]. Inside it `this` is the target entity, and implicit
    /// block ids derive from the scope `contribute:<Entity>`.
    pub(super) fn contribute_decl(&mut self, node: &SyntaxNode) {
        let Some(target) = walk::nth_name(node, 0) else {
            return;
        };
        let when_installed = walk::path_text(node).map(|(s, _)| s);
        let scope = format!("contribute:{}", target.text);
        let mut path = Vec::new();
        self.this_entity = Some(target.text.clone());
        let blocks = self.blocks(&scope, node, &mut path);
        self.this_entity = None;
        self.contributions.push(Contribution {
            target_entity: target.text,
            when_installed,
            blocks,
            comment: walk::doc_comment(node),
        });
    }

    /// `bridge <Entity> with|from <app>.<Entity> via <field> view <view>`
    pub(super) fn bridge_decl(&mut self, node: &SyntaxNode) {
        let names = walk::names(node);
        let (Some(entity), Some(link_field), Some(view)) =
            (names.first(), names.get(1), names.get(2))
        else {
            return;
        };
        let Some(paired) = walk::child(node, K::Path) else {
            return;
        };
        let mut segments: Vec<String> = walk::path_segments(paired)
            .into_iter()
            .map(|n| n.text)
            .collect();
        let paired_entity = segments.pop().unwrap_or_default();
        let paired_app = (!segments.is_empty()).then(|| segments.join("."));
        let direction = if walk::has_word(node, "from") {
            "incoming"
        } else {
            "outgoing"
        };
        self.bridges.push(Bridge {
            direction: direction.to_owned(),
            paired_entity,
            link_field: link_field.text.clone(),
            view: view.text.clone(),
            // `_` is the decompiler's placeholder for a bridge without a
            // subject entity; it reads back as absent.
            entity: Some(entity.text.clone()).filter(|e| e != "_"),
            paired_app,
        });
    }

    // ── blocks ───────────────────────────────────────────────────────

    /// The blocks that are direct children of `container`, with implicit
    /// ids derived from `scope` and their index path.
    pub(super) fn blocks(
        &mut self,
        scope: &str,
        container: &SyntaxNode,
        path: &mut Vec<usize>,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        let items: Vec<&SyntaxNode> = container
            .child_nodes()
            .filter(|n| matches!(n.kind(), K::BlockDecl | K::GenericBlock | K::JsonBlock))
            .collect();
        for (index, item) in items.into_iter().enumerate() {
            path.push(index);
            let block = match item.kind() {
                K::BlockDecl => self.sugar_block(scope, item, path),
                K::GenericBlock => self.generic_block(scope, item, path),
                _ => self.json_block(item),
            };
            path.pop();
            if let Some(block) = block {
                out.push(block);
            }
        }
        out
    }

    /// The block object `{ id, type, config }`. The id is the source's `#id`
    /// pin when it has one, else the implicit id derived from `scope`,
    /// `path` and `block_type`.
    pub(super) fn block_value(
        scope: &str,
        path: &[usize],
        node: &SyntaxNode,
        block_type: &str,
        config: Map<String, Value>,
    ) -> Value {
        let id = walk::child(node, K::IdPin)
            .and_then(|pin| walk::tokens(pin).next())
            .and_then(|t| t.text.strip_prefix('#').map(str::to_owned))
            .unwrap_or_else(|| implicit_block_id(scope, path, block_type));
        object(vec![
            ("id", Value::String(id)),
            ("type", Value::String(block_type.to_owned())),
            ("config", Value::Object(config)),
        ])
    }

    /// `json { … } [when <expr>]`: the literal is the whole block object.
    /// A trailing gate lands in its `config.visible_when`, as it does for a
    /// `block` (a missing `config` is created); a `config` that is not an
    /// object cannot take one and is reported.
    fn json_block(&mut self, node: &SyntaxNode) -> Option<Value> {
        let mut value = self.json(walk::child(node, K::ObjectLit)?)?;
        let Some(gate) = walk::child(node, K::ElementGate) else {
            return Some(value);
        };
        let Value::Object(block) = &mut value else {
            return Some(value);
        };
        let config = block
            .entry("config")
            .or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(config) = config else {
            self.error(
                DiagMeta::COMPILE_BLOCK_OPTION,
                gate.span(),
                "a `when` gate goes in the block's `config`, which is not an object here",
            );
            return None;
        };
        self.gate(node, config)?;
        Some(value)
    }

    /// `block <type> [#id] { … }`
    fn generic_block(&mut self, scope: &str, node: &SyntaxNode, path: &[usize]) -> Option<Value> {
        let type_node = walk::child(node, K::Name)?;
        let block_type: String = walk::tokens(type_node)
            .map(|t| t.name().to_owned())
            .collect();
        let mut config = self.json_object(node)?;
        self.gate(node, &mut config)?;
        let mut value = Self::block_value(scope, path, node, &block_type, config);
        // Children inside the literal take the implicit ids of their
        // positions when the source pins none, exactly as the edit ops
        // fill them, so the two never disagree about a nested block's id.
        let mut path = path.to_vec();
        crate::layout::fill_ids(scope, &mut value, &mut path);
        Some(value)
    }

    /// One sugar block, per the head word's row in the sugar table.
    ///
    /// A block type a `use` sets belongs to that block alone: it is
    /// cleared however the block ends, so a block dropped part-way never
    /// hands its `custom:` type to the next one.
    fn sugar_block(
        &mut self,
        scope: &str,
        node: &SyntaxNode,
        path: &mut Vec<usize>,
    ) -> Option<Value> {
        let value = self.sugar_block_value(scope, node, path);
        self.block_type_override = None;
        value
    }

    /// The body of [`Emitter::sugar_block`], which may exit early.
    fn sugar_block_value(
        &mut self,
        scope: &str,
        node: &SyntaxNode,
        path: &mut Vec<usize>,
    ) -> Option<Value> {
        let head = walk::first_word(node)?.name().to_owned();
        let row = tables::block_sugar(&head)?;
        let mut config = Map::new();
        let args = block_args(node);
        self.check_placement_in_view(&head, node);
        match head.as_str() {
            "list" => self.list_block(node, &args, &mut config)?,
            "board" => {
                let entity = walk::nth_name(node, 0)?.text;
                config.insert("schema_id".to_owned(), Value::String(String::new()));
                config.insert("schema_name".to_owned(), Value::String(entity));
                self.apply_args(&args, &mut config, "board")?;
            }
            "section" => {
                let (label, _) = walk::first_string(node)?;
                config.insert("label".to_owned(), Value::String(label));
                let children = self.blocks(scope, node, path);
                config.insert("children".to_owned(), Value::Array(children));
            }
            "field" => {
                let key = walk::nth_name(node, 0)?.text;
                config.insert("field_key".to_owned(), Value::String(key));
                self.apply_args(&args, &mut config, "field")?;
            }
            "related" => self.related_block(node, &args, &mut config)?,
            "jobs" => {
                config.insert("schema_id".to_owned(), Value::String(String::new()));
                self.apply_args(&args, &mut config, "jobs")?;
            }
            "action" => self.action_block(node, &args, &mut config)?,
            "stat" | "chart" => {
                let (label, _) = walk::first_string(node)?;
                config.insert("label".to_owned(), Value::String(label));
                if walk::has_word(node, "from") {
                    self.query_reference(node, &mut config)?;
                } else if let Some(expr) = walk::expr_child(node) {
                    let value = self.aggregate(expr)?;
                    config.insert("value".to_owned(), value);
                }
                self.apply_args(&args, &mut config, &head)?;
            }
            "card" | "columns" | "tabs" | "text" | "badge" | "image" | "link" | "each" | "use" => {
                self.element_block(&head, scope, node, path, &args, &mut config)?;
            }
            _ => return None,
        }
        self.gate(node, &mut config)?;
        let block_type = self.block_type_override.take();
        Some(Self::block_value(
            scope,
            path,
            node,
            block_type.as_deref().unwrap_or(row.block_type),
            config,
        ))
    }

    /// `list <Entity> …` or `list from <query>(args) …`
    fn list_block(
        &mut self,
        node: &SyntaxNode,
        args: &[Arg<'_>],
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        if walk::has_word(node, "from") {
            self.query_reference(node, config)?;
        } else {
            let entity = walk::nth_name(node, 0)?.text;
            config.insert("entity_name".to_owned(), Value::String(entity));
        }
        self.apply_args(args, config, "list")
    }

    /// `related <Entity> [where <field> = this[.<field>]] …`
    fn related_block(
        &mut self,
        node: &SyntaxNode,
        args: &[Arg<'_>],
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        let entity = walk::nth_name(node, 0)?.text;
        config.insert("related_entity_name".to_owned(), Value::String(entity));
        if let Some(predicate) = walk::child(node, K::WhereClause).and_then(walk::expr_child) {
            let expr = self.expr(predicate)?;
            if let Some((filter_field, source_field)) = related_filter(&expr) {
                config.insert("filter_field".to_owned(), Value::String(filter_field));
                config.insert("source_field".to_owned(), Value::String(source_field));
            } else {
                self.error(
                    DiagMeta::COMPILE_RELATED_WHERE_SHAPE,
                    predicate.span(),
                    "a related list's `where` is `<field> = this` or `<field> = this.<field>`",
                );
                return None;
            }
        }
        self.apply_args(args, config, "related")
    }

    /// `action "<label>" event <ev> | script <name> [inputs (…)] …`
    fn action_block(
        &mut self,
        node: &SyntaxNode,
        args: &[Arg<'_>],
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        let (label, _) = walk::first_string(node)?;
        config.insert("label".to_owned(), Value::String(label));
        let target = walk::child(node, K::ActionTarget)?;
        let name = walk::nth_name(target, 0)?;
        if walk::has_word(target, "event") {
            // `on <schema>` names the board; without it the block binds by
            // an empty `schema_id`, as the canvas writes it.
            if !args.iter().any(|a| a.word == "on") {
                config.insert("schema_id".to_owned(), Value::String(String::new()));
            }
            config.insert("event_type".to_owned(), Value::String(name.text));
        } else {
            self.check_script(&name);
            config.insert("action".to_owned(), Value::String(name.text));
            if let Some(inputs) = walk::child(target, K::InputList) {
                config.insert("inputs".to_owned(), inputs_value(inputs));
            }
        }
        self.apply_args(args, config, "action")
    }

    /// `from <query>(<name>: <expr>, …)` → `query` and `args`, the
    /// argument expressions lowered with the names in scope as parameters.
    pub(super) fn query_reference(
        &mut self,
        node: &SyntaxNode,
        config: &mut Map<String, Value>,
    ) -> Option<()> {
        let query = walk::nth_name(node, 0)?;
        let Some(info) = self.symbols.queries.get(&query.text).cloned() else {
            self.error(
                DiagMeta::COMPILE_UNKNOWN_QUERY,
                query.span,
                format!("no query named `{}`", query.text),
            );
            return None;
        };
        config.insert("query".to_owned(), Value::String(query.text.clone()));
        let mut args = Map::new();
        if let Some(list) = walk::child(node, K::ArgList) {
            for arg in walk::children(list, K::Arg) {
                let name = walk::nth_name(arg, 0)?;
                if !info.params.contains(&name.text) {
                    self.error(
                        DiagMeta::COMPILE_PARAM_UNKNOWN,
                        name.span,
                        format!("`{}` has no parameter `{}`", query.text, name.text),
                    );
                }
                let value = walk::expr_child(arg)?;
                let scope = self.binding_scope();
                let value = self.dal(value, &scope)?;
                args.insert(name.text, value);
            }
        }
        for param in &info.params {
            if !args.contains_key(param) {
                self.error(
                    DiagMeta::COMPILE_PARAM_UNBOUND,
                    query.span,
                    format!("`{}` needs `{param}`", query.text),
                );
            }
        }
        config.insert("args".to_owned(), Value::Object(args));
        Some(())
    }

    /// `stat "…" = <aggregate>` → the counting select.
    fn aggregate(&mut self, node: &SyntaxNode) -> Option<Value> {
        let expr = self.expr(node)?;
        match dal::lower_aggregate(&expr, &dal::Scope::new()) {
            Ok(value) => Some(value),
            Err(error) => {
                self.errors.push(error.into_diagnostic(node.span()));
                None
            }
        }
    }

    /// Apply the block's `<option> <value>` pairs, each to the config keys
    /// its row in [`tables::BLOCK_OPTIONS`] names for `head`; an option the
    /// head has no row for is reported.
    pub(super) fn apply_args(
        &mut self,
        args: &[Arg<'_>],
        config: &mut Map<String, Value>,
        head: &str,
    ) -> Option<()> {
        for arg in args {
            let Some(row) = tables::block_option(&arg.word, head) else {
                self.error(
                    DiagMeta::COMPILE_BLOCK_OPTION,
                    arg.span,
                    format!("`{}` is not an option of this block", arg.word),
                );
                return None;
            };
            let key = row.config_keys.first().copied()?;
            let value = match arg.word.as_str() {
                "columns" | "summary" => names_value(arg.node),
                "size" => {
                    let token = walk::first_int(arg.node)?;
                    let Ok(size) = token.text.parse::<u64>() else {
                        self.error(
                            DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                            token.span,
                            "`size` is a 64-bit count",
                        );
                        return None;
                    };
                    Value::from(size)
                }
                "search" | "updated" => Value::Bool(path_word(arg.node) == "on"),
                "sort" => {
                    let field = walk::nth_name(arg.node, 0)?.text;
                    let dir = if walk::has_word(arg.node, "desc") {
                        "desc"
                    } else {
                        "asc"
                    };
                    let dir_key = row.config_keys.get(1).copied()?;
                    config.insert(key.to_owned(), Value::String(field));
                    config.insert(dir_key.to_owned(), Value::String(dir.to_owned()));
                    continue;
                }
                "label" | "confirm" | "empty" | "help" => {
                    let (text, _) = walk::first_string(arg.node)?;
                    Value::String(text)
                }
                "hide" => Value::Bool(path_word(arg.node) == "terminal"),
                "visible" | "enabled" => {
                    let expr = walk::expr_child(arg.node)?;
                    self.browser_gate(expr)?
                }
                "title" | "alt" => {
                    let expr = walk::expr_child(arg.node)?;
                    self.value_expr(expr)?
                }
                "colour" => Value::String(walk::nth_name(arg.node, 0)?.text),
                "format" => {
                    // `format money USD`: the format word (a `Name`), then
                    // the currency as a bare token after it.
                    let format = walk::nth_name(arg.node, 0)?.text;
                    let currency = walk::tokens(arg.node).filter(|t| t.is_wordlike()).nth(1);
                    if let Some(currency) = currency {
                        let currency_key = row.config_keys.get(1).copied()?;
                        config.insert(
                            currency_key.to_owned(),
                            Value::String(currency.name().to_owned()),
                        );
                    }
                    Value::String(format)
                }
                // layout, display, on, sum, state, kind, permission: one word.
                _ => Value::String(path_word(arg.node)),
            };
            config.insert(key.to_owned(), value);
        }
        Some(())
    }
}

/// The `<option> <value>` pairs of a block, in source order.
fn block_args(node: &SyntaxNode) -> Vec<Arg<'_>> {
    walk::children(node, K::BlockArg)
        .filter_map(|arg| {
            let head = walk::first_word(arg)?;
            Some(Arg {
                word: head.name().to_owned(),
                span: head.span,
                node: arg,
            })
        })
        .collect()
}

/// An option's bracketed name list as a JSON array of strings.
fn names_value(node: &SyntaxNode) -> Value {
    let names: Vec<String> = walk::list_names(node).into_iter().map(|n| n.text).collect();
    strings(&names)
}

/// The dotted text of the option's `Path` value.
fn path_word(node: &SyntaxNode) -> String {
    walk::path_text(node).map(|(s, _)| s).unwrap_or_default()
}

/// `<field> = this` → (`field`, `id`); `<field> = this.<g>` → (`field`, `g`).
fn related_filter(expr: &Expr) -> Option<(String, String)> {
    let Expr::Binary(BinOp::Eq, lhs, rhs) = expr else {
        return None;
    };
    let ((Expr::Field(field), Expr::This(this)) | (Expr::This(this), Expr::Field(field))) =
        (lhs.unparen(), rhs.unparen())
    else {
        return None;
    };
    let [field] = field.as_slice() else {
        return None;
    };
    let source = if this.is_empty() {
        "id".to_owned()
    } else {
        this.join(".")
    };
    Some((field.clone(), source))
}

/// `(<name>: <type> [required] [label "…"], …)` → `inputs[]`.
fn inputs_value(list: &SyntaxNode) -> Value {
    let inputs = walk::children(list, K::InputDecl)
        .filter_map(|input| {
            let name = walk::nth_name(input, 0)?.text;
            let input_type = walk::child(input, K::TypeRef)
                .and_then(walk::first_word)
                .map(|t| t.name().to_owned())
                .unwrap_or_default();
            let mut entries = vec![
                ("name", Value::String(name)),
                ("type", Value::String(input_type)),
            ];
            if walk::has_word(input, "required") {
                entries.push(("required", Value::Bool(true)));
            }
            let mut previous: Option<String> = None;
            for token in walk::tokens(input) {
                if token.kind == TokenKind::Str {
                    if let Some(word) = &previous {
                        if word == "label" || word == "help" {
                            entries.push((
                                if word == "label" { "label" } else { "help" },
                                Value::String(walk::string_value(token)),
                            ));
                        }
                    }
                }
                previous = token.is_wordlike().then(|| token.name().to_owned());
            }
            Some(object(entries))
        })
        .collect();
    Value::Array(inputs)
}
