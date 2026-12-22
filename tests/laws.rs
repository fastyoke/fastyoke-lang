// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The three laws of the language.
//!
//! 1. Totality: parsing, compiling and formatting never panic, on any
//!    bytes and on any token soup, and printing a parse is the identity.
//! 2. Round trip: a random well-formed document decompiles and
//!    recompiles to the same canonical JSON.
//! 3. Preservation: every edit leaves every byte outside its spans
//!    untouched, on the committed fixtures and on random op sequences.

mod strategies;

#[cfg(fastyoke_monorepo)]
use std::path::{Path, PathBuf};

use proptest::prelude::*;

use fastyoke_lang::edit::{apply, plan, Splice};
use fastyoke_lang::EditOp;

fn compile_text(src: &str) -> Result<fastyoke_lang::CompiledDoc, String> {
    fastyoke_lang::compile(&fastyoke_lang::parse(src)).map_err(|report| {
        report
            .errors
            .iter()
            .map(|d| format!("{} {} @{}..{}", d.code, d.message, d.span.start, d.span.end))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// `src` with every splice's original bytes cut out.
fn outside_before(src: &str, splices: &[Splice]) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for splice in splices {
        out.push_str(src.get(cursor..splice.span.start).unwrap_or_default());
        cursor = splice.span.end;
    }
    out.push_str(src.get(cursor..).unwrap_or_default());
    out
}

/// `edited` with every splice's inserted text cut out.
fn outside_after(edited: &str, splices: &[Splice]) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    let mut shift: isize = 0;
    for splice in splices {
        let start =
            usize::try_from(isize::try_from(splice.span.start).unwrap_or(0) + shift).unwrap_or(0);
        out.push_str(edited.get(cursor..start).unwrap_or_default());
        cursor = start + splice.text.len();
        shift += isize::try_from(splice.text.len()).unwrap_or(0)
            - isize::try_from(splice.span.len()).unwrap_or(0);
    }
    out.push_str(edited.get(cursor..).unwrap_or_default());
    out
}

/// Apply `op` to `src` and check law 3 on the way; `None` when the op does
/// not apply to this document.
fn checked_edit(src: &str, op: &EditOp) -> Result<Option<String>, String> {
    let tree = fastyoke_lang::parse(src).cst;
    let Ok(splices) = plan(&tree, op) else {
        return Ok(None);
    };
    let edited = match fastyoke_lang::edit(&tree, op) {
        Ok(tree) => fastyoke_lang::print(&tree),
        Err(fastyoke_lang::EditError::Syntax(_)) => return Ok(None),
        Err(e) => return Err(format!("{op:?}: {e}")),
    };
    if edited != apply(src, &splices) {
        return Err(format!("{op:?}: edit does not apply its own plan"));
    }
    if outside_before(src, &splices) != outside_after(&edited, &splices) {
        return Err(format!(
            "{op:?}: bytes outside the spans changed\n{src}\n---\n{edited}"
        ));
    }
    Ok(Some(edited))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, .. ProptestConfig::default() })]

    #[test]
    fn law_one_parse_compile_and_fmt_are_total_on_bytes(src in "\\PC*") {
        let parsed = fastyoke_lang::parse(&src);
        prop_assert_eq!(fastyoke_lang::print(&parsed.cst), src.clone());
        let _ = fastyoke_lang::compile(&parsed);
        let formatted = fastyoke_lang::fmt(&parsed.cst);
        let _ = fastyoke_lang::parse(&formatted);
    }

    #[test]
    fn law_one_parse_compile_and_fmt_are_total_on_token_soup(src in strategies::token_soup()) {
        let parsed = fastyoke_lang::parse(&src);
        prop_assert_eq!(fastyoke_lang::print(&parsed.cst), src.clone());
        let _ = fastyoke_lang::compile(&parsed);
        let once = fastyoke_lang::fmt(&parsed.cst);
        let twice = fastyoke_lang::fmt(&fastyoke_lang::parse(&once).cst);
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn law_two_random_documents_round_trip(src in strategies::document()) {
        let doc = compile_text(&src).map_err(|e| TestCaseError::fail(format!("{e}\n{src}")))?;
        let expected = doc.canonical_json().map_err(|e| TestCaseError::fail(e.to_string()))?;
        let decompiled = fastyoke_lang::print(&fastyoke_lang::decompile(&doc));
        let again = compile_text(&decompiled).map_err(|e| TestCaseError::fail(format!("{e}\n--- source ---\n{src}\n--- decompiled ---\n{decompiled}")))?;
        let got = again.canonical_json().map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(got, expected, "\n--- source ---\n{}\n--- decompiled ---\n{}", src, decompiled);
        let formatted = fastyoke_lang::fmt(&fastyoke_lang::parse(&src).cst);
        prop_assert_eq!(fastyoke_lang::fmt(&fastyoke_lang::parse(&formatted).cst), formatted.clone());
    }

    #[test]
    fn law_three_random_edits_stay_in_their_spans((src, ops) in strategies::edits()) {
        let mut text = src;
        for op in &ops {
            if let Some(edited) = checked_edit(&text, op).map_err(TestCaseError::fail)? {
                text = edited;
            }
        }
    }
}

#[cfg(fastyoke_monorepo)]
fn edits_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus")
        .join("edits")
}

#[cfg(fastyoke_monorepo)]
#[test]
fn law_three_holds_on_every_edit_fixture() -> Result<(), String> {
    let mut count = 0;
    for entry in std::fs::read_dir(edits_dir()).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        count += 1;
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let fixture: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = fixture
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or_default()
            .to_owned();
        let ops: Vec<EditOp> =
            serde_json::from_value(fixture.get("ops").cloned().unwrap_or_default())
                .map_err(|e| format!("{name}: {e}"))?;
        let before = fixture
            .get("before")
            .and_then(|b| b.as_str())
            .unwrap_or_default()
            .to_owned();
        let after = fixture
            .get("after")
            .and_then(|a| a.as_str())
            .unwrap_or_default()
            .to_owned();
        let mut current = before;
        for op in &ops {
            current = checked_edit(&current, op)?
                .ok_or_else(|| format!("{name}: {op:?} did not apply"))?;
        }
        assert_eq!(current, after, "{name}: edited text");
        compile_text(&current).map_err(|e| format!("{name}: after does not compile: {e}"))?;
    }
    assert!(count >= 30, "expected the edit fixtures, found {count}");
    Ok(())
}
