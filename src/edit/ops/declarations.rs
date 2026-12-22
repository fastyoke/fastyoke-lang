// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Declaration-level ops for the code lane (the Studio's source-first
//! editing surface): components (`script … component`), `spa` pages,
//! views, and the arguments of a `use` mount. Each is a splice that
//! leaves every byte outside its span untouched: a declaration is
//! appended after the last of its kind, a clause is rewritten in place,
//! and a rename follows every `use` that names the declaration. Nothing
//! here reads a sidecar.

use serde_json::Value;

use super::super::{EditError, Splice};
use super::views::visit;
use super::{replace, Planner};
use crate::compiled::ScriptProp;
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::decompile::logic::prop_decl;
use crate::decompile::print::ident;
use crate::expr::quote;
use crate::lexer::TokenKind;
use crate::walk;
use crate::Span;

/// The `using sdk …` clause for `sdk:`-prefixed (or bare) grant words.
fn sdk_grant_text(grant: &[String]) -> String {
    if grant.is_empty() {
        return String::new();
    }
    let words: Vec<&str> = grant
        .iter()
        .map(|g| g.strip_prefix("sdk:").unwrap_or(g))
        .collect();
    format!("using sdk {}", words.join(", "))
}

/// The `props (…)` clause for compiled `ScriptProp` values.
fn props_text(props: &[Value]) -> Result<String, EditError> {
    if props.is_empty() {
        return Ok(String::new());
    }
    let typed: Vec<ScriptProp> = props
        .iter()
        .map(|p| serde_json::from_value(p.clone()))
        .collect::<Result<_, _>>()
        .map_err(|e| EditError::Invalid(format!("a prop is not a `ScriptProp`: {e}")))?;
    let decls: Vec<String> = typed.iter().map(prop_decl).collect();
    Ok(format!("props ({})", decls.join(", ")))
}

/// Whether `node` is a `use` mount naming `target`.
fn is_use_of(node: &SyntaxNode, target: &str) -> bool {
    node.kind() == K::BlockDecl
        && walk::first_word(node).is_some_and(|t| t.name() == "use")
        && walk::nth_name(node, 0).is_some_and(|n| n.text == target)
}

impl<'a> Planner<'a> {
    /// The `script` declaration named `name`, which must be a component.
    ///
    /// [`EditError::NotFound`] when no script has the name;
    /// [`EditError::Invalid`] when the script is another kind.
    fn component(&self, name: &str) -> Result<&'a SyntaxNode, EditError> {
        let decl = self.declaration(K::ScriptDecl, name, "component")?;
        if !walk::has_word(decl, "component") {
            return Err(EditError::Invalid(format!(
                "script `{name}` is not a component"
            )));
        }
        Ok(decl)
    }

    /// The `use` mounts naming `target`, with the scope each sits in.
    fn uses_of(&self, target: &str) -> Vec<String> {
        let mut out = Vec::new();
        for decl in self.root.child_nodes() {
            let scope = match decl.kind() {
                K::PageDecl => walk::nth_name(decl, 0).map(|n| format!("page {}", n.text)),
                K::ViewDecl => walk::nth_name(decl, 0).map(|n| format!("view {}", n.text)),
                K::ContributeDecl => {
                    walk::nth_name(decl, 0).map(|n| format!("contribute {}", n.text))
                }
                _ => None,
            };
            let Some(scope) = scope else { continue };
            let mut found = false;
            visit(decl, &mut |node: &SyntaxNode| {
                if is_use_of(node, target) {
                    found = true;
                }
            });
            if found {
                out.push(scope);
            }
        }
        out
    }

    /// Rename a declaration's name token and every `use` naming it.
    fn rename_declaration_and_uses(&self, decl: &SyntaxNode, from: &str, to: &str) -> Vec<Splice> {
        let mut splices = Vec::new();
        if let Some(name) = walk::nth_name(decl, 0) {
            splices.push(replace(name.span, &ident(to)));
        }
        visit(self.root, &mut |node: &SyntaxNode| {
            if is_use_of(node, from) {
                if let Some(name) = walk::nth_name(node, 0) {
                    splices.push(replace(name.span, &ident(to)));
                }
            }
        });
        splices
    }

    /// Refuse `name` when a script or a view already has it: components and
    /// views share the namespace a `use` mount resolves against.
    fn refuse_taken(&self, name: &str) -> Result<(), EditError> {
        if self.declaration(K::ScriptDecl, name, "script").is_ok()
            || self.declaration(K::ViewDecl, name, "view").is_ok()
        {
            return Err(EditError::Invalid(format!(
                "`{name}` is already a script or a view"
            )));
        }
        Ok(())
    }

    // ── components ───────────────────────────────────────────────────

    /// Plan [`EditOp::AddComponent`](super::super::EditOp::AddComponent):
    /// append `script <name> component [props (…)] [using sdk …] from
    /// "<path>"` after the last script, query, view, page, entity or `app`
    /// clause. Refuses a name a script or view already has; a prop that does
    /// not deserialize as a `ScriptProp` is [`EditError::Invalid`].
    pub(super) fn add_component(
        &self,
        name: &str,
        props: &[Value],
        grant: &[String],
        path: &str,
    ) -> Result<Vec<Splice>, EditError> {
        self.refuse_taken(name)?;
        let mut text = format!("script {} component", ident(name));
        let props = props_text(props)?;
        if !props.is_empty() {
            text.push(' ');
            text.push_str(&props);
        }
        let grant = sdk_grant_text(grant);
        if !grant.is_empty() {
            text.push(' ');
            text.push_str(&grant);
        }
        text.push_str(" from ");
        text.push_str(&quote(path));
        let anchor = self.last_declaration(&[
            K::ScriptDecl,
            K::QueryDecl,
            K::ViewDecl,
            K::PageDecl,
            K::EntityDecl,
            K::AppDecl,
        ]);
        Ok(vec![self.append_declaration(anchor, &text)])
    }

    /// The position a clause is inserted at when absent: after `props (…)`
    /// when present, else after the `component` word.
    fn clause_anchor(decl: &SyntaxNode, after_props: bool) -> usize {
        if after_props {
            if let Some(list) = walk::child(decl, K::PropsList) {
                return list.span().end;
            }
        }
        walk::tokens(decl)
            .find(|t| t.name() == "component")
            .map_or(decl.span().end, |t| t.span.end)
    }

    /// Replace, remove or insert a clause node of `decl`.
    fn set_clause(
        decl: &SyntaxNode,
        existing: Option<&SyntaxNode>,
        text: &str,
        insert_at: usize,
    ) -> Vec<Splice> {
        match (existing, text.is_empty()) {
            (Some(node), true) => {
                let start = node
                    .first_token()
                    .map_or(node.span().start, |t| t.full_span().start);
                vec![Splice {
                    span: Span::new(start, node.span().end),
                    text: String::new(),
                }]
            }
            (Some(node), false) => vec![replace(node.span(), text)],
            (None, true) => Vec::new(),
            (None, false) => {
                let _ = decl;
                vec![Splice {
                    span: Span::new(insert_at, insert_at),
                    text: format!(" {text}"),
                }]
            }
        }
    }

    /// Plan [`EditOp::SetComponentProps`](super::super::EditOp::SetComponentProps):
    /// replace the component's `props (…)` clause, insert it after the
    /// `component` word, or remove it when `props` is empty.
    pub(super) fn set_component_props(
        &self,
        name: &str,
        props: &[Value],
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.component(name)?;
        let text = props_text(props)?;
        let at = Self::clause_anchor(decl, false);
        Ok(Self::set_clause(
            decl,
            walk::child(decl, K::PropsList),
            &text,
            at,
        ))
    }

    /// Plan [`EditOp::SetComponentGrant`](super::super::EditOp::SetComponentGrant):
    /// replace the component's `using sdk …` clause, insert it after `props
    /// (…)` (or the `component` word), or remove it when `grant` is empty.
    pub(super) fn set_component_grant(
        &self,
        name: &str,
        grant: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.component(name)?;
        let text = sdk_grant_text(grant);
        let at = Self::clause_anchor(decl, true);
        Ok(Self::set_clause(
            decl,
            walk::child(decl, K::GrantList),
            &text,
            at,
        ))
    }

    /// Plan [`EditOp::SetComponentPath`](super::super::EditOp::SetComponentPath):
    /// rewrite the string of the component's `from "<path>"`; a component
    /// with no sidecar string is [`EditError::Invalid`].
    pub(super) fn set_component_path(
        &self,
        name: &str,
        path: &str,
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.component(name)?;
        let token = walk::tokens(decl)
            .find(|t| t.kind == TokenKind::Str)
            .ok_or_else(|| {
                EditError::Invalid(format!("component `{name}` has no `from \"…\"` sidecar"))
            })?;
        Ok(vec![replace(token.span, &quote(path))])
    }

    /// Plan [`EditOp::RenameComponent`](super::super::EditOp::RenameComponent):
    /// rename the declaration and every `use` that mounts it. Refuses a new
    /// name a script or view already has; a rename to the same name plans
    /// nothing.
    pub(super) fn rename_component(&self, from: &str, to: &str) -> Result<Vec<Splice>, EditError> {
        let decl = self.component(from)?;
        if from == to {
            return Ok(Vec::new());
        }
        self.refuse_taken(to)?;
        Ok(self.rename_declaration_and_uses(decl, from, to))
    }

    /// Plan [`EditOp::DeleteComponent`](super::super::EditOp::DeleteComponent):
    /// remove the declaration; refused, naming the scopes, while any `use`
    /// still mounts it.
    pub(super) fn delete_component(&self, name: &str) -> Result<Vec<Splice>, EditError> {
        let decl = self.component(name)?;
        let uses = self.uses_of(name);
        if !uses.is_empty() {
            return Err(EditError::Invalid(format!(
                "component `{name}` is used in {}; remove the mounts first",
                uses.join(", ")
            )));
        }
        Ok(self.delete_declaration(decl))
    }

    // ── spa pages ────────────────────────────────────────────────────

    /// A directory with one trailing slash and no leading `./`.
    fn dir_text(dir: &str) -> String {
        format!(
            "{}/",
            dir.trim().trim_start_matches("./").trim_end_matches('/')
        )
    }

    /// Plan [`EditOp::AddSpaPage`](super::super::EditOp::AddSpaPage): append
    /// `page <slug> "<title>" spa from "<dir>/" [using sdk …] {}` after the
    /// last page (or entity, or `app` clause). The directory is normalized
    /// by [`Self::dir_text`]. Refuses a slug already in use.
    pub(super) fn add_spa_page(
        &self,
        slug: &str,
        title: &str,
        dir: &str,
        grant: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        if self.page(slug).is_ok() {
            return Err(EditError::Invalid(format!("page `{slug}` exists")));
        }
        let mut text = format!(
            "page {} {} spa from {}",
            ident(slug),
            quote(title),
            quote(&Self::dir_text(dir))
        );
        let grant = sdk_grant_text(grant);
        if !grant.is_empty() {
            text.push(' ');
            text.push_str(&grant);
        }
        text.push_str(" {}");
        let anchor = self.last_declaration(&[K::PageDecl, K::EntityDecl, K::AppDecl]);
        Ok(vec![self.append_declaration(anchor, &text)])
    }

    /// The `PageKind` node of page `slug`, which must be an `spa` page
    /// ([`EditError::Invalid`] otherwise).
    fn spa_kind(&self, slug: &str) -> Result<&'a SyntaxNode, EditError> {
        let page = self.page(slug)?;
        let kind = walk::child(page, K::PageKind)
            .filter(|k| walk::has_word(k, "spa"))
            .ok_or_else(|| EditError::Invalid(format!("page `{slug}` is not an `spa` page")))?;
        Ok(kind)
    }

    /// Plan [`EditOp::SetSpaDir`](super::super::EditOp::SetSpaDir): rewrite
    /// the directory string of an `spa` page, normalized by
    /// [`Self::dir_text`].
    pub(super) fn set_spa_dir(&self, slug: &str, dir: &str) -> Result<Vec<Splice>, EditError> {
        let kind = self.spa_kind(slug)?;
        let token = walk::tokens(kind)
            .find(|t| t.kind == TokenKind::Str)
            .ok_or_else(|| EditError::Invalid(format!("page `{slug}` names no directory")))?;
        Ok(vec![replace(token.span, &quote(&Self::dir_text(dir)))])
    }

    /// Plan [`EditOp::SetPageGrant`](super::super::EditOp::SetPageGrant):
    /// replace an `spa` page's `using sdk …` clause, append it after the
    /// page kind, or remove it when `grant` is empty.
    pub(super) fn set_page_grant(
        &self,
        slug: &str,
        grant: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        let kind = self.spa_kind(slug)?;
        let text = sdk_grant_text(grant);
        Ok(Self::set_clause(
            kind,
            walk::child(kind, K::GrantList),
            &text,
            kind.span().end,
        ))
    }

    // ── views ────────────────────────────────────────────────────────

    /// Plan [`EditOp::AddView`](super::super::EditOp::AddView): append `view
    /// <name> (<params>) { … }` after the last view, else after the last
    /// entity or `app` clause. Parameters are written as given; the body is
    /// dedented (the indentation its lines share is removed) and each
    /// non-blank line placed one level in, so its own nesting is kept.
    /// Refuses a name a script or view already has.
    pub(super) fn add_view(
        &self,
        name: &str,
        params: &[String],
        body: &str,
    ) -> Result<Vec<Splice>, EditError> {
        self.refuse_taken(name)?;
        let nl = self.newline;
        let mut text = format!("view {} ({})", ident(name), params.join(", "));
        let body = super::body::dedent(body);
        let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            text.push_str(" {}");
        } else {
            text.push_str(" {");
            for line in lines {
                text.push_str(nl);
                text.push_str("  ");
                text.push_str(line);
            }
            text.push_str(nl);
            text.push('}');
        }
        let anchor = self
            .last_declaration(&[K::ViewDecl])
            .or_else(|| self.last_declaration(&[K::EntityDecl, K::AppDecl]));
        Ok(vec![self.append_declaration(anchor, &text)])
    }

    /// Plan [`EditOp::RenameView`](super::super::EditOp::RenameView): rename
    /// the declaration and every `use` that mounts it. Refuses a new name a
    /// script or view already has; a rename to the same name plans nothing.
    pub(super) fn rename_view(&self, from: &str, to: &str) -> Result<Vec<Splice>, EditError> {
        let decl = self.declaration(K::ViewDecl, from, "view")?;
        if from == to {
            return Ok(Vec::new());
        }
        self.refuse_taken(to)?;
        Ok(self.rename_declaration_and_uses(decl, from, to))
    }

    /// Plan [`EditOp::DeleteView`](super::super::EditOp::DeleteView): remove
    /// the declaration; refused, naming the scopes, while any `use` still
    /// mounts it.
    pub(super) fn delete_view(&self, name: &str) -> Result<Vec<Splice>, EditError> {
        let decl = self.declaration(K::ViewDecl, name, "view")?;
        let uses = self.uses_of(name);
        if !uses.is_empty() {
            return Err(EditError::Invalid(format!(
                "view `{name}` is used in {}; inline or remove the mounts first",
                uses.join(", ")
            )));
        }
        Ok(self.delete_declaration(decl))
    }

    // ── use arguments ────────────────────────────────────────────────

    /// Set one named argument of the `use` at `path` to `value`, written as
    /// in a source (`this`, a variable, `"text"`, `compact`, `7`); a name
    /// the mount does not pass is added.
    pub(super) fn set_use_arg(
        &self,
        scope: &str,
        path: &[usize],
        name: &str,
        value: &str,
    ) -> Result<Vec<Splice>, EditError> {
        let element = self.element_at(scope, path)?;
        if !(element.kind() == K::BlockDecl
            && walk::first_word(element).is_some_and(|t| t.name() == "use"))
        {
            return Err(EditError::Invalid(format!(
                "element {} of `{scope}` is not a `use`",
                super::path_text(path)
            )));
        }
        let text = format!("{}: {}", ident(name), value.trim());
        let Some(args) = walk::child(element, K::UseArgs) else {
            let pos = walk::nth_name(element, 0).map_or(element.span().end, |n| n.span.end);
            return Ok(vec![Splice {
                span: Span::new(pos, pos),
                text: format!(" ({text})"),
            }]);
        };
        let existing = walk::children(args, K::UseArg).find(|arg| {
            let names = walk::names(arg);
            names.len() == 2 && names.first().is_some_and(|n| n.text == name)
                || (names.len() == 1
                    && walk::has_word(arg, "this")
                    && names.first().is_some_and(|n| n.text == name))
        });
        if let Some(arg) = existing {
            return Ok(vec![replace(arg.span(), &text)]);
        }
        let close = walk::tokens(args)
            .filter(|t| t.kind == TokenKind::Punct && t.text == ")")
            .last()
            .ok_or_else(|| EditError::Invalid("the `use` arguments are not closed".to_owned()))?;
        let has_args = walk::children(args, K::UseArg).next().is_some();
        Ok(vec![Splice {
            span: Span::new(close.span.start, close.span.start),
            text: if has_args { format!(", {text}") } else { text },
        }])
    }
}
