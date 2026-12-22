// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Element-grained ops: every drag, drop, inspector change, wrap and pin
//! of the Studio tree editor is one of these, addressed by `(scope, index
//! path)` over sugar bodies, and each, like the page-level ops beside it,
//! is a splice that leaves every byte outside its span untouched.

use serde_json::Value;

use super::super::{apply, EditError, EditOp, Splice};
use super::{path_text, replace, Planner};
use crate::bind::implicit_block_id;
use crate::cst::{SyntaxKind as K, SyntaxNode};
use crate::decompile::print::{self, ident, json};
use crate::expr::{is_ident, jsonlogic, quote};
use crate::lexer::TokenKind;
use crate::tables::{self, BlockOption, PropKind};
use crate::walk;
use crate::Span;

impl<'a> Planner<'a> {
    /// The container an `AddElement` / `MoveElement` lands in: the scope
    /// body for an empty path, else an element with a body.
    pub(super) fn container_at(
        &self,
        scope: &str,
        path: &[usize],
    ) -> Result<&'a SyntaxNode, EditError> {
        if path.is_empty() {
            return self.scope_body(scope);
        }
        let element = self.element_at(scope, path)?;
        if !Self::has_element_body(element) {
            return Err(EditError::Unsupported(format!(
                "element {} of `{scope}` (it has no body to hold elements)",
                path_text(path)
            )));
        }
        Ok(element)
    }

    /// An element's own text: to the end of its last line when it owns
    /// its line (a trailing comment rides along), else exactly its span.
    pub(super) fn element_text(&self, element: &SyntaxNode) -> String {
        if Self::starts_line(element) {
            self.item_text(element)
        } else {
            self.src
                .get(element.span().start..element.span().end)
                .unwrap_or_default()
                .to_owned()
        }
    }

    /// `text` with every line after the first re-indented from `from` to
    /// `to` (the first line takes the indentation of wherever it lands).
    pub(super) fn reindent(&self, text: &str, from: &str, to: &str) -> String {
        let mut lines = text.split('\n');
        let mut out = lines.next().unwrap_or_default().to_owned();
        for line in lines {
            out.push('\n');
            let body = line.strip_prefix(from).unwrap_or(line);
            if body.trim().is_empty() {
                out.push_str(body);
            } else {
                out.push_str(to);
                out.push_str(body);
            }
        }
        // The file's newline style: `split('\n')` left any `\r` in place.
        let _ = self.newline;
        out
    }

    /// The indentation elements of `container` have (or would have).
    pub(super) fn child_indent(&self, container: &'a SyntaxNode) -> String {
        match Self::elements_of(container).first() {
            Some(first) if Self::starts_line(first) => self.indent_of(first),
            _ => format!("{}  ", self.indent_of(container)),
        }
    }

    /// Insert `text` (an element's lines) into `container` at `index` among
    /// `siblings`, which are the container's elements minus any being moved.
    fn insert_element(
        &self,
        container: &'a SyntaxNode,
        siblings: &[&'a SyntaxNode],
        index: Option<usize>,
        text: &str,
    ) -> Result<Splice, EditError> {
        match index {
            Some(index) if index < siblings.len() => {
                let anchor = siblings
                    .get(index)
                    .copied()
                    .ok_or_else(|| EditError::NotFound(format!("element {index}")))?;
                Ok(self.insert_line_before(anchor, text))
            }
            _ => match siblings.last() {
                Some(last) => Ok(self.insert_line_after(last, text)),
                None => self.insert_first_in_body(container, text),
            },
        }
    }

    /// Plan [`EditOp::AddElement`]: insert `line` (trimmed, its later lines
    /// re-indented) into the container at `parent` at `index`, or last.
    ///
    /// The line takes the indentation of the container's existing children,
    /// or one level inside the container when it has none; a container
    /// printed without a body gets one opened. `parent` must name an element
    /// with a body (see [`Self::container_at`]).
    pub(super) fn add_element(
        &self,
        scope: &str,
        parent: &[usize],
        index: Option<usize>,
        line: &str,
    ) -> Result<Vec<Splice>, EditError> {
        let container = self.container_at(scope, parent)?;
        let siblings = Self::elements_of(container);
        let indent = self.child_indent(container);
        let text = self.reindent(line.trim(), "", &indent);
        Ok(vec![
            self.insert_element(container, &siblings, index, &text)?
        ])
    }

    /// Plan [`EditOp::MoveElement`]: remove the element at `from` (with its
    /// body) and re-insert its text, re-indented to the new depth, in the
    /// container `to` names, at `to`'s last index.
    ///
    /// `to`'s parent path names the container as the tree stands before the
    /// move (as [`EditOp::MoveElement`] documents), and its last index counts
    /// that container's elements without the one being moved. `from == to` plans nothing; an empty `to` and a move into the
    /// element's own subtree are [`EditError::Invalid`].
    pub(super) fn move_element(
        &self,
        scope: &str,
        from: &[usize],
        to: &[usize],
    ) -> Result<Vec<Splice>, EditError> {
        let moving = self.element_at(scope, from)?;
        let Some((&index, parent)) = to.split_last() else {
            return Err(EditError::Invalid("`to` names no position".to_owned()));
        };
        if from == to {
            return Ok(Vec::new());
        }
        if parent.len() >= from.len() && parent.get(..from.len()) == Some(from) {
            return Err(EditError::Invalid(format!(
                "cannot move element {} of `{scope}` into itself",
                path_text(from)
            )));
        }
        let container = self.container_at(scope, parent)?;
        let remaining: Vec<&SyntaxNode> = Self::elements_of(container)
            .into_iter()
            .filter(|e| !std::ptr::eq(*e, moving))
            .collect();
        let old_indent = self.indent_of(moving);
        let new_indent = match remaining.first() {
            Some(first) if Self::starts_line(first) => self.indent_of(first),
            _ => format!("{}  ", self.indent_of(container)),
        };
        let text = self.reindent(&self.element_text(moving), &old_indent, &new_indent);
        let mut splices = vec![self.remove_item(moving)];
        splices.push(self.insert_element(container, &remaining, Some(index), &text)?);
        Ok(splices)
    }

    /// Plan [`EditOp::SetElementProp`]: set one property of an element by its
    /// compiled config key.
    ///
    /// On a generic or `json` block the key is an object member (see
    /// [`Self::set_generic_member`]). On a sugar element the key is either
    /// the head's subject (see [`Self::set_subject`]) or an option word,
    /// which is rewritten in place, removed on `null`, or inserted at its
    /// canonical position (before the first option the head prints later).
    /// A key the head has no word for is [`EditError::NeedsGenericForm`],
    /// unless `convert` asks for the element to be rewritten as `block <type>
    /// { … }` (see [`Self::convert_to_generic`]).
    pub(super) fn set_element_prop(
        &self,
        scope: &str,
        path: &[usize],
        key: &str,
        value: &Value,
        convert: bool,
    ) -> Result<Vec<Splice>, EditError> {
        let element = self.element_at(scope, path)?;
        if element.kind() != K::BlockDecl {
            return Self::set_generic_member(element, key, value);
        }
        let head = walk::first_word(element)
            .map(|t| t.name().to_owned())
            .unwrap_or_default();
        let row = tables::block_sugar(&head)
            .ok_or_else(|| EditError::Unsupported(format!("a `{head}` element")))?;
        if let Some(subject) = row.subject.filter(|s| s.config_key == key) {
            return Self::set_subject(element, &head, subject.kind, key, value);
        }
        let Some(option) = tables::block_options(&head).find(|o| o.config_keys.contains(&key))
        else {
            if convert {
                return self.convert_to_generic(scope, path, element, key, value);
            }
            return Err(EditError::NeedsGenericForm {
                key: key.to_owned(),
            });
        };
        let args: Vec<&SyntaxNode> = walk::children(element, K::BlockArg).collect();
        let existing = args
            .iter()
            .copied()
            .find(|a| walk::first_word(a).is_some_and(|t| t.name() == option.word));
        if value.is_null() {
            let Some(arg) = existing else {
                return Ok(Vec::new());
            };
            if option.kind == PropKind::Sort && option.config_keys.first() != Some(&key) {
                return Err(EditError::Invalid(
                    "remove the sort field to drop the ordering".to_owned(),
                ));
            }
            let start = arg
                .first_token()
                .map_or(arg.span().start, |t| t.full_span().start);
            return Ok(vec![replace(Span::new(start, arg.span().end), "")]);
        }
        let text = option_text(option, key, value, existing)?;
        if let Some(arg) = existing {
            return Ok(vec![replace(arg.span(), &text)]);
        }
        // Canonical position: before the first option the head prints later.
        let order = |word: &str| row.options.iter().position(|w| *w == word);
        let mine = order(option.word).unwrap_or(usize::MAX);
        let later = args.iter().copied().find(|a| {
            walk::first_word(a)
                .and_then(|t| order(t.name()))
                .is_some_and(|i| i > mine)
        });
        if let Some(anchor) = later {
            let pos = anchor.span().start;
            return Ok(vec![Splice {
                span: Span::new(pos, pos),
                text: format!("{text} "),
            }]);
        }
        let pos = args
            .last()
            .map_or_else(|| head_end(element), |a| a.span().end);
        Ok(vec![Splice {
            span: Span::new(pos, pos),
            text: format!(" {text}"),
        }])
    }

    /// Rewrite a sugar head's subject (`section "Details"` → `section "Info"`).
    fn set_subject(
        element: &SyntaxNode,
        head: &str,
        kind: PropKind,
        key: &str,
        value: &Value,
    ) -> Result<Vec<Splice>, EditError> {
        let Some(text) = value.as_str() else {
            return Err(EditError::Invalid(format!("`{key}` takes a string")));
        };
        if head == "list" && walk::has_word(element, "from") {
            return Err(EditError::Invalid(
                "a `list from <query>` has no entity to set".to_owned(),
            ));
        }
        if kind == PropKind::Str {
            let token = walk::tokens(element)
                .find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))
                .ok_or_else(|| EditError::NotFound("the element's label".to_owned()))?;
            return Ok(vec![replace(token.span, &quote(text))]);
        }
        if !is_ident(text) {
            return Err(EditError::Invalid(format!("`{key}` takes a name")));
        }
        let name = walk::nth_name(element, 0)
            .ok_or_else(|| EditError::NotFound("the element's subject".to_owned()))?;
        Ok(vec![replace(name.span, &ident(text))])
    }

    /// Set (or, on `null`, remove) one member of a generic block's object.
    pub(super) fn set_generic_member(
        block: &SyntaxNode,
        key: &str,
        value: &Value,
    ) -> Result<Vec<Splice>, EditError> {
        let object = walk::child(block, K::ObjectLit)
            .ok_or_else(|| EditError::NotFound("the block's config".to_owned()))?;
        let members: Vec<&SyntaxNode> = walk::children(object, K::ObjectMember).collect();
        let position = members.iter().position(|existing| {
            walk::tokens(existing).next().is_some_and(|t| {
                if t.kind == TokenKind::Str {
                    crate::expr::unescape(&t.text) == key
                } else {
                    t.name() == key
                }
            })
        });
        if value.is_null() {
            let Some(at) = position else {
                return Ok(Vec::new());
            };
            let member = members
                .get(at)
                .copied()
                .ok_or_else(|| EditError::NotFound(key.to_owned()))?;
            let span = match (
                members.get(at + 1),
                at.checked_sub(1).and_then(|i| members.get(i)),
            ) {
                (Some(next), _) => Span::new(member.span().start, next.span().start),
                (None, Some(prev)) => Span::new(prev.span().end, member.span().end),
                (None, None) => return Ok(vec![replace(object.span(), "{}")]),
            };
            return Ok(vec![replace(span, "")]);
        }
        let member = format!("{}: {}", print::key(key), json(value));
        if let Some(existing) = position.and_then(|i| members.get(i)) {
            let value_node = walk::expr_child(existing)
                .ok_or_else(|| EditError::NotFound("the member's value".to_owned()))?;
            return Ok(vec![replace(value_node.span(), &json(value))]);
        }
        match members.last() {
            Some(last) => {
                let pos = last.span().end;
                Ok(vec![Splice {
                    span: Span::new(pos, pos),
                    text: format!(", {member}"),
                }])
            }
            None => Ok(vec![replace(object.span(), &format!("{{ {member} }}"))]),
        }
    }

    /// Rewrite a sugar element as `block <type> [#id] { … }` with `key` set:
    /// the element's compiled form is the config, so nothing is lost.
    fn convert_to_generic(
        &self,
        scope: &str,
        path: &[usize],
        element: &SyntaxNode,
        key: &str,
        value: &Value,
    ) -> Result<Vec<Splice>, EditError> {
        let parsed = crate::Parsed {
            cst: self.root.clone(),
            errors: Vec::new(),
        };
        let doc = crate::compile(&parsed).map_err(|report| {
            EditError::Invalid(format!(
                "the source must compile before an element is converted: {}",
                report
                    .errors
                    .first()
                    .map(|d| d.message.clone())
                    .unwrap_or_default()
            ))
        })?;
        let blocks: &[Value] = if let Some(entity) = scope.strip_prefix("contribute:") {
            doc.contributions
                .iter()
                .find(|c| c.target_entity == entity)
                .map(|c| c.blocks.as_slice())
        } else if let Some(view) = scope.strip_prefix("view:") {
            doc.views
                .iter()
                .find(|v| v.name == view)
                .map(|v| v.root.as_slice())
        } else {
            doc.pages
                .iter()
                .find(|p| p.slug == scope)
                .map(|p| p.blocks.as_slice())
        }
        .ok_or_else(|| EditError::NotFound(format!("scope `{scope}`")))?;
        let mut block: Option<&Value> = None;
        for &index in path {
            let items = match block {
                None => blocks,
                Some(parent) => parent
                    .pointer("/config/children")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            };
            block = Some(
                items
                    .get(index)
                    .ok_or_else(|| EditError::NotFound(format!("element {}", path_text(path))))?,
            );
        }
        let mut block = block
            .cloned()
            .ok_or_else(|| EditError::NotFound("an empty path".to_owned()))?;
        let block_type = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let id = block
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let config = block
            .get_mut("config")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| EditError::NotFound("the element's config".to_owned()))?;
        if value.is_null() {
            config.remove(key);
        } else {
            config.insert(key.to_owned(), value.clone());
        }
        let pin = if id == implicit_block_id(scope, path, &block_type) {
            String::new()
        } else {
            format!(" #{id}")
        };
        let text = format!(
            "block {block_type}{pin} {}",
            json(&Value::Object(config.clone()))
        );
        Ok(vec![replace(element.span(), &text)])
    }

    /// Plan [`EditOp::SetElementGate`]: replace the element's trailing
    /// `when <expr>` (after its body, when it has one), append one, or
    /// remove it (with the space before it) on `None`; removing a gate the
    /// element does not have plans nothing.
    ///
    /// `expr` must parse as one expression ([`EditError::Syntax`] with spans
    /// relative to `expr` otherwise). A `json` block takes a trailing gate
    /// like any block (it compiles into the literal's `config.visible_when`).
    /// A gate on an `action` (whose gate is its `visible when` option, see
    /// [`Self::set_element_prop`]) is [`EditError::Unsupported`].
    pub(super) fn set_element_gate(
        &self,
        scope: &str,
        path: &[usize],
        expr: Option<&str>,
    ) -> Result<Vec<Splice>, EditError> {
        let element = self.element_at(scope, path)?;
        let existing = walk::child(element, K::ElementGate);
        let Some(expr) = expr.map(str::trim) else {
            let Some(gate) = existing else {
                return Ok(Vec::new());
            };
            let start = gate
                .first_token()
                .map_or(gate.span().start, |t| t.full_span().start);
            return Ok(vec![replace(Span::new(start, gate.span().end), "")]);
        };
        let unsupported = match element.kind() {
            K::BlockDecl if walk::first_word(element).is_some_and(|t| t.name() == "action") => {
                Some("a `when` gate on an `action` (set its `visible_when` property)")
            }
            _ => None,
        };
        if let Some(what) = unsupported {
            return Err(EditError::Unsupported(what.to_owned()));
        }
        let (_, diagnostics) = crate::parser::parse_expr(expr);
        if !diagnostics.is_empty() {
            return Err(EditError::Syntax(diagnostics));
        }
        let text = format!("when {expr}");
        if let Some(gate) = existing {
            return Ok(vec![replace(gate.span(), &text)]);
        }
        let pos = element.span().end;
        Ok(vec![Splice {
            span: Span::new(pos, pos),
            text: format!(" {text}"),
        }])
    }

    /// Plan [`EditOp::WrapElement`]: replace the element (to the end of its
    /// line) with `head { <element> }`, the element re-indented one level
    /// in. `head`'s first word must be a container sugar head (one with
    /// slots, such as `section`); the rest of `head` is written as given.
    pub(super) fn wrap_element(
        &self,
        scope: &str,
        path: &[usize],
        head: &str,
    ) -> Result<Vec<Splice>, EditError> {
        let element = self.element_at(scope, path)?;
        let head = head.trim();
        let word = head.split_whitespace().next().unwrap_or_default();
        let row = tables::block_sugar(word)
            .filter(|row| !row.slots.is_empty())
            .ok_or_else(|| EditError::Invalid(format!("`{word}` is not a container head")))?;
        let _ = row;
        let nl = self.newline;
        let indent = self.indent_of(element);
        let inner = format!("{indent}  ");
        let body = self.reindent(&self.element_text(element), &indent, &inner);
        let text = format!("{head} {{{nl}{inner}{body}{nl}{indent}}}");
        let end = if Self::starts_line(element) {
            self.end_of_item_line(element)
        } else {
            element.span().end
        };
        Ok(vec![replace(Span::new(element.span().start, end), &text)])
    }

    /// Plan [`EditOp::UnwrapElement`]: replace a container element with its
    /// children, each re-indented to the container's depth. An empty
    /// container is removed; an element that is not a container is
    /// [`EditError::Unsupported`].
    pub(super) fn unwrap_element(
        &self,
        scope: &str,
        path: &[usize],
    ) -> Result<Vec<Splice>, EditError> {
        let element = self.element_at(scope, path)?;
        if !Self::has_element_body(element) {
            return Err(EditError::Unsupported(format!(
                "element {} of `{scope}` (not a container)",
                path_text(path)
            )));
        }
        let children = Self::elements_of(element);
        if children.is_empty() {
            return Ok(vec![self.remove_item(element)]);
        }
        let indent = self.indent_of(element);
        let mut text = String::new();
        for (i, child) in children.iter().enumerate() {
            if i > 0 {
                text.push_str(self.newline);
                text.push_str(&indent);
            }
            let child_indent = self.indent_of(child);
            text.push_str(&self.reindent(&self.element_text(child), &child_indent, &indent));
        }
        Ok(vec![replace(element.span(), &text)])
    }

    /// Plan [`EditOp::PinElementId`]: replace the element's `#id` pin, or
    /// insert one after the generic block's type name or the sugar head's
    /// subject (see [`subject_end`]). Refuses an id that is not an
    /// identifier; a `json` block (its id lives in the literal) and a head
    /// with no known subject position are [`EditError::Unsupported`].
    pub(super) fn pin_element_id(
        &self,
        scope: &str,
        path: &[usize],
        id: &str,
    ) -> Result<Vec<Splice>, EditError> {
        if !is_ident(id) {
            return Err(EditError::Invalid(format!("`{id}` is not an id")));
        }
        let element = self.element_at(scope, path)?;
        if let Some(pin) = walk::child(element, K::IdPin) {
            return Ok(vec![replace(pin.span(), &format!("#{id}"))]);
        }
        let pos = match element.kind() {
            K::GenericBlock => walk::child(element, K::Name).map(|n| n.span().end),
            K::BlockDecl => subject_end(element),
            _ => None,
        }
        .ok_or_else(|| {
            EditError::Unsupported(format!(
                "element {} of `{scope}` (a `json` block carries its id in the literal)",
                path_text(path)
            ))
        })?;
        Ok(vec![Splice {
            span: Span::new(pos, pos),
            text: format!(" #{id}"),
        }])
    }

    /// Apply `ops` in order, each on the text the previous one produced,
    /// and return the difference from the original as one splice.
    pub(super) fn batch(&self, ops: &[EditOp]) -> Result<Vec<Splice>, EditError> {
        let mut text = self.src.to_owned();
        for op in ops {
            let parsed = crate::parse(&text);
            if !parsed.errors.is_empty() {
                return Err(EditError::Syntax(parsed.errors));
            }
            let planner = Planner::new(&parsed.cst, &text);
            let splices = planner.plan(op)?;
            text = apply(&text, &splices);
        }
        Ok(one_splice(self.src, &text).into_iter().collect())
    }
}

/// `<word> <value>` for an option, from its compiled value.
fn option_text(
    option: &BlockOption,
    key: &str,
    value: &Value,
    existing: Option<&SyntaxNode>,
) -> Result<String, EditError> {
    let word = option.word;
    let invalid = |what: &str| EditError::Invalid(format!("`{key}` takes {what}"));
    let text = match option.kind {
        PropKind::Str => quote(value.as_str().ok_or_else(|| invalid("a string"))?),
        PropKind::Num => value
            .as_u64()
            .ok_or_else(|| invalid("a number"))?
            .to_string(),
        PropKind::Bool => {
            if value.as_bool().ok_or_else(|| invalid("a boolean"))? {
                "on".to_owned()
            } else {
                "off".to_owned()
            }
        }
        PropKind::Enum(words) => {
            // A one-word enum spells a `true` (`hide terminal`); `false` is its absence.
            let word_value = match value {
                Value::Bool(true) if words.len() == 1 => words.first().copied().unwrap_or_default(),
                Value::Bool(false) if words.len() == 1 => {
                    return Err(EditError::Invalid(format!(
                        "set `{key}` to null to clear it"
                    )))
                }
                Value::String(s) if words.contains(&s.as_str()) => s.as_str(),
                _ => return Err(invalid(&format!("one of {}", words.join(", ")))),
            };
            word_value.to_owned()
        }
        PropKind::Word
        | PropKind::FieldRef
        | PropKind::EntityRef
        | PropKind::SchemaRef
        | PropKind::Permission
        | PropKind::PageRef
        | PropKind::ViewRef
        | PropKind::QueryRef
        | PropKind::EventRef => {
            let s = value.as_str().ok_or_else(|| invalid("a name"))?;
            if !s.split('.').all(is_ident) {
                return Err(invalid("a name"));
            }
            s.split('.').map(ident).collect::<Vec<_>>().join(".")
        }
        PropKind::FieldList => {
            let names = value
                .as_array()
                .ok_or_else(|| invalid("a list of field names"))?
                .iter()
                .map(|v| v.as_str().filter(|s| is_ident(s)).map(ident))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| invalid("a list of field names"))?;
            format!("[{}]", names.join(", "))
        }
        PropKind::Expr => {
            let expr = match value {
                Value::String(source) => source.trim().to_owned(),
                other => print::expr(
                    &jsonlogic::lift(other).ok_or_else(|| invalid("a JSONLogic expression"))?,
                ),
            };
            format!("when {expr}")
        }
        PropKind::Value => match value {
            Value::String(source) => source.trim().to_owned(),
            other => print::expr(
                &jsonlogic::lift(other).ok_or_else(|| invalid("a JSONLogic expression"))?,
            ),
        },
        PropKind::Sort => sort_text(option, key, value, existing)?,
        PropKind::SetExpr | PropKind::Inputs | PropKind::Json => {
            return Err(EditError::Unsupported(format!(
                "`{key}` (a {} property)",
                option.kind.name()
            )))
        }
    };
    Ok(format!("{word} {text}"))
}

/// `<field> asc|desc` for a `sort` option: the field key keeps the current
/// direction, the direction key needs a field already there.
fn sort_text(
    option: &BlockOption,
    key: &str,
    value: &Value,
    existing: Option<&SyntaxNode>,
) -> Result<String, EditError> {
    let invalid = |what: &str| EditError::Invalid(format!("`{key}` takes {what}"));

    let is_field = option.config_keys.first() == Some(&key);
    let current_field = existing.and_then(|a| walk::nth_name(a, 0)).map(|n| n.text);
    let current_dir = existing.map_or("asc", |a| {
        if walk::has_word(a, "desc") {
            "desc"
        } else {
            "asc"
        }
    });
    let (field, dir) = if is_field {
        let field = value
            .as_str()
            .filter(|s| is_ident(s))
            .ok_or_else(|| invalid("a field name"))?;
        (field.to_owned(), current_dir.to_owned())
    } else {
        let dir = match value.as_str() {
            Some("asc") => "asc",
            Some("desc") => "desc",
            _ => return Err(invalid("`asc` or `desc`")),
        };
        let field = current_field.ok_or_else(|| {
            EditError::Invalid(format!(
                "set `{}` before `{key}`",
                option.config_keys.first().copied().unwrap_or_default()
            ))
        })?;
        (field, dir.to_owned())
    };
    Ok(format!("{} {dir}", ident(&field)))
}

/// Where a sugar element's head text ends: before its body's `{`, or at
/// its end when it has none.
fn head_end(element: &SyntaxNode) -> usize {
    let mut end = element.span().start;
    for child in element.children() {
        match child {
            crate::cst::Element::Token(t) if t.is_punct("{") => return end,
            crate::cst::Element::Token(t) => end = t.span.end,
            crate::cst::Element::Node(n) => end = n.span().end,
        }
    }
    end
}

/// Where an element's subject ends — the byte a `#pin` goes after.
fn subject_end(element: &SyntaxNode) -> Option<usize> {
    let head = walk::first_word(element)?;
    match head.name() {
        "list" if walk::has_word(element, "from") => Some(
            walk::child(element, K::ArgList)
                .map(|a| a.span().end)
                .or_else(|| walk::nth_name(element, 0).map(|n| n.span.end))?,
        ),
        "list" | "board" | "field" | "related" => Some(walk::nth_name(element, 0)?.span.end),
        "section" | "action" | "stat" | "chart" => walk::tokens(element)
            .find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))
            .map(|t| t.span.end),
        "jobs" => Some(head.span.end),
        _ => None,
    }
}

/// The one splice that turns `before` into `after`: the changed middle,
/// found by trimming the common prefix and suffix on character boundaries.
fn one_splice(before: &str, after: &str) -> Option<Splice> {
    if before == after {
        return None;
    }
    let mut prefix = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(prefix) || !after.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let max_suffix = before.len().min(after.len()) - prefix;
    let mut suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count()
        .min(max_suffix);
    while !before.is_char_boundary(before.len() - suffix)
        || !after.is_char_boundary(after.len() - suffix)
    {
        suffix -= 1;
    }
    Some(Splice {
        span: Span::new(prefix, before.len() - suffix),
        text: after
            .get(prefix..after.len() - suffix)
            .unwrap_or_default()
            .to_owned(),
    })
}
