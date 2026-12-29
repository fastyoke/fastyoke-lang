// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Compiler diagnostics and their public pages.
//!
//! [`CATALOG`] is the set the language site publishes. Each entry is an
//! associated constant so a typo at a call site is a compile error.
//! [`crate::Diagnostic::new`] takes one of those constants. A code the ruleset
//! already publishes stays `pub(crate)` and out of the catalog, so this
//! generator does not write a second page for the same id.

use std::fmt::Write as _;

use crate::LANGUAGE_VERSION;

/// One compiler diagnostic: the stable code, the sentence the public page
/// shows, and how to fix it. A call site may pass a more specific `message`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagMeta {
    /// Stable code, `syntax/…` or `compile/…` for catalog entries.
    pub code: &'static str,
    /// The sentence a public page shows. Not an example of a dynamic message.
    pub summary: &'static str,
    /// What to change so the diagnostic goes away.
    pub fix: &'static str,
}

/// Declares one [`DiagMeta`] associated constant.
///
/// Arguments: visibility and constant name, then the stable code, the
/// summary sentence and the fix sentence, all string literals. The generated
/// constant's rustdoc is built from the code and the summary. Codes that the
/// ruleset publishes are declared `pub(crate)`, which keeps them out of the
/// public API and out of [`CATALOG`].
macro_rules! diag {
    ($vis:vis $name:ident, $code:literal, $summary:literal, $fix:literal) => {
        #[doc = concat!("Diagnostic `", $code, "`: ", $summary, ".")]
        $vis const $name: &'static Self = &Self {
            code: $code,
            summary: $summary,
            fix: $fix,
        };
    };
}

impl DiagMeta {
    diag!(
        pub SYNTAX_CLOSED_GRAMMAR,
        "syntax/closed-grammar",
        "this word is not part of the language",
        "use a declaration, an effect verb, or a function from the reference"
    );
    diag!(
        pub SYNTAX_COMPONENT_INLINE,
        "syntax/component-inline",
        "a component is written in its own file, never as an inline script",
        "point the component at its file with `from \"<path>.tsx\"`"
    );
    diag!(
        pub SYNTAX_EXPECTED,
        "syntax/expected",
        "a required token is missing",
        "write the token the message names"
    );
    diag!(
        pub SYNTAX_LONE_HASH,
        "syntax/lone-hash",
        "expected a colour (#rrggbb) or an id pin (#name) after #",
        "write a colour as `#rrggbb` or pin an id as `#name`"
    );
    diag!(
        pub SYNTAX_TOO_DEEP,
        "syntax/too-deep",
        "expression nests too deeply",
        "split the expression so it nests less deeply"
    );
    diag!(
        pub SYNTAX_UNEXPECTED_CHARACTER,
        "syntax/unexpected-character",
        "unexpected character",
        "remove the character or replace it with one the grammar accepts"
    );
    diag!(
        pub SYNTAX_UNEXPECTED_TOKEN,
        "syntax/unexpected-token",
        "this token is not valid here",
        "replace it with the token the surrounding construct expects"
    );
    diag!(
        pub SYNTAX_UNTERMINATED_BLOCK_COMMENT,
        "syntax/unterminated-block-comment",
        "block comment is missing its closing */",
        "close the comment with `*/`"
    );
    diag!(
        pub SYNTAX_UNTERMINATED_QUOTED_IDENTIFIER,
        "syntax/unterminated-quoted-identifier",
        "quoted identifier is missing its closing backtick",
        "close the identifier with a backtick; write a backtick inside it as two"
    );
    diag!(
        pub SYNTAX_UNTERMINATED_RAW_STRING,
        "syntax/unterminated-raw-string",
        "raw string is missing its closing \"\"\"",
        "close the raw string with `\"\"\"`, followed by as many `#` as it opened with"
    );
    diag!(
        pub SYNTAX_UNTERMINATED_STRING,
        "syntax/unterminated-string",
        "string literal is missing its closing quote",
        "close the string with `\"` on the same line"
    );

    diag!(
        pub COMPILE_APP_FIELD,
        "compile/app-field",
        "an app field does not have the shape that field requires",
        "match the shape that field expects, such as a list of strings"
    );
    diag!(
        pub COMPILE_BLOCK_OPTION,
        "compile/block-option",
        "a word is not an option of this block",
        "drop the word or use an option this block accepts"
    );
    diag!(
        pub COMPILE_CLOSED_GRAMMAR,
        "compile/closed-grammar",
        "a call names a function the language does not have",
        "call a function or an aggregate from the reference"
    );
    diag!(
        pub COMPILE_COMPUTED_TYPE,
        "compile/computed-type",
        "a computed field uses a type that carries more than a value",
        "give the computed field a plain value type"
    );
    diag!(
        pub COMPILE_DUPLICATE_APP,
        "compile/duplicate-app",
        "the document declares more than one app",
        "keep a single `app` declaration"
    );
    diag!(
        pub COMPILE_DUPLICATE_NAME,
        "compile/duplicate-name",
        "the same name is declared twice",
        "rename one of the two declarations"
    );
    diag!(
        pub COMPILE_DUPLICATE_TRANSITION,
        "compile/duplicate-transition",
        "the same event from the same state is declared twice",
        "keep one transition for that event and state"
    );
    diag!(
        pub COMPILE_DUPLICATE_WORKFLOW,
        "compile/duplicate-workflow",
        "an entity declares more than one workflow",
        "merge the states and transitions into a single `workflow` block"
    );
    diag!(
        pub COMPILE_EFFECT_SHAPE,
        "compile/effect-shape",
        "a raw effect does not name an action type or a primitive",
        "name an `action_type` or a `primitive` in `do raw`"
    );
    diag!(
        pub COMPILE_EFFECT_UNKNOWN_VERB,
        "compile/effect-unknown-verb",
        "`do` names a verb the effect table does not have",
        "use a verb from the effects reference"
    );
    diag!(
        pub COMPILE_GUARD_SHAPE,
        "compile/guard-shape",
        "a guard is an operator application, not a bare value",
        "write the guard as a comparison or another operator"
    );
    diag!(
        pub COMPILE_INFER_SCHEMA,
        "compile/infer-schema",
        "a named inference has no schema and no into fields to derive one from",
        "write a schema, or name into fields that exist on the entity"
    );
    diag!(
        pub COMPILE_INFER_TIMEOUT,
        "compile/infer-timeout",
        "an infer effect needs a timeout greater than zero",
        "write a positive duration after timeout"
    );
    diag!(
        pub COMPILE_INT_OUT_OF_RANGE,
        "compile/int-out-of-range",
        "a number does not fit where it is used",
        "use a number in range for that place"
    );
    diag!(
        pub COMPILE_ALL_ARE_POSITION,
        "compile/all-are-position",
        "`all … are …` is a guard condition and can't appear here",
        "use it as a top-level condition of a transition's `when`"
    );
    diag!(
        pub COMPILE_LABEL_POSITION,
        "compile/label-position",
        "a label names a guard's `count(…)` or `sum(…)` condition and can't appear here",
        "label only a top-level `count(…)` or `sum(…)` comparison in a transition's `when`"
    );
    diag!(
        pub COMPILE_MALFORMED_EXPRESSION,
        "compile/malformed-expression",
        "this text is not a complete expression",
        "finish the expression, or remove text that is not part of one"
    );
    diag!(
        pub COMPILE_MISSING_APP,
        "compile/missing-app",
        "the document does not start with an app declaration",
        "start the file with `app <name> \"<title>\" { … }`"
    );
    diag!(
        pub COMPILE_NOT_A_LITERAL,
        "compile/not-a-literal",
        "a value is not a JSON literal",
        "use a string, number, boolean, null, or a list or object of those"
    );
    diag!(
        pub COMPILE_NOT_IN_DAL,
        "compile/not-in-dal",
        "this expression has no form in a set-level query",
        "rewrite it with the operators a set-level query allows"
    );
    diag!(
        pub COMPILE_NOT_IN_JSONLOGIC,
        "compile/not-in-jsonlogic",
        "this expression has no form in a record-local position",
        "rewrite it with the operators a record-local expression allows"
    );
    diag!(
        pub COMPILE_NOTIFY_RECIPIENT,
        "compile/notify-recipient",
        "`do notify` takes a field, `me`, or an address string",
        "pass a field, `me`, or an address string"
    );
    diag!(
        pub COMPILE_PARAM_UNBOUND,
        "compile/param-unbound",
        "a query call leaves a parameter unset",
        "pass every parameter the query declares"
    );
    diag!(
        pub COMPILE_PARAM_UNKNOWN,
        "compile/param-unknown",
        "the query has no parameter with that name",
        "pass only parameters the query declares"
    );
    diag!(
        pub COMPILE_RAW_SHAPE,
        "compile/raw-shape",
        "a raw field is not a field object",
        "write the raw field as a field object"
    );
    diag!(
        pub COMPILE_RELATED_WHERE_SHAPE,
        "compile/related-where-shape",
        "a related list's `where` is `<field> = this` or `<field> = this.<field>`",
        "write the filter in that shape"
    );
    diag!(
        pub COMPILE_SEED_VALUE,
        "compile/seed-value",
        "a seed row holds a value that is not a literal or a row reference",
        "use literals and row references in the seed row"
    );
    diag!(
        pub COMPILE_SELECT_ON_WRITE_TARGET_BUILTIN,
        "compile/select-on-write-target-builtin",
        "a write effect targets a read-only built-in",
        "target an entity; built-ins are read-only"
    );
    diag!(
        pub COMPILE_SEQUENCE_MODIFIER,
        "compile/sequence-modifier",
        "a modifier does not apply to a sequence",
        "remove the modifier; the platform issues the number"
    );
    diag!(
        pub COMPILE_SEQUENCE_SCOPE,
        "compile/sequence-scope",
        "a sequence is scoped by itself or by a field this entity does not have",
        "name another field of this entity, or drop `scoped by`"
    );
    diag!(
        pub COMPILE_SERIALIZE,
        "compile/serialize",
        "the compiled document could not be written as JSON",
        "report the diagnostic; a document that compiles should serialize"
    );
    diag!(
        pub COMPILE_SET_EXPRESSION_IN_BROWSER_POSITION,
        "compile/set-expression-in-browser-position",
        "a set-level expression cannot run in the browser",
        "move it to a computed field or a stat and reference that value"
    );
    diag!(
        pub COMPILE_SET_EXPRESSION_IN_RECORD_POSITION,
        "compile/set-expression-in-record-position",
        "a set-level expression is in a record-local position",
        "use a record-local expression, or move the set expression to a guard, computed field, or stat"
    );
    diag!(
        pub COMPILE_SET_EXPRESSION_SHAPE,
        "compile/set-expression-shape",
        "a guard hosts a set-level expression in a shape it cannot",
        "use one `count(…)` or `sum(…)` compared with a number, and `and` a record-local remainder"
    );
    diag!(
        pub COMPILE_SLA_EFFECT_SHAPE,
        "compile/sla-effect-shape",
        "an `sla` block uses an effect that needs a transition",
        "keep engine actions in the `sla` block; put `do notify` and `do schedule` on a transition"
    );
    diag!(
        pub COMPILE_UNKNOWN_ENTITY,
        "compile/unknown-entity",
        "no entity with that name is declared",
        "declare the entity, or correct the name"
    );
    diag!(
        pub COMPILE_UNKNOWN_EVENT,
        "compile/unknown-event",
        "the target has no event with that name",
        "use an event the target entity declares"
    );
    diag!(
        pub COMPILE_UNKNOWN_PAGE,
        "compile/unknown-page",
        "no page with that name is declared",
        "declare the page, or correct the name"
    );
    diag!(
        pub COMPILE_UNKNOWN_QUERY,
        "compile/unknown-query",
        "no query with that name is declared",
        "declare the query, or correct the name"
    );
    diag!(
        pub COMPILE_UNKNOWN_RULE,
        "compile/unknown-rule",
        "no rule with that name is declared",
        "declare the rule, or correct the name"
    );
    diag!(
        pub COMPILE_UNKNOWN_SCRIPT,
        "compile/unknown-script",
        "no script with that name is declared",
        "declare the script, or correct the name"
    );
    diag!(
        pub COMPILE_UNKNOWN_STATE,
        "compile/unknown-state",
        "a name is not one of the workflow's states",
        "declare the state in `states`, or correct the spelling"
    );
    diag!(
        pub COMPILE_UNSTABLE_MESSAGE_KEY,
        "compile/unstable-message-key",
        "a message key is not stable, or one key maps to two strings",
        "give the construct a stable name or id"
    );
    diag!(
        pub COMPILE_WORKFLOW_SHAPE,
        "compile/workflow-shape",
        "a workflow is missing its initial state or its states list",
        "write `initial <State>` and `states <State>, …`"
    );
    diag!(
        pub COMPILE_WRONG_ARITY,
        "compile/wrong-arity",
        "a function is called with the wrong number of arguments",
        "pass the number of arguments that function takes"
    );
    diag!(
        pub COMPILE_WRONG_TARGET,
        "compile/wrong-target",
        "this position does not lower to that target",
        "use the expression in the position that matches it"
    );

    // The ruleset does not publish these ids. They are catalog entries so a
    // reader can open a permalink.
    diag!(
        pub PAGE_DASHBOARD_BODY,
        "page/dashboard-body",
        "a dashboard page has a block body",
        "leave the dashboard body empty; widgets are authored in the page designer"
    );
    diag!(
        pub PAGE_SPA_BODY,
        "page/spa-body",
        "an spa page has a block body",
        "remove the body; an spa page's screens are the directory's React"
    );
    diag!(
        pub PAGE_SPA_DIR_SHAPE,
        "page/spa-dir-shape",
        "an spa directory is not a relative path inside the source, or another page already uses it",
        "point `spa from` at a relative directory inside the source, used by one page"
    );
    diag!(
        pub PAGE_SPA_IN_DETAIL_NAV,
        "page/spa-in-detail-nav",
        "a link passes a record to an spa page",
        "link to the spa page without a record"
    );
    diag!(
        pub VIEW_ARG_TYPE,
        "view/arg-type",
        "a `use` or component argument has the wrong type",
        "pass a value of the parameter's type"
    );
    diag!(
        pub VIEW_EACH_OVER_RECORD_LOCAL,
        "view/each-over-record-local",
        "`each` iterates a record-local value",
        "iterate an entity or a query; a field is not a set"
    );
    diag!(
        pub VIEW_REF_TRAVERSAL_IN_BROWSER,
        "view/ref-traversal-in-browser",
        "a browser expression traverses a reference",
        "use `each` with a `where`, or a query with a join"
    );
    diag!(
        pub VIEW_UNBOUND_NAME,
        "view/unbound-name",
        "a name is not in scope",
        "name a parameter or an `each` variable (`lead.company`)"
    );
    diag!(
        pub WORKFLOW_UNKNOWN_ALIAS,
        "workflow/unknown-alias",
        "an alias names a state this workflow does not declare",
        "name a state from the `states` list, or declare the state"
    );

    // Package binding is compiler-only and not yet published on the language
    // site (no `error/package/` tree). Keep it out of [`CATALOG`] until a page
    // ships; call sites still go through DiagMeta so the code cannot drift.
    diag!(
        pub(crate) PACKAGE_UNKNOWN_INTERFACE,
        "package/unknown-interface",
        "no used package exports that interface, entity, or event",
        "use a package that exports it, or correct the name"
    );

    // The ruleset already publishes these ids. Leave them out of [`CATALOG`]
    // so this generator does not overwrite those pages.
    diag!(
        pub(crate) PAGE_BLOCK_PLACEMENT,
        "page/block-placement",
        "detail-placed sugar inside a view has nothing to bind to",
        "give the view exactly one entity parameter"
    );
    diag!(
        pub(crate) SCRIPT_DUPLICATE_NAME,
        "script/duplicate-name",
        "a view and a component share a name",
        "rename one of them; `use` resolves one namespace"
    );
    diag!(
        pub(crate) SCRIPT_GRANT_KIND,
        "script/grant-kind",
        "a grant or a props list is on the wrong kind of script or page",
        "use `using sdk` on a component or an spa page, and `using db` on the other script kinds; `props` belong to a component"
    );
    diag!(
        pub(crate) VIEW_ARITY,
        "view/arity",
        "a `use`, link, or component is called with the wrong arguments",
        "pass each parameter once, by the name the declaration uses"
    );
    diag!(
        pub(crate) VIEW_RECURSIVE_USE,
        "view/recursive-use",
        "a view mounts itself through `use`",
        "break the cycle"
    );
    diag!(
        pub(crate) VIEW_UNKNOWN_VIEW,
        "view/unknown-view",
        "no view or component with that name is declared",
        "declare it, or correct the name"
    );
}

/// Every published compiler diagnostic, in page order.
///
/// `syntax`, then `compile`, then the other families. Within a family the
/// codes are alphabetical.
pub const CATALOG: &[&DiagMeta] = &[
    DiagMeta::SYNTAX_CLOSED_GRAMMAR,
    DiagMeta::SYNTAX_COMPONENT_INLINE,
    DiagMeta::SYNTAX_EXPECTED,
    DiagMeta::SYNTAX_LONE_HASH,
    DiagMeta::SYNTAX_TOO_DEEP,
    DiagMeta::SYNTAX_UNEXPECTED_CHARACTER,
    DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
    DiagMeta::SYNTAX_UNTERMINATED_BLOCK_COMMENT,
    DiagMeta::SYNTAX_UNTERMINATED_QUOTED_IDENTIFIER,
    DiagMeta::SYNTAX_UNTERMINATED_RAW_STRING,
    DiagMeta::SYNTAX_UNTERMINATED_STRING,
    DiagMeta::COMPILE_ALL_ARE_POSITION,
    DiagMeta::COMPILE_APP_FIELD,
    DiagMeta::COMPILE_BLOCK_OPTION,
    DiagMeta::COMPILE_CLOSED_GRAMMAR,
    DiagMeta::COMPILE_COMPUTED_TYPE,
    DiagMeta::COMPILE_DUPLICATE_APP,
    DiagMeta::COMPILE_DUPLICATE_NAME,
    DiagMeta::COMPILE_DUPLICATE_TRANSITION,
    DiagMeta::COMPILE_DUPLICATE_WORKFLOW,
    DiagMeta::COMPILE_EFFECT_SHAPE,
    DiagMeta::COMPILE_EFFECT_UNKNOWN_VERB,
    DiagMeta::COMPILE_GUARD_SHAPE,
    DiagMeta::COMPILE_INFER_SCHEMA,
    DiagMeta::COMPILE_INFER_TIMEOUT,
    DiagMeta::COMPILE_INT_OUT_OF_RANGE,
    DiagMeta::COMPILE_LABEL_POSITION,
    DiagMeta::COMPILE_MALFORMED_EXPRESSION,
    DiagMeta::COMPILE_MISSING_APP,
    DiagMeta::COMPILE_NOT_A_LITERAL,
    DiagMeta::COMPILE_NOT_IN_DAL,
    DiagMeta::COMPILE_NOT_IN_JSONLOGIC,
    DiagMeta::COMPILE_NOTIFY_RECIPIENT,
    DiagMeta::COMPILE_PARAM_UNBOUND,
    DiagMeta::COMPILE_PARAM_UNKNOWN,
    DiagMeta::COMPILE_RAW_SHAPE,
    DiagMeta::COMPILE_RELATED_WHERE_SHAPE,
    DiagMeta::COMPILE_SEED_VALUE,
    DiagMeta::COMPILE_SELECT_ON_WRITE_TARGET_BUILTIN,
    DiagMeta::COMPILE_SEQUENCE_MODIFIER,
    DiagMeta::COMPILE_SEQUENCE_SCOPE,
    DiagMeta::COMPILE_SERIALIZE,
    DiagMeta::COMPILE_SET_EXPRESSION_IN_BROWSER_POSITION,
    DiagMeta::COMPILE_SET_EXPRESSION_IN_RECORD_POSITION,
    DiagMeta::COMPILE_SET_EXPRESSION_SHAPE,
    DiagMeta::COMPILE_SLA_EFFECT_SHAPE,
    DiagMeta::COMPILE_UNKNOWN_ENTITY,
    DiagMeta::COMPILE_UNKNOWN_EVENT,
    DiagMeta::COMPILE_UNKNOWN_PAGE,
    DiagMeta::COMPILE_UNKNOWN_QUERY,
    DiagMeta::COMPILE_UNKNOWN_RULE,
    DiagMeta::COMPILE_UNKNOWN_SCRIPT,
    DiagMeta::COMPILE_UNKNOWN_STATE,
    DiagMeta::COMPILE_UNSTABLE_MESSAGE_KEY,
    DiagMeta::COMPILE_WORKFLOW_SHAPE,
    DiagMeta::COMPILE_WRONG_ARITY,
    DiagMeta::COMPILE_WRONG_TARGET,
    DiagMeta::PAGE_DASHBOARD_BODY,
    DiagMeta::PAGE_SPA_BODY,
    DiagMeta::PAGE_SPA_DIR_SHAPE,
    DiagMeta::PAGE_SPA_IN_DETAIL_NAV,
    DiagMeta::VIEW_ARG_TYPE,
    DiagMeta::VIEW_EACH_OVER_RECORD_LOCAL,
    DiagMeta::VIEW_REF_TRAVERSAL_IN_BROWSER,
    DiagMeta::VIEW_UNBOUND_NAME,
    DiagMeta::WORKFLOW_UNKNOWN_ALIAS,
];

/// Path of the generated index page that lists every [`CATALOG`] code by
/// family, relative to the site's content root.
const COMPILER_INDEX: &str = "error/compiler.md";

/// Render the public compiler error pages as `(path, markdown)` pairs, each
/// path relative to the content root of the language site.
///
/// One `error/<family>/<name>.md` per [`CATALOG`] code, plus `error/compiler.md`.
#[must_use]
pub fn generate() -> Vec<(String, String)> {
    let mut pages = Vec::with_capacity(CATALOG.len() + 1);
    pages.push((COMPILER_INDEX.to_owned(), compiler_index()));
    for meta in CATALOG {
        pages.push((page_path(meta.code), diag_page(meta)));
    }
    pages
}

/// The public page for `code`, the same markdown [`generate`] writes.
///
/// Catalog codes only: `syntax/`, `compile/`, and the other published
/// families in [`CATALOG`]. The six ruleset-owned ids stay out of this
/// catalog; [`fastyoke_rules::pages::explain`] publishes those pages.
#[must_use]
pub fn explain(code: &str) -> Option<String> {
    CATALOG
        .iter()
        .find(|meta| meta.code == code)
        .map(|meta| diag_page(meta))
}

/// The provenance line every generated page carries, naming the
/// [`LANGUAGE_VERSION`] the pages were rendered from.
fn banner() -> String {
    format!("Generated from the language definition for language {LANGUAGE_VERSION}.")
}

/// The page path for a diagnostic code: `family/name` becomes
/// `error/family/name.md`; a code without a slash maps to `error/<code>.md`.
fn page_path(code: &str) -> String {
    match code.split_once('/') {
        Some((family, name)) => format!("error/{family}/{name}.md"),
        None => format!("error/{code}.md"),
    }
}

/// Render the index page: frontmatter, title, banner, then one `## family`
/// section per run of [`CATALOG`] entries with one link per code.
///
/// Relies on [`CATALOG`] being grouped by family (a test enforces it); a
/// family split across the catalog would produce two headings.
fn compiler_index() -> String {
    let mut out = String::new();
    push_frontmatter(
        &mut out,
        "Compiler diagnostics",
        "Compiler diagnostics, grouped by family.",
    );
    write_block(&mut out, "# Compiler diagnostics");
    write_block(&mut out, &banner());
    let mut current = "";
    for meta in CATALOG {
        let family = meta.code.split_once('/').map_or("", |(family, _)| family);
        if family != current {
            if !current.is_empty() {
                let _ = writeln!(out);
            }
            current = family;
            let _ = writeln!(out, "## {family}");
            let _ = writeln!(out);
        }
        let code = meta.code;
        let summary = meta.summary;
        let _ = writeln!(out, "- [`{code}`](/error/{code}) — {summary}");
    }
    out
}

/// Render one diagnostic's page: frontmatter, the code as title, the
/// banner, the summary and the fix.
fn diag_page(meta: &DiagMeta) -> String {
    let mut out = String::new();
    push_frontmatter(&mut out, meta.code, meta.summary);
    let code = meta.code;
    write_block(&mut out, &format!("# {code}"));
    write_block(&mut out, &banner());
    let summary = meta.summary;
    write_block(&mut out, &format!("**Summary:** {summary}"));
    let fix = meta.fix;
    let _ = writeln!(out, "**Fix:** {fix}");
    out
}

/// Append the YAML frontmatter block (`title`, `summary`, `layout: language`)
/// followed by a blank line. Both values are emitted as quoted scalars.
fn push_frontmatter(out: &mut String, title: &str, summary: &str) {
    let title = yaml_double(title);
    let summary = yaml_double(summary);
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: {title}");
    let _ = writeln!(out, "summary: {summary}");
    let _ = writeln!(out, "layout: language");
    let _ = writeln!(out, "---");
    let _ = writeln!(out);
}

/// Append `text` as a markdown paragraph: the line plus a blank line.
fn write_block(out: &mut String, text: &str) {
    let _ = writeln!(out, "{text}");
    let _ = writeln!(out);
}

/// A double-quoted YAML scalar. Summaries contain `:`, so they cannot be bare.
///
/// Escapes backslash, double quote, newline and carriage return; every other
/// character passes through unchanged.
fn yaml_double(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use std::collections::{BTreeSet, HashSet};
    #[cfg(fastyoke_monorepo)]
    use std::fs;
    #[cfg(fastyoke_monorepo)]
    use std::path::{Path, PathBuf};

    use super::{generate, yaml_double, CATALOG, COMPILER_INDEX, LANGUAGE_VERSION};

    #[cfg(fastyoke_monorepo)]
    const REGENERATE: &str =
        "cargo test -p fastyoke-lang --lib diagnostics::tests::regenerate_diagnostics -- --ignored";

    const FORBIDDEN: &[&str] = &["CLAUDE.md", "docs/superpowers", "crates/", "Phase "];

    #[test]
    fn catalog_codes_are_grouped_by_family_then_code() {
        let mut seen = HashSet::new();
        let mut families = HashSet::new();
        let mut previous_family = "";
        let mut previous_name = "";
        assert!(!CATALOG.is_empty());
        for meta in CATALOG {
            let (family, name) = meta
                .code
                .split_once('/')
                .unwrap_or_else(|| panic!("{}: missing slash", meta.code));
            assert!(valid_name(family), "{}: family shape", meta.code);
            assert!(valid_name(name), "{}: name shape", meta.code);
            if family != previous_family {
                assert!(
                    families.insert(family),
                    "{family} is split across the catalog"
                );
                previous_family = family;
                previous_name = "";
            }
            assert!(
                name > previous_name,
                "{} is out of family-then-code order",
                meta.code
            );
            previous_name = name;
            assert!(seen.insert(meta.code), "{}: duplicate code", meta.code);
            assert!(!meta.summary.is_empty(), "{}: empty summary", meta.code);
            assert!(!meta.fix.is_empty(), "{}: empty fix", meta.code);
        }
    }

    /// Ids the ruleset already publishes. A compiler page for one of these
    /// would overwrite the ruleset file.
    #[cfg(fastyoke_monorepo)]
    #[test]
    fn ruleset_owned_codes_stay_out_of_the_catalog() {
        const SHARED: &[&str] = &[
            "page/block-placement",
            "script/duplicate-name",
            "script/grant-kind",
            "view/arity",
            "view/recursive-use",
            "view/unknown-view",
        ];
        let rules: BTreeSet<&str> = fastyoke_rules::catalog::CATALOG
            .iter()
            .map(|meta| meta.id)
            .collect();
        let src = fs::read_to_string(manifest_src().join("diagnostics.rs")).unwrap();
        let src = src.split("#[cfg(test)]").next().unwrap_or(&src);
        let declared = declared_codes(src);
        for code in SHARED {
            assert!(
                rules.contains(code),
                "{code} is not in fastyoke_rules::catalog::CATALOG"
            );
            assert!(
                CATALOG.iter().all(|meta| meta.code != *code),
                "{code} is in the compiler catalog"
            );
            let (public, _, _) = declared
                .iter()
                .find(|(_, _, declared_code)| declared_code == code)
                .unwrap_or_else(|| panic!("{code}: no const"));
            assert!(!public, "{code} must stay pub(crate)");
        }
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn declarations_match_the_catalog() {
        let src = fs::read_to_string(manifest_src().join("diagnostics.rs")).unwrap();
        let src = src.split("#[cfg(test)]").next().unwrap_or(&src);
        let declared = declared_codes(src);
        let mut catalog_codes: BTreeSet<&str> = CATALOG.iter().map(|meta| meta.code).collect();
        assert_eq!(
            catalog_codes.len(),
            CATALOG.len(),
            "duplicate catalog entry"
        );
        for (public, name, code) in &declared {
            let compiler_family = code.starts_with("syntax/") || code.starts_with("compile/");
            if *public {
                assert!(
                    catalog_codes.remove(code.as_str()),
                    "{name} ({code}) is missing from CATALOG"
                );
            } else {
                assert!(
                    !compiler_family,
                    "{name} ({code}) is a compiler code left out of CATALOG"
                );
                assert!(
                    CATALOG.iter().all(|meta| meta.code != code),
                    "{name} ({code}) is in CATALOG"
                );
                let (family, rest) = code
                    .split_once('/')
                    .unwrap_or_else(|| panic!("{code}: missing slash"));
                assert!(!family.is_empty() && valid_name(rest), "{code}: shape");
                assert_ne!(family, "syntax");
                assert_ne!(family, "compile");
            }
            let _ = name;
        }
        assert!(
            catalog_codes.is_empty(),
            "CATALOG has codes with no const: {catalog_codes:?}"
        );
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn catalog_entries_are_constructed() {
        let src = fs::read_to_string(manifest_src().join("diagnostics.rs")).unwrap();
        let src = src.split("#[cfg(test)]").next().unwrap_or(&src);
        let declared = declared_codes(src);
        let mut hay = String::new();
        collect_rs(&manifest_src(), &mut hay);
        let mut missing = Vec::new();
        for meta in CATALOG {
            let name = declared
                .iter()
                .find(|(_, _, code)| code == meta.code)
                .map_or_else(
                    || panic!("{}: no const", meta.code),
                    |(_, name, _)| name.as_str(),
                );
            if !contains_const(&hay, name) {
                missing.push(meta.code);
            }
        }
        assert!(
            missing.is_empty(),
            "catalog entries nothing constructs: {missing:?}"
        );
    }

    #[test]
    fn compiler_pages_do_not_overlap_ruleset_pages() {
        let rules: BTreeSet<String> = fastyoke_rules::pages::generate()
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        let pages = generate();
        assert_eq!(pages.len(), CATALOG.len() + 1);
        let mut seen = BTreeSet::new();
        for (path, md) in &pages {
            assert!(seen.insert(path.clone()), "duplicate path {path}");
            assert!(
                !rules.contains(path),
                "{path} is produced by both generators"
            );
            assert_public(path, md);
            if path == COMPILER_INDEX {
                assert_compiler_index(md);
            } else {
                let code = path
                    .strip_prefix("error/")
                    .and_then(|rest| rest.strip_suffix(".md"))
                    .unwrap_or_else(|| panic!("{path}: not a compiler page"));
                let meta = CATALOG
                    .iter()
                    .find(|meta| meta.code == code)
                    .unwrap_or_else(|| panic!("{path} is not a catalog code"));
                assert_eq!(page_path_of(code), *path);
                assert_diag_page(meta, md);
            }
        }
    }

    #[test]
    fn explain_returns_the_catalog_page() {
        let closed = super::explain("syntax/closed-grammar")
            .unwrap_or_else(|| panic!("syntax/closed-grammar"));
        assert!(closed.contains(super::DiagMeta::SYNTAX_CLOSED_GRAMMAR.summary));
        let generated = generate()
            .into_iter()
            .find(|(path, _)| path == "error/syntax/closed-grammar.md")
            .map_or_else(|| panic!("generated page"), |(_, md)| md);
        assert_eq!(closed, generated);

        let dashboard =
            super::explain("page/dashboard-body").unwrap_or_else(|| panic!("page/dashboard-body"));
        assert!(dashboard.contains(super::DiagMeta::PAGE_DASHBOARD_BODY.summary));

        assert!(super::explain("page/block-placement").is_none());
        assert!(super::explain("script/duplicate-name").is_none());
        assert!(super::explain("script/grant-kind").is_none());
        assert!(super::explain("view/arity").is_none());
        assert!(super::explain("view/recursive-use").is_none());
        assert!(super::explain("view/unknown-view").is_none());
        assert!(super::explain("fsm/unknown-state").is_none());
        assert!(super::explain("not-a-code").is_none());
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn compiler_pages_match_disk() {
        let root = content_root();
        let pages = generate();
        let mut expected = BTreeSet::new();
        for (rel, md) in &pages {
            let path = root.join(rel);
            let disk = fs::read_to_string(&path).unwrap_or_else(|err| {
                panic!("{rel} is missing ({err}); regenerate with: {REGENERATE}");
            });
            assert_eq!(disk, *md, "{rel} is stale; regenerate with: {REGENERATE}");
            expected.insert(rel.clone());
        }
        for family in ["syntax", "compile"] {
            let dir = root.join("error").join(family);
            let mut committed = BTreeSet::new();
            if dir.exists() {
                walk(&dir, &format!("error/{family}"), &mut committed).unwrap();
            }
            let extra: Vec<_> = committed.difference(&expected).cloned().collect();
            assert!(
                extra.is_empty(),
                "extra {family} pages {extra:?}; regenerate with: {REGENERATE}"
            );
        }
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes web/content-lang/error/syntax, error/compile, and error/compiler.md; run on demand only"]
    fn regenerate_diagnostics() {
        let root = content_root();
        let pages = generate();
        let mut keep = BTreeSet::new();
        for (rel, md) in &pages {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .unwrap_or_else(|err| panic!("mkdir {}: {err}", parent.display()));
            }
            fs::write(&path, md).unwrap_or_else(|err| panic!("write {rel}: {err}"));
            keep.insert(rel.clone());
            eprintln!("wrote {rel}");
        }
        for family in ["syntax", "compile"] {
            let dir = root.join("error").join(family);
            if !dir.exists() {
                continue;
            }
            let mut committed = BTreeSet::new();
            walk(&dir, &format!("error/{family}"), &mut committed).unwrap();
            for rel in committed.difference(&keep) {
                let path = root.join(rel);
                fs::remove_file(&path).unwrap_or_else(|err| panic!("remove {rel}: {err}"));
                eprintln!("removed {rel}");
            }
        }
    }

    fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && !name.contains('/')
            && !name.starts_with('-')
            && !name.ends_with('-')
            && !name.contains("--")
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    }

    fn page_path_of(code: &str) -> String {
        let (family, name) = code.split_once('/').unwrap();
        format!("error/{family}/{name}.md")
    }

    fn assert_diag_page(meta: &super::DiagMeta, md: &str) {
        assert!(md.contains(&format!("\ntitle: {}\n", yaml_double(meta.code))));
        assert!(md.contains(&format!("\nsummary: {}\n", yaml_double(meta.summary))));
        assert!(md.contains("\nlayout: language\n"));
        let h1 = format!("# {}", meta.code);
        let summary = format!("**Summary:** {}", meta.summary);
        let fix = format!("**Fix:** {}", meta.fix);
        let banner = banner();
        let lines = meaningful_lines(md);
        assert_eq!(lines.first().map(String::as_str), Some(h1.as_str()));
        assert_eq!(lines.get(1).map(String::as_str), Some(banner.as_str()));
        assert_eq!(lines.get(2).map(String::as_str), Some(summary.as_str()));
        assert_eq!(lines.get(3).map(String::as_str), Some(fix.as_str()));
        assert_eq!(lines.len(), 4, "{}: unexpected extra body", meta.code);
        assert_eq!(first_paragraph(md), banner);
    }

    fn assert_compiler_index(md: &str) {
        assert!(md.contains(&format!(
            "\ntitle: {}\n",
            yaml_double("Compiler diagnostics")
        )));
        assert!(md.contains("\nlayout: language\n"));
        let banner = banner();
        assert_eq!(first_paragraph(md), banner);
        let lines = meaningful_lines(md);
        assert_eq!(
            lines.first().map(String::as_str),
            Some("# Compiler diagnostics")
        );
        assert_eq!(lines.get(1).map(String::as_str), Some(banner.as_str()));
        let mut cursor = 0usize;
        let mut current = "";
        for meta in CATALOG {
            let family = meta.code.split_once('/').unwrap().0;
            if family != current {
                let marker = format!("\n## {family}\n\n");
                let pos = md
                    .find(&marker)
                    .unwrap_or_else(|| panic!("missing {family}"));
                assert!(pos > cursor, "{family} out of order");
                cursor = pos;
                current = family;
            }
            let item = format!(
                "- [`{}`](/error/{}) — {}",
                meta.code, meta.code, meta.summary
            );
            let pos = md
                .find(&item)
                .unwrap_or_else(|| panic!("index missing {}", meta.code));
            assert!(pos > cursor, "{} listed outside its family", meta.code);
            cursor = pos;
        }
    }

    fn assert_public(path: &str, md: &str) {
        for needle in FORBIDDEN {
            assert!(!md.contains(needle), "{path} contains {needle}");
        }
    }

    fn banner() -> String {
        format!("Generated from the language definition for language {LANGUAGE_VERSION}.")
    }

    fn first_paragraph(md: &str) -> String {
        let body = md
            .split_once("---\n")
            .and_then(|(_, rest)| rest.split_once("---\n"))
            .map_or(md, |(_, body)| body)
            .trim_start_matches('\n');
        let after_h1 = body.split_once("\n\n").map_or(body, |(_, rest)| rest);
        after_h1
            .split_once("\n\n")
            .map_or(after_h1, |(paragraph, _)| paragraph)
            .to_owned()
    }

    fn meaningful_lines(md: &str) -> Vec<String> {
        let body = md
            .split_once("---\n")
            .and_then(|(_, rest)| rest.split_once("---\n"))
            .map_or(md, |(_, body)| body);
        body.lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    #[cfg(fastyoke_monorepo)]
    /// `(public, const name, code)` from each `diag!` invocation.
    fn declared_codes(src: &str) -> Vec<(bool, String, String)> {
        let mut out = Vec::new();
        let mut rest = src;
        while let Some(start) = rest.find("diag!(") {
            rest = &rest[start + "diag!(".len()..];
            let end = rest.find(");").unwrap_or_else(|| panic!("unclosed diag!"));
            let body = &rest[..end];
            rest = &rest[end + 2..];
            let head = body.split(',').next().unwrap().trim();
            let public = head.starts_with("pub ") && !head.starts_with("pub(crate)");
            let name = head
                .trim_start_matches("pub(crate)")
                .trim_start_matches("pub")
                .trim()
                .to_owned();
            let code_at = body.find('"').unwrap_or_else(|| panic!("{name}: no code"));
            let after = &body[code_at + 1..];
            let code_end = after
                .find('"')
                .unwrap_or_else(|| panic!("{name}: unclosed code"));
            out.push((public, name, after[..code_end].to_owned()));
        }
        assert!(out.len() > CATALOG.len());
        out
    }

    #[cfg(fastyoke_monorepo)]
    fn contains_const(hay: &str, name: &str) -> bool {
        let needle = format!("DiagMeta::{name}");
        hay.match_indices(&needle).any(|(index, _)| {
            !matches!(
                hay[index + needle.len()..].chars().next(),
                Some(c) if c.is_ascii_alphanumeric() || c == '_'
            )
        })
    }

    #[cfg(fastyoke_monorepo)]
    fn collect_rs(dir: &Path, out: &mut String) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                collect_rs(&path, out);
                continue;
            }
            if path.file_name().and_then(|n| n.to_str()) == Some("diagnostics.rs") {
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push_str(&fs::read_to_string(&path).unwrap());
                out.push('\n');
            }
        }
    }

    #[cfg(fastyoke_monorepo)]
    fn content_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/content-lang")
    }

    #[cfg(fastyoke_monorepo)]
    fn manifest_src() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
    }

    #[cfg(fastyoke_monorepo)]
    fn walk(dir: &Path, rel: &str, out: &mut BTreeSet<String>) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, &format!("{rel}/{name}"), out)?;
            } else if name.ends_with(".md") {
                out.insert(format!("{rel}/{name}"));
            }
        }
        Ok(())
    }
}
