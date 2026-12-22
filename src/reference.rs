// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The generated language reference, committed at [`REFERENCE_PATH`]: every
//! list and table the grammar is closed by, rendered from the crate's own
//! data so the document cannot drift from the compiler. A test compares the committed file with [`generate`]; the
//! ignored test `tests::regenerate_reference` rewrites it.
//!
//! [`generate_site`] renders those same tables as public pages for the
//! language site, under `reference/` in [`SITE_ROOT`]. The ignored test
//! `tests::regenerate_site` rewrites the pages and [`VERSIONS_PATH`].

use std::fmt::Write as _;

use crate::expr::{dal, AggFunc, BinOp, Func};
use crate::keywords::{self, RESERVED, RESERVED_LIMIT};
use crate::tables::{self, EffectTarget, Placement};
use crate::LANGUAGE_VERSION;

/// The reference grammar as abridged EBNF, kept beside the parser it
/// describes. A test checks it against the language's design document.
pub const GRAMMAR: &str = include_str!("parser/grammar.txt");

/// The command that rewrites the committed reference.
pub const REGENERATE: &str =
    "cargo test -p fastyoke-lang --lib reference::tests::regenerate_reference -- --ignored";

/// Where the committed reference lives, relative to the repository root.
pub const REFERENCE_PATH: &str = "docs/yoke-language/reference.md";

/// The command that rewrites the public reference pages and `versions.json`.
pub const SITE_REGENERATE: &str =
    "cargo test -p fastyoke-lang --lib reference::tests::regenerate_site -- --ignored";

/// Where the public pages live, relative to the repository root.
pub const SITE_ROOT: &str = "web/content-lang";

/// Ruleset version stamped into [`VERSIONS_PATH`].
///
/// `fastyoke-lang` is a leaf and does not depend on `fastyoke-rules`.
/// `fastyoke-rules` asserts `RULESET_VERSION` equals this literal.
const SITE_RULESET_VERSION: &str = "1.7";

/// Where the public version stamp lives, relative to the repository root.
pub const VERSIONS_PATH: &str = "web/content-lang/versions.json";

/// Who a section is written for. The tables are shared; a few sentences are not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Audience {
    /// The committed reference at [`REFERENCE_PATH`], which may name the
    /// crate and the language's design documents.
    Internal,
    /// A page on the language site. It names no source path or internal
    /// document.
    Public,
}

/// One public reference page.
struct SitePage {
    /// Path relative to [`SITE_ROOT`].
    path: &'static str,
    /// Frontmatter title.
    title: &'static str,
    /// Frontmatter summary.
    summary: &'static str,
    /// Writes the page body after the public banner.
    write: fn(&mut String),
}

/// The public pages, in nav order. The index links to every page but itself.
const SITE_PAGES: &[SitePage] = &[
    SitePage {
        path: "reference/index.md",
        title: "Reference",
        summary: "How to read the reference.",
        write: index_page,
    },
    SitePage {
        path: "reference/words.md",
        title: "Words",
        summary: "The reserved list and the contextual groups.",
        write: words,
    },
    SitePage {
        path: "reference/lexicon.md",
        title: "Lexicon",
        summary: "Keyword, concept, compiled form, canvas label, and rule family.",
        write: lexicon,
    },
    SitePage {
        path: "reference/grammar.md",
        title: "Grammar",
        summary: "The language grammar.",
        write: grammar_page,
    },
    SitePage {
        path: "reference/types.md",
        title: "Types",
        summary: "Field types and modifiers.",
        write: types_page,
    },
    SitePage {
        path: "reference/expressions.md",
        title: "Expressions",
        summary: "Operators, precedence, and the two lowerings.",
        write: expressions_page,
    },
    SitePage {
        path: "reference/effects.md",
        title: "Effects",
        summary: "The do table.",
        write: effects_page,
    },
    SitePage {
        path: "reference/blocks.md",
        title: "Blocks",
        summary: "Block heads, sugar, and placement.",
        write: blocks,
    },
    SitePage {
        path: "reference/queries.md",
        title: "Queries",
        summary: "select and the dal literal.",
        write: queries_page,
    },
    SitePage {
        path: "reference/scripts.md",
        title: "Scripts",
        summary: "The script declaration and the grant words.",
        write: scripts_page,
    },
    SitePage {
        path: "reference/literals.md",
        title: "Literals",
        summary: "The jsonlogic, dal, block, raw, and json forms.",
        write: literals_page,
    },
];

/// Render the reference.
#[must_use]
pub fn generate() -> String {
    let mut out = String::new();
    header(&mut out);
    words(&mut out);
    lexicon(&mut out);
    grammar(&mut out);
    expressions(&mut out);
    effects(&mut out);
    blocks(&mut out);
    out
}

/// Render the public reference pages as `(path, markdown)` pairs, each path
/// relative to [`SITE_ROOT`], in the site navigation order.
#[must_use]
pub fn generate_site() -> Vec<(String, String)> {
    SITE_PAGES
        .iter()
        .map(|page| (page.path.to_owned(), render_page(page)))
        .collect()
}

/// The contents of [`VERSIONS_PATH`]: one JSON object with the language
/// version and the ruleset version literal, plus a trailing newline.
#[must_use]
pub fn versions_json() -> String {
    format!("{{\"language\":\"{LANGUAGE_VERSION}\",\"ruleset\":\"{SITE_RULESET_VERSION}\"}}\n")
}

/// Render one public page: frontmatter (title, summary, layout), the
/// generated-from banner, then the page's body writer.
fn render_page(page: &SitePage) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: {}", page.title);
    let _ = writeln!(out, "summary: {}", page.summary);
    let _ = writeln!(out, "layout: language");
    let _ = writeln!(out, "---");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Generated from the language definition for language {LANGUAGE_VERSION}."
    );
    let _ = writeln!(out);
    (page.write)(&mut out);
    out
}

/// Body of the reference index: what the reference is, the language
/// version, and a link to every other page in [`SITE_PAGES`].
fn index_page(out: &mut String) {
    let _ = writeln!(
        out,
        "Each page is one closed list of what the language accepts. The book is \
         where a list is taught."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "Language version {LANGUAGE_VERSION}.");
    let _ = writeln!(out);
    let _ = writeln!(out, "## Pages");
    let _ = writeln!(out);
    for page in SITE_PAGES {
        if page.path == "reference/index.md" {
            continue;
        }
        let href = page.path.strip_suffix(".md").unwrap_or(page.path);
        let _ = writeln!(out, "- [{}](/{href})", page.title);
    }
    let _ = writeln!(out);
}

/// `text` wrapped in single backticks as a markdown code span.
fn code(text: &str) -> String {
    format!("`{text}`")
}

/// Join words as a comma-separated list of code spans.
fn code_list(words: impl IntoIterator<Item = &'static str>) -> String {
    words.into_iter().map(code).collect::<Vec<_>>().join(", ")
}

/// The committed reference's title and internal banner (which names the
/// crate, the regenerate command and the design document).
fn header(out: &mut String) {
    let _ = writeln!(out, "# The Yoke language: reference\n");
    let _ = writeln!(
        out,
        "Generated from `crates/fastyoke-lang` (its keyword lists, its tables and the \
         grammar beside its parser) for language version {LANGUAGE_VERSION}. Do not edit \
         by hand; regenerate with `{REGENERATE}`. The guide to reading and writing \
         sources is `README.md` beside this file.\n"
    );
}

/// The reserved words (with how many of [`RESERVED_LIMIT`] are used) and
/// every contextual word group. Shared by both audiences.
fn words(out: &mut String) {
    let _ = writeln!(out, "## Reserved words\n");
    let _ = writeln!(
        out,
        "{} of the {RESERVED_LIMIT} the language may ever reserve. A reserved word can \
         never be an identifier; a colliding name is written in backticks (`` `sort` ``). \
         A backtick inside a quoted name is doubled: ``` `a``b` ``` names ``a`b``. \
         Adding one means retiring one.\n",
        RESERVED.len()
    );
    let _ = writeln!(out, "{}\n", code_list(RESERVED.iter().copied()));
    let _ = writeln!(out, "## Contextual words\n");
    let _ = writeln!(
        out,
        "Recognized only in their clause position and valid identifiers everywhere \
         else ({} words).\n",
        keywords::contextual().count()
    );
    for (group, members) in keywords::CONTEXTUAL_GROUPS {
        let _ = writeln!(out, "- {group}: {}", code_list(members.iter().copied()));
    }
    let _ = writeln!(out);
}

/// The lexicon table: one row per concept from [`tables::LEXICON`].
fn lexicon(out: &mut String) {
    let _ = writeln!(out, "## Lexicon\n");
    let _ = writeln!(
        out,
        "One word per concept: the keyword is the noun in the grammar, the compiled \
         field, the canvas label and the rule id family.\n"
    );
    let _ = writeln!(
        out,
        "| Keyword | Concept | Compiled form | Canvas label | Rule family |"
    );
    let _ = writeln!(out, "|---|---|---|---|---|");
    for row in tables::LEXICON {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            code(row.keywords),
            row.concept,
            code(row.compiled),
            row.canvas,
            code(row.rules)
        );
    }
    let _ = writeln!(out);
}

/// The grammar section for the committed reference.
fn grammar(out: &mut String) {
    write_grammar(out, Audience::Internal);
}

/// The grammar section for the public page.
fn grammar_page(out: &mut String) {
    write_grammar(out, Audience::Public);
}

/// Write the grammar heading, an audience-specific lead, and [`GRAMMAR`] in
/// a `text` fence.
fn write_grammar(out: &mut String, audience: Audience) {
    let _ = writeln!(out, "## Grammar\n");
    match audience {
        Audience::Internal => {
            let _ = writeln!(
                out,
                "Abridged EBNF (spec §14). Reserved words are quoted; `ident`, `string`, \
                 `int`, `color`, `duration`, `jsonlit` and `expr` are the lexer's and the \
                 expression grammar's productions.\n"
            );
        }
        Audience::Public => {
            let _ = writeln!(
                out,
                "Abridged EBNF. Reserved words are quoted; `ident`, `string`, \
                 `int`, `color`, `duration`, `jsonlit` and `expr` are the lexer's and the \
                 expression grammar's productions.\n"
            );
        }
    }
    let _ = writeln!(out, "```text\n{GRAMMAR}```\n");
}

/// The name of a binary-operator precedence level, 1 (loosest, `or`) to 6;
/// any higher level is unary minus.
fn precedence_name(level: u8) -> &'static str {
    match level {
        1 => "or",
        2 => "and",
        3 => "not",
        4 => "comparison",
        5 => "additive",
        6 => "multiplicative",
        _ => "unary minus",
    }
}

/// The expressions section for the committed reference.
fn expressions(out: &mut String) {
    write_expressions(out, Audience::Internal);
}

/// The expressions section for the public page.
fn expressions_page(out: &mut String) {
    write_expressions(out, Audience::Public);
}

/// Write the expressions section: the two lowerings, the binary operator
/// table with each operator's `JSONLogic` and DAL form, [`OTHER_FORMS`],
/// functions and aggregates, and the `JSONLogic` and DAL vocabularies.
fn write_expressions(out: &mut String, audience: Audience) {
    let _ = writeln!(out, "## Expressions\n");
    let _ = writeln!(
        out,
        "One grammar, two lowerings: a record-local position (a guard, a validation, a \
         browser gate) lowers to JSONLogic; a set-level position (a query, a related \
         list, a rollup, a `stat`) lowers to a DAL statement. Comparisons do not chain; \
         `=` is accepted and printed as `==`.\n"
    );
    let _ = writeln!(out, "### Binary operators\n");
    let _ = writeln!(out, "| Operator | Precedence | JSONLogic | DAL |");
    let _ = writeln!(out, "|---|---|---|---|");
    for op in BinOp::ALL {
        let jsonlogic = if *op == BinOp::Like {
            "not available (no pattern match)".to_owned()
        } else {
            code(op.symbol())
        };
        let dal_kind =
            dal::binop_name(*op).map_or_else(|| "not available (no arithmetic)".to_owned(), code);
        let _ = writeln!(
            out,
            "| {} | {} ({}) | {jsonlogic} | {dal_kind} |",
            code(op.symbol()),
            op.precedence(),
            precedence_name(op.precedence())
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "### Other forms\n");
    for (form, meaning) in OTHER_FORMS {
        let _ = writeln!(out, "- {}: {meaning}", code(form));
    }
    let _ = writeln!(out);
    functions(out);
    dal_vocabulary(out, audience);
}

/// Write the function table (name, arity, DAL name) and the aggregate
/// table. Arity reads `n or more` for a variadic function.
fn functions(out: &mut String) {
    let _ = writeln!(out, "### Functions\n");
    let _ = writeln!(
        out,
        "Set-level only: JSONLogic has no `lower`, `upper`, `length` or `coalesce`, and \
         its `substr` counts from zero where the DAL's counts from one, so a record-local \
         position refuses them rather than promise one meaning in two targets.\n"
    );
    let _ = writeln!(out, "| Function | Arguments | DAL |");
    let _ = writeln!(out, "|---|---|---|");
    for func in Func::ALL {
        let (min, max) = func.arity();
        let arguments = if max == usize::MAX {
            format!("{min} or more")
        } else if min == max {
            min.to_string()
        } else {
            format!("{min} to {max}")
        };
        let _ = writeln!(
            out,
            "| {} | {arguments} | {} |",
            code(func.name()),
            code(func.dal_name())
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "### Aggregates\n");
    let _ = writeln!(
        out,
        "`agg(Entity[.field] [where expr])`; in a guard, `count(…) op n` and \
         `sum(…) op n` compile to the engine's related-record guards.\n"
    );
    let _ = writeln!(out, "| Aggregate | DAL |");
    let _ = writeln!(out, "|---|---|");
    for agg in AggFunc::ALL {
        let _ = writeln!(out, "| {} | {} |", code(agg.name()), code(agg.dal_name()));
    }
    let _ = writeln!(out);
}

/// Write the `JSONLogic` operator allowlist (with an audience-specific
/// lead) and the DAL operators, functions, aggregates and built-in sources.
fn dal_vocabulary(out: &mut String, audience: Audience) {
    let _ = writeln!(out, "### JSONLogic operators the compiler may emit\n");
    match audience {
        Audience::Internal => {
            let _ = writeln!(
                out,
                "The hub's allowlist; a `jsonlogic {{ … }}` literal may use any of them, and \
                 the sugar emits the ones its operators map to.\n"
            );
        }
        Audience::Public => {
            let _ = writeln!(
                out,
                "A `jsonlogic {{ … }}` literal may use any of them, and the sugar emits the \
                 ones its operators map to.\n"
            );
        }
    }
    let _ = writeln!(
        out,
        "{}\n",
        code_list(tables::JSONLOGIC_OPS.iter().copied())
    );
    let _ = writeln!(out, "### DAL vocabulary\n");
    let _ = writeln!(
        out,
        "- Binary operators: {}",
        code_list(tables::DAL_BIN_OPS.iter().copied())
    );
    let _ = writeln!(
        out,
        "- Unary operators: {}",
        code_list(tables::DAL_UNARY_OPS.iter().copied())
    );
    let _ = writeln!(
        out,
        "- Functions: {}",
        code_list(tables::DAL_FUNCS.iter().copied())
    );
    let _ = writeln!(
        out,
        "- Aggregates: {}",
        code_list(tables::DAL_AGGS.iter().copied())
    );
    let sources: Vec<String> = tables::DAL_BUILTINS
        .iter()
        .map(|(word, variant)| format!("{} ({})", code(word), code(variant)))
        .collect();
    let _ = writeln!(out, "- Built-in sources: {}\n", sources.join(", "));
}

/// Expression forms outside the binary operator table.
const OTHER_FORMS: &[(&str, &str)] = &[
    ("not x", "logical negation"),
    ("-x", "arithmetic negation"),
    (
        "x is null",
        "null test (`x is not null` for the complement)",
    ),
    ("x in [a, b]", "membership in a list of literals"),
    (
        "x in (select …)",
        "membership in a subquery (set-level only)",
    ),
    ("exists (select …)", "a non-empty subquery (set-level only)"),
    ("a.b", "a field, or one level of `ref` traversal"),
    (
        "this",
        "the current record in a set-level position; `this.field` reads one of its fields",
    ),
    ("me", "the current user (set-level only)"),
    (
        "(x)",
        "grouping; parentheses survive round trips where precedence needs them",
    ),
];

/// The effects section for the committed reference.
fn effects(out: &mut String) {
    write_effects(out);
}

/// The effects section for the public page.
fn effects_page(out: &mut String) {
    write_effects(out);
}

/// Write the effect table (verb, what it compiles to, payload kind), the
/// model-call verbs note, and the lists of existing action types,
/// language-introduced action types and registered primitives.
fn write_effects(out: &mut String) {
    let _ = writeln!(out, "## Effects\n");
    let _ = writeln!(
        out,
        "Every `do` verb has a row; a verb without one is a compile error. A \
         statement-shaped verb carries a DAL statement as its payload; the others take \
         the arguments the grammar lists. `do raw {{ … }}` writes an action or a binding \
         verbatim.\n"
    );
    let _ = writeln!(out, "| Verb | Compiles to | Payload |");
    let _ = writeln!(out, "|---|---|---|");
    for row in tables::EFFECTS {
        let target = match row.target {
            EffectTarget::Action { action_type } => {
                format!("`transitions[].actions[]` with action type `{action_type}`")
            }
            EffectTarget::Primitive { slug } => {
                format!("`primitive_bindings[]` for `{slug}`")
            }
        };
        let payload = if row.statement_shaped {
            "a DAL statement"
        } else {
            "arguments"
        };
        let _ = writeln!(out, "| {} | {target} | {payload} |", code(row.verb));
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "`classify`, `extract`, and `summarize` compile to the same `INFER` action as \
         `infer`. The name after the verb is the capability. The prompt is not in the \
         workflow. `do infer \"…\"` is the form that carries a prompt string.\n"
    );
    let _ = writeln!(
        out,
        "- Engine action types in the outbox today: {}",
        code_list(tables::EXISTING_ACTIONS.iter().copied())
    );
    let introduced = "Action types the language introduces";
    let _ = writeln!(
        out,
        "- {introduced}: {}",
        code_list(tables::NEW_ACTIONS.iter().copied())
    );
    let _ = writeln!(
        out,
        "- Registered primitives: {}\n",
        code_list(tables::PRIMITIVES.iter().copied())
    );
}

/// Where a block renders, in the words the reference tables use.
fn placement(placement: Placement) -> &'static str {
    match placement {
        Placement::List => "list pages",
        Placement::Detail => "detail templates",
        Placement::Both => "either",
    }
}

/// Write the blocks section: the sugar table, the option table and the
/// known block types. Shared by both audiences.
fn blocks(out: &mut String) {
    let _ = writeln!(out, "## Blocks\n");
    let _ = writeln!(
        out,
        "A sugar head prints for a block whose config keys are all in its row; any \
         other block is the generic `block <type> [#id] {{ … }}`. An id is implicit \
         (derived from the page, the block's index path and its type) unless pinned \
         with `#id`.\n"
    );
    let _ = writeln!(out, "### Sugar\n");
    let _ = writeln!(
        out,
        "| Head | Block type | Renders on | Subject | Options | Config keys | Meaning |"
    );
    let _ = writeln!(out, "|---|---|---|---|---|---|---|");
    for row in tables::BLOCK_SUGAR {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} |",
            code(row.keyword),
            code(row.block_type),
            placement(row.placement),
            row.subject
                .map_or_else(|| "—".to_owned(), |s| code(&s.kind.shape())),
            if row.options.is_empty() {
                "—".to_owned()
            } else {
                code_list(row.options.iter().copied())
            },
            code_list(row.keys.iter().copied()),
            row.doc
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "### Options\n");
    let _ = writeln!(
        out,
        "Written after the block's subject as `<word> <value>`, in any order; the \
         decompiler prints them in each head's order above.\n"
    );
    let _ = writeln!(
        out,
        "| Option | Kind | Value | Config keys | Heads | Meaning |"
    );
    let _ = writeln!(out, "|---|---|---|---|---|---|");
    for option in tables::BLOCK_OPTIONS {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            code(option.word),
            option.kind.name(),
            code(&option.kind.shape()),
            code_list(option.config_keys.iter().copied()),
            if option.heads.is_empty() {
                "—".to_owned()
            } else {
                code_list(option.heads.iter().copied())
            },
            option.doc
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "### Known block types\n");
    let _ = writeln!(
        out,
        "Observed in the shipped layouts and the two renderers; the generic form \
         accepts any of them (and the ruleset checks placement).\n"
    );
    let _ = writeln!(
        out,
        "{}",
        code_list(tables::KNOWN_BLOCK_TYPES.iter().copied())
    );
}

/// The words of the named contextual group; empty when no group has that
/// name.
fn contextual_group(name: &str) -> &'static [&'static str] {
    keywords::CONTEXTUAL_GROUPS
        .iter()
        .find(|(group, _)| *group == name)
        .map_or(&[], |(_, words)| *words)
}

/// How a field type is written, in the same shapes the model notes list.
fn type_listing(word: &'static str) -> &'static str {
    match word {
        "money" => "money USD",
        "enum" => "enum a, b, c",
        "ref" => "ref Other",
        "computed" => "computed <type> = <expr>",
        _ => word,
    }
}

/// Body of the public types page: field types (in [`type_listing`] shape)
/// and the modifiers and reference policies.
fn types_page(out: &mut String) {
    let _ = writeln!(out, "## Field types");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "A field is `name: <type>`. `money` names a currency, `enum` a list of names, \
         `ref` an entity, and `computed` a type and an expression, a rule, or a script. \
         `sequence` may be `scoped by` a field."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "A `money` field stores a number and shows it as an amount in its currency, in the \
         reader's locale: `amount: money USD` reads `$18,000.00` in lists, boards and record \
         pages. Use `number` for counts and measures."
    );
    let _ = writeln!(out);
    let listed = contextual_group("field types")
        .iter()
        .copied()
        .map(type_listing);
    let _ = writeln!(out, "{}", code_list(listed));
    let _ = writeln!(out);
    let _ = writeln!(out, "## Modifiers");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Modifiers and reference policies follow the type. `label` and `help` take a \
         string, `validate` an expression and a message, and a `ref` may say \
         `on delete restrict`, `nullify`, or `cascade`."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{}",
        code_list(
            contextual_group("field modifiers and reference policies")
                .iter()
                .copied()
        )
    );
    let _ = writeln!(out);
}

/// Productions of [`GRAMMAR`] named in `names`, including their continuation lines.
/// `keep` drops a same-named production (`kind` is both an entity archetype and a script kind).
fn productions(names: &[&str], keep: impl Fn(&str) -> bool) -> String {
    let mut out = String::new();
    let mut take = false;
    for line in GRAMMAR.lines() {
        let continuation = line.starts_with(' ') || line.starts_with('\t');
        let head = !continuation
            && names.iter().any(|name| {
                line.strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('\t'))
            });
        if head {
            take = keep(line);
        } else if take && !continuation {
            take = false;
        }
        if take {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Write `body` in a `text` fence, adding a final newline if it lacks one.
fn grammar_fence(out: &mut String, body: &str) {
    let _ = writeln!(out, "```text");
    out.push_str(body);
    if !body.ends_with('\n') {
        out.push('\n');
    }
    let _ = writeln!(out, "```");
    let _ = writeln!(out);
}

/// Body of the public queries page: the query forms and their grammar
/// productions.
fn queries_page(out: &mut String) {
    let _ = writeln!(out, "## select and dal");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "A query is `query <name>[(<param>: <type>, …)] = select …`, or \
         `= dal {{ … }}` when the statement is written out."
    );
    let _ = writeln!(out);
    grammar_fence(
        out,
        &productions(
            &["query", "param", "selectbody", "projlist", "source"],
            |_| true,
        ),
    );
}

/// Body of the public scripts page: the declaration, its grammar
/// productions (without the entity archetype that shares the `kind`
/// production name), and the `using sdk` grant table.
fn scripts_page(out: &mut String) {
    let _ = writeln!(out, "## Declaration");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "A script is `script <name> <kind>` with its source `from \"…\"` or inline as \
         `js \"\"\"…\"\"\"`. Source that itself contains `\"\"\"` puts `#` around the \
         delimiters, `js #\"\"\"…\"\"\"#`: the string ends at `\"\"\"` followed by as many `#` \
         as it opened with, so add one more `#` than any `\"\"\"#` run inside. A component's \
         grant is `using sdk`; every other kind uses `using db`."
    );
    let _ = writeln!(out);
    grammar_fence(
        out,
        &productions(
            &[
                "script", "kind", "props", "prop", "grant", "dbgrant", "sdkgrant",
            ],
            |line| !line.contains("\"ledger\""),
        ),
    );
    let _ = writeln!(out, "## Grants");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "A `using sdk` word adds the scopes below, and any word implies `read`. \
         The `using db` words are `read`, `write`, and `fsm`."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "| Word | Scopes |");
    let _ = writeln!(out, "|---|---|");
    for (word, scopes) in tables::SDK_GRANTS {
        let _ = writeln!(
            out,
            "| {} | {} |",
            code(word),
            code_list(scopes.iter().copied())
        );
    }
    let _ = writeln!(out);
}

/// Literal words, in the order the literals page lists them.
const LITERAL_WORDS: &[&str] = &["jsonlogic", "dal", "block", "raw", "json"];

/// The one-sentence meaning of a literal word; empty for a word not in
/// [`LITERAL_WORDS`].
fn literal_sentence(word: &str) -> &'static str {
    match word {
        "jsonlogic" => "A guard written as JSONLogic.",
        "dal" => "A query written as a DAL statement.",
        "block" => "A block written as its compiled type and config.",
        "raw" => "A field, or an effect, written verbatim.",
        "json" => "A block, or a rule, written as compiled JSON.",
        _ => "",
    }
}

/// Grammar lines that introduce `word` as a literal (`jsonlit`), not as a field type.
/// A matching continuation is shown under its production head.
fn literal_lines(word: &str) -> String {
    let needle = format!("\"{word}\"");
    let mut out = String::new();
    let mut head = String::new();
    let mut head_emitted = false;
    for line in GRAMMAR.lines() {
        let continuation = line.starts_with(' ') || line.starts_with('\t');
        if !continuation {
            head.clear();
            head.push_str(line);
            head_emitted = false;
        }
        if !line.contains(&needle) || !line.contains("jsonlit") {
            continue;
        }
        if continuation && !head_emitted {
            out.push_str(&head);
            out.push('\n');
            head_emitted = true;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Body of the public literals page: per [`LITERAL_WORDS`] entry, its
/// sentence and the grammar lines that introduce it.
fn literals_page(out: &mut String) {
    let _ = writeln!(out, "## Forms");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Each word introduces a compiled value where the sugar does not cover it. \
         The operators a `jsonlogic` object may use, and the vocabulary a `dal` object \
         uses, are listed with expressions."
    );
    let _ = writeln!(out);
    for word in LITERAL_WORDS {
        let _ = writeln!(out, "### {word}");
        let _ = writeln!(out);
        let _ = writeln!(out, "{}", literal_sentence(word));
        let _ = writeln!(out);
        grammar_fence(out, &literal_lines(word));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(fastyoke_monorepo)]
    const COMMITTED: &str = include_str!("../../../docs/yoke-language/reference.md");

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn reference_is_current() {
        assert_eq!(
            generate().trim(),
            COMMITTED.trim(),
            "{REFERENCE_PATH} is stale; regenerate with: {REGENERATE}"
        );
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes the committed reference; run on demand only"]
    fn regenerate_reference() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/yoke-language/reference.md"
        );
        let written = std::fs::write(path, generate());
        assert!(written.is_ok(), "write {path}: {written:?}");
        eprintln!("wrote {path}");
    }

    #[test]
    fn reference_is_substantive() {
        let text = generate();
        for section in [
            "## Reserved words",
            "## Contextual words",
            "## Lexicon",
            "## Grammar",
            "## Expressions",
            "## Effects",
            "## Blocks",
        ] {
            assert!(text.contains(section), "missing {section}");
        }
        let rows = text.lines().filter(|l| l.starts_with("| `")).count();
        assert!(rows >= 60, "expected at least 60 table rows, got {rows}");
        for verb in tables::EFFECTS.iter().map(|r| r.verb) {
            assert!(
                text.contains(&format!("| `{verb}` |")),
                "no effect row for {verb}"
            );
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
    fn site_reference_is_current() {
        let root = format!("{}/../../{SITE_ROOT}", env!("CARGO_MANIFEST_DIR"));
        for (rel, markdown) in generate_site() {
            let path = format!("{root}/{rel}");
            let committed = read_committed(&path);
            assert_eq!(
                markdown.trim(),
                committed.trim(),
                "{path} is stale; regenerate with: {SITE_REGENERATE}"
            );
        }
        let versions = format!("{root}/versions.json");
        assert_eq!(
            versions_json().trim(),
            read_committed(&versions).trim(),
            "{versions} is stale; regenerate with: {SITE_REGENERATE}"
        );
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    #[ignore = "writes the public reference pages; run on demand only"]
    fn regenerate_site() {
        let root = format!("{}/../../{SITE_ROOT}", env!("CARGO_MANIFEST_DIR"));
        for (rel, markdown) in generate_site() {
            let path = format!("{root}/{rel}");
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let created = std::fs::create_dir_all(parent);
                assert!(created.is_ok(), "mkdir {}: {created:?}", parent.display());
            }
            let written = std::fs::write(&path, markdown);
            assert!(written.is_ok(), "write {path}: {written:?}");
            eprintln!("wrote {path}");
        }
        let versions = format!("{root}/versions.json");
        let written = std::fs::write(&versions, versions_json());
        assert!(written.is_ok(), "write {versions}: {written:?}");
        eprintln!("wrote {versions}");
    }

    #[test]
    fn site_pages_carry_the_public_banner() {
        let expected =
            format!("Generated from the language definition for language {LANGUAGE_VERSION}.");
        let pages = generate_site();
        assert_eq!(pages.len(), 11, "the reference has eleven pages");
        for (path, markdown) in &pages {
            let rest = markdown
                .strip_prefix("---\n")
                .and_then(|rest| rest.split_once("\n---\n"))
                .map(|(_, body)| body.trim_start_matches('\n'));
            let paragraph = rest.and_then(|body| body.split_once("\n\n").map(|(para, _)| para));
            assert_eq!(
                paragraph,
                Some(expected.as_str()),
                "{path} first paragraph is not the public banner"
            );
            assert!(
                markdown.contains("layout: language"),
                "{path} missing layout"
            );
            for forbidden in [
                "docs/superpowers",
                "CLAUDE.md",
                "crates/",
                "Phase ",
                "Plan ",
                "spec §",
            ] {
                assert!(!markdown.contains(forbidden), "{path} contains {forbidden}");
            }
        }
        let words = page_body(&pages, "reference/words.md");
        for word in RESERVED {
            assert!(
                words.contains(&format!("`{word}`")),
                "words page missing {word}"
            );
        }
        assert!(words.contains("Adding one means retiring one"));
        assert!(words.contains("`home`"));
        let types = page_body(&pages, "reference/types.md");
        assert!(types.contains("`money USD`"));
        assert!(types.contains("`required`"));
        assert!(types.contains("`sequence`"));
        let queries = page_body(&pages, "reference/queries.md");
        assert!(queries.contains("selectbody"));
        assert!(queries.contains("\"dal\""));
        let scripts = page_body(&pages, "reference/scripts.md");
        assert!(scripts.contains("dbgrant"));
        assert!(scripts.contains("`data:read`"));
        assert!(
            !scripts.contains("\"ledger\""),
            "the entity kind production is not a script kind"
        );
        let literals = page_body(&pages, "reference/literals.md");
        for word in ["jsonlogic", "dal", "block", "raw", "json"] {
            assert!(
                literals.contains(&format!("### {word}")),
                "literals page missing {word}"
            );
            assert!(
                literals.contains(&format!("\"{word}\"")),
                "literals page missing the grammar line for {word}"
            );
        }
    }

    fn page_body<'a>(pages: &'a [(String, String)], path: &str) -> &'a str {
        let mut found = "";
        for (page, markdown) in pages {
            if page == path {
                found = markdown;
            }
        }
        assert!(!found.is_empty(), "missing {path}");
        found
    }
}
