// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The notes a model needs to write Yoke that compiles and lints clean,
//! committed at [`NOTES_PATH`]. One text, generated from the crate's
//! tables where a table exists (field types, block heads and their options,
//! effect verbs, the reserved words) and hand-kept prose otherwise, consumed
//! by the server's system prompts and by the Studio's hand-off pack
//! through `@fastyoke/lang`, so the two prompts cannot drift. A test compares the committed file with
//! [`generate`]; the ignored test `tests::regenerate_llm_notes` rewrites
//! it.
//!
//! [`generate_site`] renders that same body as the public models page on
//! the language site ([`SITE_PATH`]). The banner names the language
//! version and no source path. The ignored test `tests::regenerate_site`
//! rewrites the page.

use std::fmt::Write as _;

use crate::keywords::RESERVED;
use crate::tables::{self, Placement};
use crate::LANGUAGE_VERSION;

/// Where the committed notes live, relative to the repository root.
pub const NOTES_PATH: &str = "docs/yoke-language/llm-notes.md";

/// The command that rewrites the committed notes.
pub const REGENERATE: &str =
    "cargo test -p fastyoke-lang --lib llm_notes::tests::regenerate_llm_notes -- --ignored";

/// Where the public page lives, relative to the repository root.
pub const SITE_PATH: &str = "web/content-lang/tools/models.md";

/// The command that rewrites the public page.
pub const SITE_REGENERATE: &str =
    "cargo test -p fastyoke-lang --lib llm_notes::tests::regenerate_site -- --ignored";

/// The second sentence of the internal banner. It names no path, so the
/// public page keeps it. The first sentence names the notes file and the
/// regenerate command, and the public page omits it.
const NOTES_INTRO: &str =
    "These are the notes a model needs to write Yoke that compiles and lints \
     clean: the shape of a source, the invariants the compiler and the ruleset \
     enforce, and the vocabulary the grammar is closed by.";

/// The simple field types a model may write, in the words of the grammar.
const FIELD_TYPES: &[&str] = &[
    "text",
    "longtext",
    "number",
    "money USD",
    "boolean",
    "date",
    "datetime",
    "enum a, b, c",
    "file",
    "json",
    "ref Other",
    "sequence",
    "computed <type> = <expr>",
];

/// Render the notes.
#[must_use]
pub fn generate() -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Yoke for models\n");
    let _ = writeln!(
        out,
        "Generated from the language crate ({NOTES_PATH}); regenerate with `{REGENERATE}`. \
         {NOTES_INTRO}\n"
    );
    body(&mut out);
    out
}

/// Render the public models page.
///
/// The body is the same text as [`generate`] writes. The banner is the
/// public one. The internal banner's first sentence names a file path and
/// a crate, so it is omitted here.
#[must_use]
pub fn generate_site() -> String {
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: Models");
    let _ = writeln!(
        out,
        "summary: The notes a model needs to write Yoke that compiles."
    );
    let _ = writeln!(out, "layout: language");
    let _ = writeln!(out, "---");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Generated from the language definition for language {LANGUAGE_VERSION}."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "{NOTES_INTRO}\n");
    body(&mut out);
    out
}

/// The three public patterns, shipped in the crate's `patterns/` directory
/// and copied into the notes. The language documentation in the FastYoke
/// repository holds identical copies (a test keeps them equal).
const EXAMPLES: &[(&str, &str, &str)] = &[
    (
        "Work order",
        "A job moves along a legal path. A parts hold leaves that path and comes back.",
        include_str!("../patterns/work-order.yoke"),
    ),
    (
        "Approval",
        "One role approves along the path, or denies and leaves it.",
        include_str!("../patterns/approval.yoke"),
    ),
    (
        "Ledger posting",
        "A draft is posted, or voided. A posted entry stays posted.",
        include_str!("../patterns/ledger-posting.yoke"),
    ),
];

/// Append the `## Examples` section: each [`EXAMPLES`] pattern under its
/// title and lead, in a `yoke` fence.
fn examples(out: &mut String) {
    let _ = writeln!(out, "\n## Examples\n");
    let _ = writeln!(
        out,
        "Three small sources. Each one compiles. The shipped catalogue is not this set.\n"
    );
    for (title, lead, source) in EXAMPLES {
        let _ = writeln!(out, "### {title}\n");
        let _ = writeln!(out, "{lead}\n");
        let _ = writeln!(out, "```yoke");
        let _ = writeln!(out, "{}", source.trim_end());
        let _ = writeln!(out, "```\n");
    }
}

/// Append the shared body of the notes and the public page: the source
/// shape, the block table, the examples, then reserved words and reply
/// rules.
fn body(out: &mut String) {
    source(out);
    blocks(out);
    examples(out);
    local_runtime(out);
    replying(out);
}

/// Append `## A source`: hand-kept prose on the app line, entities and
/// field types, workflows and transitions, effects (including model
/// calls), queries, pages, seeds, views and identifier rules. The field
/// types and effect verbs are filled from the tables.
fn source(out: &mut String) {
    let _ = writeln!(out, "## A source\n");
    let _ = writeln!(
        out,
        "- A FastYoke app is one Yoke source file. `app <slug> \"Name\" {{ tagline \"…\" \
         category \"…\" icon <name> }}` opens it; a bare slug is the first-party id \
         `fastyoke.<slug>`, a backticked slug (`app `crm` \"CRM\"`) is the app id verbatim."
    );
    let _ = writeln!(
        out,
        "- Each `entity Name \"Singular\" plural \"Plural\" {{ … }}` lists its fields as \
         `key: type` lines with modifiers such as `required`, `label \"…\"`, `pii`, \
         `mask except Role`, and `allow Role, Other`. \
         The types: {}.",
        code_list(FIELD_TYPES.iter().copied())
    );
    let _ = writeln!(
        out,
        "- An entity's lifecycle is its `workflow {{ initial S  states A, B, S  terminal Z  \
         event: A -> B }}` block. State names are PascalCase, exactly one is `initial`, \
         `terminal` lists the states a job ends in, and `Cancelled` is reserved: \
         cancellation is the admin override, never a state or a transition \
         (`fsm/cancelled-state`)."
    );
    let _ = writeln!(
        out,
        "- A transition is `event: From -> To`, optionally guarded: `requires field, other` \
         (the fields are present), `when <expr>` (a comparison over the record's own \
         fields, e.g. `when role == \"manager\" and notes < 5`), or `guard jsonlogic {{ … }}`. \
         Events are snake_case verbs. A self-loop (`From -> From`) must carry a guard \
         (`fsm/unbounded-self-loop`). A workflow may name its legal path with \
         `guarantee A -> B -> C`: the first name is the initial state, the last is \
         terminal, and each step has a transition. An edge that leaves that path or \
         returns to it is marked `aside`. A self-loop is not a step of the guarantee. \
         `idempotency job, event, client_key` names the retry key, on the workflow or on \
         one transition. A date, a datetime, `timestamp`, or `event_timestamp` is rejected. \
         `fail Other` after the target names the other outcome of a model call. \
         `by Manager` names who may fire the event. It is an actor list, and it is not a guard. \
         `invariant <expr>` on the entity or inside the workflow is a contract. The expression \
         is the one the language already has."
    );
    let _ = writeln!(
        out,
        "- A transition's `do` lines are effects; the verbs: {}.",
        code_list(tables::EFFECTS.iter().map(|r| r.verb))
    );
    let _ = writeln!(
        out,
        "- `do infer \"…\" from field schema {{ name: text, score: enum low, high }} timeout 5s into name, score` \
         calls the tenant's configured model with only the named fields. The schema uses \
         field types except `ref`, `computed`, and `file`. A matching answer moves the job \
         to the target and writes `into`. Extra fields, a timeout, or text that is not the \
         schema move it to the `fail` state. Replay of the same idempotency key does not \
         call the model again. A `pii` field in `from` is `effect/infer-over-pii`. A tenant \
         that is not entitled reports `effect/infer-requires-ee` and the engine refuses."
    );
    let _ = writeln!(
        out,
        "- `do classify urgency from notes into urgency timeout 5s`, and the same shape \
         with `extract` or `summarize`, is that same action. The name is the capability. \
         The prompt lives in tenant policy or a package, so the workflow does not carry \
         it, and lint does not call a model. The schema is the types of the `into` \
         fields, or a `schema {{ … }}` block when one is written. When no prompt is \
         configured, the engine takes the `fail` state and does not call a model. \
         `do infer \"…\"` is the form that still prints a prompt string."
    );
    let _ = writeln!(
        out,
        "- Queries are `query name(param: type) = select … from Entity where … sort … limit n`. \
         Pages are `page slug \"Title\" list [Entity] {{ … }}` or `page slug \"Title\" detail \
         Entity {{ … }}` holding blocks; `nav [a, b]` and `home a` follow. \
         `seed demo {{ Entity row {{ key: value }} state S }}` seeds records; a bare word \
         in a value names another seeded row."
    );
    let _ = writeln!(
        out,
        "- A `view name (param: Entity, row: query) {{ … }}` is a reusable element tree; \
         `use name (args)` mounts it from a page or another view. Inside a view only \
         `<param>.<field>` and an `each` variable reach data (`this` is unbound there)."
    );
    let _ = writeln!(
        out,
        "- Identifiers may contain `-` between alphanumerics, so subtraction is written \
         with spaces. `//` comments are allowed. Never add an `engine` block: a \
         tenant-authored app cannot carry one. A block type the registry does not \
         know is `page/unknown-block-type`."
    );
}

/// Append `## Blocks and elements`: the general block syntax, then one
/// table row per block sugar head with its placement, subject shape and
/// options.
fn blocks(out: &mut String) {
    let _ = writeln!(out, "\n## Blocks and elements\n");
    let _ = writeln!(
        out,
        "A page or view body holds one block per line. Every head takes its subject, \
         then options as `<word> <value>` in any order, then an optional `#id` pin, and \
         any element takes a trailing `when <expr>` gate. A container's body is `{{ … }}`. \
         Anything else is the generic `block <type> [#id] {{ <json config> }}`.\n"
    );
    let _ = writeln!(out, "| Head | Renders on | Subject | Options |");
    let _ = writeln!(out, "|---|---|---|---|");
    for row in tables::BLOCK_SUGAR {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            row.keyword,
            placement(row.placement),
            row.subject
                .map_or_else(|| "—".to_owned(), |s| format!("`{}`", s.kind.shape())),
            if row.options.is_empty() {
                "—".to_owned()
            } else {
                code_list(row.options.iter().copied())
            }
        );
    }
}

/// What `npx fastyoke dev` refuses. The rule list is
/// `frontend/sdk-local/src/runtime/yoke/support.ts`; that file decides.
fn local_runtime(out: &mut String) {
    let _ = writeln!(out, "\n## Running a source locally\n");
    let _ = writeln!(
        out,
        "`npx fastyoke init --yoke` writes an `app.yoke`, and `npx fastyoke dev` runs it \
         with no account. That local runtime runs part of the language and refuses the \
         whole file when it uses anything else, naming each line. When the ask is a source \
         that runs there:\n"
    );
    let _ = writeln!(
        out,
        "- Use entities, fields, states, transitions, `when`, `requires`, `by`, \
         `idempotency`, `invariant` and `seed` rows. Pages, views, navigation, labels and \
         queries load and are ignored."
    );
    let _ = writeln!(
        out,
        "- Leave out `do` effects, `fail`, `sla`, `signature`, `bindings`, `ledger` and \
         rollup entities, `place`, packages and extensions; the field rules `mask`, \
         `allow`, `validate`, `computed`, `sequence` and `on delete`; guards that count \
         other records or name a rule; and an `invariant` on an entity with no `workflow`."
    );
    let _ = writeln!(
        out,
        "- A `by` role is granted when the token is made: \
         `npx fastyoke token --user sam --role editor --as Manager`. A workflow whose \
         `idempotency` names `client_key` needs one in every transition request."
    );
}

/// Append `## Reserved words` (from [`RESERVED`]) and `## Replying`, the
/// rules for how a model formats its answer and applies lint suggestions.
fn replying(out: &mut String) {
    let _ = writeln!(out, "\n## Reserved words\n");
    let _ = writeln!(
        out,
        "Never an identifier; a colliding name is written in backticks: {}.",
        code_list(RESERVED.iter().copied())
    );
    let _ = writeln!(out, "\n## Replying\n");
    let _ = writeln!(
        out,
        "- Reply with exactly one fenced ```yoke block holding what was asked for: the \
         complete source when the ask is the app, or only the element lines of the \
         addressed body when the ask is a body. Prose outside the fence is ignored; a \
         second fence is a failure."
    );
    let _ = writeln!(
        out,
        "- Carry everything the ask does not name through unchanged, comments included. \
         Keep the `app` line's slug as it is."
    );
    let _ = writeln!(
        out,
        "- A lint finding may carry `suggestion`. Apply `suggestion.ops` as edit \
         operations and lint again. Do not invent a JSON dialect (`states: [A, B]`, \
         `from:`) and do not rewrite the file by hand when `ops` is present. A finding \
         without `suggestion` has no single safe repair."
    );
}

/// Where a block renders, in the words the block table uses.
fn placement(p: Placement) -> &'static str {
    match p {
        Placement::List => "list pages",
        Placement::Detail => "detail templates",
        Placement::Both => "either",
    }
}

/// Join items as a comma-separated list of backticked code spans.
fn code_list<'a>(items: impl Iterator<Item = &'a str>) -> String {
    items
        .map(|i| format!("`{i}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    #[cfg(fastyoke_monorepo)]
    const COMMITTED: &str = include_str!("../../../docs/yoke-language/llm-notes.md");

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn llm_notes_are_current() {
        assert_eq!(
            generate().trim(),
            COMMITTED.trim(),
            "{NOTES_PATH} is stale; regenerate with: {REGENERATE}"
        );
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes the committed notes; run on demand only"]
    fn regenerate_llm_notes() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/yoke-language/llm-notes.md"
        );
        let written = std::fs::write(path, generate());
        assert!(written.is_ok(), "write {path}: {written:?}");
        eprintln!("wrote {path}");
    }

    #[test]
    fn llm_notes_name_every_head_and_verb() {
        let text = generate();
        for row in tables::BLOCK_SUGAR {
            assert!(
                text.contains(&format!("| `{}` |", row.keyword)),
                "no row for {}",
                row.keyword
            );
        }
        for row in tables::EFFECTS {
            assert!(
                text.contains(&format!("`{}`", row.verb)),
                "no verb {}",
                row.verb
            );
        }
        assert!(text.contains("`Cancelled` is reserved"));
        assert!(text.contains("```yoke"));
        assert!(text.contains("app `field-service`"));
        assert!(text.contains("app `approvals`"));
        assert!(text.contains("app `ledger`"));
        assert!(!text.contains("backend/assets/yokes"));
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn the_crate_patterns_equal_the_repository_examples() {
        let pairs = [
            (
                include_str!("../patterns/work-order.yoke"),
                include_str!("../../../docs/yoke-language/examples/work-order.yoke"),
            ),
            (
                include_str!("../patterns/approval.yoke"),
                include_str!("../../../docs/yoke-language/examples/approval.yoke"),
            ),
            (
                include_str!("../patterns/ledger-posting.yoke"),
                include_str!("../../../docs/yoke-language/examples/ledger-posting.yoke"),
            ),
        ];
        for (i, (crate_copy, repo_copy)) in pairs.iter().enumerate() {
            assert_eq!(
                crate_copy, repo_copy,
                "pattern {i}: crates/fastyoke-lang/patterns/ and docs/yoke-language/examples/ differ; copy one over the other"
            );
        }
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn the_public_examples_compile_and_are_not_the_shipped_catalogue() {
        let corpus = include_str!("../corpus/service-work-order.yoke");
        let published = include_str!("../../../docs/yoke-language/examples/work-order.yoke");
        assert_eq!(
            corpus, published,
            "the published work order is the language corpus example"
        );
        let shipped = concat!(env!("CARGO_MANIFEST_DIR"), "/../../backend/assets/yokes");
        let mut catalogue = Vec::new();
        collect_sources(std::path::Path::new(shipped), &mut catalogue);
        assert!(!catalogue.is_empty(), "the shipped catalogue is readable");
        for &(name, _lead, source) in EXAMPLES {
            let report = crate::lint(source, fastyoke_rules::Profile::Tenant)
                .unwrap_or_else(|error| panic!("{name} does not compile: {error:?}"));
            let errors: Vec<_> = report
                .findings
                .iter()
                .filter(|finding| finding.severity == fastyoke_rules::Severity::Error)
                .map(|finding| finding.rule.as_str())
                .collect();
            assert!(errors.is_empty(), "{name} has errors: {errors:?}");
            let parsed = crate::parse(source);
            let doc = crate::compile(&parsed).unwrap_or_else(|error| panic!("{name}: {error:?}"));
            let printed = crate::print(&crate::decompile(&doc));
            let again = crate::compile(&crate::parse(&printed))
                .unwrap_or_else(|error| panic!("{name} round trip: {error:?}"));
            assert_eq!(
                doc.canonical_json().ok(),
                again.canonical_json().ok(),
                "{name}"
            );
            assert!(
                !catalogue.iter().any(|shipped| shipped == source),
                "{name} is a shipped catalogue source"
            );
        }
    }

    #[cfg(fastyoke_monorepo)]
    fn collect_sources(dir: &std::path::Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "yoke") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push(text);
                }
            }
        }
    }

    #[cfg(fastyoke_monorepo)]
    fn read_committed(path: &str) -> String {
        let read = std::fs::read_to_string(path);
        assert!(
            read.is_ok(),
            "{path} is unreadable ({read:?}); regenerate with: {SITE_REGENERATE}"
        );
        read.unwrap_or_default()
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn site_notes_are_current() {
        let path = format!("{}/../../{SITE_PATH}", env!("CARGO_MANIFEST_DIR"));
        let committed = read_committed(&path);
        assert_eq!(
            generate_site().trim(),
            committed.trim(),
            "{path} is stale; regenerate with: {SITE_REGENERATE}"
        );
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes the public models page; run on demand only"]
    fn regenerate_site() {
        let path = format!("{}/../../{SITE_PATH}", env!("CARGO_MANIFEST_DIR"));
        if let Some(parent) = std::path::Path::new(&path).parent() {
            let created = std::fs::create_dir_all(parent);
            assert!(created.is_ok(), "mkdir {}: {created:?}", parent.display());
        }
        let written = std::fs::write(&path, generate_site());
        assert!(written.is_ok(), "write {path}: {written:?}");
        eprintln!("wrote {path}");
    }

    #[test]
    fn site_notes_carry_the_public_banner() {
        let markdown = generate_site();
        let expected =
            format!("Generated from the language definition for language {LANGUAGE_VERSION}.");
        let rest = markdown
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .map(|(_, body)| body.trim_start_matches('\n'));
        let paragraph = rest.and_then(|body| body.split_once("\n\n").map(|(para, _)| para));
        assert_eq!(
            paragraph,
            Some(expected.as_str()),
            "models page first paragraph is not the public banner"
        );
        assert!(markdown.contains("layout: language"));
        assert!(markdown.contains(super::NOTES_INTRO));
        let internal = generate();
        let internal_tail = internal.split_once("## A source").map(|(_, tail)| tail);
        let site_tail = markdown.split_once("## A source").map(|(_, tail)| tail);
        assert_eq!(
            site_tail, internal_tail,
            "the public body diverges from generate()"
        );
        for forbidden in [
            "docs/superpowers",
            "docs/yoke-language",
            "CLAUDE.md",
            "crates/",
            "Phase ",
            "fastyoke-lang",
        ] {
            assert!(
                !markdown.contains(forbidden),
                "models page contains {forbidden}"
            );
        }
    }
}
