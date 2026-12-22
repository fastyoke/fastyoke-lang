// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Catalog keys for the user-visible strings of a compiled Yoke.
//!
//! [`message_keys`] is the source of truth for the key scheme. It walks a
//! document and does not require the keys to already be stored on it.
//! [`stamp_listing_keys`] writes the label key onto fields, pages, entities
//! and block config when `extra.listing` is set, so an installed document
//! can call `t(key)`. Decompile does not print `message_key`; the next
//! compile fills it again.
//!
//! A document with no listing is not stamped. Stamping `yoke.tenant.<slug>`
//! on every compile would change the canonical JSON of every 1.x document.
//! Call [`message_keys`] with `tenant.<slug>` for that draft.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::compiled::{Board, CompiledDoc, Entity};
use crate::diagnostics::DiagMeta;
use crate::humanize::sentence_case_label;
use crate::{Diagnostic, Span};

/// One catalog string. `key` is the message key; `value` is the US English
/// source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogString {
    /// `yoke.<listing>.…`
    pub key: String,
    /// The US English source text.
    pub value: String,
}

/// The strings a document contributes, plus any `compile/unstable-message-key`
/// warnings. A warning means a block with a translatable string had no
/// stable anchor and the key uses `ordinal-<n>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageKeys {
    /// Catalog rows, sorted by key.
    pub strings: Vec<CatalogString>,
    /// Unstable anchors. Compile still succeeds.
    pub warnings: Vec<Diagnostic>,
}

/// Walk `doc` and return its catalog strings for `listing_id`.
///
/// `listing_id` is the marketplace id (`fastyoke.helpdesk`) or, for a
/// tenant draft, `tenant.<app slug>`. The key prefix is `yoke.<listing_id>`.
#[must_use]
pub fn message_keys(doc: &CompiledDoc, listing_id: &str) -> MessageKeys {
    let mut clone = doc.clone();
    fill(&mut clone, listing_id)
}

/// Write label keys onto `doc` when it already carries `extra.listing`.
pub fn stamp_listing_keys(doc: &mut CompiledDoc) {
    let Some(listing) = listing_id(doc) else {
        return;
    };
    let _ = fill(doc, &listing);
}

/// The listing id stored at `extra.listing`, if it is a non-empty string.
/// `None` means the document is not stamped.
fn listing_id(doc: &CompiledDoc) -> Option<String> {
    doc.extra
        .get("listing")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// Accumulates catalog rows and unstable-key warnings during one walk.
///
/// Rows are keyed in a [`BTreeMap`] so [`Sink::finish`] returns them sorted
/// by key, and the first string recorded for a key wins.
struct Sink {
    /// Message key to US English source text.
    rows: BTreeMap<String, String>,
    /// `compile/unstable-message-key` warnings, in walk order.
    warnings: Vec<Diagnostic>,
}

impl Sink {
    /// Record `value` under `key`. Empty strings are skipped. A key already
    /// mapped to a different string keeps its first value and adds a
    /// warning, because two strings sharing one key would collide in the
    /// catalog; the same string under the same key is a silent no-op.
    fn record(&mut self, key: String, value: &str) {
        if value.is_empty() {
            return;
        }
        if let Some(existing) = self.rows.get(&key) {
            if existing != value {
                self.warnings.push(Diagnostic::new(
                    DiagMeta::COMPILE_UNSTABLE_MESSAGE_KEY,
                    Span::new(0, 0),
                    format!("`{key}` already maps to a different string"),
                ));
            }
            return;
        }
        self.rows.insert(key, value.to_owned());
    }

    /// Warn that a translatable string in `scope` (a page slug, contributed
    /// entity or view name) fell back to the positional `anchor`.
    fn warn(&mut self, scope: &str, anchor: &str) {
        self.warnings.push(Diagnostic::new(
            DiagMeta::COMPILE_UNSTABLE_MESSAGE_KEY,
            Span::new(0, 0),
            format!("`{scope}` has no stable anchor; the key uses `{anchor}`"),
        ));
    }

    /// Consume the sink into a [`MessageKeys`] with rows sorted by key.
    fn finish(self) -> MessageKeys {
        MessageKeys {
            strings: self
                .rows
                .into_iter()
                .map(|(key, value)| CatalogString { key, value })
                .collect(),
            warnings: self.warnings,
        }
    }
}

/// Join `yoke.<listing_id>` and `parts` with dots into one message key.
fn yoke_key(listing_id: &str, parts: &[&str]) -> String {
    let mut key = format!("yoke.{listing_id}");
    for part in parts {
        key.push('.');
        key.push_str(part);
    }
    key
}

/// The walk behind [`message_keys`] and [`stamp_listing_keys`].
///
/// Records the app name and tagline, each entity (with its board, if any),
/// boards with no matching entity, then the blocks of every page,
/// contribution and view. Writes `message_key` onto entities, fields, page
/// titles and labelled block configs as it goes, so callers that only want
/// the strings pass a clone. Each page, contribution and view numbers its
/// positional anchors from zero.
fn fill(doc: &mut CompiledDoc, listing_id: &str) -> MessageKeys {
    let mut sink = Sink {
        rows: BTreeMap::new(),
        warnings: Vec::new(),
    };
    sink.record(yoke_key(listing_id, &["app", "name"]), &doc.meta.name);
    sink.record(yoke_key(listing_id, &["app", "tagline"]), &doc.meta.tagline);

    let boards = doc.boards.clone();
    let mut seen = Vec::new();
    for entity in &mut doc.entities {
        let board = boards.iter().find(|b| b.entity_name == entity.name);
        catalog_entity(listing_id, entity, board, &mut sink);
        seen.push(entity.name.clone());
    }
    for board in &doc.boards {
        if seen.iter().any(|name| name == &board.entity_name) {
            continue;
        }
        catalog_board_only(listing_id, board, &mut sink);
    }

    for page in &mut doc.pages {
        let prefix = yoke_key(listing_id, &["page", &page.slug]);
        if let Some(title) = page.title.clone().filter(|t| !t.is_empty()) {
            let key = format!("{prefix}.title");
            sink.record(key.clone(), &title);
            page.message_key = Some(key);
        }
        let mut ordinal = 0_u32;
        walk_blocks(
            &mut page.blocks,
            &prefix,
            &page.slug,
            &mut ordinal,
            &mut sink,
        );
    }
    for contribution in &mut doc.contributions {
        let prefix = yoke_key(listing_id, &["contribute", &contribution.target_entity]);
        let mut ordinal = 0_u32;
        walk_blocks(
            &mut contribution.blocks,
            &prefix,
            &contribution.target_entity,
            &mut ordinal,
            &mut sink,
        );
    }
    for view in &mut doc.views {
        let prefix = yoke_key(listing_id, &["view", &view.name]);
        let mut ordinal = 0_u32;
        walk_blocks(&mut view.root, &prefix, &view.name, &mut ordinal, &mut sink);
    }
    sink.finish()
}

/// Catalog one entity: its singular name (the board alias when a board
/// exists, else the entity name), the plural when it is not the default
/// `<name>s`, a sentence-case label per board state, and per field the
/// label (falling back to the humanized key), help, validation message and
/// option labels. Stamps the name key on the entity and each label key on
/// its field.
fn catalog_entity(listing_id: &str, entity: &mut Entity, board: Option<&Board>, sink: &mut Sink) {
    let singular = match board {
        Some(board) => board.ui_aliases.singular.clone(),
        None => entity.name.clone(),
    };
    let name_key = yoke_key(listing_id, &["entity", &entity.name, "name"]);
    sink.record(name_key.clone(), &singular);
    entity.message_key = Some(name_key);
    if let Some(board) = board {
        if board.ui_aliases.plural != format!("{}s", entity.name) {
            sink.record(
                yoke_key(listing_id, &["entity", &entity.name, "plural"]),
                &board.ui_aliases.plural,
            );
        }
        for state in &board.states {
            sink.record(
                yoke_key(listing_id, &["entity", &entity.name, "state", &state.name]),
                &sentence_case_label(&state.name),
            );
        }
    }
    for field in &mut entity.fields {
        let label = field
            .label
            .clone()
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| sentence_case_label(&field.key));
        let label_key = yoke_key(
            listing_id,
            &["entity", &entity.name, "field", &field.key, "label"],
        );
        sink.record(label_key.clone(), &label);
        field.message_key = Some(label_key);
        if let Some(help) = field.help.clone().filter(|h| !h.is_empty()) {
            sink.record(
                yoke_key(
                    listing_id,
                    &["entity", &entity.name, "field", &field.key, "help"],
                ),
                &help,
            );
        }
        if let Some(message) = field
            .validate
            .as_ref()
            .map(|v| v.message.clone())
            .filter(|m| !m.is_empty())
        {
            sink.record(
                yoke_key(
                    listing_id,
                    &["entity", &entity.name, "field", &field.key, "validate"],
                ),
                &message,
            );
        }
        for option in &field.options {
            if option.is_empty() {
                continue;
            }
            sink.record(
                yoke_key(
                    listing_id,
                    &[
                        "entity",
                        &entity.name,
                        "field",
                        &field.key,
                        "option",
                        option,
                    ],
                ),
                &sentence_case_label(option),
            );
        }
    }
}

/// Catalog a board whose entity is not declared in this document: the
/// singular alias, the plural when it differs from `<name>s`, and one label
/// per state. Nothing is stamped, because there is no entity to stamp.
fn catalog_board_only(listing_id: &str, board: &Board, sink: &mut Sink) {
    sink.record(
        yoke_key(listing_id, &["entity", &board.entity_name, "name"]),
        &board.ui_aliases.singular,
    );
    if board.ui_aliases.plural != format!("{}s", board.entity_name) {
        sink.record(
            yoke_key(listing_id, &["entity", &board.entity_name, "plural"]),
            &board.ui_aliases.plural,
        );
    }
    for state in &board.states {
        sink.record(
            yoke_key(
                listing_id,
                &["entity", &board.entity_name, "state", &state.name],
            ),
            &sentence_case_label(&state.name),
        );
    }
}

/// Config fields that name what a block is about, in priority order. The
/// first non-empty one becomes the block's anchor, which keeps its keys
/// stable when blocks are reordered.
const ANCHOR_FIELDS: &[&str] = &[
    "field_key",
    "event_type",
    "action",
    "query",
    "entity_name",
    "schema_name",
    "related_entity_name",
];

/// Walk one top-level block list (a page, contribution or view root),
/// first finding the anchors that more than one differently labelled block
/// would share.
fn walk_blocks(
    blocks: &mut [Value],
    prefix: &str,
    scope: &str,
    ordinal: &mut u32,
    sink: &mut Sink,
) {
    let shared = shared_label_anchors(blocks);
    for block in blocks {
        walk_block(block, prefix, scope, ordinal, sink, &shared);
    }
}

/// Anchors whose blocks on this page carry different labels. Those blocks
/// use their pinned id so both strings stay in the catalog.
fn shared_label_anchors(blocks: &[Value]) -> BTreeSet<String> {
    let mut labels: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    collect_label_anchors(blocks, &mut labels);
    labels
        .into_iter()
        .filter_map(|(anchor, values)| (values.len() > 1).then_some(anchor))
        .collect()
}

/// Gather, for every block reachable from `blocks`, its semantic anchor and
/// the set of labels blocks with that anchor carry. Blocks without an `id`,
/// `type` or object `config` are skipped.
fn collect_label_anchors(blocks: &[Value], labels: &mut BTreeMap<String, BTreeSet<String>>) {
    for block in blocks {
        let Some(obj) = block.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(block_type) = obj.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(config) = obj.get("config").and_then(Value::as_object) else {
            continue;
        };
        if let Some(anchor) = semantic_anchor(block_type, id, config) {
            if let Some(label) = config_string(config, "label") {
                labels.entry(anchor).or_default().insert(label);
            }
        }
        collect_nested_labels(config, labels);
    }
}

/// Recurse into the containers of one block config: `children`, each
/// `columns` entry, and each tab's child list.
fn collect_nested_labels(
    config: &Map<String, Value>,
    labels: &mut BTreeMap<String, BTreeSet<String>>,
) {
    if let Some(children) = config.get("children").and_then(Value::as_array) {
        collect_label_anchors(children, labels);
    }
    if let Some(columns) = config.get("columns").and_then(Value::as_array) {
        for column in columns {
            if let Some(items) = column.as_array() {
                collect_label_anchors(items, labels);
            }
        }
    }
    if let Some(tabs) = config.get("tabs").and_then(Value::as_array) {
        for tab in tabs {
            if let Some(items) = tab_child_array(tab) {
                collect_label_anchors(items, labels);
            }
        }
    }
}

/// Catalog one block and recurse into its containers.
///
/// The anchor is the semantic anchor or, failing that, the next ordinal. A
/// shared anchor (see [`shared_label_anchors`]) is replaced by the block's
/// pinned id when it has one. Records `label` (and stamps `message_key` on
/// the config), `empty_message`, `confirm`, `help` and each input's label
/// and help. An ordinal anchor on a block with any such string adds a
/// warning. Values that are not well-formed blocks are ignored.
fn walk_block(
    block: &mut Value,
    prefix: &str,
    scope: &str,
    ordinal: &mut u32,
    sink: &mut Sink,
    shared: &BTreeSet<String>,
) {
    let Some(obj) = block.as_object() else {
        return;
    };
    let Some(id) = obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
        return;
    };
    let Some(block_type) = obj.get("type").and_then(Value::as_str).map(str::to_owned) else {
        return;
    };
    let Some(config) = obj.get("config").and_then(Value::as_object) else {
        return;
    };
    let (mut anchor, mut unstable) = block_anchor(&block_type, &id, config, ordinal);
    if shared.contains(&anchor)
        && id != anchor
        && !id.is_empty()
        && !is_implicit_id(&id, &block_type)
    {
        anchor.clone_from(&id);
        unstable = false;
    }
    let label = config_string(config, "label");
    let empty = config_string(config, "empty_message");
    let confirm = config_string(config, "confirm");
    let help = config_string(config, "help");
    let inputs = input_strings(config);
    let has_string = label.is_some()
        || empty.is_some()
        || confirm.is_some()
        || help.is_some()
        || !inputs.is_empty();
    if unstable && has_string {
        sink.warn(scope, &anchor);
    }
    if let Some(label) = label {
        let key = format!("{prefix}.{anchor}.label");
        sink.record(key.clone(), &label);
        if let Some(config) = block.get_mut("config").and_then(Value::as_object_mut) {
            config.insert("message_key".to_owned(), Value::String(key));
        }
    }
    if let Some(empty) = empty {
        sink.record(format!("{prefix}.{anchor}.empty"), &empty);
    }
    if let Some(confirm) = confirm {
        sink.record(format!("{prefix}.{anchor}.confirm"), &confirm);
    }
    if let Some(help) = help {
        sink.record(format!("{prefix}.{anchor}.help"), &help);
    }
    for (name, input_label, input_help) in inputs {
        if let Some(input_label) = input_label {
            sink.record(
                format!("{prefix}.{anchor}.input.{name}.label"),
                &input_label,
            );
        }
        if let Some(input_help) = input_help {
            sink.record(format!("{prefix}.{anchor}.input.{name}.help"), &input_help);
        }
    }
    if let Some(config) = block.get_mut("config") {
        walk_nested(config, prefix, scope, ordinal, sink, shared);
    }
}

/// Recurse into the containers of a block config: `children`, each
/// `columns` list and `tabs`.
fn walk_nested(
    config: &mut Value,
    prefix: &str,
    scope: &str,
    ordinal: &mut u32,
    sink: &mut Sink,
    shared: &BTreeSet<String>,
) {
    let Some(map) = config.as_object_mut() else {
        return;
    };
    if let Some(children) = map.get_mut("children") {
        walk_list(children, prefix, scope, ordinal, sink, shared);
    }
    if let Some(columns) = map.get_mut("columns") {
        if let Some(cols) = columns.as_array_mut() {
            for col in cols {
                walk_list(col, prefix, scope, ordinal, sink, shared);
            }
        }
    }
    if let Some(tabs) = map.get_mut("tabs") {
        walk_tabs(tabs, prefix, scope, ordinal, sink, shared);
    }
}

/// Walk a container list whose items are blocks (with `type` and
/// `config`) or tabs (with `label` and a child list); anything else is
/// skipped.
fn walk_list(
    value: &mut Value,
    prefix: &str,
    scope: &str,
    ordinal: &mut u32,
    sink: &mut Sink,
    shared: &BTreeSet<String>,
) {
    let Some(items) = value.as_array_mut() else {
        return;
    };
    for item in items {
        if item.get("type").and_then(Value::as_str).is_some() && item.get("config").is_some() {
            walk_block(item, prefix, scope, ordinal, sink, shared);
        } else if item.get("label").is_some() && tab_child_array(item).is_some() {
            walk_tab(item, prefix, scope, ordinal, sink, shared);
        }
    }
}

/// Walk every tab in a `tabs` array; a non-array value is ignored.
fn walk_tabs(
    value: &mut Value,
    prefix: &str,
    scope: &str,
    ordinal: &mut u32,
    sink: &mut Sink,
    shared: &BTreeSet<String>,
) {
    let Some(tabs) = value.as_array_mut() else {
        return;
    };
    for tab in tabs {
        walk_tab(tab, prefix, scope, ordinal, sink, shared);
    }
}

/// Catalog a tab label and walk its children.
///
/// The tab's anchor is its pinned id, else `tab-<id>` of its first pinned
/// child block, else the next ordinal (which warns when the tab has a
/// label). Children are read from `children`, or `blocks` when there is no
/// `children` key.
fn walk_tab(
    tab: &mut Value,
    prefix: &str,
    scope: &str,
    ordinal: &mut u32,
    sink: &mut Sink,
    shared: &BTreeSet<String>,
) {
    let label = tab.get("label").and_then(Value::as_str).map(str::to_owned);
    let tab_id = tab.get("id").and_then(Value::as_str).and_then(|id| {
        if id.is_empty() || is_implicit_id(id, "tab") {
            None
        } else {
            Some(id.to_owned())
        }
    });
    let child_anchor = first_pinned_block_id(tab).map(|id| format!("tab-{id}"));
    let (anchor, unstable) = if let Some(id) = tab_id {
        (id, false)
    } else if let Some(anchor) = child_anchor {
        (anchor, false)
    } else {
        let n = *ordinal;
        *ordinal += 1;
        (format!("ordinal-{n}"), true)
    };
    if unstable && label.is_some() {
        sink.warn(scope, &anchor);
    }
    if let Some(label) = label {
        sink.record(format!("{prefix}.{anchor}.label"), &label);
    }
    let item_key = if tab.get("children").is_some() {
        Some("children")
    } else if tab.get("blocks").is_some() {
        Some("blocks")
    } else {
        None
    };
    if let Some(key) = item_key {
        if let Some(children) = tab.get_mut(key) {
            walk_list(children, prefix, scope, ordinal, sink, shared);
        }
    }
}

/// A tab's child blocks: `children` if present, else `blocks`; `None` when
/// neither is an array.
fn tab_child_array(tab: &Value) -> Option<&Vec<Value>> {
    tab.get("children")
        .or_else(|| tab.get("blocks"))
        .and_then(Value::as_array)
}

/// The first child block id that was pinned by the author rather than
/// generated. A child without a string `id` or `type` is skipped; `None`
/// means no child qualifies.
fn first_pinned_block_id(tab: &Value) -> Option<String> {
    let items = tab_child_array(tab)?;
    for item in items {
        let (Some(id), Some(block_type)) = (
            item.get("id").and_then(Value::as_str),
            item.get("type").and_then(Value::as_str),
        ) else {
            continue;
        };
        if !id.is_empty() && !is_implicit_id(id, block_type) {
            return Some(id.to_owned());
        }
    }
    None
}

/// The anchor a block's keys hang off, if it has a stable one: the first
/// non-empty [`ANCHOR_FIELDS`] value, else `expr-<hash>` of a non-null
/// `value` expression, else a pinned (non-implicit) id. `None` means the
/// caller must fall back to an ordinal.
fn semantic_anchor(block_type: &str, id: &str, config: &Map<String, Value>) -> Option<String> {
    for field in ANCHOR_FIELDS {
        if let Some(value) = config.get(*field).and_then(Value::as_str) {
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    if let Some(value) = config.get("value") {
        if !value.is_null() {
            let raw = serde_json::to_string(value).unwrap_or_default();
            return Some(format!("expr-{:08x}", fnv1a(raw.as_bytes())));
        }
    }
    if !id.is_empty() && !is_implicit_id(id, block_type) {
        return Some(id.to_owned());
    }
    None
}

/// The block's [`semantic_anchor`], or `ordinal-<n>` from the running
/// counter. The `bool` is `true` for the ordinal fallback, which is
/// unstable because inserting a block earlier shifts every later key.
fn block_anchor(
    block_type: &str,
    id: &str,
    config: &Map<String, Value>,
    ordinal: &mut u32,
) -> (String, bool) {
    if let Some(anchor) = semantic_anchor(block_type, id, config) {
        return (anchor, false);
    }
    let n = *ordinal;
    *ordinal += 1;
    (format!("ordinal-{n}"), true)
}

/// Whether `id` is a compiler-generated id: `<block_type>-` followed by
/// exactly eight hex digits. Such ids are not used as anchors.
fn is_implicit_id(id: &str, block_type: &str) -> bool {
    let prefix = format!("{block_type}-");
    let Some(rest) = id.strip_prefix(&prefix) else {
        return false;
    };
    rest.len() == 8 && rest.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The config field `field` as an owned string; `None` when missing, not a
/// string, or empty.
fn config_string(config: &Map<String, Value>, field: &str) -> Option<String> {
    config
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The `(name, label, help)` of each entry in a block's `inputs` array that
/// has a non-empty name and at least one of label and help.
fn input_strings(config: &Map<String, Value>) -> Vec<(String, Option<String>, Option<String>)> {
    let Some(inputs) = config.get("inputs").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for input in inputs {
        let Some(map) = input.as_object() else {
            continue;
        };
        let Some(name) = map.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let label = map
            .get("label")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let help = map
            .get("help")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if label.is_some() || help.is_some() {
            out.push((name.to_owned(), label, help));
        }
    }
    out
}

/// 32-bit FNV-1a hash, used to derive a short stable anchor from an
/// expression's JSON.
fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::first_pinned_block_id;

    #[test]
    fn a_child_without_an_id_does_not_hide_a_later_pinned_one() {
        let tab = json!({ "children": [
            { "type": "text", "config": {} },
            { "id": 7, "type": "text" },
            { "id": "summary", "type": "text" }
        ] });
        assert_eq!(first_pinned_block_id(&tab), Some("summary".to_owned()));
    }
}
