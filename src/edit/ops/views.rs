// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `ExtractView` and `InlineView`: a subtree becomes a named `view` whose
//! parameters are the subtree's free bindings, and a `use` becomes its
//! view's body with the arguments substituted. Both are splices that
//! leave every byte outside their spans untouched: the view declaration
//! is appended after the last view (or the last entity), the origin is
//! replaced in place, and nothing else moves.

use super::super::{EditError, Splice};
use super::{path_text, replace, Planner};
use crate::cst::{SyntaxKind as K, SyntaxNode, SyntaxToken};
use crate::decompile::print::ident;
use crate::expr::is_ident;
use crate::lexer::TokenKind;
use crate::walk;
use crate::Span;

/// Heads whose `this` binds to a view's one entity parameter (the
/// emitter's placement rule), so extraction leaves their `this` alone.
const DETAIL_HEADS: &[&str] = &["section", "field", "related", "jobs"];

/// A free binding of the subtree: its name in the scope and the entity
/// or query that types it.
#[derive(Debug, Clone, PartialEq)]
struct Binding {
    /// The name as written in the scope (`this`, an `each` variable, a
    /// view parameter).
    name: String,
    /// The parameter name the view declares for it.
    param: String,
    /// The entity or query the parameter is typed by.
    of: String,
}

impl<'a> Planner<'a> {
    // ── extract ─────────────────────────────────────────────────────

    /// Plan [`EditOp::ExtractView`](super::super::EditOp::ExtractView): two
    /// splices, one replacing the element (to the end of its line) with `use
    /// <name> (<args>)` and one appending `view <name> (<params>) { … }`
    /// after the last view, else the last entity, else the last declaration.
    ///
    /// The parameters are the subtree's free bindings (see
    /// [`Self::free_bindings`]); free uses of `this` in the lifted body are
    /// rewritten to the parameter that replaces it (see
    /// [`Self::rewritten_text`]). Refuses a name that is not an identifier or
    /// is already a view, and a subtree that binds nothing, since a view
    /// needs at least one parameter.
    pub(super) fn extract_view(
        &self,
        scope: &str,
        path: &[usize],
        name: &str,
    ) -> Result<Vec<Splice>, EditError> {
        if !is_ident(name) {
            return Err(EditError::Invalid(format!(
                "`{name}` is not a valid view name"
            )));
        }
        if walk::children(self.root, K::ViewDecl)
            .any(|v| walk::nth_name(v, 0).is_some_and(|n| n.text == name))
        {
            return Err(EditError::Invalid(format!(
                "a view named `{name}` already exists"
            )));
        }
        let element = self.element_at(scope, path)?;
        let bindings = self.free_bindings(scope, path, element)?;
        if bindings.is_empty() {
            return Err(EditError::Invalid(
                "the selection binds nothing; a view needs at least one parameter".to_owned(),
            ));
        }
        let this_param = bindings
            .iter()
            .find(|b| b.name == "this")
            .map(|b| b.param.clone());
        let body = self.rewritten_text(element, this_param.as_deref());
        let indent = self.indent_of(element);
        let body = self.reindent(&body, &indent, "  ");
        let nl = self.newline;
        let params = bindings
            .iter()
            .map(|b| format!("{}: {}", ident(&b.param), ident(&b.of)))
            .collect::<Vec<_>>()
            .join(", ");
        let decl = format!("view {} ({params}) {{{nl}  {body}{nl}}}", ident(name));
        let anchor = self
            .last_declaration(&[K::ViewDecl])
            .or_else(|| self.last_declaration(&[K::EntityDecl]))
            .or_else(|| self.root.child_nodes().last());
        let args = bindings
            .iter()
            .map(|b| {
                if b.name == "this" {
                    "this".to_owned()
                } else {
                    ident(&b.name)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mount = format!("use {} ({args})", ident(name));
        let end = if Self::starts_line(element) {
            self.end_of_item_line(element)
        } else {
            element.span().end
        };
        Ok(vec![
            replace(Span::new(element.span().start, end), &mount),
            self.append_declaration(anchor, &decl),
        ])
    }

    /// The subtree's free bindings in order of first use: `this` (typed by
    /// the scope's entity; implied by detail sugar, and always placed
    /// first), an enclosing `each`'s variable, or the enclosing view's
    /// parameters. A name after a `.` or before a `:` is a field or an
    /// argument label, not a binding. `this` in a scope that binds no
    /// entity (a list page, a view) is [`EditError::Invalid`].
    fn free_bindings(
        &self,
        scope: &str,
        path: &[usize],
        element: &'a SyntaxNode,
    ) -> Result<Vec<Binding>, EditError> {
        let mut candidates: Vec<(String, String)> = Vec::new();
        for depth in 1..path.len() {
            let ancestor = self.element_at(scope, path.get(..depth).unwrap_or_default())?;
            if walk::first_word(ancestor).is_some_and(|w| w.is_word("each")) {
                if let (Some(var), Some(of)) = (
                    walk::nth_name(ancestor, 0),
                    walk::child(ancestor, K::SetExpr).and_then(|s| walk::nth_name(s, 0)),
                ) {
                    candidates.push((var.text, of.text));
                }
            }
        }
        if scope.starts_with("view:") {
            let view = self.scope_body(scope)?;
            for param in walk::child(view, K::ViewParams)
                .map(|p| walk::children(p, K::ViewParam).collect::<Vec<_>>())
                .unwrap_or_default()
            {
                let names = walk::names(param);
                if let [name, of] = names.as_slice() {
                    candidates.push((name.text.clone(), of.text.clone()));
                }
            }
        }
        let this_entity = self.scope_entity(scope);
        let tokens = element.tokens();
        let mut out: Vec<Binding> = Vec::new();
        let mut needs_this = has_detail_sugar(element);
        for (i, token) in tokens.iter().enumerate() {
            let after_dot = i > 0 && tokens.get(i - 1).is_some_and(|t| t.is_punct("."));
            let before_colon = tokens.get(i + 1).is_some_and(|t| t.is_punct(":"));
            if after_dot || before_colon {
                continue;
            }
            if token.is_word("this") {
                needs_this = true;
                continue;
            }
            if token.kind != TokenKind::Ident {
                continue;
            }
            let used = token.name();
            if out.iter().any(|b| b.name == used) {
                continue;
            }
            if let Some((_, of)) = candidates.iter().find(|(n, _)| n == used) {
                out.push(Binding {
                    name: used.to_owned(),
                    param: used.to_owned(),
                    of: of.clone(),
                });
            }
        }
        if needs_this {
            let entity = this_entity.ok_or_else(|| {
                EditError::Invalid(format!(
                    "element {} of `{scope}` uses `this`, which a `{scope}` scope does not bind",
                    path_text(path)
                ))
            })?;
            let mut param = snake_case(&entity);
            if out.iter().any(|b| b.param == param) {
                param.push_str("_record");
            }
            out.insert(
                0,
                Binding {
                    name: "this".to_owned(),
                    param,
                    of: entity,
                },
            );
        }
        Ok(out)
    }

    /// The entity `this` names in a scope: a detail page's, a
    /// contribution's; none on a list page or inside a view.
    fn scope_entity(&self, scope: &str) -> Option<String> {
        if let Some(entity) = scope.strip_prefix("contribute:") {
            return Some(entity.to_owned());
        }
        if scope.starts_with("view:") {
            return None;
        }
        let page = self.page(scope).ok()?;
        let kind = walk::child(page, K::PageKind)?;
        if walk::has_word(kind, "detail") {
            walk::nth_name(kind, 0).map(|n| n.text)
        } else {
            None
        }
    }

    /// The element's text with every free `this` renamed to the view's
    /// parameter (`this.x` → `p.x`, bare `this` → `p.id`), except inside
    /// detail sugar, whose `this` binds to the parameter by placement.
    fn rewritten_text(&self, element: &SyntaxNode, this_param: Option<&str>) -> String {
        let text = self.element_text(element);
        let Some(param) = this_param else {
            return text;
        };
        let base = element.span().start;
        let mut edits: Vec<(Span, String)> = Vec::new();
        collect_this(element, false, &mut edits, param);
        edits.sort_by_key(|(span, _)| span.start);
        let mut out = String::new();
        let mut cursor = 0usize;
        for (span, replacement) in edits {
            let (start, end) = (span.start - base, span.end - base);
            out.push_str(text.get(cursor..start).unwrap_or_default());
            out.push_str(&replacement);
            cursor = end;
        }
        out.push_str(text.get(cursor..).unwrap_or_default());
        out
    }

    // ── inline ──────────────────────────────────────────────────────

    /// Plan [`EditOp::InlineView`](super::super::EditOp::InlineView): replace
    /// the `use` at `path` by its view's body elements, re-indented to the
    /// `use`'s depth with the arguments substituted (see
    /// [`Self::substituted_text`]), and delete the view declaration. A view
    /// with an empty body simply removes the `use`.
    ///
    /// Refuses an element that is not a `use`, a gated `use` (its `when`
    /// would have nowhere to go), a view mounted more than once, and
    /// arguments that do not cover the view's parameters exactly.
    pub(super) fn inline_view(
        &self,
        scope: &str,
        path: &[usize],
    ) -> Result<Vec<Splice>, EditError> {
        let element = self.element_at(scope, path)?;
        if !walk::first_word(element).is_some_and(|w| w.is_word("use")) {
            return Err(EditError::Unsupported(format!(
                "element {} of `{scope}` (not a `use`)",
                path_text(path)
            )));
        }
        if walk::child(element, K::ElementGate).is_some() {
            return Err(EditError::Unsupported(format!(
                "element {} of `{scope}` (a gated `use`; remove its `when` first)",
                path_text(path)
            )));
        }
        let name = walk::nth_name(element, 0)
            .ok_or_else(|| EditError::Invalid("the `use` names no view".to_owned()))?;
        let view = self.declaration(K::ViewDecl, &name.text, "view")?;
        let mut uses = 0usize;
        visit(self.root, &mut |node| {
            if node.kind() == K::BlockDecl
                && walk::first_word(node).is_some_and(|w| w.is_word("use"))
                && walk::nth_name(node, 0).is_some_and(|n| n.text == name.text)
            {
                uses += 1;
            }
        });
        if uses > 1 {
            return Err(EditError::Invalid(format!(
                "view `{}` is used elsewhere; inline its other uses first",
                name.text
            )));
        }
        let params: Vec<String> = walk::child(view, K::ViewParams)
            .map(|p| {
                walk::children(p, K::ViewParam)
                    .filter_map(|param| walk::nth_name(param, 0).map(|n| n.text))
                    .collect()
            })
            .unwrap_or_default();
        let args = Self::use_arguments(element, &params)?;
        let indent = self.indent_of(element);
        let children = Self::elements_of(view);
        let mut text = String::new();
        for (i, child) in children.iter().enumerate() {
            if i > 0 {
                text.push_str(self.newline);
                text.push_str(&indent);
            }
            let substituted = self.substituted_text(child, &args);
            text.push_str(&self.reindent(&substituted, &self.indent_of(child), &indent));
        }
        let mut splices = self.delete_declaration(view);
        if children.is_empty() {
            splices.push(self.remove_item(element));
        } else {
            let end = if Self::starts_line(element) {
                self.end_of_item_line(element)
            } else {
                element.span().end
            };
            splices.push(replace(Span::new(element.span().start, end), &text));
        }
        Ok(splices)
    }

    /// The `use`'s arguments by parameter name: positional in declaration
    /// order, or `name: value`.
    fn use_arguments(
        element: &SyntaxNode,
        params: &[String],
    ) -> Result<Vec<(String, String)>, EditError> {
        let mut out = Vec::new();
        let args: Vec<&SyntaxNode> = walk::child(element, K::UseArgs)
            .map(|a| walk::children(a, K::UseArg).collect())
            .unwrap_or_default();
        for (i, arg) in args.iter().enumerate() {
            let names = walk::names(arg);
            let is_this = walk::has_word(arg, "this");
            let (param, value) = match (names.as_slice(), is_this) {
                ([param], true) => (param.text.clone(), "this".to_owned()),
                ([], true) => (
                    params.get(i).cloned().ok_or_else(|| {
                        EditError::Invalid(
                            "the `use` passes more arguments than the view declares".to_owned(),
                        )
                    })?,
                    "this".to_owned(),
                ),
                ([param, value], false) => (param.text.clone(), ident(&value.text)),
                ([value], false) => (
                    params.get(i).cloned().ok_or_else(|| {
                        EditError::Invalid(
                            "the `use` passes more arguments than the view declares".to_owned(),
                        )
                    })?,
                    ident(&value.text),
                ),
                _ => {
                    return Err(EditError::Invalid(
                        "the `use` has an argument that names nothing".to_owned(),
                    ))
                }
            };
            out.push((param, value));
        }
        for param in params {
            if !out.iter().any(|(p, _)| p == param) {
                return Err(EditError::Invalid(format!(
                    "the `use` passes nothing for parameter `{param}`"
                )));
            }
        }
        Ok(out)
    }

    /// A view body element's text with each `<param>.<field>` rewritten to
    /// `<arg>.<field>` (`<param>.id` to a bare `this` when the argument is
    /// `this`) and each `use` argument naming a parameter rewritten to the
    /// argument. Bare names elsewhere are columns, and stay.
    fn substituted_text(&self, element: &SyntaxNode, args: &[(String, String)]) -> String {
        let text = self.element_text(element);
        let base = element.span().start;
        let tokens = element.tokens();
        let mut edits: Vec<(Span, String)> = Vec::new();
        for (i, token) in tokens.iter().enumerate() {
            if token.kind != TokenKind::Ident {
                continue;
            }
            let Some((_, arg)) = args.iter().find(|(p, _)| p == token.name()) else {
                continue;
            };
            let after_dot = i > 0 && tokens.get(i - 1).is_some_and(|t| t.is_punct("."));
            if after_dot {
                continue;
            }
            let next_dot = tokens.get(i + 1).is_some_and(|t| t.is_punct("."));
            if next_dot {
                let field = tokens.get(i + 2);
                if arg == "this" && field.is_some_and(|f| f.is_word("id")) {
                    if let Some(f) = field {
                        edits.push((Span::new(token.span.start, f.span.end), "this".to_owned()));
                    }
                } else {
                    edits.push((token.span, arg.clone()));
                }
            } else if inside_use_arg(element, token.span) {
                edits.push((token.span, arg.clone()));
            }
        }
        edits.sort_by_key(|(span, _)| span.start);
        let mut out = String::new();
        let mut cursor = 0usize;
        for (span, replacement) in edits {
            let (start, end) = (span.start - base, span.end - base);
            out.push_str(text.get(cursor..start).unwrap_or_default());
            out.push_str(&replacement);
            cursor = end;
        }
        out.push_str(text.get(cursor..).unwrap_or_default());
        out
    }
}

/// Whether the subtree carries detail sugar, whose `this` is implied.
fn has_detail_sugar(element: &SyntaxNode) -> bool {
    let mut found = false;
    visit(element, &mut |node| {
        if node.kind() == K::BlockDecl
            && walk::first_word(node).is_some_and(|w| DETAIL_HEADS.iter().any(|h| w.is_word(h)))
        {
            found = true;
        }
    });
    found
}

/// Every `this` under `node` outside detail sugar, with its replacement.
fn collect_this(node: &SyntaxNode, in_detail: bool, out: &mut Vec<(Span, String)>, param: &str) {
    let in_detail = if node.kind() == K::BlockDecl {
        walk::first_word(node).is_some_and(|w| DETAIL_HEADS.iter().any(|h| w.is_word(h)))
    } else {
        in_detail
    };
    let direct: Vec<&SyntaxToken> = walk::tokens(node).collect();
    for (i, token) in direct.iter().enumerate() {
        if !token.is_word("this") || in_detail {
            continue;
        }
        let next_dot = direct.get(i + 1).is_some_and(|t| t.is_punct("."));
        let replacement = if next_dot {
            ident(param)
        } else {
            format!("{}.id", ident(param))
        };
        out.push((token.span, replacement));
    }
    for child in node.child_nodes() {
        collect_this(child, in_detail, out, param);
    }
}

/// Whether the token at `span` is a `use` argument.
fn inside_use_arg(element: &SyntaxNode, span: Span) -> bool {
    let mut found = false;
    visit(element, &mut |node| {
        if node.kind() == K::UseArg
            && node.span().start <= span.start
            && span.end <= node.span().end
        {
            found = true;
        }
    });
    found
}

/// Visit every node of the tree, pre-order.
pub(super) fn visit(node: &SyntaxNode, f: &mut dyn FnMut(&SyntaxNode)) {
    f(node);
    for child in node.child_nodes() {
        visit(child, f);
    }
}

/// `OrderBalance` → `order_balance`; `Lead` → `lead`.
fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (i, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(ch.to_lowercase());
        } else if ch == '-' {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    out
}
