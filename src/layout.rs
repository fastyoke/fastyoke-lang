// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Nested children of compiled layout blocks, and the index paths that
//! name them.
//!
//! A `section` nests its children in the source (`section "…" { … }`), but
//! the other containers — `columns`, `tabs`, `form`, `card`, `split_pane`
//! — are generic blocks whose children sit inside a JSON literal. This
//! module is the one walker over those literals: it names each nested
//! child by an **index path** relative to its block, the same path the
//! binder, the emitter, the edit ops and the outline use, so an implicit
//! id computed anywhere agrees with the one computed everywhere else.
//!
//! The path convention:
//!
//! | config slot | child | path |
//! |---|---|---|
//! | `children: [a, b]` | `b` | `[1]` |
//! | `children: [[a], [b, c]]` or `columns: [[a], [b, c]]` (`columns`) | `c` | `[1, 1]` |
//! | `tabs: [{ children: [a] }, { children: [b] }]` | `b` | `[1, 0]` |
//! | `master: a, detail: [b, c]` (`split_pane`) | `a`, `c` | `[0]`, `[2]` |
//!
//! The slots are visited in that order. A generic block's children are
//! walked for their ids only; the edit ops address them as one item
//! (`SetBlockConfigKey`), never as elements.

use serde_json::{Map, Value};

use crate::bind::implicit_block_id;

/// The nested children of `block`, each with its index path relative to
/// the block, in the order the language addresses them.
#[must_use]
pub fn nested_children(block: &Value) -> Vec<(Vec<usize>, &Value)> {
    let mut out = Vec::new();
    let Some(config) = block.get("config").and_then(Value::as_object) else {
        return out;
    };
    if let Some(children) = config.get("children").and_then(Value::as_array) {
        if is_two_dimensional(children) {
            for (i, column) in children.iter().enumerate() {
                for (j, child) in column.as_array().into_iter().flatten().enumerate() {
                    out.push((vec![i, j], child));
                }
            }
        } else {
            for (k, child) in children.iter().enumerate() {
                out.push((vec![k], child));
            }
        }
    }
    // The kernel's `columns` container keys its grid `columns`; the detail
    // template's native one keys it `children`. Same shape, same paths.
    if let Some(columns) = config.get("columns").and_then(Value::as_array) {
        if is_two_dimensional(columns) {
            for (i, column) in columns.iter().enumerate() {
                for (j, child) in column.as_array().into_iter().flatten().enumerate() {
                    out.push((vec![i, j], child));
                }
            }
        }
    }
    if let Some(tabs) = config.get("tabs").and_then(Value::as_array) {
        for (i, tab) in tabs.iter().enumerate() {
            let children = tab.get("children").and_then(Value::as_array);
            for (j, child) in children.into_iter().flatten().enumerate() {
                out.push((vec![i, j], child));
            }
        }
    }
    let mut next = 0;
    if let Some(master) = config.get("master").filter(|m| m.is_object()) {
        out.push((vec![0], master));
        next = 1;
    }
    if let Some(detail) = config.get("detail").and_then(Value::as_array) {
        for (k, child) in detail.iter().enumerate() {
            out.push((vec![next + k], child));
        }
    }
    out
}

/// Whether a `children` array is an array of arrays (`columns`).
fn is_two_dimensional(children: &[Value]) -> bool {
    !children.is_empty() && children.iter().all(Value::is_array)
}

/// Give `block` and every nested child, at any depth, the implicit id of
/// its position under `scope` wherever an id is missing or empty. `path`
/// is the block's own index path within the scope.
pub(crate) fn fill_ids(scope: &str, block: &mut Value, path: &mut Vec<usize>) {
    let Some(map) = block.as_object_mut() else {
        return;
    };
    let Some(block_type) = map.get("type").and_then(Value::as_str).map(str::to_owned) else {
        return;
    };
    let has_id = map
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    if !has_id {
        map.insert(
            "id".to_owned(),
            Value::String(implicit_block_id(scope, path, &block_type)),
        );
    }
    let Some(config) = map.get_mut("config").and_then(Value::as_object_mut) else {
        return;
    };
    fill_nested(scope, config, path);
}

/// Fill the ids of a config's nested children, mirroring
/// [`nested_children`]'s slot order and paths.
fn fill_nested(scope: &str, config: &mut Map<String, Value>, path: &mut Vec<usize>) {
    if let Some(children) = config.get_mut("children").and_then(Value::as_array_mut) {
        if is_two_dimensional(children) {
            for (i, column) in children.iter_mut().enumerate() {
                for (j, child) in column.as_array_mut().into_iter().flatten().enumerate() {
                    path.push(i);
                    path.push(j);
                    fill_ids(scope, child, path);
                    path.pop();
                    path.pop();
                }
            }
        } else {
            for (k, child) in children.iter_mut().enumerate() {
                path.push(k);
                fill_ids(scope, child, path);
                path.pop();
            }
        }
    }
    if let Some(columns) = config.get_mut("columns").and_then(Value::as_array_mut) {
        if is_two_dimensional(columns) {
            for (i, column) in columns.iter_mut().enumerate() {
                for (j, child) in column.as_array_mut().into_iter().flatten().enumerate() {
                    path.push(i);
                    path.push(j);
                    fill_ids(scope, child, path);
                    path.pop();
                    path.pop();
                }
            }
        }
    }
    if let Some(tabs) = config.get_mut("tabs").and_then(Value::as_array_mut) {
        for (i, tab) in tabs.iter_mut().enumerate() {
            let children = tab.get_mut("children").and_then(Value::as_array_mut);
            for (j, child) in children.into_iter().flatten().enumerate() {
                path.push(i);
                path.push(j);
                fill_ids(scope, child, path);
                path.pop();
                path.pop();
            }
        }
    }
    let mut next = 0;
    if let Some(master) = config.get_mut("master").filter(|m| m.is_object()) {
        path.push(0);
        fill_ids(scope, master, path);
        path.pop();
        next = 1;
    }
    if let Some(detail) = config.get_mut("detail").and_then(Value::as_array_mut) {
        for (k, child) in detail.iter_mut().enumerate() {
            path.push(next + k);
            fill_ids(scope, child, path);
            path.pop();
        }
    }
}

/// Every block id in `blocks` at any depth, top-level ids included.
#[must_use]
pub fn all_ids(blocks: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for block in blocks {
        collect_ids(block, &mut out);
    }
    out
}

/// Push `block`'s own id (when it has a string `id`) and then the ids of
/// its nested children, depth-first in [`nested_children`] order.
fn collect_ids(block: &Value, out: &mut Vec<String>) {
    if let Some(id) = block.get("id").and_then(Value::as_str) {
        out.push(id.to_owned());
    }
    for (_, child) in nested_children(block) {
        collect_ids(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths(block: &Value) -> Vec<Vec<usize>> {
        nested_children(block).into_iter().map(|(p, _)| p).collect()
    }

    #[test]
    fn every_container_shape_has_its_path_convention() {
        let card = json!({ "type": "card", "config": { "children": [
            { "type": "heading", "config": {} }, { "type": "paragraph", "config": {} } ] } });
        assert_eq!(paths(&card), vec![vec![0], vec![1]]);

        let columns = json!({ "type": "columns", "config": { "children": [
            [ { "type": "a", "config": {} } ],
            [ { "type": "b", "config": {} }, { "type": "c", "config": {} } ] ] } });
        assert_eq!(paths(&columns), vec![vec![0, 0], vec![1, 0], vec![1, 1]]);

        let tabs = json!({ "type": "tabs", "config": { "tabs": [
            { "label": "A", "children": [ { "type": "a", "config": {} } ] },
            { "label": "B", "children": [ { "type": "b", "config": {} }, { "type": "c", "config": {} } ] } ] } });
        assert_eq!(paths(&tabs), vec![vec![0, 0], vec![1, 0], vec![1, 1]]);

        let split = json!({ "type": "split_pane", "config": {
            "master": { "type": "data_grid", "config": {} },
            "detail": [ { "type": "a", "config": {} }, { "type": "b", "config": {} } ] } });
        assert_eq!(paths(&split), vec![vec![0], vec![1], vec![2]]);

        let kernel_columns = json!({ "type": "columns", "config": { "columns": [
            [ { "type": "a", "config": {} } ], [ { "type": "b", "config": {} } ] ] } });
        assert_eq!(paths(&kernel_columns), vec![vec![0, 0], vec![1, 0]]);

        let leaf = json!({ "type": "heading", "config": { "text": "x" } });
        assert!(paths(&leaf).is_empty());
        let empty_columns = json!({ "type": "columns", "config": { "children": [] } });
        assert!(paths(&empty_columns).is_empty());
    }

    #[test]
    fn fill_ids_reaches_every_depth_and_keeps_pinned_ids() {
        let mut block = json!({ "type": "columns", "config": { "children": [
            [ { "type": "tabs", "config": { "tabs": [ { "children": [
                { "type": "heading", "config": {} },
                { "id": "keep", "type": "heading", "config": {} } ] } ] } } ],
            [ { "type": "split_pane", "config": {
                "master": { "type": "data_grid", "config": {} },
                "detail": [ { "type": "form", "config": { "children": [ { "type": "form_field", "config": {} } ] } } ] } } ] ] } });
        fill_ids("p", &mut block, &mut vec![3]);
        let ids = all_ids(&[block.clone()]);
        assert_eq!(ids.len(), 8, "{ids:?}");
        assert_eq!(
            block.pointer("/id").and_then(Value::as_str),
            Some(implicit_block_id("p", &[3], "columns").as_str())
        );
        assert_eq!(
            block
                .pointer("/config/children/0/0/config/tabs/0/children/0/id")
                .and_then(Value::as_str),
            Some(implicit_block_id("p", &[3, 0, 0, 0, 0], "heading").as_str())
        );
        assert_eq!(
            block
                .pointer("/config/children/0/0/config/tabs/0/children/1/id")
                .and_then(Value::as_str),
            Some("keep")
        );
        assert_eq!(
            block
                .pointer("/config/children/1/0/config/master/id")
                .and_then(Value::as_str),
            Some(implicit_block_id("p", &[3, 1, 0, 0], "data_grid").as_str())
        );
        assert_eq!(
            block
                .pointer("/config/children/1/0/config/detail/0/config/children/0/id")
                .and_then(Value::as_str),
            Some(implicit_block_id("p", &[3, 1, 0, 1, 0], "form_field").as_str())
        );
        // Idempotent: a second pass changes nothing.
        let before = block.clone();
        fill_ids("p", &mut block, &mut vec![3]);
        assert_eq!(block, before);
    }

    #[cfg(fastyoke_monorepo)]
    /// Ids inside layouts are addressed by position; nothing else in a
    /// document may point at one. Checked over every shipped source's
    /// snapshot the crate can see (the hub corpus, and the asset
    /// directory when the crate is built inside the repository).
    #[test]
    fn no_seed_or_binding_references_a_nested_layout_id() {
        let mut dirs = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/corpus/hub"
        ))];
        let assets = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../backend/assets/yokes"
        ));
        if assets.is_dir() {
            dirs.push(assets.clone());
            dirs.push(assets.join("verticals"));
        }
        let mut checked = 0;
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|x| x != "json") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(doc) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let mut nested = Vec::new();
                for page in doc
                    .get("pages")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    for block in page
                        .get("blocks")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        for (_, child) in nested_children(block) {
                            nested.extend(all_ids(std::slice::from_ref(child)));
                        }
                    }
                }
                if nested.is_empty() {
                    continue;
                }
                checked += 1;
                let mut referenced = Vec::new();
                for row in doc
                    .pointer("/seed/rows")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(id) = row.get("id").and_then(Value::as_str) {
                        referenced.push(id.to_owned());
                    }
                }
                for binding in doc
                    .get("primitive_bindings")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(id) = binding.get("id").and_then(Value::as_str) {
                        referenced.push(id.to_owned());
                    }
                }
                for id in &nested {
                    assert!(
                        !referenced.contains(id),
                        "{}: nested layout id `{id}` is referenced by a seed row or a binding",
                        path.display()
                    );
                }
            }
        }
        assert!(
            checked >= 1,
            "no snapshot with nested layout children was checked"
        );
    }
}
