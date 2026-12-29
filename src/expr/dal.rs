// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! DAL lowering for the set-level positions (queries, rollups, `stat`
//! values and fixed filters).
//!
//! The target is the AST of FastYoke's tenant data access layer (DAL) in
//! its serde wire form: the same JSON a sandboxed script's query builder
//! sends to the server through `fastyoke::db_query` as a guest statement.
//! Column paths are always `TopLevel`; the DAL's resolve pass rewrites
//! payload fields per invocation exactly as it does for script queries.
//!
//! Two shapes the DAL does not have yet are pinned here, so the DAL can
//! adopt them as written: a query parameter is `{"Param": "<name>"}`, and the
//! implicit bindings are `{"Param": "this"}`, `{"Param": "this.<field>"}`
//! and `{"Param": "me"}`, bound by the executor from the transition or
//! request context.
//!
//! What the set-level target refuses, and why: arithmetic and `-` (the
//! DAL has no arithmetic node), a `ref` traversal `a.b` (a join, which
//! this lowering does not emit yet), a scalar subquery (the DAL has
//! `in (select …)` and `exists (select …)` only), an aggregate in expression position (the
//! DAL has no aggregate expression, so an aggregate `having` stays a
//! `dal { … }` literal), and list or object values. `x in [a, b]` is a
//! disjunction of equalities because the DAL has no list value; it prints
//! back as `or`.

use serde_json::{Map, Value};

use super::{
    operand, unary_operand, AggFunc, AggTarget, BinOp, Dir, Expr, Func, Lit, LowerError, Proj,
    Select, Target, PREC_NOT,
};
use crate::tables::DAL_BUILTINS;

/// The names bound as query parameters while lowering; every other
/// single-segment name is a column of source `0`. A *record* binding (a
/// view parameter or an `each` variable) is reached only through a field,
/// `<record>.<field>` → `{"Param": "record.field"}`, so a bare name that
/// happens to match one is still the column (`where lead == lead.id`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// Names lowered to `{"Param": name}` wherever they appear bare.
    params: Vec<String>,
    /// Record bindings: only `<record>.<field>` lowers to a `Param`; a bare
    /// name stays a column.
    records: Vec<String>,
}

impl Scope {
    /// A scope with no parameters.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A scope binding `params` as `{"Param": name}`.
    #[must_use]
    pub fn with_params<I, S>(params: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            params: params.into_iter().map(Into::into).collect(),
            records: Vec::new(),
        }
    }

    /// A scope binding `records` as record bindings (a view's record
    /// parameters or an `each` variable): only `<record>.<field>` lowers to
    /// a `Param`.
    #[must_use]
    pub fn with_records<I, S>(records: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            params: Vec::new(),
            records: records.into_iter().map(Into::into).collect(),
        }
    }

    /// Whether `name` is a record binding of this scope.
    #[must_use]
    pub fn is_record(&self, name: &str) -> bool {
        self.records.iter().any(|r| r == name)
    }

    /// Whether `name` is a parameter of this scope.
    #[must_use]
    pub fn is_param(&self, name: &str) -> bool {
        self.params.iter().any(|p| p == name)
    }

    /// The parameter names.
    #[must_use]
    pub fn params(&self) -> &[String] {
        &self.params
    }
}

/// Lower an expression to a DAL `Expr` value.
///
/// # Errors
///
/// [`LowerError::Unsupported`] for the constructs the module doc lists.
pub fn lower(expr: &Expr, scope: &Scope) -> Result<Value, LowerError> {
    match expr {
        Expr::Lit(lit) => Ok(literal(lit)),
        Expr::Field(path) => match path.as_slice() {
            [name] if scope.is_param(name) => Ok(param(name)),
            [name] => Ok(col_expr(name)),
            // `<param>.<field>`: a scalar of a bound record, sent as an
            // argument the view supplies when it runs the query.
            [name, field] if scope.is_record(name) => Ok(param(&format!("{name}.{field}"))),
            _ => Err(unsupported(format!(
                "`{}`; a `ref` traversal is a join, which the DAL lowering does not emit yet",
                path.join(".")
            ))),
        },
        Expr::This(path) => Ok(param(&binding("this", path))),
        Expr::Me => Ok(param("me")),
        Expr::Paren(inner) => lower(inner, scope),
        Expr::Not(inner) => Ok(unary("Not", lower(inner, scope)?)),
        Expr::Neg(inner) => match inner.as_ref() {
            Expr::Lit(Lit::Int(n)) => n
                .checked_neg()
                .map(|n| literal(&Lit::Int(n)))
                .ok_or_else(|| unsupported("an integer below the 64-bit range")),
            Expr::Lit(Lit::Float(f)) => Ok(literal(&Lit::Float(-f))),
            _ => Err(unsupported("`-`; the DAL has no arithmetic")),
        },
        Expr::Binary(op, lhs, rhs) => {
            let kind = binop_name(*op).ok_or_else(|| {
                unsupported(format!("`{}`; the DAL has no arithmetic", op.symbol()))
            })?;
            Ok(tagged(
                "BinOp",
                Value::Array(vec![
                    Value::String(kind.to_owned()),
                    lower(lhs, scope)?,
                    lower(rhs, scope)?,
                ]),
            ))
        }
        Expr::IsNull { expr, negated } => Ok(unary(
            if *negated { "IsNotNull" } else { "IsNull" },
            lower(expr, scope)?,
        )),
        Expr::In { expr, list } => in_list(expr, list, scope),
        Expr::InSubquery { expr, select } => {
            let column = column_of(expr, scope).ok_or_else(|| {
                unsupported("`in (select …)` with anything but a field on its left")
            })?;
            Ok(tagged(
                "InSubquery",
                Value::Array(vec![column, lower_select_body(select, scope)?]),
            ))
        }
        Expr::Exists(select) => Ok(tagged("ExistsSubquery", lower_select_body(select, scope)?)),
        Expr::Subquery(_) => Err(unsupported(
            "a scalar subquery; the DAL has `in (select …)` and `exists (select …)` only",
        )),
        Expr::Call(func, args) => {
            let args = args
                .iter()
                .map(|a| lower(a, scope))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(tagged(
                "Func",
                Value::Array(vec![
                    Value::String(func.dal_name().to_owned()),
                    Value::Array(args),
                ]),
            ))
        }
        Expr::Agg { func, .. } => Err(unsupported(format!(
            "`{}(…)` in expression position; the DAL has no aggregate expression, so an aggregate `having` is a `dal {{ … }}` literal",
            func.name()
        ))),
        Expr::List(_) => Err(unsupported("a list value; use `in [ … ]`")),
        Expr::Object(_) => Err(unsupported("an object literal")),
        Expr::Labeled { .. } => Err(LowerError::LabelPosition),
        Expr::AllAre { .. } => Err(LowerError::AllArePosition),
    }
}

/// Lower a select to a DAL `Stmt::Select` value, `{"Select": body}`: the
/// guest wire form and the `queries[].stmt` of the compiled form.
///
/// # Errors
///
/// As [`lower`], for any expression of the select.
pub fn lower_select(select: &Select, scope: &Scope) -> Result<Value, LowerError> {
    Ok(tagged("Select", lower_select_body(select, scope)?))
}

/// Lower a select to a bare DAL `SelectStmt` value, the shape a subquery
/// carries inside `InSubquery` and `ExistsSubquery`.
///
/// # Errors
///
/// As [`lower`], for any expression of the select.
pub fn lower_select_body(select: &Select, scope: &Scope) -> Result<Value, LowerError> {
    let projections = select
        .projections
        .iter()
        .map(|p| projection(p, scope))
        .collect::<Result<Vec<_>, _>>()?;
    let filter = select
        .filter
        .as_ref()
        .map(|f| lower(f, scope))
        .transpose()?
        .unwrap_or(Value::Null);
    let having = select
        .having
        .as_ref()
        .map(|h| lower(h, scope))
        .transpose()?
        .unwrap_or(Value::Null);
    let group_by = select.group_by.iter().map(|g| col(g)).collect();
    let order = select
        .order
        .iter()
        .map(|(field, dir)| {
            Value::Array(vec![col(field), Value::String(dir_name(*dir).to_owned())])
        })
        .collect();
    let mut map = Map::new();
    map.insert("from".to_owned(), source(&select.from));
    map.insert("projections".to_owned(), Value::Array(projections));
    map.insert("joins".to_owned(), Value::Array(Vec::new()));
    map.insert("filter".to_owned(), filter);
    map.insert("group_by".to_owned(), Value::Array(group_by));
    map.insert("having".to_owned(), having);
    map.insert("order".to_owned(), Value::Array(order));
    map.insert(
        "limit".to_owned(),
        select.limit.map_or(Value::Null, Value::from),
    );
    map.insert(
        "offset".to_owned(),
        select.offset.map_or(Value::Null, Value::from),
    );
    Ok(Value::Object(map))
}

/// Lower a set-level aggregate (`count(E where p)`, `sum(E.f where p)`,
/// the value of a `stat` or a rollup) to the `Stmt::Select` that computes
/// it: one `AggStar`/`Agg` projection over the entity with `p` as the
/// filter.
///
/// # Errors
///
/// [`LowerError::Unsupported`] when `expr` is not an aggregate over an
/// entity (`count(*)` names none) or its predicate cannot lower.
pub fn lower_aggregate(expr: &Expr, scope: &Scope) -> Result<Value, LowerError> {
    let Expr::Agg {
        func,
        target,
        filter,
    } = expr.unparen()
    else {
        return Err(unsupported(
            "a non-aggregate where an aggregate statement is needed",
        ));
    };
    let AggTarget::Path(path) = target else {
        return Err(unsupported("`count(*)` names no entity"));
    };
    let (entity, projection) = match path.as_slice() {
        [entity] => (
            entity,
            tagged("AggStar", Value::String(func.dal_name().to_owned())),
        ),
        [entity, field] => (
            entity,
            tagged(
                "Agg",
                Value::Array(vec![Value::String(func.dal_name().to_owned()), col(field)]),
            ),
        ),
        _ => {
            return Err(unsupported(format!(
                "`{}`; an aggregate ranges over `Entity` or `Entity.field`",
                path.join(".")
            )))
        }
    };
    let select = Select {
        projections: Vec::new(),
        from: entity.clone(),
        filter: filter.as_deref().cloned(),
        group_by: Vec::new(),
        having: None,
        order: Vec::new(),
        limit: None,
        offset: None,
    };
    let mut body = lower_select_body(&select, scope)?;
    if let Some(map) = body.as_object_mut() {
        map.insert("projections".to_owned(), Value::Array(vec![projection]));
    }
    Ok(tagged("Select", body))
}

/// The expression whose lowering is `value`, or `None` when `value` is
/// outside the sugar's image (a `PayloadJsonPath`, a source other than
/// `0`, a `Timestamp` literal, `In`/`NotIn` operators). Parentheses come
/// back where precedence needs them.
#[must_use]
pub fn lift(value: &Value) -> Option<Expr> {
    let (tag, payload) = sole_entry(value)?;
    match tag {
        "Literal" => lift_literal(payload),
        "Col" => column_name(payload).map(|name| Expr::Field(vec![name])),
        "Param" => Some(match payload.as_str()? {
            "me" => Expr::Me,
            name if name == "this" || name.starts_with("this.") => Expr::This(
                name.strip_prefix("this.")
                    .map(|rest| rest.split('.').map(str::to_owned).collect())
                    .unwrap_or_default(),
            ),
            name => Expr::Field(name.split('.').map(str::to_owned).collect()),
        }),
        "BinOp" => {
            let [kind, lhs, rhs] = payload.as_array()?.as_slice() else {
                return None;
            };
            let op = binop_of(kind.as_str()?)?;
            Some(Expr::Binary(
                op,
                Box::new(operand(op, lift(lhs)?, false, false)),
                Box::new(operand(op, lift(rhs)?, true, false)),
            ))
        }
        "UnaryOp" => {
            let [kind, inner] = payload.as_array()?.as_slice() else {
                return None;
            };
            let inner = lift(inner)?;
            Some(match kind.as_str()? {
                "Not" => Expr::Not(Box::new(unary_operand(PREC_NOT, inner))),
                "IsNull" => Expr::IsNull {
                    expr: Box::new(super::comparison_operand(inner)),
                    negated: false,
                },
                "IsNotNull" => Expr::IsNull {
                    expr: Box::new(super::comparison_operand(inner)),
                    negated: true,
                },
                _ => return None,
            })
        }
        "InSubquery" => {
            let [column, body] = payload.as_array()?.as_slice() else {
                return None;
            };
            Some(Expr::InSubquery {
                expr: Box::new(Expr::Field(vec![column_name(column)?])),
                select: Box::new(lift_select_body(body)?),
            })
        }
        "ExistsSubquery" => Some(Expr::Exists(Box::new(lift_select_body(payload)?))),
        "Func" => {
            let [name, args] = payload.as_array()?.as_slice() else {
                return None;
            };
            let func = Func::from_dal_name(name.as_str()?)?;
            let args = args
                .as_array()?
                .iter()
                .map(lift)
                .collect::<Option<Vec<_>>>()?;
            Some(Expr::Call(func, args))
        }
        _ => None,
    }
}

/// The select whose lowering is the `Stmt::Select` value `value`.
#[must_use]
pub fn lift_select(value: &Value) -> Option<Select> {
    let (tag, body) = sole_entry(value)?;
    if tag != "Select" {
        return None;
    }
    lift_select_body(body)
}

/// The select whose lowering is the bare `SelectStmt` value `value`, or
/// `None` outside the image (joins, a `Computed` that is a plain column,
/// a `Star` beside other projections).
#[must_use]
pub fn lift_select_body(value: &Value) -> Option<Select> {
    let map = value.as_object()?;
    if let Some(joins) = map.get("joins") {
        if !matches!(joins, Value::Array(j) if j.is_empty()) {
            return None;
        }
    }
    let from = source_name(map.get("from")?)?;
    let projections = map.get("projections")?.as_array()?;
    let projections = if projections.len() == 1 && projections.iter().any(|p| p == "Star") {
        vec![Proj::Star]
    } else {
        projections
            .iter()
            .map(lift_projection)
            .collect::<Option<Vec<_>>>()?
    };
    if projections.is_empty() {
        return None;
    }
    let filter = optional(map.get("filter"), lift).ok()?;
    let having = optional(map.get("having"), lift).ok()?;
    let group_by = map.get("group_by").map_or(Some(Vec::new()), |g| {
        g.as_array()?.iter().map(column_name).collect()
    })?;
    let order = map.get("order").map_or(Some(Vec::new()), |o| {
        o.as_array()?.iter().map(order_item).collect()
    })?;
    let limit = optional(map.get("limit"), count).ok()?;
    let offset = optional(map.get("offset"), count).ok()?;
    Some(Select {
        projections,
        from,
        filter,
        group_by,
        having,
        order,
        limit,
        offset,
    })
}

// ── helpers ──────────────────────────────────────────────────────────

/// An externally tagged serde enum value: `{tag: payload}`.
fn tagged(tag: &str, payload: Value) -> Value {
    let mut map = Map::new();
    map.insert(tag.to_owned(), payload);
    Value::Object(map)
}

/// The one `(key, value)` entry of a single-key JSON object, the shape of
/// every externally tagged enum value; `None` for anything else.
fn sole_entry(value: &Value) -> Option<(&str, &Value)> {
    let map = value.as_object()?;
    if map.len() != 1 {
        return None;
    }
    map.iter().next().map(|(k, v)| (k.as_str(), v))
}

/// A DAL `ColRef` on source `0` with a `TopLevel` path for `name`. Payload
/// fields are not distinguished here; the DAL's resolve pass decides.
fn col(name: &str) -> Value {
    let mut map = Map::new();
    map.insert("source".to_owned(), Value::from(0));
    map.insert(
        "path".to_owned(),
        tagged("TopLevel", Value::String(name.to_owned())),
    );
    Value::Object(map)
}

/// A column as a DAL expression: `{"Col": <ColRef>}`.
fn col_expr(name: &str) -> Value {
    tagged("Col", col(name))
}

/// A DAL query parameter, `{"Param": name}`, bound by the executor.
fn param(name: &str) -> Value {
    tagged("Param", Value::String(name.to_owned()))
}

/// A DAL `UnaryOp` of `kind` (`"Not"`, `"IsNull"`, …) over `inner`.
fn unary(kind: &str, inner: Value) -> Value {
    tagged(
        "UnaryOp",
        Value::Array(vec![Value::String(kind.to_owned()), inner]),
    )
}

/// A literal as a DAL `{"Literal": …}` value; `null` is the unit variant
/// `"Null"`, every other literal a tagged scalar.
fn literal(lit: &Lit) -> Value {
    let value = match lit {
        Lit::Str(s) => tagged("String", Value::String(s.clone())),
        Lit::Int(n) => tagged("Integer", Value::from(*n)),
        Lit::Float(f) => tagged("Float", Value::from(*f)),
        Lit::Bool(b) => tagged("Boolean", Value::Bool(*b)),
        Lit::Null => Value::String("Null".to_owned()),
    };
    tagged("Literal", value)
}

/// The parameter name of an implicit binding: `head` alone, or
/// `head.a.b` for a field path under it (`this.status`).
fn binding(head: &str, path: &[String]) -> String {
    if path.is_empty() {
        head.to_owned()
    } else {
        format!("{head}.{}", path.join("."))
    }
}

/// The DAL `BinOpKind` an operator lowers to; `None` for arithmetic,
/// which the DAL has no node for.
pub(crate) fn binop_name(op: BinOp) -> Option<&'static str> {
    Some(match op {
        BinOp::Eq => "Eq",
        BinOp::Ne => "Ne",
        BinOp::Lt => "Lt",
        BinOp::Le => "Le",
        BinOp::Gt => "Gt",
        BinOp::Ge => "Ge",
        BinOp::And => "And",
        BinOp::Or => "Or",
        BinOp::Like => "Like",
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => return None,
    })
}

/// The inverse of [`binop_name`]: the operator a DAL `BinOpKind` name
/// lifts back to, or `None` for one the sugar has no operator for.
fn binop_of(name: &str) -> Option<BinOp> {
    Some(match name {
        "Eq" => BinOp::Eq,
        "Ne" => BinOp::Ne,
        "Lt" => BinOp::Lt,
        "Le" => BinOp::Le,
        "Gt" => BinOp::Gt,
        "Ge" => BinOp::Ge,
        "And" => BinOp::And,
        "Or" => BinOp::Or,
        "Like" => BinOp::Like,
        _ => return None,
    })
}

/// The DAL `OrderDir` variant name for a sort direction.
fn dir_name(dir: Dir) -> &'static str {
    match dir {
        Dir::Asc => "Asc",
        Dir::Desc => "Desc",
    }
}

/// A `from` source: a built-in table word (per `DAL_BUILTINS`) becomes
/// `{"BuiltIn": variant}`, any other name an `{"Entity": {"name": …}}`.
fn source(name: &str) -> Value {
    if let Some((_, variant)) = DAL_BUILTINS.iter().find(|(word, _)| *word == name) {
        tagged("BuiltIn", Value::String((*variant).to_owned()))
    } else {
        let mut map = Map::new();
        map.insert("name".to_owned(), Value::String(name.to_owned()));
        tagged("Entity", Value::Object(map))
    }
}

/// The inverse of [`source`]: the source word written in a `select`, or
/// `None` for a source shape the sugar cannot express.
fn source_name(value: &Value) -> Option<String> {
    let (tag, payload) = sole_entry(value)?;
    match tag {
        "Entity" => payload
            .as_object()?
            .get("name")?
            .as_str()
            .map(str::to_owned),
        "BuiltIn" => {
            let variant = payload.as_str()?;
            DAL_BUILTINS
                .iter()
                .find(|(_, v)| *v == variant)
                .map(|(word, _)| (*word).to_owned())
        }
        _ => None,
    }
}

/// A [`LowerError::Unsupported`] for the DAL target.
fn unsupported(what: impl Into<String>) -> LowerError {
    LowerError::Unsupported {
        target: Target::Dal,
        what: what.into(),
    }
}

/// `x in [a, b, …]` as `x == a or x == b or …`, left-nested, because the
/// DAL has no list value. An empty list is refused rather than lowered to
/// a constant false the sugar could not print back.
fn in_list(expr: &Expr, list: &[Expr], scope: &Scope) -> Result<Value, LowerError> {
    let mut items = list.iter();
    let first = items
        .next()
        .ok_or_else(|| unsupported("`in []`; an empty list matches nothing"))?;
    let lhs = lower(expr, scope)?;
    let mut acc = equality(lhs.clone(), lower(first, scope)?);
    for item in items {
        acc = tagged(
            "BinOp",
            Value::Array(vec![
                Value::String("Or".to_owned()),
                acc,
                equality(lhs.clone(), lower(item, scope)?),
            ]),
        );
    }
    Ok(acc)
}

/// A DAL `Eq` comparison of two lowered operands.
fn equality(lhs: Value, rhs: Value) -> Value {
    tagged(
        "BinOp",
        Value::Array(vec![Value::String("Eq".to_owned()), lhs, rhs]),
    )
}

/// The plain column a projection names, when it is a single bare field
/// that is not a parameter; `None` sends it down the `Computed` path.
fn column_of(expr: &Expr, scope: &Scope) -> Option<Value> {
    match expr.unparen() {
        Expr::Field(path) => match path.as_slice() {
            [name] if !scope.is_param(name) => Some(col(name)),
            _ => None,
        },
        _ => None,
    }
}

/// One projection as a DAL `Projection`: `Star`, `AggStar`, `Agg` over a
/// single column, `Col`, or `Computed` for any other expression.
fn projection(proj: &Proj, scope: &Scope) -> Result<Value, LowerError> {
    match proj {
        Proj::Star => Ok(Value::String("Star".to_owned())),
        Proj::Agg(func, AggTarget::Star) => {
            Ok(tagged("AggStar", Value::String(func.dal_name().to_owned())))
        }
        Proj::Agg(func, AggTarget::Path(path)) => match path.as_slice() {
            [field] => Ok(tagged(
                "Agg",
                Value::Array(vec![Value::String(func.dal_name().to_owned()), col(field)]),
            )),
            _ => Err(unsupported(format!(
                "`{}({})`; a projected aggregate takes one field",
                func.name(),
                path.join(".")
            ))),
        },
        Proj::Expr(expr) => match column_of(expr, scope) {
            Some(column) => Ok(tagged("Col", column)),
            None => Ok(tagged("Computed", lower(expr, scope)?)),
        },
    }
}

/// A DAL `Literal` payload back as a literal expression. Negative numbers
/// lift to [`Expr::Neg`] over a positive literal, matching how the parser
/// reads `-5`; `i64::MIN` has no such form and does not lift.
fn lift_literal(payload: &Value) -> Option<Expr> {
    if payload == "Null" {
        return Some(Expr::Lit(Lit::Null));
    }
    let (kind, value) = sole_entry(payload)?;
    Some(match kind {
        "String" => Expr::Lit(Lit::Str(value.as_str()?.to_owned())),
        "Boolean" => Expr::Lit(Lit::Bool(value.as_bool()?)),
        "Integer" => {
            let n = value.as_i64()?;
            if n < 0 {
                Expr::Neg(Box::new(Expr::Lit(Lit::Int(n.checked_neg()?))))
            } else {
                Expr::Lit(Lit::Int(n))
            }
        }
        "Float" => {
            let f = value.as_f64()?;
            if f < 0.0 {
                Expr::Neg(Box::new(Expr::Lit(Lit::Float(-f))))
            } else {
                Expr::Lit(Lit::Float(f))
            }
        }
        _ => return None,
    })
}

/// The name of a `ColRef` value on source `0` with a `TopLevel` path.
fn column_name(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    if map.get("source")?.as_u64()? != 0 {
        return None;
    }
    let (kind, name) = sole_entry(map.get("path")?)?;
    if kind != "TopLevel" {
        return None;
    }
    name.as_str().map(str::to_owned)
}

/// A DAL `Projection` back as a [`Proj`]. A `Computed` that is only a bare
/// column does not lift, since lowering would have produced `Col` for it.
fn lift_projection(value: &Value) -> Option<Proj> {
    let (tag, payload) = sole_entry(value)?;
    match tag {
        "Col" => Some(Proj::Expr(Expr::Field(vec![column_name(payload)?]))),
        "AggStar" => Some(Proj::Agg(
            AggFunc::from_dal_name(payload.as_str()?)?,
            AggTarget::Star,
        )),
        "Agg" => {
            let [name, column] = payload.as_array()?.as_slice() else {
                return None;
            };
            Some(Proj::Agg(
                AggFunc::from_dal_name(name.as_str()?)?,
                AggTarget::Path(vec![column_name(column)?]),
            ))
        }
        "Computed" => match lift(payload)? {
            Expr::Field(path) if path.len() == 1 => None,
            expr => Some(Proj::Expr(expr)),
        },
        _ => None,
    }
}

/// A DAL `(ColRef, OrderDir)` pair back as a sort item.
fn order_item(value: &Value) -> Option<(String, Dir)> {
    let [column, dir] = value.as_array()?.as_slice() else {
        return None;
    };
    let dir = match dir.as_str()? {
        "Asc" => Dir::Asc,
        "Desc" => Dir::Desc,
        _ => return None,
    };
    Some((column_name(column)?, dir))
}

/// A JSON row count that fits in `u32`.
fn count(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

/// `None` or JSON `null` is an absent clause (`Ok(None)`); anything else
/// must lift, or the whole value is outside the image (`Err`).
fn optional<T>(
    value: Option<&Value>,
    lift_with: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, ()> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(present) => lift_with(present).map(Some).ok_or(()),
    }
}
