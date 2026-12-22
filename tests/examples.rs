// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `.yoke` sources under `examples/` — a rot guard, in the shape of
//! `corpus.rs` but over sources the crate does not own.
//!
//! An example is worth less than nothing once it stops compiling: it is read
//! as the way to do something, and it teaches a syntax the language no longer
//! accepts. These are not goldens for the compiled form (the corpus is that);
//! they are working apps that happen to live in the repository, so what is
//! asserted here is that each one still compiles, is still in canonical
//! layout, still round-trips, and still matches its committed `.yoke.json`.
//!
//! Regenerate a snapshot after an intentional change:
//!
//! ```sh
//! cargo run -p yokec -- compile examples/<name>/<name>.yoke -o examples/<name>/<name>.yoke.json
//! cargo run -p yokec -- fmt     examples/<name>/<name>.yoke --write
//! ```

// The examples live in the monorepo, beside the crate; outside it this
// file has nothing to read.
#![cfg(fastyoke_monorepo)]

use std::path::{Path, PathBuf};

use fastyoke_lang::compiled::{sort_keys, CompiledDoc};

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
}

/// Every `examples/*/*.yoke`, sorted by path. An example directory without a
/// source is ordinary — most example packs are seed SQL and a README — so an
/// empty directory is skipped rather than failed.
fn sources() -> Result<Vec<(String, PathBuf, String)>, String> {
    let dir = examples_dir();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let pack = entry.map_err(|e| e.to_string())?.path();
        if !pack.is_dir() {
            continue;
        }
        for inner in std::fs::read_dir(&pack).map_err(|e| format!("{}: {e}", pack.display()))? {
            let path = inner.map_err(|e| e.to_string())?.path();
            if path.extension().is_some_and(|x| x == "yoke") {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                out.push((name, path, text));
            }
        }
    }
    out.sort();
    if out.is_empty() {
        return Err(format!("no .yoke sources under {}", dir.display()));
    }
    Ok(out)
}

fn compile_text(name: &str, src: &str) -> Result<CompiledDoc, String> {
    fastyoke_lang::compile(&fastyoke_lang::parse(src)).map_err(|report| {
        let lines: Vec<String> = report
            .errors
            .iter()
            .map(|d| format!("{} {} @{}..{}", d.code, d.message, d.span.start, d.span.end))
            .collect();
        format!("{name}: {}", lines.join("; "))
    })
}

#[test]
fn every_example_compiles() -> Result<(), String> {
    for (name, _, src) in sources()? {
        let parsed = fastyoke_lang::parse(&src);
        assert!(parsed.errors.is_empty(), "{name}: {:?}", parsed.errors);
        compile_text(&name, &src)?;
    }
    Ok(())
}

/// An example is what someone copies. If it is not in the layout `fmt`
/// produces, the first thing a reader does with it — run the formatter —
/// rewrites it, and the diff looks like the example was wrong.
#[test]
fn every_example_is_canonically_formatted() -> Result<(), String> {
    for (name, path, src) in sources()? {
        let formatted = fastyoke_lang::fmt(&fastyoke_lang::parse(&src).cst);
        assert_eq!(
            formatted,
            src,
            "{name} is not canonical — run `yokec fmt {} --write`",
            path.display()
        );
    }
    Ok(())
}

/// Law 1 over the examples: a compiled document decompiles to source that
/// compiles to the same document.
#[test]
fn every_example_round_trips() -> Result<(), String> {
    for (name, _, src) in sources()? {
        let doc = compile_text(&name, &src)?;
        let source = fastyoke_lang::print(&fastyoke_lang::decompile(&doc));
        let again = compile_text(&name, &source)?;
        assert_eq!(
            doc.canonical_json().map_err(|e| e.to_string())?,
            again.canonical_json().map_err(|e| e.to_string())?,
            "{name}: decompile → compile changed the document"
        );
    }
    Ok(())
}

/// The committed `.yoke.json` beside each source is what the platform would
/// install. A source that no longer produces it is a silent divergence
/// between the example and its documentation.
#[test]
fn every_example_matches_its_snapshot() -> Result<(), String> {
    for (name, path, src) in sources()? {
        let snapshot = path.with_extension("yoke.json");
        let Ok(text) = std::fs::read_to_string(&snapshot) else {
            continue;
        };
        let committed: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", snapshot.display()))?;
        let fresh = compile_text(&name, &src)?
            .canonical_json()
            .map_err(|e| e.to_string())?;
        assert_eq!(
            sort_keys(committed),
            fresh,
            "{name}: {} is stale — recompile it",
            snapshot.display()
        );
    }
    Ok(())
}

/// Rewrite every example's `.yoke.json` from its source.
///
/// The crate-local twin of `yokec compile`, for when the compiled form
/// changes under the examples rather than the examples changing: run it,
/// read the diff, and keep it only if the change was intended.
#[test]
#[ignore = "regenerates committed snapshots; run deliberately"]
fn regenerate_example_snapshots() -> Result<(), String> {
    for (name, path, src) in sources()? {
        let snapshot = path.with_extension("yoke.json");
        if !snapshot.exists() {
            continue;
        }
        let doc = compile_text(&name, &src)?
            .canonical_json()
            .map_err(|e| e.to_string())?;
        let mut text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        text.push('\n');
        std::fs::write(&snapshot, text).map_err(|e| format!("{}: {e}", snapshot.display()))?;
    }
    Ok(())
}
