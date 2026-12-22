// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Sentence-case labels for catalog source text.
//!
//! The acronym table and the word split match the `sentenceCaseLabel`
//! helper in FastYoke's web client, so a label reads the same whether the
//! catalog or the client produced it. Both implementations are tested
//! against one shared fixture of input and output pairs, so an acronym
//! added in only one place fails a test.

/// Sentence case: the first word is capitalized, later words are lower
/// case, and a token in the acronym table keeps that casing.
///
/// `InProgress` is `In progress`, `paid` is `Paid`, `wo_no` is `WO No`.
#[must_use]
pub fn sentence_case_label(key: &str) -> String {
    let tokens = label_tokens(key);
    let mut out = String::new();
    for (index, token) in tokens.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        if let Some(fixed) = acronym(token) {
            out.push_str(fixed);
        } else if index == 0 {
            out.push_str(&capitalize_first(token));
        } else {
            out.push_str(&token.to_lowercase());
        }
    }
    out
}

/// Split on `_` and `-`, and on a camelCase boundary.
fn label_tokens(key: &str) -> Vec<String> {
    let mut spaced = String::new();
    let mut prev: Option<char> = None;
    for ch in key.chars() {
        if let Some(before) = prev {
            let boundary =
                (before.is_ascii_lowercase() || before.is_ascii_digit()) && ch.is_ascii_uppercase();
            if boundary {
                spaced.push(' ');
            }
        }
        if ch == '_' || ch == '-' {
            spaced.push(' ');
        } else {
            spaced.push(ch);
        }
        prev = Some(ch);
    }
    spaced.split_whitespace().map(str::to_owned).collect()
}

/// Upper-case the first character of `token` and keep the rest as written;
/// an empty token stays empty.
fn capitalize_first(token: &str) -> String {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().collect();
    out.push_str(chars.as_str());
    out
}

/// The fixed casing of a known acronym or unit, matched case-insensitively
/// (`qty` is `Qty`, `kv` is `kV`, `ua` is `µA`); `None` for an ordinary
/// word.
fn acronym(token: &str) -> Option<&'static str> {
    match token.to_ascii_lowercase().as_str() {
        "id" => Some("ID"),
        "no" => Some("No"),
        "sku" => Some("SKU"),
        "wo" => Some("WO"),
        "po" => Some("PO"),
        "bom" => Some("BOM"),
        "eco" => Some("ECO"),
        "dhr" => Some("DHR"),
        "avl" => Some("AVL"),
        "mrp" => Some("MRP"),
        "fg" => Some("FG"),
        "qa" => Some("QA"),
        "qty" => Some("Qty"),
        "uom" => Some("UoM"),
        "dmaic" => Some("DMAIC"),
        "spc" => Some("SPC"),
        "oee" => Some("OEE"),
        "dpmo" => Some("DPMO"),
        "cp" => Some("Cp"),
        "cpk" => Some("Cpk"),
        "usl" => Some("USL"),
        "lsl" => Some("LSL"),
        "hv" => Some("HV"),
        "kv" => Some("kV"),
        "ua" => Some("µA"),
        "coc" => Some("CoC"),
        "url" => Some("URL"),
        "api" => Some("API"),
        "ui" => Some("UI"),
        "kb" => Some("KB"),
        "crm" => Some("CRM"),
        "poc" => Some("POC"),
        _ => None,
    }
}

#[cfg(all(test, fastyoke_monorepo))]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn fixture_matches_sentence_case() {
        let raw = include_str!("../../../backend/i18n/humanize-fixtures.json");
        let cases: Vec<serde_json::Value> = serde_json::from_str(raw).expect("fixture json");
        assert!(cases.len() > 30, "the shared fixture lists every acronym");
        for case in cases {
            let input = case.get("in").and_then(|v| v.as_str()).expect("in");
            let output = case.get("out").and_then(|v| v.as_str()).expect("out");
            assert_eq!(sentence_case_label(input), output, "{input}");
        }
    }
}
