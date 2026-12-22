// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `rule`, `query`, `script`, `use`, `seed`, `data`.

use serde_json::{Map, Value};

use super::{expr_to_json, object, Emitter};
use crate::bind::{explicit_row_id, implicit_row_id};
use crate::compiled::{
    DataIo, Dependency, EntityDataIo, Extension, Param, Query, QuickFilter, Rule, Script,
    ScriptProp, Seed,
};
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::expr::{self, dal, Expr, Position};
use crate::lexer::TokenKind;
use crate::walk;

impl Emitter<'_> {
    /// `rule <name> predicate <expr>` | `rule <name> decision (…) { … }` |
    /// `rule <name> json { … }` → a [`Rule`].
    ///
    /// A predicate lowers with the record-local expression grammar. A literal
    /// takes its `kind` (default `raw`) and `body` (default: the whole
    /// object). Nothing is recorded when the body fails to lower.
    pub(super) fn rule_decl(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        let comment = walk::doc_comment(node);
        let (kind, body) = if walk::has_word(node, "predicate") {
            let Some(body) =
                walk::expr_child(node).and_then(|e| self.jsonlogic(e, Position::Validation))
            else {
                return;
            };
            ("predicate".to_owned(), body)
        } else if let Some(table) = walk::child(node, K::DecisionTable) {
            let Some(body) = self.decision_table(table) else {
                return;
            };
            ("decision".to_owned(), body)
        } else {
            let Some(map) = self.json_object(node) else {
                return;
            };
            let kind = map
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("raw")
                .to_owned();
            let body = map.get("body").cloned().unwrap_or(Value::Object(map));
            (kind, body)
        };
        self.rules.push(Rule {
            name: name.text,
            kind,
            body,
            comment,
        });
    }

    /// `decision (<params>) { <when> -> <then> … else <value> }`
    fn decision_table(&mut self, table: &SyntaxNode) -> Option<Value> {
        let params: Vec<String> = walk::list_names(table)
            .into_iter()
            .map(|n| n.text)
            .collect();
        let mut rows = Vec::new();
        for row in walk::children(table, K::DecisionRow) {
            let mut exprs = walk::expr_children(row);
            let when = exprs.next()?;
            let then = exprs.next()?;
            let when = self.jsonlogic(when, Position::Validation)?;
            let then = self.jsonlogic(then, Position::Validation)?;
            rows.push(object(vec![("when", when), ("then", then)]));
        }
        let otherwise = match walk::child(table, K::DecisionElse).and_then(walk::expr_child) {
            Some(expr) => self.jsonlogic(expr, Position::Validation)?,
            None => Value::Null,
        };
        Some(object(vec![
            ("params", super::strings(&params)),
            ("rows", Value::Array(rows)),
            ("else", otherwise),
        ]))
    }

    /// `query <name>(<params>) = select … | dal { … }` → a [`Query`].
    ///
    /// A `select` body lowers to a DAL statement with the parameters in scope
    /// as `Param` references; a `dal { … }` literal is kept verbatim. A
    /// lowering error is reported and the query is dropped.
    pub(super) fn query_decl(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        let params: Vec<Param> = walk::child(node, K::ParamList)
            .map(|list| {
                walk::children(list, K::Param)
                    .filter_map(|p| {
                        let name = walk::nth_name(p, 0)?.text;
                        let param_type = walk::child(p, K::TypeRef)
                            .and_then(walk::first_word)
                            .map(|t| t.name().to_owned())
                            .unwrap_or_default();
                        Some(Param { name, param_type })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let stmt = if let Some(body) = walk::child(node, K::SelectBody) {
            let select = match expr::select_from_cst(body) {
                Ok(select) => select,
                Err(diagnostic) => {
                    self.errors.push(diagnostic);
                    return;
                }
            };
            let scope = dal::Scope::with_params(params.iter().map(|p| p.name.clone()));
            match dal::lower_select(&select, &scope) {
                Ok(stmt) => stmt,
                Err(error) => {
                    self.errors.push(error.into_diagnostic(body.span()));
                    return;
                }
            }
        } else if let Some(literal) = walk::child(node, K::DalLiteral) {
            let Some(map) = self.json_object(literal) else {
                return;
            };
            Value::Object(map)
        } else {
            return;
        };
        self.queries.push(Query {
            name: name.text,
            params,
            stmt,
            comment: walk::doc_comment(node),
        });
    }

    /// `script <name> <kind> [props (…)] [using db|sdk …] (from "<path>" | <raw string>)`
    /// → a [`Script`].
    ///
    /// `using db …` is the grant of a guard, action, compute or process;
    /// `using sdk …` is a component's, stored `sdk:`-prefixed. The wrong one
    /// for the kind, and `props` outside a component, are reported. A plain
    /// string is the script's path; a raw string is its inline source.
    pub(super) fn script_decl(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        let kind = walk::tokens(node)
            .find(|t| {
                matches!(
                    t.name(),
                    "guard" | "action" | "compute" | "process" | "component"
                )
            })
            .map(|t| t.name().to_owned())
            .unwrap_or_default();
        let is_component = kind == "component";
        let mut grants: Vec<String> = Vec::new();
        if let Some(list) = walk::child(node, K::GrantList) {
            let sdk = walk::has_word(list, "sdk");
            if sdk != is_component {
                self.error(
                    DiagMeta::SCRIPT_GRANT_KIND,
                    list.span(),
                    if is_component {
                        "a component's grant is `using sdk …`; `using db` is for guards, actions, computes and processes"
                    } else {
                        "`using sdk …` is a component's grant; this kind takes `using db …`"
                    },
                );
            }
            grants = walk::tokens(list)
                .filter(|t| matches!(t.name(), "read" | "write" | "fsm" | "files" | "forms"))
                .map(|t| {
                    if sdk {
                        format!("sdk:{}", t.name())
                    } else {
                        t.name().to_owned()
                    }
                })
                .collect();
        }
        let props = walk::child(node, K::PropsList)
            .map(|list| {
                walk::children(list, K::PropDecl)
                    .filter_map(prop_decl)
                    .collect()
            })
            .unwrap_or_default();
        if !is_component {
            if let Some(list) = walk::child(node, K::PropsList) {
                self.error(
                    DiagMeta::SCRIPT_GRANT_KIND,
                    list.span(),
                    "`props (…)` belongs to a `component`",
                );
            }
        }
        let mut path = None;
        let mut source = None;
        if let Some(token) =
            walk::tokens(node).find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))
        {
            let text = walk::string_value(token);
            if token.kind == TokenKind::RawStr {
                source = Some(text);
            } else {
                path = Some(text);
            }
        }
        self.scripts.push(Script {
            name: name.text,
            kind,
            grants,
            props,
            path,
            source,
            bundle_hash: None,
            comment: walk::doc_comment(node),
        });
    }

    /// `use package <slug> <version>` records the dependency and does not
    /// copy the package's entities into this document.
    pub(super) fn package_decl(&mut self, node: &SyntaxNode) {
        let Some((slug, _)) = walk::path_text(node) else {
            return;
        };
        let Some(version) = walk::tokens(node).find_map(|token| match token.kind {
            TokenKind::Int | TokenKind::Float => Some(token.text.clone()),
            TokenKind::Str => Some(crate::expr::unescape(&token.text)),
            _ => None,
        }) else {
            return;
        };
        self.dependencies.push(Dependency { slug, version });
    }

    /// `use extension <slug> [at page <slug> path "…" | mount { … }]`
    pub(super) fn use_decl(&mut self, node: &SyntaxNode) {
        let Some((extension_id, _)) = walk::path_text(node) else {
            return;
        };
        let mount_at = if walk::has_word(node, "at") {
            let page = walk::nth_name(node, 0).map(|n| {
                self.check_page(&n);
                n.text
            });
            let path = walk::first_string(node).map(|(s, _)| s);
            object(vec![
                ("page", page.map_or(Value::Null, Value::String)),
                ("path", path.map_or(Value::Null, Value::String)),
            ])
        } else if walk::has_word(node, "mount") {
            match self.json_object(node) {
                Some(map) => Value::Object(map),
                None => return,
            }
        } else {
            Value::Null
        };
        self.extensions.push(Extension {
            extension_id,
            mount_at,
        });
    }

    /// `seed [demo|starter] [requires <slug>] (from "…" | { rows })`
    pub(super) fn seed_decl(&mut self, node: &SyntaxNode) {
        let mut seed = Seed {
            class: walk::tokens(node)
                .find(|t| matches!(t.name(), "demo" | "starter"))
                .map(|t| t.name().to_owned()),
            depends_on: walk::path_text(node).map(|(s, _)| s),
            ..Seed::default()
        };
        if walk::has_word(node, "from") {
            seed.path = walk::first_string(node).map(|(s, _)| s);
        }
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for item in node.child_nodes() {
            match item.kind() {
                K::SeedRow => {
                    let Some(entity) = walk::nth_name(item, 0) else {
                        continue;
                    };
                    let index = counts.entry(entity.text.clone()).or_insert(0);
                    let position = *index;
                    *index += 1;
                    self.seed_row(item, &entity.text, position, &mut seed);
                }
                K::SeedJob => {
                    if let Some(map) = self.json_object(item) {
                        seed.jobs.push(Value::Object(map));
                    }
                }
                _ => {}
            }
        }
        self.seed = Some(seed);
    }

    /// `<Entity> [<name>] { … } [state <State>]`
    fn seed_row(&mut self, node: &SyntaxNode, entity: &str, position: usize, seed: &mut Seed) {
        let heads = walk::names_before(node, K::ObjectLit);
        let row_name = heads.get(1).map(|n| n.text.clone());
        let id = explicit_row_id(node)
            .or_else(|| row_name.clone())
            .unwrap_or_else(|| implicit_row_id(entity, position));
        let Some(object_lit) = walk::child(node, K::ObjectLit) else {
            return;
        };
        let Some(Expr::Object(members)) = self.expr(object_lit) else {
            return;
        };
        let mut row = Map::new();
        row.insert("id".to_owned(), Value::String(id.clone()));
        for (key, value) in &members {
            match self.seed_value(value) {
                Ok(json) => {
                    row.insert(key.clone(), json);
                }
                Err(what) => self.error(
                    DiagMeta::COMPILE_SEED_VALUE,
                    object_lit.span(),
                    format!(
                        "{what} is not a seed value; seed rows hold literals and row references"
                    ),
                ),
            }
        }
        seed.entities
            .entry(entity.to_owned())
            .or_default()
            .push(Value::Object(row));
        if let Some(state) = walk::name_after(node, "state") {
            let state = state.text;
            if let Some(workflow) = self
                .symbols
                .entities
                .get(entity)
                .and_then(|e| e.workflow.as_ref())
            {
                if !workflow.states.contains(&state) {
                    self.error(
                        DiagMeta::COMPILE_UNKNOWN_STATE,
                        node.span(),
                        format!("`{entity}` has no state `{state}`"),
                    );
                }
            }
            seed.jobs.push(object(vec![
                ("id", Value::String(format!("{id}-job"))),
                ("schema_name", Value::String(entity.to_owned())),
                ("current_state", Value::String(state)),
                ("context_record_id", Value::String(id)),
            ]));
        }
    }

    /// A seed value: a literal, or a bare name that is a row reference
    /// (its id) or otherwise stands for itself (an enum option).
    fn seed_value(&self, expr: &Expr) -> Result<Value, String> {
        match expr {
            Expr::Field(path) => match path.as_slice() {
                [name] => Ok(Value::String(
                    self.symbols
                        .seed_rows
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| name.clone()),
                )),
                _ => Err(format!("`{}`", path.join("."))),
            },
            Expr::List(items) => items
                .iter()
                .map(|item| self.seed_value(item))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Expr::Object(members) => {
                let mut map = Map::new();
                for (key, value) in members {
                    map.insert(key.clone(), self.seed_value(value)?);
                }
                Ok(Value::Object(map))
            }
            other => expr_to_json(other),
        }
    }

    /// `data <Entity> { upsert <f> | hide [ … ] | filter "…" "…" }`
    pub(super) fn data_decl(&mut self, node: &SyntaxNode) {
        let Some(entity) = walk::nth_name(node, 0) else {
            return;
        };
        let mut hints = EntityDataIo::default();
        for field in walk::children(node, K::DataField) {
            let Some(head) = walk::first_word(field) else {
                continue;
            };
            match head.name() {
                "upsert" => hints.upsert_default_key = walk::nth_name(field, 0).map(|n| n.text),
                "hide" => {
                    hints.hidden_export_fields = walk::list_names(field)
                        .into_iter()
                        .map(|n| n.text)
                        .collect();
                }
                "filter" => {
                    let strings = walk::strings(field);
                    if let (Some((label, _)), Some((filter, _))) = (strings.first(), strings.get(1))
                    {
                        hints.export_quick_filters.push(QuickFilter {
                            label: label.clone(),
                            filter: filter.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        self.data_io
            .get_or_insert_with(DataIo::default)
            .per_entity
            .insert(entity.text, hints);
    }
}

/// One `<name>: <type> [required] [label "…"]` prop of a component.
fn prop_decl(node: &SyntaxNode) -> Option<ScriptProp> {
    let name = walk::nth_name(node, 0)?;
    let mut prop = ScriptProp {
        name: name.text,
        required: walk::has_word(node, "required"),
        label: walk::first_string(node).map(|(s, _)| s),
        ..ScriptProp::default()
    };
    if let Some(type_ref) = walk::child(node, K::TypeRef) {
        let head = walk::first_word(type_ref)
            .map(|t| t.name().to_owned())
            .unwrap_or_default();
        match head.as_str() {
            "money" => {
                prop.prop_type = String::from("money");
                prop.currency = walk::nth_name(type_ref, 0).map(|n| n.text);
            }
            "enum" => {
                prop.prop_type = String::from("enum");
                prop.options = walk::list_names(type_ref)
                    .into_iter()
                    .map(|n| n.text)
                    .collect();
            }
            "ref" => {
                prop.prop_type = String::from("relationship");
                prop.entity = walk::nth_name(type_ref, 0).map(|n| n.text);
            }
            simple => prop.prop_type = String::from(simple),
        }
    } else if let Some(entity) = walk::nth_name(node, 1) {
        prop.prop_type = String::from("entity");
        prop.entity = Some(entity.text);
    }
    Some(prop)
}
