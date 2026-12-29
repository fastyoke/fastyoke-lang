// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The expression AST and its two lowerings. Every table
//! entry checks the lowering against its fixture and that the lift
//! returns the parsed expression (`lift(lower(e)) == Some(e)`).

use serde_json::{json, Value};

use super::dal::{self, Scope};
use super::jsonlogic;
use super::{
    from_cst, quote, select_from_cst, unescape, AggFunc, AggTarget, BinOp, Dir, Expr, Func, Lit,
    LowerError, Position, Proj, Select, Target,
};

fn expr(src: &str) -> Result<Expr, String> {
    let parsed = crate::parse_expr(src);
    if !parsed.errors.is_empty() {
        return Err(format!("{src}: {:?}", parsed.errors));
    }
    let node = parsed
        .cst
        .child_nodes()
        .next()
        .ok_or_else(|| format!("{src}: no expression"))?;
    from_cst(node).map_err(|d| format!("{src}: {} {}", d.code, d.message))
}

fn select(src: &str) -> Result<Select, String> {
    let parsed = crate::parse_select(src);
    if !parsed.errors.is_empty() {
        return Err(format!("{src}: {:?}", parsed.errors));
    }
    let node = parsed
        .cst
        .child_nodes()
        .next()
        .ok_or_else(|| format!("{src}: no select"))?;
    select_from_cst(node).map_err(|d| format!("{src}: {} {}", d.code, d.message))
}

fn jl(src: &str, position: Position) -> Result<Value, String> {
    jsonlogic::lower(&expr(src)?, position).map_err(|e| format!("{src}: {e}"))
}

fn jl_err(src: &str, position: Position) -> Result<LowerError, String> {
    match jsonlogic::lower(&expr(src)?, position) {
        Ok(v) => Err(format!("{src} lowered to {v}")),
        Err(e) => Ok(e),
    }
}

fn dl(src: &str, scope: &Scope) -> Result<Value, String> {
    dal::lower(&expr(src)?, scope).map_err(|e| format!("{src}: {e}"))
}

fn dl_err(src: &str, scope: &Scope) -> Result<LowerError, String> {
    match dal::lower(&expr(src)?, scope) {
        Ok(v) => Err(format!("{src} lowered to {v}")),
        Err(e) => Ok(e),
    }
}

fn field(name: &str) -> Expr {
    Expr::Field(vec![name.to_owned()])
}

fn int(n: i64) -> Expr {
    Expr::Lit(Lit::Int(n))
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary(op, Box::new(lhs), Box::new(rhs))
}

fn col(name: &str) -> Value {
    json!({ "Col": { "source": 0, "path": { "TopLevel": name } } })
}

fn colref(name: &str) -> Value {
    json!({ "source": 0, "path": { "TopLevel": name } })
}

fn body(from: Value, projections: Vec<Value>, filter: Value) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("from".to_owned(), from);
    map.insert("projections".to_owned(), Value::Array(projections));
    map.insert("joins".to_owned(), json!([]));
    map.insert("filter".to_owned(), filter);
    map.insert("group_by".to_owned(), json!([]));
    map.insert("having".to_owned(), Value::Null);
    map.insert("order".to_owned(), json!([]));
    map.insert("limit".to_owned(), Value::Null);
    map.insert("offset".to_owned(), Value::Null);
    Value::Object(map)
}

fn entity(name: &str) -> Value {
    json!({ "Entity": { "name": name } })
}

// ── the tree ─────────────────────────────────────────────────────────

#[test]
fn from_cst_builds_the_precedence_tree() -> Result<(), String> {
    assert_eq!(
        expr("a and b or not c == 1")?,
        bin(
            BinOp::Or,
            bin(BinOp::And, field("a"), field("b")),
            Expr::Not(Box::new(bin(BinOp::Eq, field("c"), int(1))))
        )
    );
    assert_eq!(
        expr("-a * b + c")?,
        bin(
            BinOp::Add,
            bin(BinOp::Mul, Expr::Neg(Box::new(field("a"))), field("b")),
            field("c")
        )
    );
    Ok(())
}

#[test]
fn from_cst_reads_atoms_and_literals() -> Result<(), String> {
    assert_eq!(
        expr("this.owner == me")?,
        bin(BinOp::Eq, Expr::This(vec!["owner".to_owned()]), Expr::Me)
    );
    assert_eq!(expr("this")?, Expr::This(Vec::new()));
    assert_eq!(
        expr("x in [1, \"two\"]")?,
        Expr::In {
            expr: Box::new(field("x")),
            list: vec![int(1), Expr::Lit(Lit::Str("two".to_owned()))]
        }
    );
    assert_eq!(
        expr("x is not null")?,
        Expr::IsNull {
            expr: Box::new(field("x")),
            negated: true
        }
    );
    assert_eq!(
        expr("count(Lead where state != \"Converted\")")?,
        Expr::Agg {
            func: AggFunc::Count,
            target: AggTarget::Path(vec!["Lead".to_owned()]),
            filter: Some(Box::new(bin(
                BinOp::Ne,
                field("state"),
                Expr::Lit(Lit::Str("Converted".to_owned()))
            )))
        }
    );
    assert_eq!(
        expr("sum(Payment.amount)")?,
        Expr::Agg {
            func: AggFunc::Sum,
            target: AggTarget::Path(vec!["Payment".to_owned(), "amount".to_owned()]),
            filter: None
        }
    );
    assert_eq!(
        expr("count(*)")?,
        Expr::Agg {
            func: AggFunc::Count,
            target: AggTarget::Star,
            filter: None
        }
    );
    assert_eq!(expr("lower(a)")?, Expr::Call(Func::Lower, vec![field("a")]));
    assert_eq!(expr("(a)")?, Expr::Paren(Box::new(field("a"))));
    assert_eq!(
        expr("a.b")?,
        Expr::Field(vec!["a".to_owned(), "b".to_owned()])
    );
    assert_eq!(
        expr("`sort`.`order`")?,
        Expr::Field(vec!["sort".to_owned(), "order".to_owned()])
    );
    assert_eq!(
        expr("{ lead: this, subject: \"Converted\", \"k\": 1 }")?,
        Expr::Object(vec![
            ("lead".to_owned(), Expr::This(Vec::new())),
            (
                "subject".to_owned(),
                Expr::Lit(Lit::Str("Converted".to_owned()))
            ),
            ("k".to_owned(), int(1)),
        ])
    );
    assert_eq!(
        expr("\"a \\\"b\\\" \\n\"")?,
        Expr::Lit(Lit::Str("a \"b\" \n".to_owned()))
    );
    assert_eq!(
        expr("\"\"\"raw\\ntext\"\"\"")?,
        Expr::Lit(Lit::Str("raw\\ntext".to_owned()))
    );
    assert_eq!(expr("1.5")?, Expr::Lit(Lit::Float(1.5)));
    assert_eq!(expr("true")?, Expr::Lit(Lit::Bool(true)));
    assert_eq!(expr("null")?, Expr::Lit(Lit::Null));
    assert_eq!(
        expr("exists (select id from Lead)")?,
        Expr::Exists(Box::new(Select {
            projections: vec![Proj::Expr(field("id"))],
            from: "Lead".to_owned(),
            filter: None,
            group_by: Vec::new(),
            having: None,
            order: Vec::new(),
            limit: None,
            offset: None,
        }))
    );
    Ok(())
}

#[test]
fn select_from_cst_reads_every_clause() -> Result<(), String> {
    let s = select(
        "select company, count(*), sum(mrr) from Lead where owner == who by company, owner having x > 1 sort company asc, mrr desc limit 10 offset 20",
    )?;
    assert_eq!(
        s.projections,
        vec![
            Proj::Expr(field("company")),
            Proj::Agg(AggFunc::Count, AggTarget::Star),
            Proj::Agg(AggFunc::Sum, AggTarget::Path(vec!["mrr".to_owned()])),
        ]
    );
    assert_eq!(s.from, "Lead");
    assert_eq!(s.filter, Some(bin(BinOp::Eq, field("owner"), field("who"))));
    assert_eq!(s.group_by, vec!["company".to_owned(), "owner".to_owned()]);
    assert_eq!(s.having, Some(bin(BinOp::Gt, field("x"), int(1))));
    assert_eq!(
        s.order,
        vec![
            ("company".to_owned(), Dir::Asc),
            ("mrr".to_owned(), Dir::Desc)
        ]
    );
    assert_eq!((s.limit, s.offset), (Some(10), Some(20)));
    assert_eq!(select("select * from jobs")?.projections, vec![Proj::Star]);
    Ok(())
}

#[test]
fn compile_diagnostics_for_bad_trees() -> Result<(), String> {
    let cases = [
        ("99999999999999999999", "compile/int-out-of-range"),
        ("lower(a, b)", "compile/wrong-arity"),
        ("substr(a)", "compile/wrong-arity"),
        ("coalesce(a)", "compile/wrong-arity"),
        ("me.email", "compile/malformed-expression"),
    ];
    for (src, code) in cases {
        let err = expr(src).err().ok_or_else(|| format!("{src} built"))?;
        assert!(err.contains(code), "{src}: {err}");
    }
    // A tree with a syntax error still lowers to a diagnostic, never a panic.
    let parsed = crate::parse_expr("a ==");
    let node = parsed.cst.child_nodes().next().ok_or("no node")?;
    let err = from_cst(node)
        .err()
        .ok_or("built an incomplete expression")?;
    assert_eq!(err.code, "compile/malformed-expression");
    Ok(())
}

#[test]
fn standalone_parsers_flag_trailing_input() {
    let parsed = crate::parse_expr("a b");
    assert_eq!(parsed.cst.print(), "a b");
    assert!(parsed
        .errors
        .iter()
        .any(|d| d.code == "syntax/unexpected-token"));
    let parsed = crate::parse_select("a");
    assert_eq!(parsed.cst.print(), "a");
    assert!(parsed.errors.iter().any(|d| d.code == "syntax/expected"));
}

// ── JSONLogic ────────────────────────────────────────────────────────

#[test]
fn jsonlogic_table_round_trips() -> Result<(), String> {
    let a = json!({ "var": "a" });
    let b = json!({ "var": "b" });
    let c = json!({ "var": "c" });
    let table: Vec<(&str, Value)> = vec![
        ("company", json!({ "var": "company" })),
        ("a.b", json!({ "var": "a.b" })),
        (
            "turn_count < 40",
            json!({ "<": [{ "var": "turn_count" }, 40] }),
        ),
        (
            "state != \"Converted\"",
            json!({ "!=": [{ "var": "state" }, "Converted"] }),
        ),
        ("a == b", json!({ "==": [a, b] })),
        ("a <= 1.5", json!({ "<=": [a, 1.5] })),
        ("a > 0", json!({ ">": [a, 0] })),
        ("a >= -1", json!({ ">=": [a, -1] })),
        ("a and b and c", json!({ "and": [a, b, c] })),
        ("(a and b) and c", json!({ "and": [{ "and": [a, b] }, c] })),
        ("a and (b and c)", json!({ "and": [a, { "and": [b, c] }] })),
        ("a or b and c", json!({ "or": [a, { "and": [b, c] }] })),
        ("(a or b) and c", json!({ "and": [{ "or": [a, b] }, c] })),
        ("not a", json!({ "!": [a] })),
        ("not not a", json!({ "!": [{ "!": [a] }] })),
        ("not (a and b)", json!({ "!": [{ "and": [a, b] }] })),
        ("not a == b", json!({ "!": [{ "==": [a, b] }] })),
        ("(not a) == b", json!({ "==": [{ "!": [a] }, b] })),
        ("a + b + c", json!({ "+": [a, b, c] })),
        ("a - b", json!({ "-": [a, b] })),
        ("a - (b - c)", json!({ "-": [a, { "-": [b, c] }] })),
        ("a - b + c", json!({ "+": [{ "-": [a, b] }, c] })),
        ("a * (b + c)", json!({ "*": [a, { "+": [b, c] }] })),
        ("a / b", json!({ "/": [a, b] })),
        ("-a", json!({ "-": [a] })),
        ("-(a + b)", json!({ "-": [{ "+": [a, b] }] })),
        ("-5", json!(-5)),
        ("-1.5", json!(-1.5)),
        (
            "x in [\"a\", \"b\"]",
            json!({ "in": [{ "var": "x" }, ["a", "b"]] }),
        ),
        ("x is null", json!({ "==": [{ "var": "x" }, null] })),
        ("x is not null", json!({ "!=": [{ "var": "x" }, null] })),
        (
            "(a == b) is null",
            json!({ "==": [{ "==": [a, b] }, null] }),
        ),
        (
            "(a == b) in [true]",
            json!({ "in": [{ "==": [a, b] }, [true]] }),
        ),
        ("true", json!(true)),
        ("null", json!(null)),
        ("1.5", json!(1.5)),
        ("\"s\"", json!("s")),
        ("[1, 2]", json!([1, 2])),
    ];
    for (src, expected) in table {
        let e = expr(src)?;
        for position in [Position::Guard, Position::Validation, Position::BrowserGate] {
            let lowered = jsonlogic::lower(&e, position).map_err(|err| format!("{src}: {err}"))?;
            assert_eq!(lowered, expected, "lower({src})");
        }
        assert_eq!(jsonlogic::lift(&expected), Some(e), "lift(lower({src}))");
    }
    Ok(())
}

#[test]
fn equals_sign_is_equality_and_this_is_the_record() -> Result<(), String> {
    assert_eq!(
        jl("a = b", Position::Guard)?,
        jl("a == b", Position::Guard)?
    );
    assert_eq!(
        jl("this.a == 1", Position::Guard)?,
        json!({ "==": [{ "var": "a" }, 1] })
    );
    Ok(())
}

#[test]
fn jsonlogic_refuses_what_it_cannot_mean() -> Result<(), String> {
    for src in [
        "a like \"x%\"",
        "count(Lead) like 1",
        "lower(a) == \"x\"",
        "owner == me",
        "this",
        "{ a: 1 }",
    ] {
        let err = jl_err(src, Position::Validation)?;
        assert_eq!(err.code(), "compile/not-in-jsonlogic", "{src}: {err}");
    }
    assert_eq!(
        jl_err("a", Position::Query)?,
        LowerError::WrongTarget {
            position: Position::Query,
            target: Target::JsonLogic
        }
    );
    Ok(())
}

#[test]
fn jsonlogic_lift_declines_non_canonical_shapes() {
    let outside = [
        json!({ "!!": [{ "var": "a" }] }),
        json!({ "===": [{ "var": "a" }, 1] }),
        json!({ "var": ["a"] }),
        json!({ "var": "0" }),
        json!({ "var": "" }),
        json!({ "and": [{ "var": "a" }] }),
        json!({ "in": [{ "var": "x" }, "hay"] }),
        json!({ "if": [true, 1, 2] }),
        json!({ "a": 1, "b": 2 }),
        json!({ "!": { "var": "a" } }),
        json!({ "<": [1, { "var": "a" }, 3] }),
        json!({ "kind": "related_max", "entity": "E", "where": null, "op": ">", "n": 1 }),
    ];
    for value in outside {
        assert_eq!(jsonlogic::lift(&value), None, "{value}");
    }
}

#[test]
fn requires_sugar() {
    let one = json!({ "!!": [{ "var": "company" }] });
    let two = json!({ "and": [{ "!!": [{ "var": "a" }] }, { "!!": [{ "var": "b" }] }] });
    assert_eq!(jsonlogic::lower_requires(&["company"]), one);
    assert_eq!(jsonlogic::lower_requires(&["a", "b"]), two);
    assert_eq!(jsonlogic::lower_requires::<&str>(&[]), json!(true));
    assert_eq!(
        jsonlogic::lift_requires(&one),
        Some(vec!["company".to_owned()])
    );
    assert_eq!(
        jsonlogic::lift_requires(&two),
        Some(vec!["a".to_owned(), "b".to_owned()])
    );
    assert_eq!(
        jsonlogic::lift_requires(&json!({ "and": [{ "!!": [{ "var": "a" }] }] })),
        None
    );
    assert_eq!(
        jsonlogic::lift_requires(&json!({ "and": [{ "!!": [{ "var": "a" }] }, { "==": [1, 1] }] })),
        None
    );
    assert_eq!(
        jsonlogic::lift_requires(&json!({ "!!": { "var": "a" } })),
        None
    );
    assert_eq!(
        jsonlogic::lift_requires(&json!({ "!!": [{ "var": "a.b" }] })),
        None
    );
}

#[test]
fn related_aggregate_guards() -> Result<(), String> {
    let lead_is_this = json!({ "BinOp": ["Eq", col("lead"), { "Param": "this" }] });
    let src = "count(Activity where lead == this) >= 1";
    let expected = json!({
        "kind": "related_count",
        "entity": "Activity",
        "where": lead_is_this,
        "op": ">=",
        "n": 1
    });
    assert_eq!(jl(src, Position::Guard)?, expected);
    assert_eq!(jsonlogic::lift(&expected), Some(expr(src)?));
    assert_eq!(jsonlogic::related_kind(&expected), Some("related_count"));
    assert_eq!(jsonlogic::related_kind(&json!({ "==": [1, 1] })), None);
    assert_eq!(
        jl("1 <= count(Activity where lead == this)", Position::Guard)?,
        expected
    );
    assert_eq!(
        jl("count(Activity) == 0", Position::Guard)?,
        json!({ "kind": "related_count", "entity": "Activity", "where": null, "op": "==", "n": 0 })
    );

    let src = "count(Activity where lead == this) >= 1 and owner is not null and a";
    let expected = json!({
        "kind": "related_count",
        "entity": "Activity",
        "where": lead_is_this,
        "op": ">=",
        "n": 1,
        "remainder": { "and": [{ "!=": [{ "var": "owner" }, null] }, { "var": "a" }] }
    });
    assert_eq!(jl(src, Position::Guard)?, expected);
    assert_eq!(jsonlogic::lift(&expected), Some(expr(src)?));

    let src = "sum(Payment.amount where order == this) > 100";
    let expected = json!({
        "kind": "related_sum",
        "entity": "Payment",
        "field": "amount",
        "where": { "BinOp": ["Eq", col("order"), { "Param": "this" }] },
        "op": ">",
        "n": 100
    });
    assert_eq!(jl(src, Position::Guard)?, expected);
    assert_eq!(jsonlogic::lift(&expected), Some(expr(src)?));

    let src = "count(Activity where lead == this) >= 1";
    assert_eq!(
        jl_err(src, Position::BrowserGate)?.code(),
        "compile/set-expression-in-browser-position"
    );
    assert_eq!(
        jl_err(src, Position::Validation)?.code(),
        "compile/set-expression-in-record-position"
    );
    assert_eq!(
        jl_err(src, Position::BrowserValue)?.code(),
        "compile/set-expression-in-browser-position"
    );
    for src in [
        "count(*) >= 1",
        "count(Lead) >= 1 or a",
        "avg(Lead.mrr) > 1",
        "count(Lead.x) > 1",
        "sum(Payment) > 1",
        "count(Lead) >= a",
        "exists (select id from Lead)",
        "x in (select id from Lead)",
    ] {
        assert_eq!(
            jl_err(src, Position::Guard)?.code(),
            "compile/set-expression-shape",
            "{src}"
        );
    }
    Ok(())
}

#[test]
fn several_aggregates_compile_to_related_all() -> Result<(), String> {
    let lead_is_this = json!({ "BinOp": ["Eq", col("lead"), { "Param": "this" }] });
    let order_is_this = json!({ "BinOp": ["Eq", col("order"), { "Param": "this" }] });
    let src = "count(Activity where lead == this) >= 2 and sum(Payment.amount where order == this) >= 100 and priority is not null";
    let expected = json!({
        "kind": "related_all",
        "clauses": [
            { "label": "count(Activity where lead == this) >= 2", "agg": "count",
              "source": { "entity": "Activity" }, "where": lead_is_this, "op": ">=", "n": 2 },
            { "label": "sum(Payment.amount where order == this) >= 100", "agg": "sum", "field": "amount",
              "source": { "entity": "Payment" }, "where": order_is_this, "op": ">=", "n": 100 }
        ],
        "remainder": { "!=": [{ "var": "priority" }, null] }
    });
    assert_eq!(jl(src, Position::Guard)?, expected);
    assert_eq!(jsonlogic::related_kind(&expected), Some("related_all"));
    assert_eq!(jsonlogic::lift(&expected), Some(expr(src)?));

    // A label: explicit labels are kept and print back with `as`.
    let src = r#"count(Activity where lead == this) >= 2 as "Two activities" and count(Note) == 0"#;
    let got = jl(src, Position::Guard)?;
    assert_eq!(got["clauses"][0]["label"], "Two activities");
    assert_eq!(got["clauses"][1]["label"], "count(Note) == 0");
    assert_eq!(jsonlogic::lift(&got), Some(expr(src)?));
    assert_eq!(
        jsonlogic::lift(&got)
            .map(|e| crate::decompile::print::expr(&e))
            .as_deref(),
        Some(src)
    );

    // One labeled comparison is a related_all of one clause.
    let got = jl(r#"count(Note) >= 1 as "A note""#, Position::Guard)?;
    assert_eq!(got["kind"], "related_all");
    assert_eq!(got["clauses"].as_array().map(Vec::len), Some(1));

    // A built-in source is a related_all even alone.
    let src = r#"count(jobs where context_record_id == this and current_state == "Open") >= 1"#;
    let got = jl(src, Position::Guard)?;
    assert_eq!(got["kind"], "related_all");
    assert_eq!(got["clauses"][0]["source"], json!({ "builtin": "Jobs" }));
    assert_eq!(jsonlogic::lift(&got), Some(expr(src)?));
    let got = jl("sum(inventory_movements.qty_delta) > 0", Position::Guard)?;
    assert_eq!(
        got["clauses"][0]["source"],
        json!({ "builtin": "InventoryMovements" })
    );
    assert_eq!(got["clauses"][0]["field"], "qty_delta");

    // Nine is too many.
    let nine = (0..9)
        .map(|i| format!("count(Note) >= {i}"))
        .collect::<Vec<_>>()
        .join(" and ");
    assert_eq!(
        jl_err(&nine, Position::Guard)?.code(),
        "compile/set-expression-shape"
    );

    // Order: the compiler keeps clauses in source order and the remainder after.
    let got = jl(
        "a and count(Note) >= 1 and count(Lead) >= 1",
        Position::Guard,
    )?;
    assert_eq!(got["clauses"][0]["source"], json!({ "entity": "Note" }));
    assert_eq!(got["remainder"], json!({ "var": "a" }));
    Ok(())
}

#[test]
fn a_label_outside_a_guard_aggregate_is_refused() -> Result<(), String> {
    assert_eq!(
        jl_err(r#"priority > 1 as "High""#, Position::Guard)?.code(),
        "compile/label-position"
    );
    assert_eq!(
        jl_err(r#"count(Note) >= 1 as "x""#, Position::Validation)?.code(),
        "compile/label-position"
    );
    let scope = Scope::new();
    let e = expr(r#"a == 1 as "x""#)?;
    assert!(matches!(
        dal::lower(&e, &scope),
        Err(LowerError::LabelPosition)
    ));
    Ok(())
}

#[test]
fn all_are_lowers_to_one_related_all_clause() -> Result<(), String> {
    // Counted over the records: one with no job in the state (or no job at
    // all) blocks.
    let long = r#"run == this and not (id in (select context_record_id from jobs where current_state == "Approved"))"#;
    let where_ = dal::lower(&expr(long)?, &Scope::new()).map_err(|e| e.to_string())?;
    let src = "all Permit where run == this are Approved";
    let expected = json!({
        "kind": "related_all",
        "clauses": [
            { "label": src, "agg": "count", "source": { "entity": "Permit" },
              "where": where_, "op": "==", "n": 0 }
        ]
    });
    let got = jl(src, Position::Guard)?;
    assert_eq!(got, expected);
    assert_eq!(jsonlogic::lift(&got), Some(expr(src)?));
    assert_eq!(
        jsonlogic::lift(&got)
            .map(|e| crate::decompile::print::expr(&e))
            .as_deref(),
        Some(src)
    );

    // Labeled: the label is kept and prints back with `as`.
    let src = r#"all Permit where run == this are Approved as "Every permit is approved""#;
    let got = jl(src, Position::Guard)?;
    assert_eq!(got["clauses"][0]["label"], "Every permit is approved");
    assert_eq!(got["clauses"][0]["where"], expected["clauses"][0]["where"]);
    assert_eq!(
        jsonlogic::lift(&got)
            .map(|e| crate::decompile::print::expr(&e))
            .as_deref(),
        Some(src)
    );

    // No `where`.
    let got = jl("all Task are Done", Position::Guard)?;
    let where_ = dal::lower(
        &expr(r#"not (id in (select context_record_id from jobs where current_state == "Done"))"#)?,
        &Scope::new(),
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(got["clauses"][0]["where"], where_);
    assert_eq!(jsonlogic::lift(&got), Some(expr("all Task are Done")?));

    // Beside a count and a remainder.
    let src = "count(Note where lead == this) >= 1 and all Task where lead == this are Done and priority > 1";
    let got = jl(src, Position::Guard)?;
    assert_eq!(got["clauses"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        got["clauses"][1]["label"],
        "all Task where lead == this are Done"
    );
    assert_eq!(got["remainder"], json!({ ">": [{ "var": "priority" }, 1] }));
    assert_eq!(jsonlogic::lift(&got), Some(expr(src)?));
    Ok(())
}

#[test]
fn the_long_form_of_all_are_is_an_ordinary_count() -> Result<(), String> {
    // Written out by hand, the expansion is a plain count over the records:
    // it compiles and decompiles as written. Only the compiler's own
    // `related_all` clause lifts back to the sugar.
    let long = r#"count(Permit where run == this and not (id in (select context_record_id from jobs where current_state == "Approved"))) == 0"#;
    let sugar = "all Permit where run == this are Approved";
    let from_long = jl(long, Position::Guard)?;
    let from_sugar = jl(sugar, Position::Guard)?;
    assert_eq!(from_long["where"], from_sugar["clauses"][0]["where"]);
    let lifted = jsonlogic::lift(&from_long).ok_or("no lift")?;
    assert_eq!(
        jl(&crate::decompile::print::expr(&lifted), Position::Guard)?,
        from_long
    );
    Ok(())
}

#[test]
fn all_are_is_refused_outside_a_guard_condition() -> Result<(), String> {
    let src = "all Task are Done";
    assert_eq!(
        jl_err(src, Position::Validation)?.code(),
        "compile/all-are-position"
    );
    assert_eq!(
        jl_err(src, Position::BrowserGate)?.code(),
        "compile/all-are-position"
    );
    assert_eq!(
        jl_err("a or all Task are Done", Position::Guard)?.code(),
        "compile/all-are-position"
    );
    assert_eq!(
        jl_err("not all Task are Done", Position::Guard)?.code(),
        "compile/all-are-position"
    );
    let e = expr(src)?;
    assert!(matches!(
        dal::lower(&e, &Scope::new()),
        Err(LowerError::AllArePosition)
    ));
    Ok(())
}

// ── the DAL ──────────────────────────────────────────────────────────

#[test]
fn dal_table_round_trips() -> Result<(), String> {
    let scope = Scope::with_params(["who"]);
    let a = col("a");
    let b = col("b");
    let c = col("c");
    let one = json!({ "Literal": { "Integer": 1 } });
    let table: Vec<(&str, Value)> = vec![
        (
            "owner == who",
            json!({ "BinOp": ["Eq", col("owner"), { "Param": "who" }] }),
        ),
        ("a != b", json!({ "BinOp": ["Ne", a, b] })),
        ("a < 1", json!({ "BinOp": ["Lt", a, one] })),
        (
            "a <= 1.5",
            json!({ "BinOp": ["Le", a, { "Literal": { "Float": 1.5 } }] }),
        ),
        (
            "a > \"x\"",
            json!({ "BinOp": ["Gt", a, { "Literal": { "String": "x" } }] }),
        ),
        (
            "a >= 0",
            json!({ "BinOp": ["Ge", a, { "Literal": { "Integer": 0 } }] }),
        ),
        ("a and b", json!({ "BinOp": ["And", a, b] })),
        ("a or b", json!({ "BinOp": ["Or", a, b] })),
        (
            "a and b and c",
            json!({ "BinOp": ["And", { "BinOp": ["And", a, b] }, c] }),
        ),
        (
            "a and (b and c)",
            json!({ "BinOp": ["And", a, { "BinOp": ["And", b, c] }] }),
        ),
        (
            "a or b and c",
            json!({ "BinOp": ["Or", a, { "BinOp": ["And", b, c] }] }),
        ),
        (
            "(a or b) and c",
            json!({ "BinOp": ["And", { "BinOp": ["Or", a, b] }, c] }),
        ),
        (
            "company like \"A%\"",
            json!({ "BinOp": ["Like", col("company"), { "Literal": { "String": "A%" } }] }),
        ),
        ("not a", json!({ "UnaryOp": ["Not", a] })),
        (
            "not (a and b)",
            json!({ "UnaryOp": ["Not", { "BinOp": ["And", a, b] }] }),
        ),
        ("a is null", json!({ "UnaryOp": ["IsNull", a] })),
        ("a is not null", json!({ "UnaryOp": ["IsNotNull", a] })),
        (
            "(a == b) is null",
            json!({ "UnaryOp": ["IsNull", { "BinOp": ["Eq", a, b] }] }),
        ),
        ("lower(a)", json!({ "Func": ["Lower", [a]] })),
        ("upper(a)", json!({ "Func": ["Upper", [a]] })),
        (
            "coalesce(a, \"x\")",
            json!({ "Func": ["Coalesce", [a, { "Literal": { "String": "x" } }]] }),
        ),
        ("length(a)", json!({ "Func": ["Length", [a]] })),
        (
            "substr(a, 1, 2)",
            json!({ "Func": ["Substr", [a, one, { "Literal": { "Integer": 2 } }]] }),
        ),
        ("null", json!({ "Literal": "Null" })),
        ("true", json!({ "Literal": { "Boolean": true } })),
        ("-5", json!({ "Literal": { "Integer": -5 } })),
        ("-1.5", json!({ "Literal": { "Float": -1.5 } })),
        ("\"s\"", json!({ "Literal": { "String": "s" } })),
        ("this", json!({ "Param": "this" })),
        ("this.id", json!({ "Param": "this.id" })),
        ("me", json!({ "Param": "me" })),
    ];
    for (src, expected) in table {
        let e = expr(src)?;
        let lowered = dal::lower(&e, &scope).map_err(|err| format!("{src}: {err}"))?;
        assert_eq!(lowered, expected, "lower({src})");
        assert_eq!(dal::lift(&expected), Some(e), "lift(lower({src}))");
    }
    Ok(())
}

#[test]
fn dal_subqueries_round_trip() -> Result<(), String> {
    let scope = Scope::new();
    let jobs_open = body(
        json!({ "BuiltIn": "Jobs" }),
        vec![col("id")],
        json!({ "BinOp": ["Eq", col("state"), { "Literal": { "String": "Open" } }] }),
    );
    let leads_mine = body(
        entity("Lead"),
        vec![col("id")],
        json!({ "BinOp": ["Eq", col("owner"), { "Param": "me" }] }),
    );
    let table: Vec<(&str, Value)> = vec![
        (
            "job_id in (select id from jobs where state == \"Open\")",
            json!({ "InSubquery": [colref("job_id"), jobs_open] }),
        ),
        (
            "exists (select id from Lead where owner == me)",
            json!({ "ExistsSubquery": leads_mine }),
        ),
    ];
    for (src, expected) in table {
        let e = expr(src)?;
        let lowered = dal::lower(&e, &scope).map_err(|err| format!("{src}: {err}"))?;
        assert_eq!(lowered, expected, "lower({src})");
        assert_eq!(dal::lift(&expected), Some(e), "lift(lower({src}))");
    }
    Ok(())
}

#[test]
fn in_list_is_a_disjunction_of_equalities() -> Result<(), String> {
    let scope = Scope::new();
    let eq = |n: i64| json!({ "BinOp": ["Eq", col("x"), { "Literal": { "Integer": n } }] });
    assert_eq!(dl("x in [1]", &scope)?, eq(1));
    assert_eq!(
        dl("x in [1, 2, 3]", &scope)?,
        json!({ "BinOp": ["Or", { "BinOp": ["Or", eq(1), eq(2)] }, eq(3)] })
    );
    assert_eq!(dl_err("x in []", &scope)?.code(), "compile/not-in-dal");
    assert_eq!(dl("a = b", &scope)?, dl("a == b", &scope)?);
    Ok(())
}

#[test]
fn dal_refuses_what_the_dal_cannot_do() -> Result<(), String> {
    let scope = Scope::with_params(["who"]);
    for src in [
        "a + b",
        "-a",
        "count(*) > 1",
        "a.b == 1",
        "[1]",
        "{ a: 1 }",
        "(select id from Lead)",
        "who in (select id from Lead)",
    ] {
        let err = dl_err(src, &scope)?;
        assert_eq!(err.code(), "compile/not-in-dal", "{src}: {err}");
        assert!(err.to_string().contains("the DAL"), "{src}: {err}");
    }
    Ok(())
}

#[test]
fn select_star_matches_the_bridge_fixture() -> Result<(), String> {
    // Verbatim the statement the server's script-bridge tests send for
    // `select * from invoice`, so the two wire forms cannot drift apart.
    let fixture = json!({
        "Select": {
            "from": { "Entity": { "name": "invoice" } },
            "projections": ["Star"],
            "joins": [],
            "filter": null,
            "group_by": [],
            "having": null,
            "order": [],
            "limit": null,
            "offset": null
        }
    });
    let s = select("select * from invoice")?;
    let lowered = dal::lower_select(&s, &Scope::new()).map_err(|e| e.to_string())?;
    assert_eq!(lowered, fixture);
    assert_eq!(lowered.to_string(), fixture.to_string());
    assert_eq!(dal::lift_select(&fixture), Some(s));
    Ok(())
}

#[test]
fn open_leads_matches_the_spec() -> Result<(), String> {
    // The documented compiled form of the `open_leads` example query.
    let expected = json!({ "Select": {
        "from": { "Entity": { "name": "Lead" } },
        "projections": [ { "Col": { "source": 0, "path": { "TopLevel": "company" } } },
                         { "Col": { "source": 0, "path": { "TopLevel": "mrr" } } } ],
        "joins": [], "group_by": [], "having": null,
        "filter": { "BinOp": [ "And",
          { "BinOp": [ "Ne", { "Col": { "source": 0, "path": { "TopLevel": "state" } } }, { "Literal": { "String": "Converted" } } ] },
          { "BinOp": [ "Eq", { "Col": { "source": 0, "path": { "TopLevel": "owner" } } }, { "Param": "who" } ] } ] },
        "order": [ [ { "source": 0, "path": { "TopLevel": "mrr" } }, "Desc" ] ],
        "limit": 50, "offset": null } });
    let scope = Scope::with_params(["who"]);
    let as_written = select(
        "select company, mrr from Lead where state != \"Converted\" and owner = who sort mrr desc limit 50",
    )?;
    assert_eq!(
        dal::lower_select(&as_written, &scope).map_err(|e| e.to_string())?,
        expected
    );
    let canonical = select(
        "select company, mrr from Lead where state != \"Converted\" and owner == who sort mrr desc limit 50",
    )?;
    assert_eq!(dal::lift_select(&expected), Some(canonical));
    Ok(())
}

#[test]
fn every_aggregate_and_source_lowers() -> Result<(), String> {
    let scope = Scope::new();
    let src = "select count(*), sum(mrr), avg(mrr), min(mrr), max(mrr) from Lead by owner, company sort owner asc, company desc offset 5";
    let expected = json!({ "Select": {
        "from": entity("Lead"),
        "projections": [
            { "AggStar": "Count" },
            { "Agg": ["Sum", colref("mrr")] },
            { "Agg": ["Avg", colref("mrr")] },
            { "Agg": ["Min", colref("mrr")] },
            { "Agg": ["Max", colref("mrr")] }
        ],
        "joins": [],
        "filter": null,
        "group_by": [colref("owner"), colref("company")],
        "having": null,
        "order": [[colref("owner"), "Asc"], [colref("company"), "Desc"]],
        "limit": null,
        "offset": 5
    } });
    let s = select(src)?;
    assert_eq!(
        dal::lower_select(&s, &scope).map_err(|e| e.to_string())?,
        expected
    );
    assert_eq!(dal::lift_select(&expected), Some(s));

    for &(word, variant) in crate::tables::DAL_BUILTINS {
        let s = select(&format!("select id from {word}"))?;
        let expected =
            json!({ "Select": body(json!({ "BuiltIn": variant }), vec![col("id")], Value::Null) });
        assert_eq!(
            dal::lower_select(&s, &scope).map_err(|e| e.to_string())?,
            expected,
            "{word}"
        );
        assert_eq!(dal::lift_select(&expected), Some(s), "{word}");
    }

    let s = select("select lower(company) from Lead")?;
    let expected = json!({ "Select": body(entity("Lead"), vec![json!({ "Computed": { "Func": ["Lower", [col("company")]] } })], Value::Null) });
    assert_eq!(
        dal::lower_select(&s, &scope).map_err(|e| e.to_string())?,
        expected
    );
    assert_eq!(dal::lift_select(&expected), Some(s));
    Ok(())
}

#[test]
fn having_on_an_aggregate_is_not_lowerable_yet() -> Result<(), String> {
    let s = select("select company, count(*) from Lead by company having count(*) > 1")?;
    let err = dal::lower_select(&s, &Scope::new())
        .err()
        .ok_or("lowered")?;
    assert_eq!(err.code(), "compile/not-in-dal");
    assert!(err.to_string().contains("aggregate"), "{err}");
    Ok(())
}

#[test]
fn lift_declines_shapes_without_a_source_form() {
    let base = body(entity("Lead"), vec![col("id")], Value::Null);
    let mut with_join = base.clone();
    if let Some(map) = with_join.as_object_mut() {
        map.insert("joins".to_owned(), json!([{ "kind": "Inner" }]));
    }
    let mut no_projection = base.clone();
    if let Some(map) = no_projection.as_object_mut() {
        map.insert("projections".to_owned(), json!([]));
    }
    let mut star_and_more = base.clone();
    if let Some(map) = star_and_more.as_object_mut() {
        map.insert("projections".to_owned(), json!(["Star", col("id")]));
    }
    let mut computed_column = base;
    if let Some(map) = computed_column.as_object_mut() {
        map.insert("projections".to_owned(), json!([{ "Computed": col("id") }]));
    }
    for value in [with_join, no_projection, star_and_more, computed_column] {
        assert_eq!(dal::lift_select_body(&value), None, "{value}");
    }
    let outside = [
        json!({ "Col": { "source": 1, "path": { "TopLevel": "a" } } }),
        json!({ "Col": { "source": 0, "path": { "PayloadJsonPath": ["a", "b"] } } }),
        json!({ "Literal": { "Timestamp": 1 } }),
        json!({ "BinOp": ["In", col("a"), col("b")] }),
        json!({ "BinOp": ["NotIn", col("a"), col("b")] }),
        json!({ "Func": ["Frobnicate", []] }),
        json!({ "Select": {} }),
    ];
    for value in outside {
        assert_eq!(dal::lift(&value), None, "{value}");
    }
}

#[test]
fn aggregate_lowers_to_a_counting_select() -> Result<(), String> {
    let scope = Scope::new();
    let count = expr("count(Lead where state != \"Converted\")")?;
    let expected = json!({ "Select": body(
        entity("Lead"),
        vec![json!({ "AggStar": "Count" })],
        json!({ "BinOp": ["Ne", col("state"), { "Literal": { "String": "Converted" } }] })
    ) });
    assert_eq!(
        dal::lower_aggregate(&count, &scope).map_err(|e| e.to_string())?,
        expected
    );

    let sum = expr("sum(Payment.amount where order == this)")?;
    let expected = json!({ "Select": body(
        entity("Payment"),
        vec![json!({ "Agg": ["Sum", colref("amount")] })],
        json!({ "BinOp": ["Eq", col("order"), { "Param": "this" }] })
    ) });
    assert_eq!(
        dal::lower_aggregate(&sum, &scope).map_err(|e| e.to_string())?,
        expected
    );

    for src in ["count(*)", "lower(a)", "count(a.b.c)"] {
        let err = dal::lower_aggregate(&expr(src)?, &scope).err().ok_or(src)?;
        assert_eq!(err.code(), "compile/not-in-dal", "{src}");
    }
    Ok(())
}

// ── strings and errors ───────────────────────────────────────────────

#[test]
fn strings_escape_and_unescape() {
    for s in [
        "",
        "plain",
        "quote \" back \\ nl \n tab \t cr \r",
        "üñí 😀",
        "\u{1}\u{7f}",
    ] {
        assert_eq!(unescape(&quote(s)), s, "{s:?}");
        assert!(crate::lexer::lex(&quote(s))
            .iter()
            .any(|t| t.kind == crate::lexer::TokenKind::Str && t.text == quote(s)));
    }
    assert_eq!(unescape("\"\\u{1F600}\""), "😀");
    assert_eq!(unescape("\"\\u0041\""), "A");
    assert_eq!(unescape("\"\\q\""), "q");
    assert_eq!(unescape("\"\\u{zz}\""), "\u{FFFD}");
    assert_eq!(unescape("\"trailing\\\""), "trailing\\");
    assert_eq!(super::raw_content("\"\"\"a\\nb\"\"\""), "a\\nb");
}

#[test]
fn positions_and_errors_have_stable_codes() {
    assert!(Position::Guard.is_record_local());
    assert!(!Position::Stat.is_record_local());
    let errors = [
        (
            LowerError::SetLevelInBrowserPosition { what: "x".into() },
            "compile/set-expression-in-browser-position",
        ),
        (
            LowerError::SetLevelInRecordPosition {
                position: Position::Validation,
                what: "x".into(),
            },
            "compile/set-expression-in-record-position",
        ),
        (
            LowerError::SetLevelShape { what: "x".into() },
            "compile/set-expression-shape",
        ),
        (
            LowerError::Unsupported {
                target: Target::JsonLogic,
                what: "x".into(),
            },
            "compile/not-in-jsonlogic",
        ),
        (
            LowerError::Unsupported {
                target: Target::Dal,
                what: "x".into(),
            },
            "compile/not-in-dal",
        ),
        (
            LowerError::WrongTarget {
                position: Position::Query,
                target: Target::JsonLogic,
            },
            "compile/wrong-target",
        ),
    ];
    for (error, code) in errors {
        assert_eq!(error.code(), code);
        let diagnostic = error.clone().into_diagnostic(crate::Span::new(1, 2));
        assert_eq!(diagnostic.code, code);
        assert_eq!(diagnostic.message, error.to_string());
    }
    assert_eq!(BinOp::from_symbol("="), Some(BinOp::Eq));
    assert_eq!(BinOp::Lt.flipped(), Some(BinOp::Gt));
    assert_eq!(BinOp::Like.flipped(), None);
    assert_eq!(Func::from_dal_name("Substr"), Some(Func::Substr));
    assert_eq!(AggFunc::from_dal_name("Avg"), Some(AggFunc::Avg));
}

#[test]
fn print_expr_round_trips_a_lifted_value_and_declines_the_rest() {
    let printed =
        jl("lead.mrr > 10 and owner = \"sam\"", Position::Guard).map(|v| crate::print_expr(&v));
    assert_eq!(
        printed,
        Ok(Some("lead.mrr > 10 and owner == \"sam\"".to_owned()))
    );
    assert_eq!(crate::print_expr(&json!({ "nonsense": [] })), None);
}

#[test]
fn raw_quote_fences_only_when_it_must() {
    assert_eq!(super::raw_quote("a"), "\"\"\"a\"\"\"");
    assert_eq!(super::raw_quote("a\"\"\"b"), "#\"\"\"a\"\"\"b\"\"\"#");
    assert_eq!(super::raw_quote("a\"\"\"#b"), "##\"\"\"a\"\"\"#b\"\"\"##");
    assert_eq!(super::raw_quote("say \"x\""), "#\"\"\"say \"x\"\"\"\"#");
    // The `"""#` run starts at the second quote, overlapping the first `"""`.
    assert_eq!(super::raw_quote("\"\"\"\"#"), "##\"\"\"\"\"\"\"#\"\"\"##");
}

proptest::proptest! {
    #[test]
    fn raw_quote_lexes_as_one_token_that_reads_back(body in "[\"#a\\n]{0,12}") {
        let quoted = super::raw_quote(&body);
        let tokens: Vec<_> = crate::lexer::lex(&quoted)
            .into_iter()
            .filter(|t| t.kind != crate::lexer::TokenKind::Eof)
            .collect();
        proptest::prop_assert_eq!(tokens.len(), 1, "{:?}", quoted);
        proptest::prop_assert_eq!(tokens[0].kind, crate::lexer::TokenKind::RawStr);
        proptest::prop_assert_eq!(super::raw_content(&tokens[0].text), body);
    }
}
