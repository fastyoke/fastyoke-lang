// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `JSONLogic` lowering for the record-local positions (guards,
//! validation rules and browser-side gates and values).
//!
//! The image of [`lower`] is the sugar: a value in it decompiles to
//! `when …`, `requires …` or a related-aggregate guard; anything else is a
//! `jsonlogic { … }` literal. Only operators the server's allowlist
//! (`tables::JSONLOGIC_OPS`) and the grammar share are emitted, in their
//! canonical array form (`{"!":[x]}`, never `{"!":x}`), and the n-ary
//! operators `and`, `or`, `+` and `*` flatten an unparenthesised chain
//! into one application.
//!
//! What the record-local target refuses, and why: the scalar functions
//! (`JSONLogic`'s `substr` is zero-based where SQL's is one-based, and
//! `lower`, `upper`, `length`, `coalesce` do not exist there, so one
//! grammar could not promise one meaning in both targets), `like` (no
//! pattern match), `me` (no user binding in the sandbox data), a bare
//! `this` (a record is not a value) and object literals (an object is an
//! operator application in `JSONLogic`). Each is a
//! [`LowerError::Unsupported`] with the reason in its message.

use serde_json::{Map, Number, Value};

use super::{
    comparison_operand, dal, is_ident, operand, unary_operand, AggFunc, AggTarget, BinOp, Expr,
    Func, Lit, LowerError, Position, Target, PREC_NEG, PREC_NOT,
};

/// Lower an expression for a record-local `position`.
///
/// In [`Position::Guard`], one `count(E where p) op n` or
/// `sum(E.f where p) op n` at the top level (alone, or `and`-ed with a
/// record-local remainder) becomes the `related_count` / `related_sum`
/// guard object `{"kind", "entity", ["field"], "where", "op", "n",
/// ["remainder"]}`, whose `where` is a DAL expression with `this` and `me`
/// as `Param`s. Every other value is plain `JSONLogic`.
///
/// # Errors
///
/// [`LowerError::WrongTarget`] for a set-level position; a set-level error
/// ([`LowerError::SetLevelInBrowserPosition`],
/// [`LowerError::SetLevelInRecordPosition`] or
/// [`LowerError::SetLevelShape`]) for aggregates and subqueries; and
/// [`LowerError::Unsupported`] for the constructs the module doc lists.
pub fn lower(expr: &Expr, position: Position) -> Result<Value, LowerError> {
    if !position.is_record_local() {
        return Err(LowerError::WrongTarget {
            position,
            target: Target::JsonLogic,
        });
    }
    if position == Position::Guard {
        if let Some(guard) = related_guard(expr)? {
            return Ok(guard);
        }
    }
    local(expr, position)
}

/// The `requires a, b` sugar: `{"!!":[{"var":"a"}]}` for one field, an
/// `and` of those for several, `true` for none.
#[must_use]
pub fn lower_requires<S: AsRef<str>>(fields: &[S]) -> Value {
    let mut items: Vec<Value> = fields
        .iter()
        .map(|f| operator("!!", vec![var_named(f.as_ref())]))
        .collect();
    match items.len() {
        0 => Value::Bool(true),
        1 => items.pop().unwrap_or(Value::Bool(true)),
        _ => operator("and", items),
    }
}

/// The fields of a value in the exact image of [`lower_requires`], or
/// `None` (a single-field `and`, a mixed `and` and the `{"!!":x}`
/// shorthand are all outside it).
#[must_use]
pub fn lift_requires(value: &Value) -> Option<Vec<String>> {
    if let Some(one) = required_field(value) {
        return Some(vec![one]);
    }
    let items = sole_entry(value)
        .filter(|(key, _)| *key == "and")
        .and_then(|(_, args)| args.as_array())?;
    if items.len() < 2 {
        return None;
    }
    items.iter().map(required_field).collect()
}

/// The `related_count` / `related_sum` kind of a guard object produced by
/// [`lower`], or `None` for plain `JSONLogic`. A `JSONLogic` value is an
/// object with exactly one operator key, so a `kind` key is unambiguous.
#[must_use]
pub fn related_kind(value: &Value) -> Option<&str> {
    value
        .as_object()?
        .get("kind")?
        .as_str()
        .filter(|kind| matches!(*kind, "related_count" | "related_sum"))
}

/// The expression whose lowering is `value`, or `None` when `value` is
/// outside the sugar's image (the decompiler then prints a
/// `jsonlogic { … }` literal). Parentheses come back exactly where the
/// grammar's precedence needs them.
#[must_use]
pub fn lift(value: &Value) -> Option<Expr> {
    match value {
        Value::Null => Some(Expr::Lit(Lit::Null)),
        Value::Bool(b) => Some(Expr::Lit(Lit::Bool(*b))),
        Value::Number(n) => number(n),
        Value::String(s) => Some(Expr::Lit(Lit::Str(s.clone()))),
        Value::Array(items) => items
            .iter()
            .map(lift)
            .collect::<Option<Vec<_>>>()
            .map(Expr::List),
        Value::Object(map) => {
            if related_kind(value).is_some() {
                return lift_related(map);
            }
            let (key, args) = sole_entry(value)?;
            application(key, args)
        }
    }
}

// ── lowering ─────────────────────────────────────────────────────────

/// Lower `expr` as plain `JSONLogic` for a record-local `position`, with no
/// related-guard detection. `this.a` and a bare `a` both become
/// `{"var":"a"}`, since the sandbox data is the record itself.
fn local(expr: &Expr, position: Position) -> Result<Value, LowerError> {
    match expr {
        Expr::Lit(lit) => Ok(literal(lit)),
        Expr::This(path) if path.is_empty() => {
            Err(unsupported("`this` as a value; name a field of it"))
        }
        Expr::Field(path) | Expr::This(path) => Ok(var(path)),
        // A view element's value scope carries the user as `me`; the
        // record-local positions have no such binding.
        Expr::Me if position == Position::BrowserValue => Ok(var_named("me")),
        Expr::Me => Err(unsupported(
            "`me`; record-local positions have no user binding",
        )),
        Expr::Paren(inner) => local(inner, position),
        Expr::Not(inner) => Ok(operator("!", vec![local(inner, position)?])),
        Expr::Neg(inner) => negate(inner, position),
        Expr::Binary(op, lhs, rhs) => binary(*op, lhs, rhs, position),
        Expr::IsNull { expr, negated } => Ok(operator(
            if *negated { "!=" } else { "==" },
            vec![local(expr, position)?, Value::Null],
        )),
        Expr::In { expr, list } => Ok(operator(
            "in",
            vec![local(expr, position)?, Value::Array(all(list, position)?)],
        )),
        Expr::List(items) => Ok(Value::Array(all(items, position)?)),
        Expr::Object(_) => Err(unsupported(
            "an object literal; an object is an operator application in JSONLogic",
        )),
        // `coalesce(a, b)` is the one `if` the lowering ever emits, and
        // only in a value position; `if` is not authorable as such.
        Expr::Call(Func::Coalesce, args) if position == Position::BrowserValue => {
            match args.as_slice() {
                [a, b] => Ok(operator(
                    "if",
                    vec![
                        operator("!=", vec![local(a, position)?, Value::Null]),
                        local(a, position)?,
                        local(b, position)?,
                    ],
                )),
                _ => Err(unsupported(
                    "`coalesce(…)` with other than two arguments in a value position",
                )),
            }
        }
        Expr::Call(func, _) => Err(unsupported(format!(
            "`{}(…)`; scalar functions have no JSONLogic form",
            func.name()
        ))),
        Expr::Agg { .. } | Expr::InSubquery { .. } | Expr::Exists(_) | Expr::Subquery(_) => {
            Err(set_level(position, describe(expr)))
        }
    }
}

/// Lower every item of a list, failing on the first that does not lower.
fn all(items: &[Expr], position: Position) -> Result<Vec<Value>, LowerError> {
    items.iter().map(|item| local(item, position)).collect()
}

/// A binary operator: the n-ary ones (`and`, `or`, `+`, `*`) flatten their
/// left spine into one application (`+` becomes `cat` when a string
/// literal is in the chain of a [`Position::BrowserValue`]), `like` is
/// refused, and the rest are two-argument applications.
fn binary(op: BinOp, lhs: &Expr, rhs: &Expr, position: Position) -> Result<Value, LowerError> {
    match op {
        BinOp::And | BinOp::Or | BinOp::Add | BinOp::Mul => {
            let mut args = Vec::new();
            chain(op, lhs, position, &mut args)?;
            args.push(local(rhs, position)?);
            // In a value position a `+` chain with a string literal in it is
            // concatenation (JSONLogic's `cat`); numeric `+` stays `+`.
            let name = if op == BinOp::Add
                && position == Position::BrowserValue
                && has_string_literal(lhs, rhs)
            {
                "cat"
            } else {
                op.symbol()
            };
            Ok(operator(name, args))
        }
        BinOp::Like => Err(unsupported("`like`; JSONLogic has no pattern match")),
        _ => Ok(operator(
            op.symbol(),
            vec![local(lhs, position)?, local(rhs, position)?],
        )),
    }
}

/// Whether an unparenthesised `+` chain holds a string literal.
fn has_string_literal(lhs: &Expr, rhs: &Expr) -> bool {
    fn spine(expr: &Expr) -> bool {
        match expr {
            Expr::Lit(Lit::Str(_)) => true,
            Expr::Binary(BinOp::Add, l, r) => spine(l) || spine(r),
            _ => false,
        }
    }
    spine(lhs) || spine(rhs)
}

/// Flatten the unparenthesised left spine of an n-ary operator.
fn chain(
    op: BinOp,
    expr: &Expr,
    position: Position,
    out: &mut Vec<Value>,
) -> Result<(), LowerError> {
    match expr {
        Expr::Binary(inner, lhs, rhs) if *inner == op => {
            chain(op, lhs, position, out)?;
            out.push(local(rhs, position)?);
        }
        other => out.push(local(other, position)?),
    }
    Ok(())
}

/// Unary minus: folded into a numeric literal when the operand is one (an
/// `i64::MIN` negation is refused rather than wrapped), otherwise the
/// one-argument `{"-":[x]}`.
fn negate(inner: &Expr, position: Position) -> Result<Value, LowerError> {
    match inner {
        Expr::Lit(Lit::Int(n)) => n
            .checked_neg()
            .map(Value::from)
            .ok_or_else(|| unsupported("an integer below the 64-bit range")),
        Expr::Lit(Lit::Float(f)) => Ok(Value::from(-f)),
        other => Ok(operator("-", vec![local(other, position)?])),
    }
}

/// A literal as the matching JSON scalar.
fn literal(lit: &Lit) -> Value {
    match lit {
        Lit::Str(s) => Value::String(s.clone()),
        Lit::Int(n) => Value::from(*n),
        Lit::Float(f) => Value::from(*f),
        Lit::Bool(b) => Value::Bool(*b),
        Lit::Null => Value::Null,
    }
}

/// `{"var":"a.b"}` for a field path.
fn var(path: &[String]) -> Value {
    var_named(&path.join("."))
}

/// `{"var": name}` for a dotted name already joined.
fn var_named(name: &str) -> Value {
    let mut map = Map::new();
    map.insert("var".to_owned(), Value::String(name.to_owned()));
    Value::Object(map)
}

/// An operator application in canonical array form: `{name: [args…]}`.
fn operator(name: &str, args: Vec<Value>) -> Value {
    let mut map = Map::new();
    map.insert(name.to_owned(), Value::Array(args));
    Value::Object(map)
}

/// A [`LowerError::Unsupported`] for the `JSONLogic` target.
fn unsupported(what: impl Into<String>) -> LowerError {
    LowerError::Unsupported {
        target: Target::JsonLogic,
        what: what.into(),
    }
}

/// The error for a set-level construct in record-local `position`: the
/// browser-position (gate or value), guard-shape or other-record-position
/// variant of [`LowerError`], so the message can say what to do instead.
fn set_level(position: Position, what: String) -> LowerError {
    match position {
        Position::BrowserGate | Position::BrowserValue => {
            LowerError::SetLevelInBrowserPosition { what }
        }
        Position::Guard => LowerError::SetLevelShape { what },
        other => LowerError::SetLevelInRecordPosition {
            position: other,
            what,
        },
    }
}

/// A short description of a set-level construct for an error message.
fn describe(expr: &Expr) -> String {
    match expr {
        Expr::Agg { func, .. } => format!("`{}(…)`", func.name()),
        Expr::InSubquery { .. } => "`in (select …)`".to_owned(),
        Expr::Exists(_) => "`exists (select …)`".to_owned(),
        _ => "a subquery".to_owned(),
    }
}

// ── the related-aggregate guard ──────────────────────────────────────

/// A `count(…)`/`sum(…)` compared with a number.
struct SetComparison<'a> {
    /// The aggregate, `count` or `sum` (others are rejected later).
    func: AggFunc,
    /// Its target: the related entity, or `Entity.field` for `sum`.
    target: &'a AggTarget,
    /// The aggregate's optional `where` predicate, lowered to DAL.
    filter: Option<&'a Expr>,
    /// The comparison, normalized so the aggregate is on the left.
    op: BinOp,
    /// The numeric bound, already a JSON number.
    n: Value,
}

/// Find the one `count(…)`/`sum(…)` comparison among the top-level
/// conjuncts of a guard and build the related-aggregate guard object from
/// it, lowering the other conjuncts as its `remainder`.
///
/// Returns `Ok(None)` when there is no such comparison (the guard is plain
/// `JSONLogic`), and an error for a second aggregate comparison, a
/// `count(*)`, an aggregate other than `count`/`sum`, or a target that is
/// not `Entity` / `Entity.field` as the aggregate requires.
fn related_guard(expr: &Expr) -> Result<Option<Value>, LowerError> {
    let mut found: Option<SetComparison<'_>> = None;
    let mut rest: Vec<&Expr> = Vec::new();
    for conjunct in conjuncts(expr) {
        match set_comparison(conjunct.unparen()) {
            Some(cmp) if found.is_some() => {
                return Err(shape(format!(
                    "a second `{}(…)`; a guard hosts one aggregate comparison",
                    cmp.func.name()
                )));
            }
            Some(cmp) => found = Some(cmp),
            None => rest.push(conjunct),
        }
    }
    let Some(cmp) = found else {
        return Ok(None);
    };
    let AggTarget::Path(path) = cmp.target else {
        return Err(shape("`count(*)` names no entity".to_owned()));
    };
    let (entity, field) = match path.as_slice() {
        [entity] => (entity.as_str(), None),
        [entity, field] => (entity.as_str(), Some(field.as_str())),
        _ => {
            return Err(shape(format!(
                "`{}` is not `Entity` or `Entity.field`",
                path.join(".")
            )))
        }
    };
    let kind = match (cmp.func, field) {
        (AggFunc::Count, None) => "related_count",
        (AggFunc::Count, Some(_)) => {
            return Err(shape("`count` takes an entity, not a field".to_owned()));
        }
        (AggFunc::Sum, Some(_)) => "related_sum",
        (AggFunc::Sum, None) => return Err(shape("`sum` needs `Entity.field`".to_owned())),
        (other, _) => {
            return Err(shape(format!(
                "`{}(…)` is not a guard kind; only `count` and `sum` are",
                other.name()
            )));
        }
    };
    let filter = match cmp.filter {
        Some(predicate) => dal::lower(predicate, &dal::Scope::new())?,
        None => Value::Null,
    };
    let mut map = Map::new();
    map.insert("kind".to_owned(), Value::String(kind.to_owned()));
    map.insert("entity".to_owned(), Value::String(entity.to_owned()));
    if let Some(field) = field {
        map.insert("field".to_owned(), Value::String(field.to_owned()));
    }
    map.insert("where".to_owned(), filter);
    map.insert("op".to_owned(), Value::String(cmp.op.symbol().to_owned()));
    map.insert("n".to_owned(), cmp.n);
    let remainder = match rest.as_slice() {
        [] => None,
        [one] => Some(local(one, Position::Guard)?),
        many => Some(operator(
            "and",
            many.iter()
                .map(|e| local(e, Position::Guard))
                .collect::<Result<Vec<_>, _>>()?,
        )),
    };
    if let Some(remainder) = remainder {
        map.insert("remainder".to_owned(), remainder);
    }
    Ok(Some(Value::Object(map)))
}

/// The unparenthesised left spine of a top-level `and`.
fn conjuncts(expr: &Expr) -> Vec<&Expr> {
    let mut out = Vec::new();
    collect_conjuncts(expr, &mut out);
    out
}

/// Recursive worker for [`conjuncts`].
fn collect_conjuncts<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    match expr {
        Expr::Binary(BinOp::And, lhs, rhs) => {
            collect_conjuncts(lhs, out);
            out.push(rhs);
        }
        other => out.push(other),
    }
}

/// `agg(…) op n` or `n op agg(…)` (the operator then flipped so the
/// aggregate reads first); `None` for any other expression, including
/// `like` and non-comparisons.
fn set_comparison(expr: &Expr) -> Option<SetComparison<'_>> {
    let Expr::Binary(op, lhs, rhs) = expr else {
        return None;
    };
    if !op.is_comparison() || *op == BinOp::Like {
        return None;
    }
    if let (Some(agg), Some(n)) = (aggregate_of(lhs), number_of(rhs)) {
        return Some(SetComparison {
            func: agg.0,
            target: agg.1,
            filter: agg.2,
            op: *op,
            n,
        });
    }
    if let (Some(n), Some(agg)) = (number_of(lhs), aggregate_of(rhs)) {
        return Some(SetComparison {
            func: agg.0,
            target: agg.1,
            filter: agg.2,
            op: op.flipped()?,
            n,
        });
    }
    None
}

/// The parts of an aggregate expression, looking through parentheses.
fn aggregate_of(expr: &Expr) -> Option<(AggFunc, &AggTarget, Option<&Expr>)> {
    match expr.unparen() {
        Expr::Agg {
            func,
            target,
            filter,
        } => Some((*func, target, filter.as_deref())),
        _ => None,
    }
}

/// A numeric literal (optionally negated, optionally parenthesized) as a
/// JSON number; `None` for anything else.
fn number_of(expr: &Expr) -> Option<Value> {
    match expr.unparen() {
        Expr::Lit(Lit::Int(n)) => Some(Value::from(*n)),
        Expr::Lit(Lit::Float(f)) => Some(Value::from(*f)),
        Expr::Neg(inner) => match inner.as_ref() {
            Expr::Lit(Lit::Int(n)) => n.checked_neg().map(Value::from),
            Expr::Lit(Lit::Float(f)) => Some(Value::from(-f)),
            _ => None,
        },
        _ => None,
    }
}

/// A [`LowerError::SetLevelShape`]: a related guard that does not fit the
/// one shape the guard kinds support.
fn shape(what: String) -> LowerError {
    LowerError::SetLevelShape { what }
}

// ── lifting ──────────────────────────────────────────────────────────

/// The `(key, value)` entry of a single-key JSON object, the shape of every
/// `JSONLogic` operator application; `None` otherwise.
fn sole_entry(value: &Value) -> Option<(&str, &Value)> {
    let map = value.as_object()?;
    if map.len() != 1 {
        return None;
    }
    map.iter().next().map(|(k, v)| (k.as_str(), v))
}

/// The field of a `requires` item, `{"!!":[{"var":"f"}]}`, when `f` is a
/// plain identifier; `None` for any other value.
fn required_field(value: &Value) -> Option<String> {
    let (key, args) = sole_entry(value)?;
    if key != "!!" {
        return None;
    }
    let [arg] = args.as_array()?.as_slice() else {
        return None;
    };
    let (inner_key, name) = sole_entry(arg)?;
    if inner_key != "var" {
        return None;
    }
    let name = name.as_str()?;
    is_ident(name).then(|| name.to_owned())
}

/// A JSON number back as a literal expression. Negative values lift to
/// [`Expr::Neg`] over a positive literal, matching how the parser reads
/// `-5`; `i64::MIN` does not lift.
fn number(n: &Number) -> Option<Expr> {
    if let Some(i) = n.as_i64() {
        return Some(if i < 0 {
            Expr::Neg(Box::new(Expr::Lit(Lit::Int(i.checked_neg()?))))
        } else {
            Expr::Lit(Lit::Int(i))
        });
    }
    let f = n.as_f64()?;
    Some(if f < 0.0 {
        Expr::Neg(Box::new(Expr::Lit(Lit::Float(-f))))
    } else {
        Expr::Lit(Lit::Float(f))
    })
}

/// Lift one operator application `{key: args}` back into the sugar, or
/// `None` when the operator, its arity or its arguments fall outside what
/// [`lower`] can produce. Operands are re-parenthesized where precedence
/// requires it so the result prints back to the same value.
fn application(key: &str, args: &Value) -> Option<Expr> {
    if key == "var" {
        return var_expr(args);
    }
    let args = args.as_array()?;
    match (key, args.as_slice()) {
        ("!", [a]) => Some(Expr::Not(Box::new(unary_operand(PREC_NOT, lift(a)?)))),
        ("-", [a]) => Some(Expr::Neg(Box::new(unary_operand(PREC_NEG, lift(a)?)))),
        ("and" | "or" | "+" | "*", [first, rest @ ..]) if !rest.is_empty() => {
            nary(BinOp::from_symbol(key)?, first, rest)
        }
        ("cat", [first, rest @ ..]) if !rest.is_empty() => nary(BinOp::Add, first, rest),
        ("if", [cond, a, b]) if is_null_test(cond, a) => {
            Some(Expr::Call(Func::Coalesce, vec![lift(a)?, lift(b)?]))
        }
        ("-" | "/", [a, b]) => binary_expr(BinOp::from_symbol(key)?, a, b),
        ("==" | "!=", [a, Value::Null]) => Some(Expr::IsNull {
            expr: Box::new(comparison_operand(lift(a)?)),
            negated: key == "!=",
        }),
        ("==" | "!=" | "<" | "<=" | ">" | ">=", [a, b]) => {
            binary_expr(BinOp::from_symbol(key)?, a, b)
        }
        ("in", [needle, Value::Array(haystack)]) => Some(Expr::In {
            expr: Box::new(comparison_operand(lift(needle)?)),
            list: haystack.iter().map(lift).collect::<Option<Vec<_>>>()?,
        }),
        _ => None,
    }
}

/// A `var` back as a field path (or `me`), provided every segment is a
/// plain identifier; a default value (`{"var":["a", 0]}`) does not lift.
fn var_expr(args: &Value) -> Option<Expr> {
    let name = args.as_str()?;
    if name == "me" {
        return Some(Expr::Me);
    }
    let path: Vec<String> = name.split('.').map(str::to_owned).collect();
    if path.iter().all(|segment| is_ident(segment)) {
        Some(Expr::Field(path))
    } else {
        None
    }
}

/// Whether `cond` is `{"!=": [a, null]}` — the test `coalesce` lowers to.
fn is_null_test(cond: &Value, a: &Value) -> bool {
    sole_entry(cond).is_some_and(|(key, args)| {
        key == "!="
            && matches!(args.as_array().map(Vec::as_slice), Some([x, Value::Null]) if x == a)
    })
}

/// A two-argument application back as [`Expr::Binary`], operands
/// parenthesized as precedence and associativity require.
fn binary_expr(op: BinOp, a: &Value, b: &Value) -> Option<Expr> {
    Some(Expr::Binary(
        op,
        Box::new(operand(op, lift(a)?, false, true)),
        Box::new(operand(op, lift(b)?, true, true)),
    ))
}

/// An n-ary application back as a left-nested [`Expr::Binary`] chain,
/// which lowers again to the same single application.
fn nary(op: BinOp, first: &Value, rest: &[Value]) -> Option<Expr> {
    let mut acc = operand(op, lift(first)?, false, true);
    for item in rest {
        acc = Expr::Binary(
            op,
            Box::new(acc),
            Box::new(operand(op, lift(item)?, true, true)),
        );
    }
    Some(acc)
}

/// The `related_count` / `related_sum` guard object back as
/// `agg(Entity[.field] [where …]) op n [and remainder…]`. The comparison is
/// always printed first, whatever order the source had; `None` for an
/// inconsistent object (a `count` with a field, a `sum` without one, a
/// non-comparison operator).
fn lift_related(map: &Map<String, Value>) -> Option<Expr> {
    let func = match map.get("kind")?.as_str()? {
        "related_count" => AggFunc::Count,
        "related_sum" => AggFunc::Sum,
        _ => return None,
    };
    let mut path = vec![map.get("entity")?.as_str()?.to_owned()];
    match (func, map.get("field")) {
        (AggFunc::Sum, Some(field)) => path.push(field.as_str()?.to_owned()),
        (AggFunc::Count, None) => {}
        _ => return None,
    }
    let filter = match map.get("where") {
        None | Some(Value::Null) => None,
        Some(predicate) => Some(Box::new(dal::lift(predicate)?)),
    };
    let op = BinOp::from_symbol(map.get("op")?.as_str()?)?;
    if !op.is_comparison() || op == BinOp::Like {
        return None;
    }
    let n = number(map.get("n")?.as_number()?)?;
    let comparison = Expr::Binary(
        op,
        Box::new(Expr::Agg {
            func,
            target: AggTarget::Path(path),
            filter,
        }),
        Box::new(n),
    );
    match map.get("remainder") {
        None | Some(Value::Null) => Some(comparison),
        Some(remainder) => {
            let remainder = lift(remainder)?;
            let mut acc = comparison;
            for conjunct in owned_conjuncts(remainder) {
                acc = Expr::Binary(
                    BinOp::And,
                    Box::new(acc),
                    Box::new(operand(BinOp::And, conjunct, true, true)),
                );
            }
            Some(acc)
        }
    }
}

/// The unparenthesised left spine of an `and`, by value.
fn owned_conjuncts(expr: Expr) -> Vec<Expr> {
    match expr {
        Expr::Binary(BinOp::And, lhs, rhs) => {
            let mut out = owned_conjuncts(*lhs);
            out.push(*rhs);
            out
        }
        other => vec![other],
    }
}
