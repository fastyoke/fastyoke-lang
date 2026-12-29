// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The per-op planners: locate the construct, produce its splices.

use serde_json::Value;

use crate::compiled::{Branding, ColorMode, Tier};
use crate::cst::{Element, SyntaxKind as K, SyntaxNode};
use crate::decompile::print::{self, color, ident};
use crate::expr::{quote, raw_quote};
use crate::lexer::{Token, TokenKind};
use crate::tables;
use crate::walk;
use crate::Span;

mod body;
mod declarations;
mod elements;
mod views;

use super::{EditError, EditOp, GuardOp, Splice};

/// `Role, Other`, each name one identifier. A reserved word is backticked.
fn role_list(roles: &[String]) -> Result<String, EditError> {
    for role in roles {
        if role.is_empty() || role.chars().any(|c| matches!(c, '\n' | '\r' | ',')) {
            return Err(EditError::Invalid(
                "a role name is one identifier".to_owned(),
            ));
        }
    }
    Ok(roles
        .iter()
        .map(|role| ident(role))
        .collect::<Vec<_>>()
        .join(", "))
}

/// A script name `name()` accepts: one lexer ident, and not a reserved word.
fn is_script_name(name: &str) -> bool {
    let b = name.as_bytes();
    match b.first() {
        Some(c) if c.is_ascii_alphabetic() || *c == b'_' => {}
        _ => return false,
    }
    if crate::keywords::is_reserved(name) {
        return false;
    }
    let mut i = 1;
    while i < b.len() {
        let Some(c) = b.get(i) else {
            return false;
        };
        if c.is_ascii_alphanumeric() || *c == b'_' {
            i += 1;
            continue;
        }
        if *c == b'-' && b.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) {
            i += 2;
            continue;
        }
        return false;
    }
    true
}

/// A planner over one tree and its printed source.
pub(crate) struct Planner<'a> {
    /// The parsed document the ops address.
    root: &'a SyntaxNode,
    /// The printed text of `root`; every [`Splice`] span is a byte range of it.
    src: &'a str,
    /// The file's newline style (`"\r\n"` when the source contains one,
    /// else `"\n"`), reused for every line an op inserts.
    newline: &'static str,
}

impl<'a> Planner<'a> {
    /// A planner over `root`, whose printed text is `src`.
    ///
    /// `src` must be `root.print()`: every span the planner reads or emits is
    /// a byte offset into it. The newline style is sniffed once here.
    pub(crate) fn new(root: &'a SyntaxNode, src: &'a str) -> Self {
        Self {
            root,
            src,
            newline: if src.contains("\r\n") { "\r\n" } else { "\n" },
        }
    }

    /// One arm per op — a dispatch table, so its length tracks the
    /// vocabulary rather than any one op's complexity.
    #[allow(clippy::too_many_lines)]
    pub(super) fn plan(&self, op: &EditOp) -> Result<Vec<Splice>, EditError> {
        match op {
            EditOp::AddState { board, name, after } => {
                self.add_state(board, name, after.as_deref())
            }
            EditOp::RenameState { board, from, to } => self.rename_state(board, from, to),
            EditOp::DeleteState { board, name } => self.delete_state(board, name),
            EditOp::AddTransition {
                board,
                event,
                from,
                to,
                after,
            } => self.add_transition(board, event, from, to, after.as_deref()),
            EditOp::RepointTransition {
                board,
                event,
                from,
                to,
            } => self.repoint_transition(board, event, from.as_deref(), to.as_deref()),
            EditOp::DeleteTransition { board, event } => self.delete_transition(board, event),
            EditOp::SetGuard {
                board,
                event,
                guard,
            } => self.set_guard(board, event, guard),
            EditOp::AddEffect { board, event, line } => self.add_effect(board, event, line),
            EditOp::RemoveEffect {
                board,
                event,
                index,
            } => self.remove_effect(board, event, *index),
            EditOp::MoveEffect {
                board,
                event,
                from,
                to,
            } => self.move_effect(board, event, *from, *to),
            EditOp::AddScript {
                name,
                kind,
                grants,
                source,
            } => self.add_script(name, kind, grants, source),
            EditOp::AddEntity { name, after } => self.add_entity(name, after.as_deref()),
            EditOp::RenameEntity { from, to } => self.rename_entity(from, to),
            EditOp::DeleteEntity { name } => Ok(self.delete_declaration(self.entity(name)?)),
            EditOp::AddField {
                entity,
                line,
                after,
            } => self.add_field(entity, line, after.as_deref()),
            EditOp::RenameField {
                entity,
                from,
                to,
                boards,
            } => self.rename_field(entity, from, to, boards),
            EditOp::DeleteField {
                entity,
                name,
                boards,
            } => self.delete_field(entity, name, boards),
            EditOp::AddPage {
                slug,
                kind,
                title,
                entity,
            } => self.add_page(slug, kind, title.as_deref(), entity.as_deref()),
            EditOp::MovePage { slug, before } => self.move_page(slug, before.as_deref()),
            EditOp::DeletePage { slug } => Ok(self.delete_declaration(self.page(slug)?)),
            EditOp::AddBlock { page, line, index } => self.add_block(page, line, *index),
            EditOp::SetBlockConfigKey {
                page,
                index,
                key,
                value,
            } => self.set_block_config_key(page, *index, key, value),
            EditOp::MoveBlock { page, from, to } => self.move_block(page, *from, *to),
            EditOp::DeleteBlock { page, index } => {
                let block = self.block(page, *index)?;
                Ok(vec![self.remove_item(block)])
            }
            EditOp::SetNav { slugs } => self.set_nav(slugs),
            EditOp::AddSeedRow { line } => self.add_seed_row(line),
            EditOp::AddQuery { source } => Ok(self.add_query(source)),
            EditOp::RenameQuery { from, to } => self.rename_query(from, to),
            EditOp::DeleteQuery { name } => Ok(self.delete_declaration(self.query(name)?)),
            EditOp::SetScriptGrants { script, grants } => self.set_script_grants(script, grants),
            EditOp::AddWorkflow { entity, initial } => self.add_workflow(entity, initial),
            EditOp::SetInitial { board, state } => self.set_initial(board, state),
            EditOp::SetGuarantee { board, states } => self.set_guarantee(board, states),
            EditOp::SetIdempotency {
                board,
                event,
                parts,
            } => self.set_idempotency(board, event.as_deref(), parts),
            EditOp::ToggleAside {
                board,
                event,
                aside,
            } => self.toggle_aside(board, event, *aside),
            EditOp::SetPlace {
                entity,
                place,
                conflict,
            } => self.set_place(entity, place, conflict),
            EditOp::SetMask {
                entity,
                field,
                roles,
            } => self.set_field_roles(entity, field, "mask", roles),
            EditOp::SetAllow {
                entity,
                field,
                roles,
            } => self.set_field_roles(entity, field, "allow", roles),
            EditOp::SetFail {
                board,
                event,
                state,
            } => self.set_fail(board, event, state),
            EditOp::SetTerminal {
                board,
                state,
                terminal,
            } => self.set_terminal(board, state, *terminal),
            EditOp::RenameTransition {
                board,
                event,
                from,
                new_event,
            } => self.rename_transition(board, event, from.as_deref(), new_event),
            EditOp::SetAliases {
                entity,
                singular,
                plural,
            } => self.set_aliases(entity, singular.as_deref(), plural.as_deref()),
            EditOp::SetAppField { key, value } => self.set_app_field(key, value),
            EditOp::SetPageBlocks { slug, blocks } => self.set_page_blocks(slug, blocks),
            EditOp::AddCustomPage {
                slug,
                title,
                ext_id,
                path,
            } => self.add_custom_page(slug, title, ext_id, path),
            EditOp::SetPageTitle { slug, title } => self.set_page_title(slug, title),
            EditOp::SetBindings { bindings } => self.set_bindings(bindings),
            EditOp::AddElement {
                scope,
                parent,
                index,
                line,
            } => self.add_element(scope, parent, *index, line),
            EditOp::MoveElement { scope, from, to } => self.move_element(scope, from, to),
            EditOp::DeleteElement { scope, path } => {
                let element = self.element_at(scope, path)?;
                Ok(vec![self.remove_item(element)])
            }
            EditOp::SetElementProp {
                scope,
                path,
                key,
                value,
                convert,
            } => self.set_element_prop(scope, path, key, value, *convert),
            EditOp::SetElementGate { scope, path, expr } => {
                self.set_element_gate(scope, path, expr.as_deref())
            }
            EditOp::WrapElement { scope, path, head } => self.wrap_element(scope, path, head),
            EditOp::UnwrapElement { scope, path } => self.unwrap_element(scope, path),
            EditOp::PinElementId { scope, path, id } => self.pin_element_id(scope, path, id),
            EditOp::ReplaceBody {
                scope,
                parent,
                text,
            } => self.replace_body(scope, parent, text),
            EditOp::ExtractView { scope, path, name } => self.extract_view(scope, path, name),
            EditOp::InlineView { scope, path } => self.inline_view(scope, path),
            EditOp::AddComponent {
                name,
                props,
                grant,
                path,
            } => self.add_component(name, props, grant, path),
            EditOp::SetComponentProps { name, props } => self.set_component_props(name, props),
            EditOp::SetComponentGrant { name, grant } => self.set_component_grant(name, grant),
            EditOp::SetComponentPath { name, path } => self.set_component_path(name, path),
            EditOp::RenameComponent { from, to } => self.rename_component(from, to),
            EditOp::DeleteComponent { name } => self.delete_component(name),
            EditOp::AddSpaPage {
                slug,
                title,
                dir,
                grant,
            } => self.add_spa_page(slug, title, dir, grant),
            EditOp::SetSpaDir { slug, dir } => self.set_spa_dir(slug, dir),
            EditOp::SetPageGrant { slug, grant } => self.set_page_grant(slug, grant),
            EditOp::AddView { name, params, body } => self.add_view(name, params, body),
            EditOp::RenameView { from, to } => self.rename_view(from, to),
            EditOp::DeleteView { name } => self.delete_view(name),
            EditOp::SetUseArg {
                scope,
                path,
                name,
                value,
            } => self.set_use_arg(scope, path, name, value),
            EditOp::Batch { ops } => self.batch(ops),
        }
    }

    // ── finders ──────────────────────────────────────────────────────

    /// The first top-level declaration of `kind` whose first name is `name`.
    ///
    /// `what` names the construct in the [`EditError::NotFound`] message
    /// (`entity`, `page`, …).
    fn declaration(&self, kind: K, name: &str, what: &str) -> Result<&'a SyntaxNode, EditError> {
        walk::children(self.root, kind)
            .find(|d| walk::nth_name(d, 0).is_some_and(|n| n.text == name))
            .ok_or_else(|| EditError::NotFound(format!("{what} `{name}`")))
    }

    /// The `entity` declaration named `name`, or [`EditError::NotFound`].
    fn entity(&self, name: &str) -> Result<&'a SyntaxNode, EditError> {
        self.declaration(K::EntityDecl, name, "entity")
    }

    /// The `page` declaration whose slug is `slug`, or [`EditError::NotFound`].
    fn page(&self, slug: &str) -> Result<&'a SyntaxNode, EditError> {
        self.declaration(K::PageDecl, slug, "page")
    }

    /// The `query` declaration named `name`, or [`EditError::NotFound`].
    fn query(&self, name: &str) -> Result<&'a SyntaxNode, EditError> {
        self.declaration(K::QueryDecl, name, "query")
    }

    /// The `workflow { … }` block of entity `board`.
    ///
    /// [`EditError::NotFound`] when the entity is missing or has no workflow.
    fn workflow(&self, board: &str) -> Result<&'a SyntaxNode, EditError> {
        walk::child(self.entity(board)?, K::WorkflowDecl)
            .ok_or_else(|| EditError::NotFound(format!("workflow of `{board}`")))
    }

    /// Every declaration of `event` in `board`'s workflow, in source order.
    ///
    /// An event may be declared on several lines (one per set of source
    /// states), so ops that change "the transition" change all of them.
    /// Never empty: no declaration is [`EditError::NotFound`].
    fn transitions(&self, board: &str, event: &str) -> Result<Vec<&'a SyntaxNode>, EditError> {
        let found: Vec<&SyntaxNode> = walk::children(self.workflow(board)?, K::TransitionDecl)
            .filter(|t| walk::nth_name(t, 0).is_some_and(|n| n.text == event))
            .collect();
        if found.is_empty() {
            return Err(EditError::NotFound(format!(
                "transition `{event}` of `{board}`"
            )));
        }
        Ok(found)
    }

    /// The blocks directly inside page `page` (sugar, generic and `json`
    /// blocks), in source order; the index an op names counts these.
    fn blocks(&self, page: &str) -> Result<Vec<&'a SyntaxNode>, EditError> {
        Ok(self
            .page(page)?
            .child_nodes()
            .filter(|n| matches!(n.kind(), K::BlockDecl | K::GenericBlock | K::JsonBlock))
            .collect())
    }

    /// The `index`-th block of page `page`, or [`EditError::NotFound`] past the end.
    fn block(&self, page: &str, index: usize) -> Result<&'a SyntaxNode, EditError> {
        self.blocks(page)?
            .get(index)
            .copied()
            .ok_or_else(|| EditError::NotFound(format!("block {index} of `{page}`")))
    }

    // ── element addressing ───────────────────────────────────────────

    /// The declaration a scope names: a page by slug, `contribute:<Entity>`
    /// for a contribution, `view:<name>` for a view.
    pub(crate) fn scope_body(&self, scope: &str) -> Result<&'a SyntaxNode, EditError> {
        if let Some(entity) = scope.strip_prefix("contribute:") {
            return walk::children(self.root, K::ContributeDecl)
                .find(|c| walk::nth_name(c, 0).is_some_and(|n| n.text == entity))
                .ok_or_else(|| EditError::NotFound(format!("contribution to `{entity}`")));
        }
        if let Some(view) = scope.strip_prefix("view:") {
            return walk::children(self.root, K::ViewDecl)
                .find(|v| walk::nth_name(v, 0).is_some_and(|n| n.text == view))
                .ok_or_else(|| EditError::NotFound(format!("view `{view}`")));
        }
        self.page(scope)
    }

    /// The block items directly inside `container` (a scope body or a
    /// `section`), in source order.
    pub(crate) fn elements_of(container: &'a SyntaxNode) -> Vec<&'a SyntaxNode> {
        container
            .child_nodes()
            .filter(|n| matches!(n.kind(), K::BlockDecl | K::GenericBlock | K::JsonBlock))
            .collect()
    }

    /// The element at an index path within a scope, walking sugar bodies
    /// (`section { … }`). A generic or `json` block is one item: a path
    /// into its JSON children is [`EditError::Unsupported`], since those
    /// children are edited through `SetBlockConfigKey`.
    pub(crate) fn element_at(
        &self,
        scope: &str,
        path: &[usize],
    ) -> Result<&'a SyntaxNode, EditError> {
        let mut container = self.scope_body(scope)?;
        let mut node = None;
        for (depth, index) in path.iter().enumerate() {
            if let Some(parent) = node {
                if !Self::has_element_body(parent) {
                    return Err(EditError::Unsupported(format!(
                        "element {} of `{scope}` (inside a generic block)",
                        path_text(path.get(..=depth).unwrap_or_default())
                    )));
                }
                container = parent;
            }
            node = Some(
                Self::elements_of(container)
                    .get(*index)
                    .copied()
                    .ok_or_else(|| {
                        EditError::NotFound(format!(
                            "element {} of `{scope}`",
                            path_text(path.get(..=depth).unwrap_or_default())
                        ))
                    })?,
            );
        }
        node.ok_or_else(|| EditError::NotFound(format!("an empty path into `{scope}`")))
    }

    /// Whether a block item nests elements in the source: a sugar head
    /// with a body (`section`, `card`, `each`), a slot container
    /// (`columns`, `tabs`) or one of their slot items (`column`, `tab`).
    fn has_element_body(item: &SyntaxNode) -> bool {
        let head = walk::first_word(item).map_or("", |t| t.name());
        item.kind() == K::BlockDecl
            && (matches!(head, "column" | "tab")
                || tables::block_sugar(head).is_some_and(|row| !row.slots.is_empty()))
    }

    // ── text geometry ────────────────────────────────────────────────

    /// The byte where the line containing `pos` ends (at its newline, or
    /// the end of the text).
    fn line_end(&self, pos: usize) -> usize {
        let rest = self.src.get(pos..).unwrap_or_default();
        match rest.find('\n') {
            Some(offset) => {
                let end = pos + offset;
                // `end` is 0 when the source opens with a bare `\n`.
                if self.newline == "\r\n" && end > 0 && self.src.get(end - 1..end) == Some("\r") {
                    end - 1
                } else {
                    end
                }
            }
            None => self.src.len(),
        }
    }

    /// The byte where the line containing `pos` starts.
    fn line_start(&self, pos: usize) -> usize {
        self.src
            .get(..pos)
            .and_then(|before| before.rfind('\n'))
            .map_or(0, |i| i + 1)
    }

    /// The indentation of the line a node starts on.
    fn indent_of(&self, node: &SyntaxNode) -> String {
        let start = node.span().start;
        let line_start = self.line_start(start);
        let prefix = self.src.get(line_start..start).unwrap_or_default();
        prefix
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    /// Whether the node begins a line (a newline precedes it in its
    /// leading trivia).
    fn starts_line(node: &SyntaxNode) -> bool {
        node.first_token()
            .is_some_and(|t| t.leading.iter().any(|tr| tr.text.contains('\n')))
    }

    /// Where `node`'s own text ends, including a trailing comment on the
    /// same line.
    fn end_of_item_line(&self, node: &SyntaxNode) -> usize {
        self.line_end(node.span().end)
    }

    /// Insert `text` as a new line after `anchor`, at the anchor's
    /// indentation (or inline after it when the anchor shares its line).
    fn insert_line_after(&self, anchor: &SyntaxNode, text: &str) -> Splice {
        if Self::starts_line(anchor) {
            let pos = self.end_of_item_line(anchor);
            Splice {
                span: Span::new(pos, pos),
                text: format!("{}{}{text}", self.newline, self.indent_of(anchor)),
            }
        } else {
            let pos = anchor.span().end;
            Splice {
                span: Span::new(pos, pos),
                text: format!(" {text}"),
            }
        }
    }

    /// Insert `text` as a new line before `anchor`.
    fn insert_line_before(&self, anchor: &SyntaxNode, text: &str) -> Splice {
        if Self::starts_line(anchor) {
            let pos = self.line_start(anchor.span().start);
            Splice {
                span: Span::new(pos, pos),
                text: format!("{}{text}{}", self.indent_of(anchor), self.newline),
            }
        } else {
            let pos = anchor.span().start;
            Splice {
                span: Span::new(pos, pos),
                text: format!("{text} "),
            }
        }
    }

    /// Insert `text` as the first line of a `{ … }` body owned by `decl`,
    /// opening a one-line `{}` into a block.
    fn insert_first_in_body(&self, decl: &SyntaxNode, text: &str) -> Result<Splice, EditError> {
        let (open, close) = braces(decl)
            .ok_or_else(|| EditError::Unsupported("a declaration without a body".to_owned()))?;
        let indent = self.indent_of(decl);
        let between = self
            .src
            .get(open.span.end..close.span.start)
            .unwrap_or_default();
        if between.contains('\n') {
            let pos = open.span.end;
            Ok(Splice {
                span: Span::new(pos, pos),
                text: format!("{}{indent}  {text}", self.newline),
            })
        } else {
            Ok(Splice {
                span: Span::new(open.span.start, close.span.end),
                text: format!("{{{nl}{indent}  {text}{nl}{indent}}}", nl = self.newline),
            })
        }
    }

    /// Remove a body item: its whole line when it owns one (with its
    /// trailing comment), else the item and the space before it.
    fn remove_item(&self, item: &SyntaxNode) -> Splice {
        if Self::starts_line(item) {
            let start = self.line_start(item.span().start);
            let mut end = self.end_of_item_line(item);
            if self.src.get(end..end + self.newline.len()) == Some(self.newline) {
                end += self.newline.len();
            }
            Splice {
                span: Span::new(start, end),
                text: String::new(),
            }
        } else {
            let start = item
                .first_token()
                .map_or(item.span().start, |t| t.full_span().start);
            Splice {
                span: Span::new(start, item.span().end),
                text: String::new(),
            }
        }
    }

    /// Remove a top-level declaration with the blank line and comments
    /// above it; the newline that ends its last line stays, so the
    /// neighbours keep one blank line between them.
    fn delete_declaration(&self, decl: &SyntaxNode) -> Vec<Splice> {
        vec![Splice {
            span: Span::new(decl.full_span().start, self.end_of_item_line(decl)),
            text: String::new(),
        }]
    }

    /// Append a declaration after `anchor` (or at the end of the file).
    fn append_declaration(&self, anchor: Option<&SyntaxNode>, text: &str) -> Splice {
        let nl = self.newline;
        if let Some(anchor) = anchor {
            let pos = self.end_of_item_line(anchor);
            Splice {
                span: Span::new(pos, pos),
                text: format!("{nl}{nl}{text}"),
            }
        } else {
            let pos = self.src.trim_end().len();
            let prefix = if pos == 0 {
                String::new()
            } else {
                format!("{nl}{nl}")
            };
            Splice {
                span: Span::new(pos, pos),
                text: format!("{prefix}{text}"),
            }
        }
    }

    /// The last top-level declaration of one of `kinds`, in file order.
    fn last_declaration(&self, kinds: &[K]) -> Option<&'a SyntaxNode> {
        self.root
            .child_nodes()
            .filter(|d| kinds.contains(&d.kind()))
            .last()
    }

    /// The declaration text of `decl` without the blank lines above it,
    /// but with its doc comments.
    fn declaration_text(&self, decl: &SyntaxNode) -> String {
        let start = decl.full_span().start;
        let end = self.end_of_item_line(decl);
        self.src
            .get(start..end)
            .unwrap_or_default()
            .trim_start_matches(['\n', '\r', ' ', '\t'])
            .to_owned()
    }

    // ── states ───────────────────────────────────────────────────────

    /// Plan [`EditOp::AddState`]: insert `, name` after the state `after`
    /// (or the last state) in the `states` list.
    ///
    /// Refuses a name the list already holds; a missing `states` clause or
    /// `after` state is [`EditError::NotFound`].
    fn add_state(
        &self,
        board: &str,
        name: &str,
        after: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        let states = walk::child(workflow, K::StatesClause)
            .and_then(|c| walk::child(c, K::IdentList))
            .ok_or_else(|| EditError::NotFound(format!("`states` of `{board}`")))?;
        let names = walk::names(states);
        if names.iter().any(|n| n.text == name) {
            return Err(EditError::Invalid(format!("`{name}` is already a state")));
        }
        let anchor = match after {
            Some(after) => names
                .iter()
                .find(|n| n.text == after)
                .ok_or_else(|| EditError::NotFound(format!("state `{after}`")))?,
            None => names
                .last()
                .ok_or_else(|| EditError::NotFound("a state to append after".to_owned()))?,
        };
        Ok(vec![Splice {
            span: Span::new(anchor.span.end, anchor.span.end),
            text: format!(", {}", ident(name)),
        }])
    }

    /// Plan [`EditOp::RenameState`]: rewrite `from` in the workflow's
    /// `initial`, `states`, `terminal` and alias clauses, in every
    /// transition's sources and target, and in the `state` of every seed row
    /// of `board`.
    ///
    /// [`EditError::NotFound`] when the workflow never names `from`;
    /// [`EditError::Invalid`] when it already names `to` (a rename to the
    /// same name plans nothing).
    fn rename_state(&self, board: &str, from: &str, to: &str) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        let splices = Self::state_mentions(workflow, from, to);
        if splices.is_empty() {
            return Err(EditError::NotFound(format!("state `{from}` of `{board}`")));
        }
        if from == to {
            return Ok(Vec::new());
        }
        if !Self::state_mentions(workflow, to, to).is_empty() {
            return Err(EditError::Invalid(format!(
                "state `{to}` of `{board}` exists"
            )));
        }
        let mut splices = splices;
        for seed in walk::children(self.root, K::SeedDecl) {
            for row in walk::children(seed, K::SeedRow) {
                let is_board = walk::nth_name(row, 0).is_some_and(|n| n.text == board);
                if let Some(state) = walk::name_after(row, "state") {
                    if is_board && state.text == from {
                        splices.push(replace(state.span, &ident(to)));
                    }
                }
            }
        }
        Ok(splices)
    }

    /// The renames of `from` to `to` in a workflow's `initial`, `states`,
    /// `terminal` and alias clauses and in every transition's sources and
    /// target; empty when the workflow never names `from`.
    fn state_mentions(workflow: &SyntaxNode, from: &str, to: &str) -> Vec<Splice> {
        let mut splices = Vec::new();
        for clause in workflow.child_nodes() {
            match clause.kind() {
                K::InitialClause | K::StatesClause | K::TerminalClause | K::AliasesClause => {
                    splices.extend(Self::rename_names_in(clause, from, to));
                }
                K::TransitionDecl => {
                    if let Some(list) = walk::child(clause, K::FromList) {
                        splices.extend(Self::rename_names_in(list, from, to));
                    }
                    if let Some(target) = walk::names(clause).get(1) {
                        if target.text == from {
                            splices.push(replace(target.span, &ident(to)));
                        }
                    }
                }
                _ => {}
            }
        }
        splices
    }

    /// Rename every `Name` under `node` (recursively) that reads `from`.
    fn rename_names_in(node: &SyntaxNode, from: &str, to: &str) -> Vec<Splice> {
        let mut out = Vec::new();
        collect_names(node, &mut |name: &SyntaxNode| {
            if let Some(named) = walk::name_of(name) {
                if named.text == from {
                    out.push(replace(named.span, &ident(to)));
                }
            }
        });
        out
    }

    /// Plan [`EditOp::DeleteState`]: drop `name` from the `states` and
    /// `terminal` lists and remove its alias entries.
    ///
    /// Refuses the initial state, a state any transition uses as a source or
    /// target, and the last remaining state; a `terminal` clause left empty
    /// is removed as a whole line.
    fn delete_state(&self, board: &str, name: &str) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        if walk::child(workflow, K::InitialClause)
            .and_then(|c| walk::nth_name(c, 0))
            .is_some_and(|n| n.text == name)
        {
            return Err(EditError::Invalid(format!(
                "`{name}` is the initial state of `{board}`"
            )));
        }
        for transition in walk::children(workflow, K::TransitionDecl) {
            let uses = walk::child(transition, K::FromList)
                .map(walk::list_names)
                .unwrap_or_default()
                .iter()
                .any(|n| n.text == name)
                || walk::names(transition)
                    .get(1)
                    .is_some_and(|n| n.text == name);
            if uses {
                let event = walk::nth_name(transition, 0)
                    .map(|n| n.text)
                    .unwrap_or_default();
                return Err(EditError::Invalid(format!(
                    "`{name}` is used by transition `{event}`; delete or repoint it first"
                )));
            }
        }
        let mut splices = Vec::new();
        let mut found = false;
        for clause in workflow.child_nodes() {
            match clause.kind() {
                K::StatesClause | K::TerminalClause => {
                    let Some(list) = walk::child(clause, K::IdentList) else {
                        continue;
                    };
                    let names = walk::names(list);
                    if !names.iter().any(|n| n.text == name) {
                        continue;
                    }
                    found = true;
                    if names.len() == 1 {
                        if clause.kind() == K::StatesClause {
                            return Err(EditError::Invalid(
                                "a workflow keeps at least one state".to_owned(),
                            ));
                        }
                        splices.push(self.remove_item(clause));
                    } else if let Some(splice) = Self::remove_from_list(list, name) {
                        splices.push(splice);
                    }
                }
                K::AliasesClause => {
                    let entries: Vec<&SyntaxNode> = walk::children(clause, K::AliasEntry).collect();
                    let matched: Vec<&SyntaxNode> = entries
                        .iter()
                        .copied()
                        .filter(|entry| walk::nth_name(entry, 0).is_some_and(|n| n.text == name))
                        .collect();
                    if matched.is_empty() {
                        continue;
                    }
                    if matched.len() == entries.len() {
                        splices.push(self.remove_item(clause));
                    } else {
                        for entry in matched {
                            splices.push(self.remove_item(entry));
                        }
                    }
                }
                _ => {}
            }
        }
        if !found {
            return Err(EditError::NotFound(format!("state `{name}` of `{board}`")));
        }
        Ok(splices)
    }

    /// Remove `name` from a comma list, with one neighbouring comma.
    fn remove_from_list(list: &SyntaxNode, name: &str) -> Option<Splice> {
        let children = list.children();
        let position = children.iter().position(|c| match c {
            Element::Node(n) => walk::name_of(n).is_some_and(|named| named.text == name),
            Element::Token(_) => false,
        })?;
        let item = children.get(position)?;
        let next_comma = children.get(position + 1).and_then(|c| match c {
            Element::Token(t) if t.is_punct(",") => Some(t),
            _ => None,
        });
        let prev_comma = position
            .checked_sub(1)
            .and_then(|i| children.get(i))
            .and_then(|c| match c {
                Element::Token(t) if t.is_punct(",") => Some(t),
                _ => None,
            });
        let span = if let Some(next) = next_comma {
            // `A, B` → drop `A, ` up to the following name's own text.
            let following = children
                .get(position + 2)
                .map_or(next.span.end, |c| c.span().start);
            Span::new(item.span().start, following)
        } else {
            let prev = prev_comma?;
            Span::new(prev.span.start, item.span().end)
        };
        Some(Splice {
            span,
            text: String::new(),
        })
    }

    // ── transitions ──────────────────────────────────────────────────

    /// Plan [`EditOp::AddTransition`]: insert `event: from, … -> to` as a
    /// new line after the last declaration of `after`, or after the last
    /// transition or workflow clause, or as the first line of an empty
    /// workflow body.
    fn add_transition(
        &self,
        board: &str,
        event: &str,
        from: &[String],
        to: &str,
        after: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        let line = format!(
            "{}: {} -> {}",
            ident(event),
            from.iter().map(|f| ident(f)).collect::<Vec<_>>().join(", "),
            ident(to)
        );
        let anchor = match after {
            Some(after) => self.transitions(board, after)?.last().copied(),
            None => workflow
                .child_nodes()
                .filter(|n| {
                    matches!(
                        n.kind(),
                        K::TransitionDecl
                            | K::IdempotencyClause
                            | K::GuaranteeClause
                            | K::TerminalClause
                            | K::StatesClause
                            | K::InitialClause
                    )
                })
                .last(),
        };
        match anchor {
            Some(anchor) => Ok(vec![self.insert_line_after(anchor, &line)]),
            None => Ok(vec![self.insert_first_in_body(workflow, &line)?]),
        }
    }

    /// Plan [`EditOp::RepointTransition`]: replace the source list and/or
    /// the target of every declaration of `event`. A `None` part is left
    /// as it is.
    fn repoint_transition(
        &self,
        board: &str,
        event: &str,
        from: Option<&[String]>,
        to: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        let mut splices = Vec::new();
        for transition in self.transitions(board, event)? {
            if let Some(from) = from {
                let list = walk::child(transition, K::FromList)
                    .ok_or_else(|| EditError::NotFound("source states".to_owned()))?;
                splices.push(replace(
                    list.span(),
                    &from.iter().map(|f| ident(f)).collect::<Vec<_>>().join(", "),
                ));
            }
            if let Some(to) = to {
                let target = walk::names(transition)
                    .get(1)
                    .cloned()
                    .ok_or_else(|| EditError::NotFound("target state".to_owned()))?;
                splices.push(replace(target.span, &ident(to)));
            }
        }
        Ok(splices)
    }

    /// Plan [`EditOp::DeleteTransition`]: remove every declaration line of `event`.
    fn delete_transition(&self, board: &str, event: &str) -> Result<Vec<Splice>, EditError> {
        Ok(self
            .transitions(board, event)?
            .into_iter()
            .map(|t| self.remove_item(t))
            .collect())
    }

    /// Plan [`EditOp::SetGuard`]: replace, add after the target state, or
    /// (for [`GuardOp::Clear`]) remove the guard clause of every declaration
    /// of `event`.
    ///
    /// A `when` expression is inserted as written; a malformed one is caught
    /// when [`super::edit`] re-parses the result.
    fn set_guard(
        &self,
        board: &str,
        event: &str,
        guard: &GuardOp,
    ) -> Result<Vec<Splice>, EditError> {
        let text = match guard {
            GuardOp::Requires { fields } => format!(
                "requires {}",
                fields
                    .iter()
                    .map(|f| ident(f))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            GuardOp::When { expr } => format!("when {expr}"),
            GuardOp::Clear => String::new(),
        };
        let mut splices = Vec::new();
        for transition in self.transitions(board, event)? {
            let target = walk::names(transition)
                .get(1)
                .cloned()
                .ok_or_else(|| EditError::NotFound("target state".to_owned()))?;
            match (walk::child(transition, K::GuardClause), text.is_empty()) {
                (Some(existing), true) => splices.push(Splice {
                    span: Span::new(target.span.end, existing.span().end),
                    text: String::new(),
                }),
                (Some(existing), false) => splices.push(replace(existing.span(), &text)),
                (None, true) => {}
                (None, false) => splices.push(Splice {
                    span: Span::new(target.span.end, target.span.end),
                    text: format!(" {text}"),
                }),
            }
        }
        Ok(splices)
    }

    /// Plan [`EditOp::AddEffect`]: append a `do …` line (the `do` is added
    /// when `line` omits it) after the last effect of the first declaration
    /// of `event`, opening a `{ … }` effect block when the transition has
    /// none.
    fn add_effect(&self, board: &str, event: &str, line: &str) -> Result<Vec<Splice>, EditError> {
        let line = if line.trim_start().starts_with("do ") {
            line.trim().to_owned()
        } else {
            format!("do {}", line.trim())
        };
        let transition = self
            .transitions(board, event)?
            .first()
            .copied()
            .ok_or_else(|| EditError::NotFound(format!("transition `{event}`")))?;
        if let Some(block) = walk::child(transition, K::EffectBlock) {
            return match walk::children(block, K::EffectStmt).last() {
                Some(last) => Ok(vec![self.insert_line_after(last, &line)]),
                None => Ok(vec![self.insert_first_in_body(block, &line)?]),
            };
        }
        let pos = transition.span().end;
        let indent = self.indent_of(transition);
        let nl = self.newline;
        Ok(vec![Splice {
            span: Span::new(pos, pos),
            text: format!(" {{{nl}{indent}  {line}{nl}{indent}}}"),
        }])
    }

    /// Plan [`EditOp::RemoveEffect`]: remove the `index`-th `do` line of the
    /// first declaration of `event`; an index past the end is
    /// [`EditError::NotFound`].
    fn remove_effect(
        &self,
        board: &str,
        event: &str,
        index: usize,
    ) -> Result<Vec<Splice>, EditError> {
        let transition = self
            .transitions(board, event)?
            .first()
            .copied()
            .ok_or_else(|| EditError::NotFound(format!("transition `{event}`")))?;
        let stmt = walk::child(transition, K::EffectBlock)
            .and_then(|block| walk::children(block, K::EffectStmt).nth(index))
            .ok_or_else(|| EditError::NotFound(format!("effect {index} of `{event}`")))?;
        Ok(vec![self.remove_item(stmt)])
    }

    /// The `do` statements of the first declaration of `event`, in source
    /// order; empty when the transition has no effect block.
    fn effect_stmts(&self, board: &str, event: &str) -> Result<Vec<&'a SyntaxNode>, EditError> {
        let transition = self
            .transitions(board, event)?
            .first()
            .copied()
            .ok_or_else(|| EditError::NotFound(format!("transition `{event}`")))?;
        Ok(walk::child(transition, K::EffectBlock)
            .map(|block| walk::children(block, K::EffectStmt).collect())
            .unwrap_or_default())
    }

    /// `to` is the index in the final list. `from == to` plans nothing.
    /// An index past the end is [`EditError::NotFound`], so the file is unchanged.
    fn move_effect(
        &self,
        board: &str,
        event: &str,
        from: usize,
        to: usize,
    ) -> Result<Vec<Splice>, EditError> {
        let effects = self.effect_stmts(board, event)?;
        if let Some(index) = [from, to].into_iter().find(|i| *i >= effects.len()) {
            return Err(EditError::NotFound(format!("effect {index} of `{event}`")));
        }
        if from == to {
            return Ok(Vec::new());
        }
        let Some(moving) = effects.get(from).copied() else {
            return Err(EditError::NotFound(format!("effect {from} of `{event}`")));
        };
        let text = self.item_text(moving);
        let mut splices = vec![self.remove_item(moving)];
        let remaining: Vec<&SyntaxNode> = effects
            .iter()
            .copied()
            .filter(|stmt| !std::ptr::eq(*stmt, moving))
            .collect();
        if let Some(anchor) = remaining.get(to) {
            splices.push(self.insert_line_before(anchor, &text));
        } else {
            let last = remaining
                .last()
                .ok_or_else(|| EditError::Invalid("no other effect".to_owned()))?;
            splices.push(self.insert_line_after(last, &text));
        }
        Ok(splices)
    }

    /// Plan [`EditOp::AddScript`]: append `script <name> <kind> [using …]
    /// js """<source>"""` after the last script (or the `app` clause).
    ///
    /// Grants print as `using sdk …` when every grant is `sdk:`-prefixed and
    /// as `using db …` when none is. Refuses a grant list that mixes the
    /// two (a script has one clause), a name that is not a script name (see
    /// [`is_script_name`]), an unknown kind, and a name another script
    /// already has. Any source is written: one containing `"""` gets a
    /// hashed raw string (`#"""…"""#`, see [`raw_quote`]).
    fn add_script(
        &self,
        name: &str,
        kind: &str,
        grants: &[String],
        source: &str,
    ) -> Result<Vec<Splice>, EditError> {
        if !is_script_name(name) {
            return Err(EditError::Invalid(format!("`{name}` is not a script name")));
        }
        if !matches!(
            kind,
            "guard" | "action" | "compute" | "process" | "component"
        ) {
            return Err(EditError::Invalid(format!("`{kind}` is not a script kind")));
        }
        if self.declaration(K::ScriptDecl, name, "script").is_ok() {
            return Err(EditError::Invalid(format!("script `{name}` exists")));
        }
        let sdk = grants.iter().filter(|g| g.starts_with("sdk:")).count();
        if sdk != 0 && sdk != grants.len() {
            return Err(EditError::Invalid(
                "a script's grants are all `sdk:` grants or all `db` grants, not a mix".to_owned(),
            ));
        }
        let grants_src = if grants.is_empty() {
            String::new()
        } else {
            let words: Vec<&str> = grants
                .iter()
                .map(|g| g.strip_prefix("sdk:").unwrap_or(g.as_str()))
                .collect();
            format!(
                " using {} {}",
                if sdk == 0 { "db" } else { "sdk" },
                words.join(", ")
            )
        };
        let line = format!(
            "script {} {kind}{grants_src} js {}",
            ident(name),
            raw_quote(source)
        );
        let anchor = self.last_declaration(&[K::ScriptDecl, K::AppDecl]);
        Ok(vec![self.append_declaration(anchor, &line)])
    }

    /// The `do` lines of the first declaration of `event` on `board`, with
    /// their verb and their text as written; backs [`super::transition_effects`].
    pub(crate) fn transition_effects(
        &self,
        board: &str,
        event: &str,
    ) -> Result<Vec<super::EffectLine>, EditError> {
        Ok(self
            .effect_stmts(board, event)?
            .into_iter()
            .enumerate()
            .map(|(index, stmt)| super::EffectLine {
                index,
                verb: walk::token_after(stmt, "do")
                    .map(|t| t.name().to_owned())
                    .unwrap_or_default(),
                line: self.item_text(stmt).trim().to_owned(),
            })
            .collect())
    }

    // ── entities and fields ──────────────────────────────────────────

    /// Plan [`EditOp::AddEntity`]: append `entity <name> {}` after entity
    /// `after`, else after the last entity (or the `app` clause, or at the
    /// end of the file). Refuses a name that is already an entity.
    fn add_entity(&self, name: &str, after: Option<&str>) -> Result<Vec<Splice>, EditError> {
        if self.entity(name).is_ok() {
            return Err(EditError::Invalid(format!("entity `{name}` exists")));
        }
        let anchor = match after {
            Some(after) => Some(self.entity(after)?),
            None => self.last_declaration(&[K::EntityDecl, K::AppDecl]),
        };
        Ok(vec![self.append_declaration(
            anchor,
            &format!("entity {} {{}}", ident(name)),
        )])
    }

    /// Plan [`EditOp::RenameEntity`]: rewrite every place the document names
    /// entity `from` — its declaration, contributions, data and bridge
    /// declarations, seed rows, query `from` and rollup clauses, page kinds,
    /// `list`/`board`/`related` blocks over the entity, entity-naming
    /// effects (`append`, `update`, `delete`, `transition`, `spawn`),
    /// `ref` field types and aggregate paths.
    ///
    /// A bridge's paired entity is renamed only when it is a bare name (this
    /// app's own); `app.Entity` names another listing's entity. A new name
    /// another entity already has is [`EditError::Invalid`]; a rename to the
    /// same name plans nothing.
    fn rename_entity(&self, from: &str, to: &str) -> Result<Vec<Splice>, EditError> {
        self.entity(from)?;
        if from == to {
            return Ok(Vec::new());
        }
        if self.entity(to).is_ok() {
            return Err(EditError::Invalid(format!("entity `{to}` exists")));
        }
        let mut splices = Vec::new();
        visit(self.root, &mut |node: &SyntaxNode| {
            let names = walk::names(node);
            let first = names.first();
            let hit = |named: &walk::Named| named.text == from;
            match node.kind() {
                K::EntityDecl
                | K::ContributeDecl
                | K::DataDecl
                | K::SeedRow
                | K::FromClause
                | K::RollupClause => {
                    if let Some(named) = first.filter(|n| hit(n)) {
                        splices.push(replace(named.span, &ident(to)));
                    }
                }
                K::BridgeDecl => {
                    if let Some(named) = first.filter(|n| hit(n)) {
                        splices.push(replace(named.span, &ident(to)));
                    }
                    // The paired entity too, when it is this app's own: a
                    // bare name. `app.Entity` names another listing's entity.
                    if let Some(path) = walk::child(node, K::Path) {
                        if let [segment] = walk::path_segments(path).as_slice() {
                            if segment.text == from {
                                splices.push(replace(segment.span, &ident(to)));
                            }
                        }
                    }
                }
                K::PageKind => {
                    if let Some(named) = first.filter(|n| hit(n)) {
                        splices.push(replace(named.span, &ident(to)));
                    }
                }
                K::BlockDecl => {
                    let head = walk::first_word(node).map(|t| t.name().to_owned());
                    if matches!(head.as_deref(), Some("list" | "board" | "related"))
                        && !walk::has_word(node, "from")
                    {
                        if let Some(named) = first.filter(|n| hit(n)) {
                            splices.push(replace(named.span, &ident(to)));
                        }
                    }
                }
                K::EffectStmt => {
                    let verb = walk::token_after(node, "do").map(|t| t.name().to_owned());
                    if matches!(
                        verb.as_deref(),
                        Some("append" | "update" | "delete" | "transition" | "spawn")
                    ) {
                        if let Some(named) = first.filter(|n| hit(n)) {
                            splices.push(replace(named.span, &ident(to)));
                        }
                    }
                }
                K::TypeRef if walk::has_word(node, "ref") => {
                    if let Some(named) = first.filter(|n| hit(n)) {
                        splices.push(replace(named.span, &ident(to)));
                    }
                }
                K::AggExpr => {
                    if let Some(path) = walk::child(node, K::Path) {
                        if let Some(segment) = walk::path_segments(path).first() {
                            if segment.text == from {
                                splices.push(replace(segment.span, &ident(to)));
                            }
                        }
                    }
                }
                _ => {}
            }
        });
        Ok(splices)
    }

    /// Plan [`EditOp::AddField`]: insert the field line (trimmed) after field
    /// `after`, else after the last field, else as the first line of the
    /// entity body.
    fn add_field(
        &self,
        entity: &str,
        line: &str,
        after: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.entity(entity)?;
        let fields: Vec<&SyntaxNode> = walk::children(decl, K::FieldDecl).collect();
        let anchor = match after {
            Some(after) => Some(
                *fields
                    .iter()
                    .find(|f| walk::nth_name(f, 0).is_some_and(|n| n.text == after))
                    .ok_or_else(|| EditError::NotFound(format!("field `{after}`")))?,
            ),
            None => fields.last().copied(),
        };
        match anchor {
            Some(anchor) => Ok(vec![self.insert_line_after(anchor, line.trim())]),
            None => Ok(vec![self.insert_first_in_body(decl, line.trim())?]),
        }
    }

    // ── pages and blocks ─────────────────────────────────────────────

    /// The `FieldDecl` of `name` under `entity`.
    fn field_decl(&self, entity: &str, name: &str) -> Result<&'a SyntaxNode, EditError> {
        walk::children(self.entity(entity)?, K::FieldDecl)
            .find(|f| walk::nth_name(f, 0).is_some_and(|n| n.text == name))
            .ok_or_else(|| EditError::NotFound(format!("field `{name}` of `{entity}`")))
    }

    /// Plan [`EditOp::RenameField`]: rewrite the field's declaration and
    /// every reference [`Self::field_sites`] attributes to `entity`.
    ///
    /// Refuses (through [`Self::refuse_unattributed_board`]) while a board
    /// the source cannot attribute lists the field and `boards` does not
    /// claim it.
    fn rename_field(
        &self,
        entity: &str,
        from: &str,
        to: &str,
        boards: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.field_decl(entity, from)?;
        self.refuse_unattributed_board(from, boards)?;
        let declared = walk::nth_name(decl, 0)
            .ok_or_else(|| EditError::NotFound(format!("field `{from}` of `{entity}`")))?;
        let mut splices = vec![replace(declared.span, &ident(to))];
        splices.extend(
            self.field_sites(entity, from, boards)
                .into_iter()
                .map(|span| replace(span, &ident(to))),
        );
        Ok(splices)
    }

    /// Plan [`EditOp::DeleteField`]: remove the field's line.
    ///
    /// Refuses while any site still references the field (a silently
    /// stripped guard is worse than a refused edit), while an unattributed
    /// board lists it, and when it is the entity's only field. Seed rows do
    /// not count: they are example records, so the field's values go with it.
    fn delete_field(
        &self,
        entity: &str,
        name: &str,
        boards: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.field_decl(entity, name)?;
        self.refuse_unattributed_board(name, boards)?;
        // A delete that silently strips a guard is worse than a refused
        // edit, so anything still naming the field stops it — the rule
        // `delete_state` follows for a state a transition still uses.
        let uses = self.field_uses(entity, name, boards);
        if !uses.is_empty() {
            return Err(EditError::Invalid(format!(
                "field `{name}` of `{entity}` is still used by {}; remove those uses first",
                uses.join(", ")
            )));
        }
        if walk::children(self.entity(entity)?, K::FieldDecl).count() == 1 {
            return Err(EditError::Invalid(format!(
                "`{entity}` keeps at least one field"
            )));
        }
        let mut splices: Vec<Splice> = self
            .seed_members(entity, name)
            .into_iter()
            .map(|member| self.remove_member(member))
            .collect();
        splices.push(self.remove_item(decl));
        Ok(splices)
    }

    /// Where the document uses `field` of `entity`, in words, once each:
    /// "the workflow of `lease`", "page `leases`", "query `expiring`".
    /// Seed rows are left out; [`Self::delete_field`] clears those itself.
    pub(super) fn field_uses(&self, entity: &str, field: &str, boards: &[String]) -> Vec<String> {
        let seeded: Vec<Span> = walk::children(self.root, K::SeedDecl)
            .map(SyntaxNode::span)
            .collect();
        let mut uses: Vec<String> = Vec::new();
        for site in self.field_sites(entity, field, boards) {
            let holds = |span: Span| span.start <= site.start && site.end <= span.end;
            if seeded.iter().any(|s| holds(*s)) {
                continue;
            }
            let named = |kind: K, what: &str| {
                walk::children(self.root, kind)
                    .find(|n| holds(n.span()))
                    .and_then(|n| walk::nth_name(n, 0))
                    .map(|n| format!("{what} `{}`", n.text))
            };
            let place = named(K::PageDecl, "page")
                .or_else(|| named(K::QueryDecl, "query"))
                .unwrap_or_else(|| format!("the workflow of `{entity}`"));
            if !uses.contains(&place) {
                uses.push(place);
            }
        }
        uses
    }

    /// The members of `entity`'s seed rows that give `field` a value. A key
    /// nested inside a value is part of that value, not this field.
    fn seed_members(&self, entity: &str, field: &str) -> Vec<&'a SyntaxNode> {
        walk::children(self.root, K::SeedDecl)
            .flat_map(|seed| walk::children(seed, K::SeedRow))
            .filter(|row| walk::nth_name(row, 0).is_some_and(|n| n.text == entity))
            .filter_map(|row| walk::child(row, K::ObjectLit))
            .flat_map(|object| walk::children(object, K::ObjectMember))
            .filter(|m| walk::first_word(m).is_some_and(|t| t.name() == field))
            .collect()
    }

    /// Remove `key: value` with the comma that separates it, and its whole
    /// line when nothing else is on it.
    fn remove_member(&self, member: &SyntaxNode) -> Splice {
        let blank = |c: char| c == ' ' || c == '\t';
        let Span { mut start, mut end } = member.span();
        let rest = self.src.get(end..).unwrap_or_default();
        let after = rest.trim_start();
        if after.starts_with(',') {
            end += rest.len() - after.len() + 1;
            let line = self.line_start(start);
            let alone = self
                .src
                .get(line..start)
                .is_some_and(|s| s.chars().all(blank));
            let tail = self.src.get(end..).unwrap_or_default();
            let next = tail.trim_start_matches(blank);
            end += tail.len() - next.len();
            if alone && next.starts_with(self.newline) {
                start = line;
                end += self.newline.len();
            }
        } else if let Some(before) = self.src.get(..start) {
            // The last member: the comma to drop is the one before it.
            if let Some(kept) = before.trim_end().strip_suffix(',') {
                start = kept.len();
            }
        }
        Splice {
            span: Span::new(start, end),
            text: String::new(),
        }
    }

    /// Refuse when a board summary names the field and the caller has not
    /// said which entity that board belongs to.
    ///
    /// The alternative is to rewrite it anyway (and corrupt an unrelated
    /// entity that shares a field name) or to skip it (and leave a summary
    /// naming a field that no longer exists). Both are silent; this is not.
    fn refuse_unattributed_board(&self, field: &str, boards: &[String]) -> Result<(), EditError> {
        let entities: Vec<String> = walk::children(self.root, K::EntityDecl)
            .filter_map(|e| walk::nth_name(e, 0).map(|n| n.text))
            .collect();
        let mut seen: Vec<String> = Vec::new();
        visit(self.root, &mut |node: &SyntaxNode| {
            if node.kind() != K::BlockDecl
                || walk::first_word(node).map(Token::name) != Some("board")
            {
                return;
            }
            let Some(board) = walk::nth_name(node, 0) else {
                return;
            };
            // A board named after an entity belongs to it — that is the
            // convention a tenant-authored document follows, and the one
            // `rename_entity` already relies on. Only a board that names no
            // entity at all is the asset-named case the caller must resolve.
            if entities.contains(&board.text)
                || boards.contains(&board.text)
                || seen.contains(&board.text)
            {
                return;
            }
            if Self::ident_list_names(node).iter().any(|n| n.text == field) {
                seen.push(board.text.clone());
            }
        });
        if seen.is_empty() {
            return Ok(());
        }
        Err(EditError::Invalid(format!(
            "board `{}` lists `{field}`, and the source does not say which entity that board \
             belongs to; pass it in `boards` to rewrite it",
            seen.join("`, `")
        )))
    }

    /// Every span that *references* `field` as a field of `entity`, the
    /// declaration excluded.
    ///
    /// Scoping is the whole difficulty: a bare field name means nothing on
    /// its own — half the entities in a document have a `name` — so a site
    /// counts only where the source says which entity it is about. That is
    /// the entity's own body (its workflow's guards, expressions and
    /// effects), a seed row that names the entity, a list or detail page
    /// bound to it, a query selecting from it, and a board the caller has
    /// attributed to it.
    fn field_sites(&self, entity: &str, field: &str, boards: &[String]) -> Vec<Span> {
        let mut spans = Vec::new();
        let Ok(decl) = self.entity(entity) else {
            return spans;
        };

        // 1. The entity's own workflow: `requires f`, `when this.f = …`,
        //    and an effect's assignment target. Nested inside the entity
        //    declaration, so the scoping is structural.
        if let Some(workflow) = walk::child(decl, K::WorkflowDecl) {
            visit(workflow, &mut |node: &SyntaxNode| match node.kind() {
                K::GuardClause => spans.extend(
                    walk::list_names(node)
                        .into_iter()
                        .filter(|n| n.text == field)
                        .map(|n| n.span),
                ),
                K::FieldRef => {
                    if let Some(span) = Self::field_ref_span(node, field) {
                        spans.push(span);
                    }
                }
                _ => {}
            });
        }

        // 2. Seed rows of this entity: `entity { field: value, … }`.
        for seed in walk::children(self.root, K::SeedDecl) {
            for row in walk::children(seed, K::SeedRow) {
                if walk::nth_name(row, 0).is_none_or(|n| n.text != entity) {
                    continue;
                }
                spans.extend(Self::member_key_spans(row, field));
            }
        }

        // 3. Pages: a list or related block over this entity, the `field`
        //    blocks of a detail page bound to it, and a board of its own.
        //    Blocks nest (a `field` sits inside a `section`), so this walks
        //    the page rather than only its direct children.
        for page in walk::children(self.root, K::PageDecl) {
            let detail_of = walk::child(page, K::PageKind)
                .filter(|k| walk::has_word(k, "detail"))
                .and_then(|k| walk::nth_name(k, 0))
                .map(|n| n.text);
            let on_detail = detail_of.as_deref() == Some(entity);
            visit(page, &mut |block: &SyntaxNode| {
                if block.kind() != K::BlockDecl {
                    return;
                }
                let head = walk::first_word(block).map(Token::name);
                let named = walk::nth_name(block, 0);
                let scoped = match head {
                    Some("list" | "related") => named.as_ref().is_some_and(|n| n.text == entity),
                    Some("board") => named
                        .as_ref()
                        .is_some_and(|n| n.text == entity || boards.contains(&n.text)),
                    Some("field") => {
                        if on_detail {
                            if let Some(n) = named.as_ref().filter(|n| n.text == field) {
                                spans.push(n.span);
                            }
                        }
                        false
                    }
                    _ => false,
                };
                if !scoped {
                    return;
                }
                spans.extend(
                    Self::ident_list_names(block)
                        .into_iter()
                        .filter(|n| n.text == field)
                        .map(|n| n.span),
                );
                // `sort <field> asc` names one field outside the list.
                if let Some(sort) = walk::name_after(block, "sort").filter(|n| n.text == field) {
                    spans.push(sort.span);
                }
            });
        }

        // 4. Queries selecting from this entity.
        for query in walk::children(self.root, K::QueryDecl) {
            let from_entity = walk::child(query, K::SelectBody)
                .and_then(|b| walk::child(b, K::FromClause))
                .or_else(|| walk::child(query, K::FromClause))
                .and_then(|c| walk::nth_name(c, 0))
                .map(|n| n.text);
            if from_entity.as_deref() != Some(entity) {
                continue;
            }
            visit(query, &mut |node: &SyntaxNode| match node.kind() {
                K::FieldRef => {
                    if let Some(span) = Self::field_ref_span(node, field) {
                        spans.push(span);
                    }
                }
                // `select company from …` — a projection names a field
                // directly rather than through an expression.
                K::Projection => spans.extend(
                    walk::names(node)
                        .into_iter()
                        .filter(|n| n.text == field)
                        .map(|n| n.span),
                ),
                _ => {}
            });
        }

        spans.sort_by_key(|s| s.start);
        spans.dedup_by_key(|s| s.start);
        spans
    }

    /// The span a `FieldRef` gives `field`, if it names it.
    ///
    /// A `FieldRef` holds raw tokens rather than `Name` nodes: `this . total`
    /// or a bare `total`. The field is the segment after `this`/`me`, or the
    /// first segment when there is no receiver — never a later one, so
    /// `this.address.city` names `address`.
    fn field_ref_span(node: &SyntaxNode, field: &str) -> Option<Span> {
        let words: Vec<&Token> = walk::tokens(node).filter(|t| t.is_wordlike()).collect();
        let first = words.first()?;
        let target = match first.name() {
            "this" | "me" => words.get(1)?,
            _ => first,
        };
        (target.name() == field).then_some(target.span)
    }

    /// The `key` spans of an object body under `node` whose key is `field`.
    ///
    /// An `ObjectMember`'s key is a bumped token rather than a `Name` node,
    /// so this reads the token.
    fn member_key_spans(node: &SyntaxNode, field: &str) -> Vec<Span> {
        let mut spans = Vec::new();
        visit(node, &mut |n: &SyntaxNode| {
            if n.kind() != K::ObjectMember {
                return;
            }
            if let Some(key) = walk::first_word(n).filter(|t| t.name() == field) {
                spans.push(key.span);
            }
        });
        spans
    }

    /// Every name of every `IdentList` under `node`, at any depth — a
    /// block's `columns [ … ]` and `summary [ … ]` sit under an argument
    /// rather than directly under the block.
    fn ident_list_names(node: &SyntaxNode) -> Vec<walk::Named> {
        let mut out = Vec::new();
        visit(node, &mut |n: &SyntaxNode| {
            if n.kind() == K::IdentList {
                out.extend(walk::names(n));
            }
        });
        out
    }

    /// Plan [`EditOp::AddPage`]: append `page <slug> ["title"] <kind>
    /// [<entity>] {}` after the last page (or entity, or `app` clause).
    /// `kind` is inserted as written. Refuses a slug already in use.
    fn add_page(
        &self,
        slug: &str,
        kind: &str,
        title: Option<&str>,
        entity: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        if self.page(slug).is_ok() {
            return Err(EditError::Invalid(format!("page `{slug}` exists")));
        }
        let title = title.map_or_else(String::new, |t| format!(" {}", crate::expr::quote(t)));
        let entity = entity.map_or_else(String::new, |e| format!(" {}", ident(e)));
        let text = format!("page {}{title} {}{entity} {{}}", ident(slug), kind.trim());
        let anchor = self.last_declaration(&[K::PageDecl, K::EntityDecl, K::AppDecl]);
        Ok(vec![self.append_declaration(anchor, &text)])
    }

    /// Plan [`EditOp::MovePage`]: delete the page's declaration (with its
    /// comments) and re-insert its text before page `before`, or after the
    /// last other page. Moving a page before itself plans nothing; moving
    /// the only page last is [`EditError::Invalid`].
    fn move_page(&self, slug: &str, before: Option<&str>) -> Result<Vec<Splice>, EditError> {
        let page = self.page(slug)?;
        let text = self.declaration_text(page);
        let mut splices = self.delete_declaration(page);
        let nl = self.newline;
        if let Some(before) = before {
            let target = self.page(before)?;
            if std::ptr::eq(target, page) {
                return Ok(Vec::new());
            }
            let pos = target.full_span().start;
            splices.push(Splice {
                span: Span::new(pos, pos),
                text: format!("{nl}{nl}{text}"),
            });
        } else {
            let last = walk::children(self.root, K::PageDecl)
                .filter(|p| !std::ptr::eq(*p, page))
                .last()
                .ok_or_else(|| EditError::Invalid("no other page to move after".to_owned()))?;
            splices.push(self.append_declaration(Some(last), &text));
        }
        Ok(splices)
    }

    /// Plan [`EditOp::AddBlock`]: insert the block line before the block now
    /// at `index`, or after the last block when `index` is `None` or past
    /// the end, or as the first line of an empty page body.
    fn add_block(
        &self,
        page: &str,
        line: &str,
        index: Option<usize>,
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.page(page)?;
        let blocks = self.blocks(page)?;
        let line = line.trim();
        match index {
            Some(index) if index < blocks.len() => {
                let anchor = blocks
                    .get(index)
                    .copied()
                    .ok_or_else(|| EditError::NotFound(format!("block {index}")))?;
                Ok(vec![self.insert_line_before(anchor, line)])
            }
            _ => match blocks.last() {
                Some(last) => Ok(vec![self.insert_line_after(last, line)]),
                None => Ok(vec![self.insert_first_in_body(decl, line)?]),
            },
        }
    }

    /// Plan [`EditOp::SetBlockConfigKey`] on a generic or `json` block; a
    /// sugar block is [`EditError::Unsupported`] since its config is spread
    /// over option words rather than a JSON object.
    fn set_block_config_key(
        &self,
        page: &str,
        index: usize,
        key: &str,
        value: &serde_json::Value,
    ) -> Result<Vec<Splice>, EditError> {
        let block = self.block(page, index)?;
        if block.kind() == K::BlockDecl {
            return Err(EditError::Unsupported(
                "a sugar block; rewrite it as `block <type> { … }` first".to_owned(),
            ));
        }
        Self::set_generic_member(block, key, value)
    }

    /// Plan [`EditOp::MoveBlock`]: remove the block line at `from` and
    /// re-insert its text before the block that will follow it, so `to` is
    /// its index in the final list; `from == to` plans nothing.
    fn move_block(&self, page: &str, from: usize, to: usize) -> Result<Vec<Splice>, EditError> {
        let blocks = self.blocks(page)?;
        let moving = blocks
            .get(from)
            .copied()
            .ok_or_else(|| EditError::NotFound(format!("block {from} of `{page}`")))?;
        if from == to {
            return Ok(Vec::new());
        }
        let text = self.item_text(moving);
        let mut splices = vec![self.remove_item(moving)];
        let remaining: Vec<&SyntaxNode> = blocks
            .iter()
            .copied()
            .filter(|b| !std::ptr::eq(*b, moving))
            .collect();
        if let Some(anchor) = remaining.get(to) {
            splices.push(self.insert_line_before(anchor, &text));
        } else {
            let last = remaining
                .last()
                .ok_or_else(|| EditError::Invalid("no other block".to_owned()))?;
            splices.push(self.insert_line_after(last, &text));
        }
        Ok(splices)
    }

    /// A body item's own text, from its first byte to the end of its line.
    fn item_text(&self, item: &SyntaxNode) -> String {
        let end = self.end_of_item_line(item);
        self.src
            .get(item.span().start..end)
            .unwrap_or_default()
            .trim_end()
            .to_owned()
    }

    /// Plan [`EditOp::SetNav`]: replace the text between the `nav` list's
    /// brackets, or append `nav [ … ]` after the last page (or entity, or
    /// `app` clause) when the document has none. Slugs are not checked
    /// against the declared pages.
    fn set_nav(&self, slugs: &[String]) -> Result<Vec<Splice>, EditError> {
        let list = slugs
            .iter()
            .map(|s| ident(s))
            .collect::<Vec<_>>()
            .join(", ");
        if let Some(nav) = walk::child(self.root, K::NavDecl) {
            let open = walk::tokens(nav)
                .find(|t| t.is_punct("["))
                .ok_or_else(|| EditError::NotFound("`[` of nav".to_owned()))?;
            let close = walk::tokens(nav)
                .find(|t| t.is_punct("]"))
                .ok_or_else(|| EditError::NotFound("`]` of nav".to_owned()))?;
            Ok(vec![replace(
                Span::new(open.span.end, close.span.start),
                &list,
            )])
        } else {
            let anchor = self.last_declaration(&[K::PageDecl, K::EntityDecl, K::AppDecl]);
            Ok(vec![
                self.append_declaration(anchor, &format!("nav [{list}]"))
            ])
        }
    }

    // ── seed, queries, scripts ───────────────────────────────────────

    /// Plan [`EditOp::AddSeedRow`]: insert the row after the last row or
    /// job of the first `seed` block, or create `seed demo { … }` at the end
    /// of the file when there is none. A seed read from a sidecar file
    /// (`seed … from "…"`) is [`EditError::Unsupported`].
    fn add_seed_row(&self, line: &str) -> Result<Vec<Splice>, EditError> {
        let line = line.trim();
        if let Some(seed) = walk::child(self.root, K::SeedDecl) {
            if walk::has_word(seed, "from") {
                return Err(EditError::Unsupported(
                    "a seed that lives in a sidecar file".to_owned(),
                ));
            }
            let rows: Vec<&SyntaxNode> = seed
                .child_nodes()
                .filter(|n| matches!(n.kind(), K::SeedRow | K::SeedJob))
                .collect();
            match rows.last() {
                Some(last) => Ok(vec![self.insert_line_after(last, line)]),
                None => Ok(vec![self.insert_first_in_body(seed, line)?]),
            }
        } else {
            let nl = self.newline;
            let anchor = self.root.child_nodes().last();
            Ok(vec![self.append_declaration(
                anchor,
                &format!("seed demo {{{nl}  {line}{nl}}}"),
            )])
        }
    }

    /// Plan [`EditOp::AddQuery`]: append the declaration (trimmed, inserted
    /// as written) after the last query, or after the last declaration of
    /// any kind.
    fn add_query(&self, source: &str) -> Vec<Splice> {
        let anchor = self
            .last_declaration(&[K::QueryDecl])
            .or_else(|| self.root.child_nodes().last());
        vec![self.append_declaration(anchor, source.trim())]
    }

    /// Plan [`EditOp::RenameQuery`]: rewrite the query's name and every
    /// `… from <query>` block that reads it. A new name another query
    /// already has is [`EditError::Invalid`]; a rename to the same name
    /// plans nothing.
    fn rename_query(&self, from: &str, to: &str) -> Result<Vec<Splice>, EditError> {
        let decl = self.query(from)?;
        if from == to {
            return Ok(Vec::new());
        }
        if self.query(to).is_ok() {
            return Err(EditError::Invalid(format!("query `{to}` exists")));
        }
        let mut splices = Vec::new();
        if let Some(name) = walk::nth_name(decl, 0) {
            splices.push(replace(name.span, &ident(to)));
        }
        visit(self.root, &mut |node: &SyntaxNode| {
            if node.kind() == K::BlockDecl && walk::has_word(node, "from") {
                if let Some(name) = walk::name_after(node, "from") {
                    if name.text == from {
                        splices.push(replace(name.span, &ident(to)));
                    }
                }
            }
        });
        Ok(splices)
    }

    /// Plan [`EditOp::SetScriptGrants`]: replace the script's grant list with
    /// `using db <grants>`, add it after the declaration, or remove it (with
    /// the space before it) when `grants` is empty. Grant words are written
    /// as given.
    fn set_script_grants(&self, script: &str, grants: &[String]) -> Result<Vec<Splice>, EditError> {
        let decl = self.declaration(K::ScriptDecl, script, "script")?;
        let text = if grants.is_empty() {
            String::new()
        } else {
            format!("using db {}", grants.join(", "))
        };
        match (walk::child(decl, K::GrantList), text.is_empty()) {
            (Some(list), true) => {
                let start = list
                    .first_token()
                    .map_or(list.span().start, |t| t.full_span().start);
                Ok(vec![Splice {
                    span: Span::new(start, list.span().end),
                    text: String::new(),
                }])
            }
            (Some(list), false) => Ok(vec![replace(list.span(), &text)]),
            (None, true) => Ok(Vec::new()),
            (None, false) => {
                let pos = decl.span().end;
                Ok(vec![Splice {
                    span: Span::new(pos, pos),
                    text: format!(" {text}"),
                }])
            }
        }
    }

    // ── the canvas vocabulary ────────────────────────────────────────

    /// Plan [`EditOp::AddWorkflow`]: insert a `workflow { … }` block whose
    /// `initial` and `states` lines both name `initial`, after the entity's
    /// last field (separated by a blank line), or as the first item of an
    /// empty entity body. Refuses an entity that already has a workflow.
    fn add_workflow(&self, entity: &str, initial: &str) -> Result<Vec<Splice>, EditError> {
        let decl = self.entity(entity)?;
        if walk::child(decl, K::WorkflowDecl).is_some() {
            return Err(EditError::Invalid(format!(
                "entity `{entity}` already has a workflow"
            )));
        }
        let nl = self.newline;
        let state = ident(initial);
        if let Some(last) = walk::children(decl, K::FieldDecl).last() {
            let indent = self.indent_of(last);
            let pos = self.end_of_item_line(last);
            Ok(vec![Splice {
                span: Span::new(pos, pos),
                text: format!(
                    "{nl}{nl}{indent}workflow {{{nl}{indent}  initial {state}{nl}{indent}  states {state}{nl}{indent}}}"
                ),
            }])
        } else {
            let indent = format!("{}  ", self.indent_of(decl));
            let text = format!(
                "workflow {{{nl}{indent}  initial {state}{nl}{indent}  states {state}{nl}{indent}}}"
            );
            Ok(vec![self.insert_first_in_body(decl, &text)?])
        }
    }

    /// Plan [`EditOp::SetInitial`]: rewrite the `initial` clause's state, or
    /// insert `initial <state>` as the workflow's first line. `state` must be
    /// in the `states` list; naming the current initial state plans
    /// nothing.
    fn set_initial(&self, board: &str, state: &str) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        let states = walk::child(workflow, K::StatesClause)
            .map(walk::list_names)
            .unwrap_or_default();
        if !states.iter().any(|s| s.text == state) {
            return Err(EditError::NotFound(format!("state `{state}` of `{board}`")));
        }
        match walk::child(workflow, K::InitialClause).and_then(|c| walk::nth_name(c, 0)) {
            Some(current) if current.text == state => Ok(Vec::new()),
            Some(current) => Ok(vec![replace(current.span, &ident(state))]),
            None => Ok(vec![self.insert_first_in_body(
                workflow,
                &format!("initial {}", ident(state)),
            )?]),
        }
    }

    /// Plan [`EditOp::SetGuarantee`]: write `guarantee A -> B -> …`, replacing
    /// the existing clause or inserting it after the `terminal`, `states` or
    /// `initial` clause. An empty list removes the clause; a single state is
    /// [`EditError::Invalid`]; every state must be declared.
    fn set_guarantee(&self, board: &str, states: &[String]) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        let clause = walk::child(workflow, K::GuaranteeClause);
        if states.is_empty() {
            return match clause {
                Some(clause) => Ok(vec![self.remove_item(clause)]),
                None => Ok(Vec::new()),
            };
        }
        if states.len() < 2 {
            return Err(EditError::Invalid(
                "a guarantee names the initial state and at least one step".to_owned(),
            ));
        }
        let declared = walk::child(workflow, K::StatesClause)
            .map(walk::list_names)
            .unwrap_or_default();
        for state in states {
            if !declared.iter().any(|s| s.text == *state) {
                return Err(EditError::NotFound(format!("state `{state}` of `{board}`")));
            }
        }
        let line = format!(
            "guarantee {}",
            states
                .iter()
                .map(|s| ident(s))
                .collect::<Vec<_>>()
                .join(" -> ")
        );
        if let Some(clause) = clause {
            Ok(vec![replace(clause.span(), &line)])
        } else {
            let anchor = walk::child(workflow, K::TerminalClause)
                .or_else(|| walk::child(workflow, K::StatesClause))
                .or_else(|| walk::child(workflow, K::InitialClause));
            match anchor {
                Some(anchor) => Ok(vec![self.insert_line_after(anchor, &line)]),
                None => Ok(vec![self.insert_first_in_body(workflow, &line)?]),
            }
        }
    }

    /// Plan [`EditOp::SetIdempotency`]: write `idempotency a, b` on every
    /// declaration of `event` (before its effect block, or at the line's
    /// end) or, with no event, as a workflow line after the guarantee,
    /// terminal, states or initial clause. An empty `parts` removes the
    /// clause; removing an absent clause plans nothing.
    fn set_idempotency(
        &self,
        board: &str,
        event: Option<&str>,
        parts: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        let line = format!(
            "idempotency {}",
            parts
                .iter()
                .map(|p| ident(p))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if let Some(event) = event {
            let mut splices = Vec::new();
            for transition in self.transitions(board, event)? {
                let clause = walk::child(transition, K::IdempotencyClause);
                match (parts.is_empty(), clause) {
                    (true, None) => {}
                    (true, Some(clause)) => splices.push(self.remove_item(clause)),
                    (false, Some(clause)) => splices.push(replace(clause.span(), &line)),
                    (false, None) => {
                        let at = walk::child(transition, K::EffectBlock)
                            .map_or_else(|| transition.span().end, |b| b.span().start);
                        let (start, text) = match self.src.as_bytes().get(at.saturating_sub(1)) {
                            Some(b' ') if at > 0 => (at - 1, format!(" {line} ")),
                            _ => (at, format!(" {line}")),
                        };
                        splices.push(Splice {
                            span: Span::new(start, at),
                            text,
                        });
                    }
                }
            }
            return Ok(splices);
        }
        let workflow = self.workflow(board)?;
        let clause = walk::child(workflow, K::IdempotencyClause);
        if parts.is_empty() {
            return match clause {
                Some(clause) => Ok(vec![self.remove_item(clause)]),
                None => Ok(Vec::new()),
            };
        }
        if let Some(clause) = clause {
            Ok(vec![replace(clause.span(), &line)])
        } else {
            let anchor = walk::child(workflow, K::GuaranteeClause)
                .or_else(|| walk::child(workflow, K::TerminalClause))
                .or_else(|| walk::child(workflow, K::StatesClause))
                .or_else(|| walk::child(workflow, K::InitialClause));
            match anchor {
                Some(anchor) => Ok(vec![self.insert_line_after(anchor, &line)]),
                None => Ok(vec![self.insert_first_in_body(workflow, &line)?]),
            }
        }
    }

    /// Plan [`EditOp::ToggleAside`]: add the `aside` word to every
    /// declaration of `event` that lacks it (before its effect block, or at
    /// the line's end), or remove it with the space before it. Declarations
    /// already as asked are left alone.
    fn toggle_aside(
        &self,
        board: &str,
        event: &str,
        aside: bool,
    ) -> Result<Vec<Splice>, EditError> {
        let mut splices = Vec::new();
        for transition in self.transitions(board, event)? {
            let token = walk::tokens(transition).find(|t| t.is_word("aside"));
            match (aside, token) {
                (true, Some(_)) | (false, None) => {}
                (true, None) => {
                    let at = walk::child(transition, K::EffectBlock)
                        .map_or_else(|| transition.span().end, |b| b.span().start);
                    let (start, text) = match self.src.as_bytes().get(at.saturating_sub(1)) {
                        Some(b' ') if at > 0 => (at - 1, " aside ".to_owned()),
                        _ => (at, " aside".to_owned()),
                    };
                    splices.push(Splice {
                        span: Span::new(start, at),
                        text,
                    });
                }
                (false, Some(token)) => {
                    let mut start = token.span.start;
                    if start > 0 && self.src.as_bytes().get(start - 1) == Some(&b' ') {
                        start -= 1;
                    }
                    splices.push(Splice {
                        span: Span::new(start, token.span.end),
                        text: String::new(),
                    });
                }
            }
        }
        Ok(splices)
    }

    /// Plan [`EditOp::SetPlace`]: write `place <place> conflict <conflict>`
    /// on the entity, replacing the locality clause or inserting it just
    /// before the entity's `{`. Both parts empty removes the clause; any
    /// other combination must be a valid `place` and `conflict` word.
    fn set_place(
        &self,
        entity: &str,
        place: &str,
        conflict: &str,
    ) -> Result<Vec<Splice>, EditError> {
        if !(place.is_empty() && conflict.is_empty()) {
            if place != "edge" && place != "replicated" {
                return Err(EditError::Invalid(
                    "place is `edge` or `replicated`".to_owned(),
                ));
            }
            if conflict != "lww" && conflict != "fsm" && conflict != "reject" {
                return Err(EditError::Invalid(
                    "conflict is `lww`, `fsm`, or `reject`".to_owned(),
                ));
            }
        }
        let decl = self.entity(entity)?;
        let clause = walk::child(decl, K::LocalityClause);
        if place.is_empty() && conflict.is_empty() {
            return Ok(clause
                .map(|c| vec![self.remove_item(c)])
                .unwrap_or_default());
        }
        let text = format!("place {place} conflict {conflict}");
        if let Some(clause) = clause {
            return Ok(vec![replace(clause.span(), &text)]);
        }
        let open = decl
            .children()
            .iter()
            .find_map(|child| match child {
                Element::Token(token) if token.is_punct("{") => Some(token),
                _ => None,
            })
            .ok_or_else(|| EditError::Invalid(format!("`{entity}` has no body")))?;
        let at = open.span.start;
        let leading = match self.src.as_bytes().get(at.saturating_sub(1)) {
            Some(b' ' | b'\n' | b'\t') => "",
            _ => " ",
        };
        Ok(vec![Splice {
            span: Span::new(at, at),
            text: format!("{leading}{text} "),
        }])
    }

    /// Plan [`EditOp::SetMask`] (`keyword` = `"mask"`) and
    /// [`EditOp::SetAllow`] (`keyword` = `"allow"`): replace the field's
    /// `mask except …` / `allow …` modifier, append it at the end of the
    /// field line, or remove it when `roles` is empty. Each role must be a
    /// single identifier (see [`role_list`]).
    fn set_field_roles(
        &self,
        entity: &str,
        field: &str,
        keyword: &str,
        roles: &[String],
    ) -> Result<Vec<Splice>, EditError> {
        let list = role_list(roles)?;
        let decl = self.field_decl(entity, field)?;
        let modifier = walk::children(decl, K::Modifier)
            .find(|m| walk::first_word(m).is_some_and(|t| t.is_word(keyword)));
        if roles.is_empty() {
            return Ok(modifier
                .map(|m| vec![self.remove_item(m)])
                .unwrap_or_default());
        }
        let text = if keyword == "mask" {
            format!("mask except {list}")
        } else {
            format!("allow {list}")
        };
        match modifier {
            Some(modifier) => Ok(vec![replace(modifier.span(), &text)]),
            None => Ok(vec![Splice {
                span: Span::new(decl.span().end, decl.span().end),
                text: format!(" {text}"),
            }]),
        }
    }

    /// Plan [`EditOp::SetFail`]: write `fail <state>` after the target of
    /// every declaration of `event`, replacing an existing `fail`, or remove
    /// it when `state` is empty. A non-empty state must be declared in the
    /// workflow's `states`.
    fn set_fail(&self, board: &str, event: &str, state: &str) -> Result<Vec<Splice>, EditError> {
        if !state.is_empty() {
            let workflow = self.workflow(board)?;
            let states = walk::child(workflow, K::StatesClause)
                .ok_or_else(|| EditError::NotFound(format!("`states` of `{board}`")))?;
            if !walk::list_names(states)
                .iter()
                .any(|name| name.text == state)
            {
                return Err(EditError::NotFound(format!("state `{state}` of `{board}`")));
            }
        }
        let mut splices = Vec::new();
        for transition in self.transitions(board, event)? {
            let word = transition.children().iter().find_map(|child| match child {
                Element::Token(token) if token.is_word("fail") => Some(token),
                _ => None,
            });
            let fail_name = walk::name_after(transition, "fail");
            match (state.is_empty(), word, fail_name) {
                (true, None, _) => {}
                (true, Some(word), Some(name)) => splices.push(Splice {
                    span: Span::new(word.full_span().start, name.span.end),
                    text: String::new(),
                }),
                (true, Some(word), None) => splices.push(Splice {
                    span: word.span,
                    text: String::new(),
                }),
                (false, Some(word), Some(name)) => splices.push(replace(
                    Span::new(word.span.start, name.span.end),
                    &format!("fail {}", ident(state)),
                )),
                (false, _, _) => {
                    let to = walk::names(transition).into_iter().nth(1).ok_or_else(|| {
                        EditError::Invalid(format!("`{event}` has no target state"))
                    })?;
                    splices.push(Splice {
                        span: Span::new(to.span.end, to.span.end),
                        text: format!(" fail {}", ident(state)),
                    });
                }
            }
        }
        Ok(splices)
    }

    /// Plan [`EditOp::SetTerminal`]: add `state` to the `terminal` list
    /// (creating `terminal <state>` after the `states` line), or remove it
    /// (dropping the whole line when it was the only terminal). A state
    /// already as asked plans nothing; the state must be declared.
    fn set_terminal(
        &self,
        board: &str,
        state: &str,
        terminal: bool,
    ) -> Result<Vec<Splice>, EditError> {
        let workflow = self.workflow(board)?;
        let states = walk::child(workflow, K::StatesClause)
            .ok_or_else(|| EditError::NotFound(format!("`states` of `{board}`")))?;
        if !walk::list_names(states).iter().any(|s| s.text == state) {
            return Err(EditError::NotFound(format!("state `{state}` of `{board}`")));
        }
        let clause = walk::child(workflow, K::TerminalClause);
        let list = clause.and_then(|c| walk::child(c, K::IdentList));
        let names = list.map(walk::names).unwrap_or_default();
        let listed = names.iter().any(|n| n.text == state);
        match (terminal, listed) {
            (true, true) | (false, false) => Ok(Vec::new()),
            (true, false) => match names.last() {
                Some(tail) => Ok(vec![Splice {
                    span: Span::new(tail.span.end, tail.span.end),
                    text: format!(", {}", ident(state)),
                }]),
                None => {
                    Ok(vec![self.insert_line_after(
                        states,
                        &format!("terminal {}", ident(state)),
                    )])
                }
            },
            (false, true) => {
                let (Some(clause), Some(list)) = (clause, list) else {
                    return Ok(Vec::new());
                };
                if names.len() == 1 {
                    Ok(vec![self.remove_item(clause)])
                } else {
                    Ok(Self::remove_from_list(list, state).into_iter().collect())
                }
            }
        }
    }

    /// Plan [`EditOp::RenameTransition`]: rename every declaration of `event`
    /// whose sources equal `from` (all of them when `from` is `None`).
    ///
    /// Only when every declaration was renamed do the references follow
    /// (see [`Self::event_references`]): a partial rename splits the event,
    /// so the old name stays valid for the declarations left behind. Refuses
    /// a new name the board already declares.
    fn rename_transition(
        &self,
        board: &str,
        event: &str,
        from: Option<&[String]>,
        new_event: &str,
    ) -> Result<Vec<Splice>, EditError> {
        let declarations = self.transitions(board, event)?;
        if new_event != event && self.transitions(board, new_event).is_ok() {
            return Err(EditError::Invalid(format!(
                "transition `{new_event}` of `{board}` exists"
            )));
        }
        let mut splices = Vec::new();
        let mut renamed_all = true;
        for transition in declarations {
            let sources: Vec<String> = walk::child(transition, K::FromList)
                .map(walk::list_names)
                .unwrap_or_default()
                .into_iter()
                .map(|n| n.text)
                .collect();
            if from.is_some_and(|from| from != sources.as_slice()) {
                renamed_all = false;
                continue;
            }
            if let Some(name) = walk::nth_name(transition, 0) {
                splices.push(replace(name.span, &ident(new_event)));
            }
        }
        if splices.is_empty() {
            return Err(EditError::NotFound(format!(
                "transition `{event}` of `{board}` from those states"
            )));
        }
        if renamed_all {
            splices.extend(self.event_references(board, event, new_event));
        }
        Ok(splices)
    }

    /// Renames for the `do transition <board>.<event>` effects anywhere
    /// and the `action … event <event>` blocks on the board's pages and
    /// contributions.
    fn event_references(&self, board: &str, event: &str, new_event: &str) -> Vec<Splice> {
        let mut splices = Vec::new();
        visit(self.root, &mut |node: &SyntaxNode| {
            if node.kind() != K::EffectStmt
                || !walk::token_after(node, "do").is_some_and(|t| t.is_word("transition"))
            {
                return;
            }
            let names = walk::names(node);
            if let (Some(entity), Some(named)) = (names.first(), names.get(1)) {
                if entity.text == board && named.text == event {
                    splices.push(replace(named.span, &ident(new_event)));
                }
            }
        });
        let subjects = self.root.child_nodes().filter(|d| match d.kind() {
            K::PageDecl => walk::child(d, K::PageKind)
                .and_then(|k| walk::nth_name(k, 0))
                .is_some_and(|n| n.text == board),
            K::ContributeDecl => walk::nth_name(d, 0).is_some_and(|n| n.text == board),
            _ => false,
        });
        for subject in subjects {
            visit(subject, &mut |node: &SyntaxNode| {
                if node.kind() == K::ActionTarget && walk::has_word(node, "event") {
                    if let Some(named) = walk::nth_name(node, 0) {
                        if named.text == event {
                            splices.push(replace(named.span, &ident(new_event)));
                        }
                    }
                }
            });
        }
        splices
    }

    /// Plan [`EditOp::SetAliases`]: rewrite the alias strings after the
    /// entity's name (`"Lead" plural "Leads"`), insert them, or remove them
    /// when both are `None`. A plural without a singular writes the entity
    /// name as the singular.
    fn set_aliases(
        &self,
        entity: &str,
        singular: Option<&str>,
        plural: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        let decl = self.entity(entity)?;
        let name = walk::nth_name(decl, 0)
            .ok_or_else(|| EditError::NotFound(format!("entity `{entity}`")))?;
        // The alias tokens: the strings and the `plural` word between the
        // name and the body, all direct tokens of the declaration.
        let aliases: Vec<&Token> = walk::tokens(decl)
            .filter(|t| {
                t.span.start >= name.span.end
                    && (matches!(t.kind, TokenKind::Str | TokenKind::RawStr) || t.is_word("plural"))
            })
            .collect();
        let text = match (singular, plural) {
            (None, None) => String::new(),
            (Some(singular), None) => quote(singular),
            (singular, Some(plural)) => format!(
                "{} plural {}",
                quote(singular.unwrap_or(entity)),
                quote(plural)
            ),
        };
        match (aliases.first(), aliases.last()) {
            (Some(_), Some(last)) if text.is_empty() => Ok(vec![Splice {
                span: Span::new(name.span.end, last.span.end),
                text: String::new(),
            }]),
            (Some(first), Some(last)) => Ok(vec![replace(
                Span::new(first.span.start, last.span.end),
                &text,
            )]),
            _ if text.is_empty() => Ok(Vec::new()),
            _ => Ok(vec![Splice {
                span: Span::new(name.span.end, name.span.end),
                text: format!(" {text}"),
            }]),
        }
    }

    /// Plan [`EditOp::SetAppField`]: `name` rewrites the app title string
    /// and `slug` the name token (inserted after `app` in a blank draft);
    /// every other key goes through [`app_field_line`] and replaces, appends
    /// or removes that key's line in the `app` clause.
    fn set_app_field(&self, key: &str, value: &Value) -> Result<Vec<Splice>, EditError> {
        let app = walk::child(self.root, K::AppDecl)
            .ok_or_else(|| EditError::NotFound("the app clause".to_owned()))?;
        if key == "name" {
            let Value::String(title) = value else {
                return Err(EditError::Invalid("the app name is a string".to_owned()));
            };
            let token = walk::tokens(app)
                .find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))
                .ok_or_else(|| EditError::NotFound("the app name".to_owned()))?;
            return Ok(vec![replace(token.span, &quote(title))]);
        }
        if key == "slug" {
            let Value::String(slug) = value else {
                return Err(EditError::Invalid("the app slug is a string".to_owned()));
            };
            let text = print::app_slug(slug);
            // `app `` "…"` (the blank draft) has no name node to replace:
            // the slug goes in after the keyword instead.
            if let Some(name) = walk::nth_name(app, 0) {
                return Ok(vec![replace(name.span, &text)]);
            }
            let keyword = walk::first_word(app)
                .ok_or_else(|| EditError::NotFound("the app clause".to_owned()))?;
            return Ok(vec![Splice {
                span: Span::new(keyword.span.end, keyword.span.end),
                text: format!(" {text}"),
            }]);
        }
        let line = app_field_line(key, value)?;
        let fields: Vec<&SyntaxNode> = walk::children(app, K::AppField).collect();
        let existing = fields
            .iter()
            .copied()
            .find(|f| walk::first_word(f).is_some_and(|t| t.is_word(key)));
        match (existing, line) {
            (Some(field), Some(line)) => Ok(vec![replace(field.span(), &line)]),
            (Some(field), None) => Ok(vec![self.remove_item(field)]),
            (None, Some(line)) => match fields.last() {
                Some(last) => Ok(vec![self.insert_line_after(last, &line)]),
                None => Ok(vec![self.insert_first_in_body(app, &line)?]),
            },
            (None, None) => Ok(Vec::new()),
        }
    }

    /// Plan [`EditOp::SetBindings`]: replace the `app` clause's `bindings`
    /// list (only the list, so an aligned key keeps its padding), append the
    /// line, or remove it when `bindings` is empty.
    ///
    /// Each binding must be an object with a `primitive` string and a
    /// `trigger` object, and none may be one that prints as a transition's
    /// effect (see [`Self::attached_transition`]).
    fn set_bindings(&self, bindings: &[Value]) -> Result<Vec<Splice>, EditError> {
        for (i, binding) in bindings.iter().enumerate() {
            let which = binding
                .get("binding_id")
                .and_then(Value::as_str)
                .map_or_else(|| format!("binding {i}"), |id| format!("binding `{id}`"));
            let shaped = binding.get("primitive").is_some_and(Value::is_string)
                && binding.get("trigger").is_some_and(Value::is_object);
            if !shaped {
                return Err(EditError::Invalid(format!(
                    "{which} is not a binding: it needs a `primitive` string and a `trigger` object"
                )));
            }
            if let Some((board, event)) = self.attached_transition(binding) {
                return Err(EditError::Invalid(format!(
                    "{which} is attached to transition `{board}.{event}`: edit it as that \
                     transition's effect"
                )));
            }
        }
        let app = walk::child(self.root, K::AppDecl)
            .ok_or_else(|| EditError::NotFound("the app clause".to_owned()))?;
        let fields: Vec<&SyntaxNode> = walk::children(app, K::AppField).collect();
        let existing = fields
            .iter()
            .copied()
            .find(|f| walk::first_word(f).is_some_and(|t| t.is_word("bindings")));
        let refs: Vec<&Value> = bindings.iter().collect();
        let line = (!bindings.is_empty()).then(|| print::bindings_line(&refs));
        match (existing, line) {
            // Only the list is replaced, so a column-aligned key keeps its
            // padding.
            (Some(field), Some(line)) => match walk::child(field, K::ListLit) {
                Some(list) => Ok(vec![replace(list.span(), &print::bindings_list(&refs))]),
                None => Ok(vec![replace(field.span(), &line)]),
            },
            (Some(field), None) => Ok(vec![self.remove_item(field)]),
            (None, Some(line)) => match fields.last() {
                Some(last) => Ok(vec![self.insert_line_after(last, &line)]),
                None => Ok(vec![self.insert_first_in_body(app, &line)?]),
            },
            (None, None) => Ok(Vec::new()),
        }
    }

    /// `(board, event)` when `binding` prints on a declared transition —
    /// the decompiler's rule: a trigger of exactly `kind`, `board` and
    /// `event`, naming a transition this document declares.
    fn attached_transition(&self, binding: &Value) -> Option<(String, String)> {
        let trigger = binding.get("trigger")?.as_object()?;
        if trigger.len() != 3 || trigger.get("kind")?.as_str()? != "on_transition" {
            return None;
        }
        let board = trigger.get("board")?.as_str()?;
        let event = trigger.get("event")?.as_str()?;
        self.transitions(board, event)
            .ok()
            .map(|_| (board.to_owned(), event.to_owned()))
    }

    /// Plan [`EditOp::SetPageBlocks`]: replace everything between the page's
    /// braces with the decompiler's printing of `blocks`, after filling in
    /// implicit ids (see [`with_implicit_ids`]); an empty list leaves `{}`.
    fn set_page_blocks(&self, slug: &str, blocks: &[Value]) -> Result<Vec<Splice>, EditError> {
        let page = self.page(slug)?;
        let (open, close) = braces(page)
            .ok_or_else(|| EditError::Unsupported("a page without a body".to_owned()))?;
        if blocks.is_empty() {
            return Ok(vec![replace(
                Span::new(open.span.start, close.span.end),
                "{}",
            )]);
        }
        let nl = self.newline;
        let indent = self.indent_of(page);
        let mut text = String::new();
        let blocks = with_implicit_ids(slug, blocks);
        for line in crate::decompile::block_lines(slug, &blocks).lines() {
            text.push_str(nl);
            text.push_str(&indent);
            text.push_str(line);
        }
        text.push_str(nl);
        text.push_str(&indent);
        Ok(vec![replace(
            Span::new(open.span.end, close.span.start),
            &text,
        )])
    }

    /// Plan [`EditOp::AddCustomPage`]: append `page <slug> "title" custom
    /// <ext.id> "path" {}` after the last page (or entity, or `app` clause).
    /// Refuses a slug already in use.
    fn add_custom_page(
        &self,
        slug: &str,
        title: &str,
        ext_id: &str,
        path: &str,
    ) -> Result<Vec<Splice>, EditError> {
        if self.page(slug).is_ok() {
            return Err(EditError::Invalid(format!("page `{slug}` exists")));
        }
        let segments: Vec<String> = ext_id.split('.').map(str::to_owned).collect();
        let text = format!(
            "page {} {} custom {} {} {{}}",
            ident(slug),
            quote(title),
            print::path(&segments),
            quote(path)
        );
        let anchor = self.last_declaration(&[K::PageDecl, K::EntityDecl, K::AppDecl]);
        Ok(vec![self.append_declaration(anchor, &text)])
    }

    /// Plan [`EditOp::SetPageTitle`]: replace the page's title string,
    /// insert one after the slug, or remove it (with the space before it)
    /// when `title` is empty.
    fn set_page_title(&self, slug: &str, title: &str) -> Result<Vec<Splice>, EditError> {
        let page = self.page(slug)?;
        let name =
            walk::nth_name(page, 0).ok_or_else(|| EditError::NotFound(format!("page `{slug}`")))?;
        let existing =
            walk::tokens(page).find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr));
        match (existing, title.is_empty()) {
            (Some(token), true) => Ok(vec![Splice {
                span: Span::new(name.span.end, token.span.end),
                text: String::new(),
            }]),
            (Some(token), false) => Ok(vec![replace(token.span, &quote(title))]),
            (None, true) => Ok(Vec::new()),
            (None, false) => Ok(vec![Splice {
                span: Span::new(name.span.end, name.span.end),
                text: format!(" {}", quote(title)),
            }]),
        }
    }
}

/// The blocks with an id filled in wherever one is missing: a canvas
/// block arrives as `{ type, config }` and takes the implicit id of its
/// position, so it prints as bare sugar rather than a `#pin`. A section's
/// children get theirs from their own positions.
pub(crate) fn with_implicit_ids(scope: &str, blocks: &[Value]) -> Vec<Value> {
    fill_ids(scope, blocks, &mut Vec::new())
}

/// `0.2.1` for a path, as the implicit id derives it.
#[cfg_attr(not(test), allow(dead_code))]
fn path_text(path: &[usize]) -> String {
    path.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// Fill missing ids in `blocks`, each addressed by `path` plus its own
/// index; `path` is restored before returning.
fn fill_ids(scope: &str, blocks: &[Value], path: &mut Vec<usize>) -> Vec<Value> {
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            path.push(index);
            let mut filled = block.clone();
            crate::layout::fill_ids(scope, &mut filled, path);
            path.pop();
            filled
        })
        .collect()
}

/// The `app` field line for `key` and its compiled `value`, `None` when
/// the value removes the line.
fn app_field_line(key: &str, value: &Value) -> Result<Option<String>, EditError> {
    let invalid = |what: &str| EditError::Invalid(format!("`{key}` takes {what}"));
    if value.is_null() {
        return Ok(None);
    }
    let line = match key {
        "tagline" | "category" => {
            format!(
                "{key} {}",
                quote(value.as_str().ok_or_else(|| invalid("a string"))?)
            )
        }
        "icon" => match value.as_str().ok_or_else(|| invalid("a string"))? {
            "" => return Ok(None),
            icon => format!("icon {}", ident(icon)),
        },
        "industries" | "authors" => {
            let items = value
                .as_array()
                .ok_or_else(|| invalid("a list of strings"))?;
            if items.is_empty() {
                return Ok(None);
            }
            let mut quoted = Vec::with_capacity(items.len());
            for item in items {
                quoted.push(quote(
                    item.as_str().ok_or_else(|| invalid("a list of strings"))?,
                ));
            }
            format!("{key} [{}]", quoted.join(", "))
        }
        "tier" => match serde_json::from_value::<Tier>(value.clone())
            .map_err(|_| invalid("a tier object tagged on `kind`"))?
        {
            Tier::Free => "tier free".to_owned(),
            Tier::ProTrial { days } => format!("tier pro_trial {days}d"),
            Tier::Paid { stripe_price } => format!("tier paid {}", ident(&stripe_price)),
        },
        "brand" => {
            let branding: Branding = serde_json::from_value(value.clone())
                .map_err(|_| invalid("a branding object (`primary`, `accent`, `mode`)"))?;
            let mut parts = vec![format!("brand primary {}", color(&branding.primary))];
            if let Some(accent) = &branding.accent {
                parts.push(format!("accent {}", color(accent)));
            }
            match branding.mode {
                ColorMode::Light => {}
                ColorMode::Dark => parts.push("mode dark".to_owned()),
                ColorMode::System => parts.push("mode system".to_owned()),
            }
            parts.join(" ")
        }
        "classification" => match value.as_str() {
            Some(class @ ("pure_declarative" | "engine_backed")) => {
                format!("classification {class}")
            }
            _ => return Err(invalid("`pure_declarative` or `engine_backed`")),
        },
        "version" => match value.as_u64().and_then(|v| u32::try_from(v).ok()) {
            Some(1) => return Ok(None),
            Some(version) => format!("version {version}"),
            None => return Err(invalid("a revision number")),
        },
        _ => return Err(EditError::Unsupported(format!("app field `{key}`"))),
    };
    Ok(Some(line))
}

/// A [`Splice`] that replaces `span` with `text`.
fn replace(span: Span, text: &str) -> Splice {
    Splice {
        span,
        text: text.to_owned(),
    }
}

/// The `{` and `}` tokens directly under `decl`.
fn braces(decl: &SyntaxNode) -> Option<(&Token, &Token)> {
    let open = walk::tokens(decl).find(|t| t.is_punct("{"))?;
    let close = walk::tokens(decl).rev_last_brace()?;
    Some((open, close))
}

/// Iterator extension: the last `}` token.
trait LastBrace<'a> {
    /// The last `}` token the iterator yields, if any.
    fn rev_last_brace(self) -> Option<&'a Token>;
}

impl<'a, I: Iterator<Item = &'a Token>> LastBrace<'a> for I {
    fn rev_last_brace(self) -> Option<&'a Token> {
        self.filter(|t| t.is_punct("}")).last()
    }
}

/// Visit every node of the tree, pre-order.
fn visit(node: &SyntaxNode, f: &mut dyn FnMut(&SyntaxNode)) {
    f(node);
    for child in node.child_nodes() {
        visit(child, f);
    }
}

/// Visit every `Name` node under `node`.
fn collect_names(node: &SyntaxNode, f: &mut dyn FnMut(&SyntaxNode)) {
    visit(node, &mut |n| {
        if n.kind() == K::Name {
            f(n);
        }
    });
}

#[cfg(test)]
mod line_tests {
    use super::Planner;

    /// A CRLF source that opens with a bare `\n`: the line ending at byte 0
    /// has no `\r` before it to look at.
    #[test]
    fn line_end_at_the_first_byte_of_a_crlf_file() {
        let src = "\napp a \"A\" {\r\n}\r\n";
        let parsed = crate::parse(src);
        let planner = Planner::new(&parsed.cst, src);
        assert_eq!(planner.line_end(0), 0);
        assert_eq!(planner.line_end(1), src.find('\r').unwrap_or_default());
    }
}
