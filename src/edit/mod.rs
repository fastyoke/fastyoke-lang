// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Formatting-preserving structural edits over the lossless CST.
//!
//! An edit is planned as a list of [`Splice`]s over the printed source:
//! byte ranges of the original text and the text that replaces each. The
//! ranges are exactly the spans the operation names (a state's token, a
//! transition's line, the end of a body), so every byte outside them is
//! untouched by construction: an edit never reflows, re-indents or drops a
//! comment it does not name, so the printed text changes only where the
//! edit is about. Inserted lines inherit the indentation of the sibling
//! they land next to; the file's own newline style is kept. The spliced text is re-parsed, so the tree
//! that comes back is exactly the parser's tree for the edited source.
//!
//! The vocabulary is the canvas's: states, transitions, guards and effects
//! of a workflow; entities and fields; pages and their blocks; navigation;
//! seed rows; queries; a script's data grant. Ops that add a declaration
//! or a line take the line's source text (the canvas renders it); ops that
//! rename touch every reference, and a rename is one op with many spans.

pub(crate) mod ops;
#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
pub(crate) mod tests;

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::cst::SyntaxNode;
use crate::{Diagnostic, Span};

/// One structural edit, named by the document's own vocabulary (boards,
/// events, entities, pages, element paths) rather than by byte offsets.
/// Serializable so a fixture or an API can carry it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[non_exhaustive]
pub enum EditOp {
    /// Add a state to a workflow's `states` list, after `after` or last.
    AddState {
        /// The entity whose workflow changes.
        board: String,
        /// The new state.
        name: String,
        /// The state to insert after; `None` appends.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Rename a state everywhere the workflow and its seed rows name it.
    RenameState {
        /// The entity whose workflow changes.
        board: String,
        /// The current name.
        from: String,
        /// The new name.
        to: String,
    },
    /// Remove a state no transition uses and that is not the initial one.
    DeleteState {
        /// The entity whose workflow changes.
        board: String,
        /// The state to remove.
        name: String,
    },
    /// Add a transition line, after the transition `after` or last.
    AddTransition {
        /// The entity whose workflow changes.
        board: String,
        /// The event name.
        event: String,
        /// Source states.
        from: Vec<String>,
        /// Target state.
        to: String,
        /// The event to insert after; `None` appends.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Change a transition's source states and/or its target.
    RepointTransition {
        /// The entity whose workflow changes.
        board: String,
        /// The event to change.
        event: String,
        /// New source states, when given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Vec<String>>,
        /// New target, when given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// Remove every declaration of an event.
    DeleteTransition {
        /// The entity whose workflow changes.
        board: String,
        /// The event to remove.
        event: String,
    },
    /// Replace, add or clear a transition's guard.
    SetGuard {
        /// The entity whose workflow changes.
        board: String,
        /// The event whose guard changes.
        event: String,
        /// The new guard.
        guard: GuardOp,
    },
    /// Append a `do …` line to a transition, opening its block if needed.
    AddEffect {
        /// The entity whose workflow changes.
        board: String,
        /// The event that gains the effect.
        event: String,
        /// The line, e.g. `do notify owner "Converted"` (`do` is optional).
        line: String,
    },
    /// Remove the `index`-th `do` line of a transition.
    RemoveEffect {
        /// The entity whose workflow changes.
        board: String,
        /// The event that loses the effect.
        event: String,
        /// Zero-based position among the transition's `do` lines.
        index: usize,
    },
    /// Move one `do` line. `to` is its index in the final list.
    /// `from == to` is a no-op. An index past the end is [`EditError::NotFound`].
    MoveEffect {
        /// The entity whose workflow changes.
        board: String,
        /// The event whose effect moves.
        event: String,
        /// Zero-based position among the transition's `do` lines.
        from: usize,
        /// Index in the list after the move.
        to: usize,
    },
    /// Insert a `script` declaration with inline source.
    /// Refuses a name that is not a lexer ident, a reserved word, and a name
    /// the document already declares. Source containing `"""` is written as
    /// a hashed raw string (`#"""…"""#`).
    AddScript {
        /// The script name.
        name: String,
        /// `guard`, `action`, `compute`, `process`, or `component`.
        kind: String,
        /// Grants, printed the way the decompiler prints them.
        #[serde(default)]
        grants: Vec<String>,
        /// Inline source, written verbatim inside a raw string.
        source: String,
    },
    /// Add an empty entity declaration after `after` or after the last one.
    AddEntity {
        /// The new entity's name.
        name: String,
        /// The entity to insert after; `None` appends after the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Rename an entity everywhere the document names it.
    RenameEntity {
        /// The current name.
        from: String,
        /// The new name.
        to: String,
    },
    /// Remove an entity declaration.
    DeleteEntity {
        /// The entity to remove.
        name: String,
    },
    /// Add a field line to an entity, after `after` or after the last field.
    AddField {
        /// The entity that gains the field.
        entity: String,
        /// The line, e.g. `email: text pii`.
        line: String,
        /// The field to insert after; `None` appends.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Rename a field everywhere this entity's document names it.
    RenameField {
        /// The entity that owns the field.
        entity: String,
        /// The current field key.
        from: String,
        /// The new field key.
        to: String,
        /// The board names that belong to this entity.
        ///
        /// A page writes `board bid_lifecycle summary [ … ]`, and
        /// `bid_lifecycle` is a *schema* name that a listing's schemas asset
        /// binds to entity `bid` at install time — the source never says so
        /// and the binder never resolves it. So the caller, who can read the
        /// pairing from the tenant's schemas, supplies it here. Leaving it
        /// empty means "only what the source itself attributes to the
        /// entity", and the op then refuses rather than leave a board
        /// summary naming a field that no longer exists.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        boards: Vec<String>,
    },
    /// Remove a field declaration and its values in seed rows. Refuses while
    /// anything else still names it, the way [`EditOp::DeleteState`] refuses
    /// a state a transition uses.
    DeleteField {
        /// The entity that loses the field.
        entity: String,
        /// The field key.
        name: String,
        /// The board names that belong to this entity; see
        /// [`EditOp::RenameField`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        boards: Vec<String>,
    },
    /// Add an empty page declaration after the last page.
    AddPage {
        /// The page slug.
        slug: String,
        /// The page kind, e.g. `list`, `detail Lead`, `custom acme.x "/p"`.
        kind: String,
        /// The page title.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The entity the page renders, written after the kind as an
        /// identifier (`list Lead`); `None` leaves the kind as given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entity: Option<String>,
    },
    /// Move a page declaration before another page, or last.
    MovePage {
        /// The page to move.
        slug: String,
        /// The page to move before; `None` moves it last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    /// Remove a page declaration.
    DeletePage {
        /// The page to remove.
        slug: String,
    },
    /// Insert a block line into a page at `index` (or append).
    AddBlock {
        /// The page.
        page: String,
        /// The block line, e.g. `list Lead columns [company]`.
        line: String,
        /// Zero-based position; `None` appends.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    /// Set one key of a generic (`block … { … }` or `json { … }`) block's
    /// config; a sugar block is [`EditError::Unsupported`].
    SetBlockConfigKey {
        /// The page.
        page: String,
        /// Zero-based position of the block on the page.
        index: usize,
        /// The config key.
        key: String,
        /// The new value.
        value: serde_json::Value,
    },
    /// Move a block from one position to another on the same page.
    MoveBlock {
        /// The page.
        page: String,
        /// Current zero-based position.
        from: usize,
        /// Position after the move.
        to: usize,
    },
    /// Remove the `index`-th block of a page.
    DeleteBlock {
        /// The page.
        page: String,
        /// Zero-based position.
        index: usize,
    },
    /// Replace the navigation list, adding a `nav` declaration if none.
    SetNav {
        /// The page slugs, in order.
        slugs: Vec<String>,
    },
    /// Add a seed row line, creating a `seed demo { … }` if none.
    AddSeedRow {
        /// The row, e.g. `Lead lead3 { company: "Initech" } state New`.
        line: String,
    },
    /// Add a query declaration after the last query (or last of all).
    AddQuery {
        /// The declaration, e.g. `query hot = select * from Lead where mrr > 100`.
        source: String,
    },
    /// Rename a query everywhere the document names it.
    RenameQuery {
        /// The current name.
        from: String,
        /// The new name.
        to: String,
    },
    /// Remove a query declaration.
    DeleteQuery {
        /// The query to remove.
        name: String,
    },
    /// Replace a script's `using db …` grant; an empty list removes it.
    SetScriptGrants {
        /// The script.
        script: String,
        /// `read`, `write`, `fsm`.
        grants: Vec<String>,
    },
    // ── the canvas vocabulary ────────────────────────────────────────
    /// Give an entity that has no workflow one with a single state, the
    /// initial one; the line lands after the last field.
    AddWorkflow {
        /// The entity that gains the workflow.
        entity: String,
        /// The one state, which is also the initial state.
        initial: String,
    },
    /// Make `state` (one of the workflow's states) the initial state.
    SetInitial {
        /// The entity whose workflow changes.
        board: String,
        /// The new initial state.
        state: String,
    },
    /// Set the workflow's `guarantee` line, or remove it when `states` is empty.
    SetGuarantee {
        /// The entity whose workflow changes.
        board: String,
        /// The spine, initial state first. Empty removes the clause.
        states: Vec<String>,
    },
    /// Set a workflow or transition `idempotency` line, or remove it when `parts` is empty.
    SetIdempotency {
        /// The entity whose workflow changes.
        board: String,
        /// The event, when the clause sits on one transition. Absent means the workflow.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<String>,
        /// The atoms, in order. Empty removes the clause.
        parts: Vec<String>,
    },
    /// Mark a transition `aside`, or clear that mark.
    ToggleAside {
        /// The entity whose workflow changes.
        board: String,
        /// The event to mark.
        event: String,
        /// `true` adds `aside`; `false` removes it.
        aside: bool,
    },
    /// `place edge|replicated conflict lww|fsm|reject` on the entity, or
    /// remove the clause when `place` and `conflict` are both empty.
    SetPlace {
        /// The entity.
        entity: String,
        /// `edge` or `replicated`. Empty, with an empty conflict, removes the clause.
        place: String,
        /// `lww`, `fsm`, or `reject`.
        conflict: String,
    },
    /// `mask except Role, …` on a field, or remove it when `roles` is empty.
    SetMask {
        /// The entity.
        entity: String,
        /// The field key.
        field: String,
        /// Roles that may see the value. Empty removes the modifier.
        roles: Vec<String>,
    },
    /// `allow Role, …` on a field, or remove it when `roles` is empty.
    SetAllow {
        /// The entity.
        entity: String,
        /// The field key.
        field: String,
        /// Roles that may read and write the field. Empty removes the modifier.
        roles: Vec<String>,
    },
    /// `fail State` on every declaration of `event`, or remove it when `state` is empty.
    SetFail {
        /// The entity whose workflow changes.
        board: String,
        /// The event.
        event: String,
        /// The failure state. Empty removes `fail`.
        state: String,
    },
    /// Add `state` to the workflow's `terminal` list (creating the line
    /// after `states` if needed) or remove it from the list; a no-op when
    /// the state is already as asked.
    SetTerminal {
        /// The entity whose workflow changes.
        board: String,
        /// The state.
        state: String,
        /// Whether the state is terminal.
        terminal: bool,
    },
    /// Rename an event: every declaration of it, or only the declaration
    /// whose source states are exactly `from`. When the whole event is
    /// renamed, the `do transition <board>.<event>` effects and the
    /// `action … event <event>` blocks on the board's pages follow.
    RenameTransition {
        /// The entity whose workflow changes.
        board: String,
        /// The current event name.
        event: String,
        /// The source states of the one declaration to rename; `None`
        /// renames every declaration of the event.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Vec<String>>,
        /// The new event name; refused when the board already has it.
        new_event: String,
    },
    /// Set the display labels of an entity (`entity Lead "Lead" plural
    /// "Leads"`); `None` restores the default (the name; the name plus
    /// `s`).
    SetAliases {
        /// The entity.
        entity: String,
        /// The singular label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        singular: Option<String>,
        /// The plural label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plural: Option<String>,
    },
    /// Set one field of the `app` clause from its compiled value: `name`
    /// (the title), `slug` (the name token, printed by the decompiler's
    /// rule), `tagline`, `category`, `icon` and `classification` take a
    /// string, `industries` and `authors` a list of strings, `version` a
    /// number (`1`, the default, removes the line), `tier` and `brand`
    /// their compiled objects. `null` (or an empty icon or list) removes
    /// the line; the title and the slug cannot be removed.
    SetAppField {
        /// The field.
        key: String,
        /// The compiled value.
        value: serde_json::Value,
    },
    /// Replace every block of a page with the given compiled blocks,
    /// printed through the block sugar where it applies; a block whose id
    /// is not the implicit id of its new position keeps it as a `#pin`,
    /// and a block without an id takes the implicit id of its position.
    SetPageBlocks {
        /// The page.
        slug: String,
        /// The compiled blocks (`{ id, type, config }` each).
        blocks: Vec<serde_json::Value>,
    },
    /// Add an empty `custom` page after the last page.
    AddCustomPage {
        /// The page slug.
        slug: String,
        /// The page title.
        title: String,
        /// The extension that renders it, e.g. `acme.portal`.
        ext_id: String,
        /// The path within the extension.
        path: String,
    },
    /// Set a page's title; an empty title removes it.
    SetPageTitle {
        /// The page.
        slug: String,
        /// The title.
        title: String,
    },
    /// Replace the app clause's `bindings [ … ]` list — the primitive
    /// bindings that do not print on a transition. A binding whose trigger
    /// is exactly `on_transition` for a board and event the document
    /// declares prints as that transition's `do …` effect instead: edit it
    /// with [`EditOp::AddEffect`] / [`EditOp::RemoveEffect`], and this op
    /// refuses it. The list prints in the given order (pass the source's
    /// order to leave untouched bindings where they are); an empty list
    /// removes the line.
    SetBindings {
        /// The complete app-clause binding list (compiled binding objects).
        bindings: Vec<serde_json::Value>,
    },
    /// Insert a printed element line inside the element at `parent` (a
    /// scope body when `parent` is empty) at `index`, or last. A container
    /// head without a body (`section "x"` printed bare) is opened.
    AddElement {
        /// The scope: a page slug, `contribute:<Entity>` or `view:<name>`.
        scope: String,
        /// The index path of the parent element; empty for the scope itself.
        #[serde(default)]
        parent: Vec<usize>,
        /// Zero-based position among the parent's elements; `None` appends.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        /// The element's source line (a sugar line or `block … { … }`).
        line: String,
    },
    /// Move an element (with its body) into another container, or to
    /// another position in its own; the element's text is re-indented to
    /// its new depth.
    ///
    /// `to`'s parent path names the container as the tree stands before the
    /// move; its last index is the element's position among that
    /// container's elements once it has been taken out. So moving `[0]` to
    /// `[2, 0]` lands first in the container that is `[2]` now (`[1]` after
    /// the move), and moving `[0]` to `[2]` in the same container puts it
    /// after the element that is `[2]` now.
    MoveElement {
        /// The scope.
        scope: String,
        /// The element's current index path.
        from: Vec<usize>,
        /// The container's current index path, then the element's index in
        /// it after the move.
        to: Vec<usize>,
    },
    /// Remove an element and its body.
    DeleteElement {
        /// The scope.
        scope: String,
        /// The element's index path.
        path: Vec<usize>,
    },
    /// Set one property of an element by its compiled config key: an option
    /// word is rewritten in place, added at its canonical position or
    /// removed on `null`; the head's subject is rewritten when the key is
    /// the subject's; a generic block's member is set. A key the sugar head
    /// cannot print is [`EditError::NeedsGenericForm`] unless `convert`,
    /// which rewrites the element as `block <type> { … }`.
    SetElementProp {
        /// The scope.
        scope: String,
        /// The element's index path.
        path: Vec<usize>,
        /// The compiled config key (the schema's `config_key`).
        key: String,
        /// The new value; `null` removes the property.
        value: serde_json::Value,
        /// Allow the sugar-to-generic conversion.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        convert: bool,
    },
    /// Add, replace or remove (`None`) the element's trailing `when` gate.
    SetElementGate {
        /// The scope.
        scope: String,
        /// The element's index path.
        path: Vec<usize>,
        /// The gate expression source, or `None` to remove it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expr: Option<String>,
    },
    /// Wrap an element in a container: `head { <element> }`.
    WrapElement {
        /// The scope.
        scope: String,
        /// The element's index path.
        path: Vec<usize>,
        /// The container's head line, e.g. `section "Details"`.
        head: String,
    },
    /// Replace a container element by its children, lifted one level.
    UnwrapElement {
        /// The scope.
        scope: String,
        /// The container's index path.
        path: Vec<usize>,
    },
    /// Pin an element's id (`#id` after its subject), replacing any pin.
    PinElementId {
        /// The scope.
        scope: String,
        /// The element's index path.
        path: Vec<usize>,
        /// The id to pin.
        id: String,
    },
    /// Lift an element (with its body) into a new `view` declaration whose
    /// parameters are the subtree's free bindings (`this` typed by the
    /// scope's entity, an enclosing `each`'s variable, the enclosing view's
    /// parameters), and replace it by `use <name> (<args>)`. The
    /// declaration lands after the last view, else after the last entity.
    ExtractView {
        /// The scope.
        scope: String,
        /// The element's index path.
        path: Vec<usize>,
        /// The new view's name.
        name: String,
    },
    /// Replace a `use` by its view's body with the arguments substituted,
    /// and delete the view; refused when the view has other uses.
    InlineView {
        /// The scope.
        scope: String,
        /// The `use` element's index path.
        path: Vec<usize>,
    },
    /// Replace the items of a body (a scope's, or a container element's)
    /// with `text`, element lines re-indented to the body's depth; nothing
    /// outside the braces changes. `text` that does not parse as element
    /// items is [`EditError::Syntax`] with spans relative to `text`.
    ReplaceBody {
        /// The scope.
        scope: String,
        /// The index path of the container whose body is replaced; empty
        /// for the scope's own body.
        #[serde(default)]
        parent: Vec<usize>,
        /// The new body: element lines, as written in a source.
        text: String,
    },
    /// Declare a `component` script after the last declaration:
    /// `script <name> component [props (…)]
    /// [using sdk …] from "<path>"`. Refused when a script or view of that
    /// name exists.
    AddComponent {
        /// The component name.
        name: String,
        /// The typed props as compiled `ScriptProp` values.
        #[serde(default)]
        props: Vec<serde_json::Value>,
        /// The grant words (`sdk:`-prefixed or bare).
        #[serde(default)]
        grant: Vec<String>,
        /// The sidecar path, relative to the source.
        path: String,
    },
    /// Replace a component's `props (…)`; an empty list removes the clause.
    SetComponentProps {
        /// The component.
        name: String,
        /// The compiled `ScriptProp` values.
        props: Vec<serde_json::Value>,
    },
    /// Replace a component's `using sdk …`; an empty list removes it.
    SetComponentGrant {
        /// The component.
        name: String,
        /// The grant words.
        grant: Vec<String>,
    },
    /// Rewrite a component's `from "<path>"`.
    SetComponentPath {
        /// The component.
        name: String,
        /// The new sidecar path.
        path: String,
    },
    /// Rename a component and every `use` that mounts it.
    RenameComponent {
        /// The current name.
        from: String,
        /// The new name.
        to: String,
    },
    /// Remove a component declaration; refused while a `use` mounts it.
    DeleteComponent {
        /// The component.
        name: String,
    },
    /// Declare an `spa` page after the last page: `page <slug> "<title>"
    /// spa from "<dir>/" [using sdk …] {}`.
    AddSpaPage {
        /// The page slug.
        slug: String,
        /// The page title.
        title: String,
        /// The directory (a trailing slash is added).
        dir: String,
        /// The grant words.
        #[serde(default)]
        grant: Vec<String>,
    },
    /// Rewrite an `spa` page's directory.
    SetSpaDir {
        /// The page.
        slug: String,
        /// The new directory.
        dir: String,
    },
    /// Replace an `spa` page's `using sdk …`; an empty list removes it.
    SetPageGrant {
        /// The page.
        slug: String,
        /// The grant words.
        grant: Vec<String>,
    },
    /// Declare a view after the last view (or the last entity): `view
    /// <name> (<params>) { <body> }` with the body's element lines.
    AddView {
        /// The view name.
        name: String,
        /// The parameters as written (`lead: Lead`).
        #[serde(default)]
        params: Vec<String>,
        /// The body: element lines, as written in a source.
        #[serde(default)]
        body: String,
    },
    /// Rename a view and every `use` that mounts it.
    RenameView {
        /// The current name.
        from: String,
        /// The new name.
        to: String,
    },
    /// Remove a view declaration; refused while a `use` mounts it.
    DeleteView {
        /// The view.
        name: String,
    },
    /// Set one named argument of a `use` mount to a value written as in a
    /// source; a name the mount does not pass is added.
    SetUseArg {
        /// The scope.
        scope: String,
        /// The index path of the `use` element.
        path: Vec<usize>,
        /// The argument name.
        name: String,
        /// The value text (`this`, `order`, `"front"`, `compact`, `7`).
        value: String,
    },
    /// Apply ops in order on one tree; the result is one splice covering
    /// everything that changed, and any failing op fails the batch.
    Batch {
        /// The ops, applied in order.
        ops: Vec<EditOp>,
    },
}

/// The guard a [`EditOp::SetGuard`] sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GuardOp {
    /// `requires a, b`
    Requires {
        /// The required fields.
        fields: Vec<String>,
    },
    /// `when <expr>`
    When {
        /// The expression source.
        expr: String,
    },
    /// No guard.
    Clear,
}

/// Why an edit could not be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditError {
    /// The target the op names is not in the tree.
    NotFound(String),
    /// The op would leave the document inconsistent.
    Invalid(String),
    /// The op cannot be expressed on this construct.
    Unsupported(String),
    /// The edited text does not parse; the diagnostics say where.
    Syntax(Vec<Diagnostic>),
    /// The sugar head cannot print this key; re-issue with `convert: true`
    /// to rewrite the element as `block <type> { … }`.
    NeedsGenericForm {
        /// The config key the head has no option word for.
        key: String,
    },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(what) => write!(f, "{what} not found"),
            Self::Invalid(why) => write!(f, "{why}"),
            Self::Unsupported(what) => write!(f, "{what} cannot be edited this way"),
            Self::NeedsGenericForm { key } => write!(
                f,
                "`{key}` has no option word on this head; convert the element to `block <type> {{ … }}` to set it"
            ),
            Self::Syntax(diagnostics) => {
                write!(f, "the edited source does not parse:")?;
                for d in diagnostics {
                    write!(f, " {} ({}..{})", d.message, d.span.start, d.span.end)?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for EditError {}

/// One replacement in the source: `span` of the original text becomes
/// `text`. An insertion has an empty span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Splice {
    /// The bytes replaced, in the original text.
    pub span: Span,
    /// The replacement.
    pub text: String,
}

/// One `do` line of a transition, in source order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EffectLine {
    /// Zero-based position among the transition's `do` lines.
    pub index: usize,
    /// The verb after `do` (`webhook`, `notify`, `algorithm`, `run`, `raw`, …).
    pub verb: String,
    /// The line as written, without its indentation (`do webhook "a"`).
    pub line: String,
}

/// The `do` lines of `event` on `board`, in source order.
///
/// A transition with no effect block returns an empty list. Notify and
/// schedule are included here even though they compile to bindings rather
/// than `transition.actions`.
///
/// # Errors
///
/// [`EditError::NotFound`] when the board or the event is missing.
pub fn transition_effects(
    cst: &SyntaxNode,
    board: &str,
    event: &str,
) -> Result<Vec<EffectLine>, EditError> {
    let src = cst.print();
    ops::Planner::new(cst, &src).transition_effects(board, event)
}

/// Where the document uses a field, in words, once each: the reasons
/// [`EditOp::DeleteField`] would refuse. Empty when nothing does.
#[must_use]
pub fn field_uses(cst: &SyntaxNode, entity: &str, field: &str, boards: &[String]) -> Vec<String> {
    let src = cst.print();
    ops::Planner::new(cst, &src).field_uses(entity, field, boards)
}

/// Plan the splices of `op` over `cst` without applying them.
///
/// # Errors
///
/// [`EditError::NotFound`], [`EditError::Invalid`] or
/// [`EditError::Unsupported`], as the op's documentation says.
pub fn plan(cst: &SyntaxNode, op: &EditOp) -> Result<Vec<Splice>, EditError> {
    let src = cst.print();
    let planner = ops::Planner::new(cst, &src);
    let mut splices = planner.plan(op)?;
    splices.sort_by_key(|s| (s.span.start, s.span.end));
    Ok(splices)
}

/// Apply splices to `src`. Splices must not overlap; they are applied from
/// the end so earlier offsets stay valid.
#[must_use]
pub fn apply(src: &str, splices: &[Splice]) -> String {
    let mut ordered: Vec<&Splice> = splices.iter().collect();
    ordered.sort_by_key(|s| (s.span.start, s.span.end));
    let mut out = String::with_capacity(src.len());
    let mut cursor = 0;
    for splice in ordered {
        let start = splice.span.start.clamp(cursor, src.len());
        let end = splice.span.end.clamp(start, src.len());
        out.push_str(src.get(cursor..start).unwrap_or_default());
        out.push_str(&splice.text);
        cursor = end;
    }
    out.push_str(src.get(cursor..).unwrap_or_default());
    out
}

/// The current items of a body (a scope's, or a container element's) as
/// source lines at column zero: what a `ReplaceBody` edit replaces, and
/// what an assistant is shown before it writes the replacement.
///
/// # Errors
///
/// [`EditError::NotFound`] for a scope or path that does not exist,
/// [`EditError::Unsupported`] for an element without a body.
pub fn body_text(cst: &SyntaxNode, scope: &str, parent: &[usize]) -> Result<String, EditError> {
    let src = cst.print();
    ops::Planner::new(cst, &src).body_text(scope, parent)
}

/// Apply one edit to a tree.
///
/// # Errors
///
/// As [`plan`], plus [`EditError::Syntax`] when the edited text does not
/// parse cleanly although the original did (a malformed line was given).
pub fn edit(cst: &SyntaxNode, op: &EditOp) -> Result<SyntaxNode, EditError> {
    let src = cst.print();
    let splices = plan(cst, op)?;
    let edited = apply(&src, &splices);
    let parsed = crate::parse(&edited);
    if !parsed.errors.is_empty() && crate::parse(&src).errors.is_empty() {
        return Err(EditError::Syntax(parsed.errors));
    }
    Ok(parsed.cst)
}
