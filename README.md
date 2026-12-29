# fastyoke-lang: the Yoke language

**Yoke is a small, closed language for business apps.** A `.yoke` file
declares an app's entities and their fields, each entity's workflow (a
finite state machine with guarded transitions), its pages, queries, rules
and seed data. This crate parses, checks, compiles, decompiles, formats and
edits Yoke source.

[![crates.io](https://img.shields.io/crates/v/fastyoke-lang.svg)](https://crates.io/crates/fastyoke-lang)
[![docs.rs](https://docs.rs/fastyoke-lang/badge.svg)](https://docs.rs/fastyoke-lang)
[![license: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/fastyoke/fastyoke-lang/blob/main/README.md#license)

```yoke
app `approvals` "Approvals" {
  tagline  "A request waits for one decision."
  category "Operations"
  icon     check
}

entity Request "Request" plural "Requests" {
  decision: enum approved, denied
  reason: text

  workflow {
    initial Submitted
    states Submitted, Approved, Denied
    terminal Approved, Denied

    approve: Submitted -> Approved when decision == "approved" by Manager
    deny:    Submitted -> Denied   when decision == "denied"   by Manager
  }
}
```

Yoke is the source form of apps on [FastYoke](https://www.fastyoke.io). The
compiler's output, the *compiled document* (`YokeDoc` JSON), is what the
platform installs. Language guide and reference:
<https://www.fastyoke.io/lang>.

```toml
[dependencies]
fastyoke-lang = "0.1"
```

## Design

Four properties hold for everything in the language, and each is enforced
by a test rather than stated as an intention:

- **Small.** At most 40 reserved words ([`keywords`]).
- **Closed.** No loops, no function calls, no general conditionals.
  Expressions and effects come from fixed tables ([`tables`]), so a Yoke
  file can describe behaviour but cannot run arbitrary code. Guards lower
  to [JSONLogic](https://jsonlogic.com), never to host code.
- **Lossless and isomorphic.** Source compiles to the compiled document and
  decompiles back. Parsing never loses a byte: [`print`] of a parsed tree is
  the original text, comments and whitespace included.
- **Formatting-preserving edits.** [`edit`] applies a structural change (add a
  state, rename a field, add a transition) and changes no byte outside the
  edited span, so a visual editor and a person editing text can work on the
  same file without fighting over layout.

The pipeline:

```text
text ──parse──▶ lossless tree ──bind──▶ names resolved ──emit──▶ compiled JSON
                     │
                     └──edit(op)──▶ tree' ──print──▶ text'   (identical outside the edit)
compiled JSON ──decompile──▶ canonical tree ──print──▶ text  (when no source exists)
```

This crate never touches a database, never emits SQL, and never evaluates
a guard, a script or a query. It depends on `serde`, `serde_json` and
[`fastyoke-rules`](https://crates.io/crates/fastyoke-rules) only.

## Quick start

```rust
let src = r#"
app `approvals` "Approvals" { category "Operations" }

entity Request "Request" plural "Requests" {
  decision: enum approved, denied

  workflow {
    initial Submitted
    states Submitted, Approved, Denied
    terminal Approved, Denied

    approve: Submitted -> Approved when decision == "approved"
    deny:    Submitted -> Denied   when decision == "denied"
  }
}
"#;

// Parsing never fails, and is lossless.
let parsed = fastyoke_lang::parse(src);
assert!(parsed.errors.is_empty());
assert_eq!(fastyoke_lang::print(&parsed.cst), src);

// Compile to the compiled document (YokeDoc JSON).
let doc = fastyoke_lang::compile(&parsed).expect("compiles");
let json = doc.canonical_json().expect("serializes");
assert!(json.to_string().contains("Submitted"));

// Decompile back to canonical source, which compiles to the same document.
let again = fastyoke_lang::print(&fastyoke_lang::decompile(&doc));
let redoc = fastyoke_lang::compile(&fastyoke_lang::parse(&again)).expect("compiles");
assert_eq!(redoc.canonical_json().unwrap(), json);

// Lint with the shared ruleset; findings carry source spans.
let report = fastyoke_lang::lint(src, fastyoke_rules::Profile::Tenant).expect("compiles");
for finding in &report.findings {
    println!("{} {}: {}", finding.severity.as_str(), finding.rule, finding.message);
}
```

## Entry points

| Function | Does |
|---|---|
| [`parse`] | Source to a lossless tree plus syntax diagnostics. Never fails. |
| [`compile`], [`compile_with`] | Tree to the compiled document, or a [`Report`] of every error with its span. |
| [`decompile`] | Compiled document to its canonical tree. |
| [`print`] | Tree to text, exactly. |
| [`fmt`] | Tree to text in the canonical layout. Idempotent and comment-preserving. |
| [`edit`] | Apply an [`EditOp`] without disturbing the rest of the file. |
| [`outline`] | Every declaration with its spans, for editor outlines and navigation. |
| [`lint`] | Compile, then run the [`fastyoke-rules`](https://docs.rs/fastyoke-rules) catalogue with source spans. |
| [`parse_expr`], [`print_expr`], [`parse_select`] | The expression and query sub-languages on their own. |

Diagnostics have stable kebab-case codes (`syntax/*`, `compile/*`) listed in
[`diagnostics`]. The grammar is in [`reference::GRAMMAR`].

## Related crates

- [`fastyoke-rules`](https://crates.io/crates/fastyoke-rules): the lint
  catalogue this crate runs in [`lint`].
- [`yoke-fsm`](https://crates.io/crates/yoke-fsm): a durable FSM workflow
  engine for Rust, built on the same guard model.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/fastyoke/fastyoke-lang/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/fastyoke/fastyoke-lang/blob/main/LICENSE-MIT))

at your option.

If you pass it on under the Apache License, keep the text of
[NOTICE.md](https://github.com/fastyoke/fastyoke-lang/blob/main/NOTICE.md) with it, as section 4 of that license asks.

[`keywords`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/keywords/index.html
[`tables`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/tables/index.html
[`diagnostics`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/diagnostics/index.html
[`reference::GRAMMAR`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/reference/constant.GRAMMAR.html
[`parse`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.parse.html
[`compile`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.compile.html
[`compile_with`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.compile_with.html
[`decompile`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.decompile.html
[`print`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.print.html
[`fmt`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.fmt.html
[`edit`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.edit.html
[`outline`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.outline.html
[`lint`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/lint/fn.lint.html
[`parse_expr`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.parse_expr.html
[`print_expr`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.print_expr.html
[`parse_select`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/fn.parse_select.html
[`Report`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/struct.Report.html
[`EditOp`]: https://docs.rs/fastyoke-lang/latest/fastyoke_lang/enum.EditOp.html
