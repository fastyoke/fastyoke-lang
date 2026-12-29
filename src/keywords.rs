// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Reserved and contextual words.
//!
//! A **reserved** word can never be an identifier; a colliding name is
//! written in backticks. A **contextual** word is recognized only in its
//! clause position and is a valid identifier everywhere else. The reserved
//! list is capped at [`RESERVED_LIMIT`] by a test: adding one means
//! retiring one.

/// The ceiling on reserved words. The language keeps its reserved list
/// small so that ordinary field names stay usable; a test enforces the cap.
pub const RESERVED_LIMIT: usize = 40;

/// The reserved words, sorted so [`is_reserved`] can binary-search.
///
/// Declaration heads (`app entity page nav contribute bridge rule query
/// script use seed data view`; `home` is contextual, parsed by position at
/// top level), the workflow head, guard and effect heads
/// (`requires when guard do`), expression operators and literals (`and or
/// not in like is null true false this me`), and the words that terminate an
/// expression (`where from else by select having sort limit offset asc
/// desc`), which are reserved precisely so a field name can never be
/// mistaken for a clause boundary. `order` is deliberately *not* reserved:
/// it is one of the most common field names in the shipped apps, so the
/// ordering clause is spelled `sort`.
pub const RESERVED: &[&str] = &[
    "and",
    "app",
    "asc",
    "bridge",
    "by",
    "contribute",
    "data",
    "desc",
    "do",
    "else",
    "entity",
    "false",
    "from",
    "guard",
    "having",
    "in",
    "is",
    "like",
    "limit",
    "me",
    "nav",
    "not",
    "null",
    "offset",
    "or",
    "page",
    "query",
    "requires",
    "rule",
    "script",
    "seed",
    "select",
    "sort",
    "this",
    "true",
    "use",
    "view",
    "when",
    "where",
    "workflow",
];

/// Contextual words, grouped by the clause that recognizes them. The
/// parser matches them by position, never by this list; it exists so
/// the generated reference ([`crate::reference`]) and the
/// tests can see the whole vocabulary, group by group.
pub const CONTEXTUAL_GROUPS: &[(&str, &[&str])] = &[
    (
        "`app { … }` fields and the `catalog { … }` clause",
        &[
            "tagline",
            "category",
            "icon",
            "authors",
            "industries",
            "tier",
            "free",
            "pro_trial",
            "paid",
            "brand",
            "primary",
            "accent",
            "mode",
            "light",
            "dark",
            "system",
            "spec",
            "recipe",
            "version",
            "classification",
            "pure_declarative",
            "engine_backed",
            "engine",
            "extra",
            "bindings",
            "catalog",
            "kind",
            "visibility",
            "pricing",
            "recurring",
            "one_time",
            "owned",
            "launch",
            "cap",
            "public",
            "private",
            "yoke",
            "connector",
            "app_extension",
            "playbook",
        ],
    ),
    (
        "`entity` heads and storage archetypes",
        &["plural", "ledger", "rollup", "over"],
    ),
    (
        "aggregates (also callable in expressions, always followed by `(`)",
        &["count", "sum", "avg", "min", "max"],
    ),
    (
        "field types",
        &[
            "text", "longtext", "number", "money", "boolean", "date", "datetime", "file", "json",
            "enum", "ref", "computed", "sequence",
        ],
    ),
    (
        "field modifiers and reference policies",
        &[
            "required", "pii", "hidden", "readonly", "label", "help", "validate", "mask", "except",
            "allow", "on", "delete", "restrict", "nullify", "cascade", "scoped",
        ],
    ),
    (
        "entity locality (`fsm` is already a grant word)",
        &["place", "conflict", "edge", "replicated", "lww", "reject"],
    ),
    (
        "`workflow { … }` clauses, state decorations, the guard literal, a guard condition's label and `all … are`",
        &[
            "initial",
            "states",
            "terminal",
            "guarantee",
            "idempotency",
            "enforce",
            "actors",
            "client_key",
            "aside",
            "aliases",
            "state",
            "color",
            "sla",
            "signature",
            "jsonlogic",
            "fail",
            "invariant",
            "as",
            "all",
            "are",
        ],
    ),
    (
        "effect verbs and their clause words",
        &[
            "append",
            "update",
            "set",
            "transition",
            "spawn",
            "webhook",
            "run",
            "algorithm",
            "recompute",
            "notify",
            "schedule",
            "raw",
            "infer",
            "classify",
            "extract",
            "summarize",
            "schema",
            "timeout",
            "into",
        ],
    ),
    (
        "page kinds and block sugar heads",
        &[
            "list",
            "detail",
            "custom",
            "spa",
            "dashboard",
            "block",
            "board",
            "section",
            "field",
            "related",
            "jobs",
            "action",
            "stat",
            "chart",
            "inputs",
            "confirm",
            "columns",
            "display",
            "updated",
            "empty",
            "size",
            "search",
            "summary",
            "types",
            "event",
        ],
    ),
    ("top-level declarations parsed by position", &["home"]),
    (
        "view elements and their option words",
        &[
            "card", "column", "tabs", "tab", "badge", "image", "link", "each", "title", "style",
            "format", "colour", "alt",
        ],
    ),
    (
        // `view` left this group when it became a declaration head; the
        // bridge clause `… via <field> view <view>` still matches by text.
        "`contribute` and `bridge` clause words",
        &["to", "installed", "with", "via"],
    ),
    (
        "rules, scripts and grants",
        &[
            "predicate",
            "decision",
            "compute",
            "process",
            "js",
            "using",
            "db",
            "read",
            "write",
            "fsm",
            "component",
            "props",
            "sdk",
            "files",
            "forms",
        ],
    ),
    (
        "extensions, seeds, data hints and the query literal",
        &[
            "extension",
            "package",
            "at",
            "path",
            "mount",
            "job",
            "demo",
            "starter",
            "upsert",
            "hide",
            "filter",
            "dal",
        ],
    ),
];

/// Every contextual word, in group order.
pub fn contextual() -> impl Iterator<Item = &'static str> {
    CONTEXTUAL_GROUPS
        .iter()
        .flat_map(|(_, words)| words.iter().copied())
}

/// Whether `word` is reserved.
#[must_use]
pub fn is_reserved(word: &str) -> bool {
    RESERVED.binary_search(&word).is_ok()
}

/// Whether `word` is a contextual keyword somewhere in the grammar.
#[must_use]
pub fn is_contextual(word: &str) -> bool {
    contextual().any(|w| w == word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn is_identifier(w: &str) -> bool {
        let mut chars = w.chars();
        chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit())
    }

    #[test]
    fn reserved_is_at_most_40() {
        assert!(
            RESERVED.len() <= RESERVED_LIMIT,
            "R1: {} reserved words, limit {}",
            RESERVED.len(),
            RESERVED_LIMIT
        );
    }

    #[test]
    fn reserved_is_sorted_and_unique() {
        let mut sorted = RESERVED.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, RESERVED, "RESERVED must be sorted and unique");
    }

    #[test]
    fn contextual_is_unique() {
        let set: BTreeSet<&str> = contextual().collect();
        assert_eq!(
            set.len(),
            contextual().count(),
            "CONTEXTUAL_GROUPS has duplicates"
        );
    }

    #[test]
    fn reserved_and_contextual_are_disjoint() {
        let clashes: Vec<&str> = contextual().filter(|w| is_reserved(w)).collect();
        assert!(clashes.is_empty(), "words in both lists: {clashes:?}");
    }

    #[test]
    fn every_word_is_a_plain_identifier() {
        for w in RESERVED.iter().copied().chain(contextual()) {
            assert!(is_identifier(w), "{w:?} is not a lowercase identifier");
        }
    }

    #[test]
    fn view_is_reserved_and_home_is_contextual() {
        assert_eq!(RESERVED.len(), 40, "the swap is zero net");
        assert!(is_reserved("view"));
        assert!(!is_reserved("home"));
        assert!(is_contextual("home"));
        assert!(!is_contextual("view"));
    }

    #[test]
    fn spec_examples_are_classified_as_documented() {
        for w in [
            "app", "where", "sort", "limit", "do", "requires", "this", "me", "view",
        ] {
            assert!(is_reserved(w), "{w} should be reserved");
        }
        for w in [
            "tagline", "tier", "catalog", "text", "initial", "list", "using", "dal",
        ] {
            assert!(is_contextual(w), "{w} should be contextual");
            assert!(!is_reserved("order"), "order must stay a plain identifier");
            assert!(!is_reserved(w), "{w} must not be reserved");
        }
    }
}
