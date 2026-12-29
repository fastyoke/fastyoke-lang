// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The expression grammar and its two lowerings. One expression grammar
//! serves every position in a Yoke document; where the expression sits
//! decides whether it lowers to `JSONLogic` or to a DAL statement.
//!
//! [`Expr`] is the typed view of an expression subtree of the lossless
//! tree; [`from_cst`] builds it and is total over any tree the parser
//! produces. [`jsonlogic`] lowers an expression for the record-local
//! positions (a transition guard, a validation rule, a browser-side gate),
//! where one record is tested in the sandbox. [`dal`] lowers it for the
//! set-level positions (a query, a related list, a rollup, a `stat`, a
//! fixed filter), where a set is scanned by the tenant data access layer.
//! Each target has a `lift` back into [`Expr`] that returns `None` outside
//! the sugar's image, which is how the decompiler decides between
//! `when …` / `select …` and a `jsonlogic { … }` / `dal { … }` literal: a
//! compiled form the sugar can reproduce exactly is printed as sugar, and
//! anything else falls back to the verbatim literal, so decompiling never
//! loses meaning.
//!
//! Parentheses survive in the tree as [`Expr::Paren`] because they carry
//! meaning for `JSONLogic`'s n-ary operators: `a and b and c` is one
//! `{"and":[a,b,c]}` while `(a and b) and c` is a nested pair. The lifts
//! put parentheses back exactly where precedence needs them, so
//! `lift(lower(e)) == Some(e)` for every canonically parenthesised `e`
//! (parentheses only where the grammar would otherwise regroup).

pub mod dal;
pub mod jsonlogic;
#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;

use std::fmt::{self, Write as _};
use std::iter::Peekable;
use std::str::Chars;

use crate::cst::{Element, SyntaxKind as K, SyntaxNode};
use crate::diagnostics::DiagMeta;
use crate::lexer::{Token, TokenKind};
use crate::Diagnostic;

// ── the typed expression ─────────────────────────────────────────────

/// A literal value.
#[derive(Debug, Clone, PartialEq)]
pub enum Lit {
    /// A `"…"` string with its escapes resolved, or a `"""…"""` raw string.
    Str(String),
    /// A decimal integer.
    Int(i64),
    /// A decimal number with a fractional part.
    Float(f64),
    /// `true` or `false`.
    Bool(bool),
    /// `null`.
    Null,
}

/// Binary operators, in the grammar's spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    /// `or`
    Or,
    /// `and`
    And,
    /// `==` (also written `=`)
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `like`
    Like,
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
}

/// Binding strength of `or`.
pub(crate) const PREC_OR: u8 = 1;
/// Binding strength of `and`.
pub(crate) const PREC_AND: u8 = 2;
/// Binding strength of `not`.
pub(crate) const PREC_NOT: u8 = 3;
/// Binding strength of the comparisons, `in`, `like` and `is null`.
pub(crate) const PREC_CMP: u8 = 4;
/// Binding strength of `+` and `-`.
pub(crate) const PREC_ADD: u8 = 5;
/// Binding strength of `*` and `/`.
pub(crate) const PREC_MUL: u8 = 6;
/// Binding strength of unary minus.
pub(crate) const PREC_NEG: u8 = 7;

impl BinOp {
    /// Every operator, lowest precedence first.
    pub const ALL: &'static [Self] = &[
        Self::Or,
        Self::And,
        Self::Eq,
        Self::Ne,
        Self::Lt,
        Self::Le,
        Self::Gt,
        Self::Ge,
        Self::Like,
        Self::Add,
        Self::Sub,
        Self::Mul,
        Self::Div,
    ];

    /// The operator as written in canonical source (`==`, never `=`).
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Or => "or",
            Self::And => "and",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Like => "like",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
        }
    }

    /// The operator for an operator token's text; `=` is equality too.
    #[must_use]
    pub fn from_symbol(text: &str) -> Option<Self> {
        Some(match text {
            "or" => Self::Or,
            "and" => Self::And,
            "=" | "==" => Self::Eq,
            "!=" => Self::Ne,
            "<" => Self::Lt,
            "<=" => Self::Le,
            ">" => Self::Gt,
            ">=" => Self::Ge,
            "like" => Self::Like,
            "+" => Self::Add,
            "-" => Self::Sub,
            "*" => Self::Mul,
            "/" => Self::Div,
            _ => return None,
        })
    }

    /// Binding strength; higher binds tighter.
    #[must_use]
    pub const fn precedence(self) -> u8 {
        match self {
            Self::Or => PREC_OR,
            Self::And => PREC_AND,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge | Self::Like => {
                PREC_CMP
            }
            Self::Add | Self::Sub => PREC_ADD,
            Self::Mul | Self::Div => PREC_MUL,
        }
    }

    /// Whether this is a comparison; comparisons never chain.
    #[must_use]
    pub const fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge | Self::Like
        )
    }

    /// The relation with its operands swapped (`a < b` is `b > a`), for
    /// the six ordering comparisons; `None` for everything else.
    #[must_use]
    pub const fn flipped(self) -> Option<Self> {
        Some(match self {
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            _ => return None,
        })
    }
}

/// Scalar functions: the DAL's `FuncKind`, spelled as in source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Func {
    /// `lower(s)`
    Lower,
    /// `upper(s)`
    Upper,
    /// `coalesce(a, b, …)`
    Coalesce,
    /// `length(s)`
    Length,
    /// `substr(s, start[, len])`
    Substr,
}

impl Func {
    /// Every function.
    pub const ALL: &'static [Self] = &[
        Self::Lower,
        Self::Upper,
        Self::Coalesce,
        Self::Length,
        Self::Substr,
    ];

    /// The function for its source name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "lower" => Self::Lower,
            "upper" => Self::Upper,
            "coalesce" => Self::Coalesce,
            "length" => Self::Length,
            "substr" => Self::Substr,
            _ => return None,
        })
    }

    /// The source name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Lower => "lower",
            Self::Upper => "upper",
            Self::Coalesce => "coalesce",
            Self::Length => "length",
            Self::Substr => "substr",
        }
    }

    /// The DAL `FuncKind` variant name.
    #[must_use]
    pub const fn dal_name(self) -> &'static str {
        match self {
            Self::Lower => "Lower",
            Self::Upper => "Upper",
            Self::Coalesce => "Coalesce",
            Self::Length => "Length",
            Self::Substr => "Substr",
        }
    }

    /// The DAL function for its variant name.
    #[must_use]
    pub fn from_dal_name(name: &str) -> Option<Self> {
        [
            Self::Lower,
            Self::Upper,
            Self::Coalesce,
            Self::Length,
            Self::Substr,
        ]
        .into_iter()
        .find(|f| f.dal_name() == name)
    }

    /// The accepted argument counts, inclusive.
    #[must_use]
    pub const fn arity(self) -> (usize, usize) {
        match self {
            Self::Lower | Self::Upper | Self::Length => (1, 1),
            Self::Coalesce => (2, usize::MAX),
            Self::Substr => (2, 3),
        }
    }
}

/// Aggregates: the DAL's `AggFn`, spelled as in source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AggFunc {
    /// `count(…)`
    Count,
    /// `sum(…)`
    Sum,
    /// `avg(…)`
    Avg,
    /// `min(…)`
    Min,
    /// `max(…)`
    Max,
}

impl AggFunc {
    /// Every aggregate.
    pub const ALL: &'static [Self] = &[Self::Count, Self::Sum, Self::Avg, Self::Min, Self::Max];

    /// The aggregate for its source name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "count" => Self::Count,
            "sum" => Self::Sum,
            "avg" => Self::Avg,
            "min" => Self::Min,
            "max" => Self::Max,
            _ => return None,
        })
    }

    /// The source name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::Min => "min",
            Self::Max => "max",
        }
    }

    /// The DAL `AggFn` variant name.
    #[must_use]
    pub const fn dal_name(self) -> &'static str {
        match self {
            Self::Count => "Count",
            Self::Sum => "Sum",
            Self::Avg => "Avg",
            Self::Min => "Min",
            Self::Max => "Max",
        }
    }

    /// The aggregate for its DAL variant name.
    #[must_use]
    pub fn from_dal_name(name: &str) -> Option<Self> {
        [Self::Count, Self::Sum, Self::Avg, Self::Min, Self::Max]
            .into_iter()
            .find(|f| f.dal_name() == name)
    }
}

/// What an aggregate ranges over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AggTarget {
    /// `count(*)`
    Star,
    /// A field (`sum(mrr)` in a select) or an entity, optionally with a
    /// field (`count(Lead where …)`, `sum(Payment.amount where …)`).
    Path(Vec<String>),
}

/// Sort direction of a `sort` item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    /// `asc` (the default)
    Asc,
    /// `desc`
    Desc,
}

/// An expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A literal.
    Lit(Lit),
    /// A field reference, `a` or `a.b` (one-level `ref` traversal).
    Field(Vec<String>),
    /// `this` (the current record) with an optional field path.
    This(Vec<String>),
    /// `me` (the current user).
    Me,
    /// `( … )`, kept because it is meaningful for n-ary lowerings.
    Paren(Box<Expr>),
    /// `not …`
    Not(Box<Expr>),
    /// `- …`
    Neg(Box<Expr>),
    /// `lhs op rhs`
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `… is null` / `… is not null`
    IsNull {
        /// The tested expression.
        expr: Box<Expr>,
        /// `is not null` when true.
        negated: bool,
    },
    /// `… in [ … ]`
    In {
        /// The needle.
        expr: Box<Expr>,
        /// The haystack.
        list: Vec<Expr>,
    },
    /// `… in ( select … )`
    InSubquery {
        /// The needle.
        expr: Box<Expr>,
        /// The subquery.
        select: Box<Select>,
    },
    /// `exists ( select … )`
    Exists(Box<Select>),
    /// `( select … )` used as a value.
    Subquery(Box<Select>),
    /// `func( … )`
    Call(Func, Vec<Expr>),
    /// `agg( * | path [where …] )`
    Agg {
        /// The aggregate.
        func: AggFunc,
        /// What it ranges over.
        target: AggTarget,
        /// The `where` predicate.
        filter: Option<Box<Expr>>,
    },
    /// `[ … ]`
    List(Vec<Expr>),
    /// `{ key: value, … }`
    Object(Vec<(String, Expr)>),
    /// `<comparison> as "<label>"`: a labeled guard condition. Meaningful
    /// only as a top-level `count(…)`/`sum(…)` conjunct of a guard; every
    /// other position refuses it ([`LowerError::LabelPosition`]).
    Labeled {
        /// The labeled comparison.
        expr: Box<Expr>,
        /// The label.
        label: String,
    },
    /// `all <entity> [where <filter>] are <state>`: every record of the
    /// entity (that matches) has its lifecycle job in `state`. A guard
    /// condition only; it lowers to a `related_all` clause counting the
    /// jobs not in `state` ([`LowerError::AllArePosition`] elsewhere).
    AllAre {
        /// The entity.
        entity: String,
        /// The `where` predicate over the entity's records.
        filter: Option<Box<Expr>>,
        /// The state every matching record's job must be in.
        state: String,
    },
}

impl Expr {
    /// Binding strength of the top operator; `None` for an atom, a call,
    /// an aggregate or a parenthesised expression.
    pub(crate) fn precedence(&self) -> Option<u8> {
        match self {
            Self::Binary(op, ..) => Some(op.precedence()),
            Self::Not(_) => Some(PREC_NOT),
            Self::IsNull { .. }
            | Self::In { .. }
            | Self::InSubquery { .. }
            | Self::Labeled { .. }
            | Self::AllAre { .. } => Some(PREC_CMP),
            Self::Neg(_) => Some(PREC_NEG),
            _ => None,
        }
    }

    /// The expression with any outer parentheses removed.
    pub(crate) fn unparen(&self) -> &Self {
        match self {
            Self::Paren(inner) => inner.unparen(),
            other => other,
        }
    }
}

/// Parenthesise `child` if it would not otherwise parse back as the
/// `right`/left operand of `parent`. With `keep_nesting`, a left operand
/// with the same operator is parenthesised too, for a target whose
/// lowering flattens same-operator chains (`JSONLogic`'s n-ary `and`, `or`,
/// `+` and `*`).
pub(crate) fn operand(parent: BinOp, child: Expr, right: bool, keep_nesting: bool) -> Expr {
    let Some(prec) = child.precedence() else {
        return child;
    };
    let parent_prec = parent.precedence();
    let needs = if prec < parent_prec {
        true
    } else if prec > parent_prec {
        false
    } else if parent.is_comparison() || right {
        true
    } else {
        keep_nesting && matches!(&child, Expr::Binary(op, ..) if *op == parent)
    };
    if needs {
        Expr::Paren(Box::new(child))
    } else {
        child
    }
}

/// Parenthesise the operand of a prefix operator of strength `prec`.
pub(crate) fn unary_operand(prec: u8, child: Expr) -> Expr {
    match child.precedence() {
        Some(c) if c < prec || prec == PREC_NEG => Expr::Paren(Box::new(child)),
        _ => child,
    }
}

/// Parenthesise the left operand of `is null` or `in`.
pub(crate) fn comparison_operand(child: Expr) -> Expr {
    match child.precedence() {
        Some(c) if c <= PREC_CMP => Expr::Paren(Box::new(child)),
        _ => child,
    }
}

/// One projection of a select.
#[derive(Debug, Clone, PartialEq)]
pub enum Proj {
    /// `*`
    Star,
    /// `agg( field | * )`
    Agg(AggFunc, AggTarget),
    /// A field, or any other expression (a DAL `Computed`).
    Expr(Expr),
}

/// A `select …` body: the typed form of a `SelectBody` node, shared by
/// `query` declarations and `( select … )` subqueries.
#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    /// The projections; `[Proj::Star]` for `*`.
    pub projections: Vec<Proj>,
    /// An entity name or a built-in source (`jobs`, `event_log`,
    /// `fsm_schemas`).
    pub from: String,
    /// `where …`
    pub filter: Option<Expr>,
    /// `by …`
    pub group_by: Vec<String>,
    /// `having …`
    pub having: Option<Expr>,
    /// `sort …`
    pub order: Vec<(String, Dir)>,
    /// `limit n`
    pub limit: Option<u32>,
    /// `offset n`
    pub offset: Option<u32>,
}

// ── positions and errors ─────────────────────────────────────────────

/// Where an expression is evaluated, which decides its lowering: the
/// record-local positions lower to `JSONLogic`, the set-level ones to the
/// DAL (see [`Position::is_record_local`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Position {
    /// A transition guard: record-local `JSONLogic`, except that one
    /// `count(…)`/`sum(…)` comparison becomes a `related_*` guard kind.
    Guard,
    /// A field's `validate` rule: record-local `JSONLogic`.
    Validation,
    /// `visible_when`, `enabled_when`, a form's `visible_if`: `JSONLogic`
    /// evaluated in the browser.
    BrowserGate,
    /// A view element's value (`text <expr>`, a card's `title`): `JSONLogic`
    /// whose *value* the browser computes against the element's scope (the
    /// view's parameters, the current record and the user as `me`).
    BrowserValue,
    /// A `query` declaration: a DAL statement.
    Query,
    /// A rollup's `where`: a DAL expression.
    Rollup,
    /// A `stat` value: a DAL aggregate statement.
    Stat,
    /// A fixed filter on a list or related block: a DAL expression.
    Filter,
}

impl Position {
    /// Whether the expression is tested against one record (`JSONLogic`)
    /// rather than scanned over a set (DAL).
    #[must_use]
    pub const fn is_record_local(self) -> bool {
        matches!(
            self,
            Self::Guard | Self::Validation | Self::BrowserGate | Self::BrowserValue
        )
    }

    /// A human-readable name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Guard => "guard",
            Self::Validation => "validation rule",
            Self::BrowserGate => "browser-side gate",
            Self::BrowserValue => "browser-side value",
            Self::Query => "query",
            Self::Rollup => "rollup",
            Self::Stat => "stat",
            Self::Filter => "filter",
        }
    }
}

/// A lowering target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// The record-local target.
    JsonLogic,
    /// The set-level target.
    Dal,
}

impl Target {
    /// A human-readable name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::JsonLogic => "JSONLogic",
            Self::Dal => "the DAL",
        }
    }
}

/// Why an expression could not be lowered to a target.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LowerError {
    /// A set-level construct in a browser-evaluated position: the browser
    /// holds one record, never the set (the ruleset reports the same
    /// mistake as `effect/set-expression-in-browser-position`).
    SetLevelInBrowserPosition {
        /// The construct.
        what: String,
    },
    /// A set-level construct in a record-local position that is neither a
    /// guard nor browser-evaluated.
    SetLevelInRecordPosition {
        /// The position.
        position: Position,
        /// The construct.
        what: String,
    },
    /// A set-level construct a guard cannot host in this shape: a guard
    /// hosts one `count(…)` or `sum(…)` compared with a number at its top
    /// level, `and`-ed with a record-local remainder.
    SetLevelShape {
        /// What is wrong.
        what: String,
    },
    /// The construct has no form in the target.
    Unsupported {
        /// The target.
        target: Target,
        /// The construct.
        what: String,
    },
    /// The position belongs to the other target.
    WrongTarget {
        /// The position.
        position: Position,
        /// The target that was asked for.
        target: Target,
    },
    /// A label (`as "…"`) outside a guard's top-level aggregate comparison.
    LabelPosition,
    /// `all … are …` outside a guard's top-level conditions.
    AllArePosition,
}

impl LowerError {
    /// The catalog entry for this error.
    #[must_use]
    pub const fn meta(&self) -> &'static DiagMeta {
        match self {
            Self::SetLevelInBrowserPosition { .. } => {
                DiagMeta::COMPILE_SET_EXPRESSION_IN_BROWSER_POSITION
            }
            Self::SetLevelInRecordPosition { .. } => {
                DiagMeta::COMPILE_SET_EXPRESSION_IN_RECORD_POSITION
            }
            Self::SetLevelShape { .. } => DiagMeta::COMPILE_SET_EXPRESSION_SHAPE,
            Self::Unsupported {
                target: Target::JsonLogic,
                ..
            } => DiagMeta::COMPILE_NOT_IN_JSONLOGIC,
            Self::Unsupported {
                target: Target::Dal,
                ..
            } => DiagMeta::COMPILE_NOT_IN_DAL,
            Self::WrongTarget { .. } => DiagMeta::COMPILE_WRONG_TARGET,
            Self::LabelPosition => DiagMeta::COMPILE_LABEL_POSITION,
            Self::AllArePosition => DiagMeta::COMPILE_ALL_ARE_POSITION,
        }
    }

    /// The stable `compile/*` code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.meta().code
    }

    /// The error as a diagnostic anchored at `span`.
    #[must_use]
    pub fn into_diagnostic(self, span: crate::Span) -> Diagnostic {
        Diagnostic::new(self.meta(), span, self.to_string())
    }
}

impl fmt::Display for LowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetLevelInBrowserPosition { what } => write!(
                f,
                "{what} is evaluated over a set and cannot run in the browser; move it to a computed field or a stat and reference that value"
            ),
            Self::SetLevelInRecordPosition { position, what } => write!(
                f,
                "{what} is evaluated over a set and cannot appear in a {}",
                position.name()
            ),
            Self::SetLevelShape { what } => write!(
                f,
                "a guard hosts one `count(…)` or `sum(…)` compared with a number at its top level: {what}"
            ),
            Self::Unsupported { target, what } => {
                write!(f, "{what} has no form in {}", target.name())
            }
            Self::WrongTarget { position, target } => {
                write!(f, "a {} does not lower to {}", position.name(), target.name())
            }
            Self::LabelPosition => write!(
                f,
                "a label (`as \"…\"`) names a guard's `count(…)` or `sum(…)` condition and can't appear here"
            ),
            Self::AllArePosition => write!(
                f,
                "`all … are …` is a guard condition and can't appear here"
            ),
        }
    }
}

impl std::error::Error for LowerError {}

// ── from the tree ────────────────────────────────────────────────────

/// Build the typed expression for an expression node of the tree.
///
/// # Errors
///
/// A `compile/*` diagnostic when the node is not a complete expression
/// (`compile/malformed-expression`), an integer does not fit
/// (`compile/int-out-of-range`), a function is called with the wrong
/// number of arguments (`compile/wrong-arity`) or a name outside the
/// grammar is called (`compile/closed-grammar`).
pub fn from_cst(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    match node.kind() {
        K::Literal => literal(node),
        K::FieldRef => field_ref(node),
        K::BinaryExpr => binary(node),
        K::UnaryExpr => unary(node),
        K::ParenExpr => Ok(Expr::Paren(Box::new(from_cst(single_node(node)?)?))),
        K::CallExpr => call(node),
        K::AggExpr => aggregate(node),
        K::InExpr => in_expr(node),
        K::IsNullExpr => is_null(node),
        K::LabeledExpr => labeled(node),
        K::AllAreExpr => all_are(node),
        K::ExistsExpr => Ok(Expr::Exists(Box::new(subquery(single_node(node)?)?))),
        K::SubqueryExpr => Ok(Expr::Subquery(Box::new(subquery(node)?))),
        K::ListLit => Ok(Expr::List(items(node)?)),
        K::ObjectLit => object(node),
        K::Error => Err(malformed(node, "this text is not an expression")),
        other => Err(malformed(node, format!("{other:?} is not an expression"))),
    }
}

/// Build the typed select for a `SelectBody` node of the tree.
///
/// # Errors
///
/// A `compile/malformed-expression` diagnostic when the node is not a
/// complete select, or any error of [`from_cst`] for its expressions.
pub fn select_from_cst(node: &SyntaxNode) -> Result<Select, Diagnostic> {
    if node.kind() != K::SelectBody {
        return Err(malformed(node, "not a select"));
    }
    let mut select = Select {
        projections: Vec::new(),
        from: String::new(),
        filter: None,
        group_by: Vec::new(),
        having: None,
        order: Vec::new(),
        limit: None,
        offset: None,
    };
    let mut has_from = false;
    for clause in node.child_nodes() {
        match clause.kind() {
            K::Projections => select.projections = projections(clause)?,
            K::FromClause => {
                select.from =
                    name_of(clause).ok_or_else(|| malformed(clause, "`from` needs a source"))?;
                has_from = true;
            }
            K::WhereClause => select.filter = Some(from_cst(single_node(clause)?)?),
            K::ByClause => {
                select.group_by = clause
                    .child_nodes()
                    .filter(|n| n.kind() == K::IdentList)
                    .flat_map(SyntaxNode::child_nodes)
                    .filter_map(name_of)
                    .collect();
            }
            K::HavingClause => select.having = Some(from_cst(single_node(clause)?)?),
            K::OrderClause => select.order = order_items(clause)?,
            K::LimitClause => select.limit = Some(count_of(clause)?),
            K::OffsetClause => select.offset = Some(count_of(clause)?),
            K::Error => return Err(malformed(clause, "this text is not part of a select")),
            _ => {}
        }
    }
    if !has_from || select.projections.is_empty() {
        return Err(malformed(node, "select is incomplete"));
    }
    Ok(select)
}

/// A `compile/malformed-expression` diagnostic over `node`'s span. Used for
/// trees the parser already flagged (or left incomplete) so the typed view
/// stays total instead of panicking.
fn malformed(node: &SyntaxNode, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(DiagMeta::COMPILE_MALFORMED_EXPRESSION, node.span(), message)
}

/// The tokens directly under `node`, skipping child nodes.
fn direct_tokens(node: &SyntaxNode) -> impl Iterator<Item = &Token> {
    node.children().iter().filter_map(|c| match c {
        Element::Token(t) => Some(t),
        Element::Node(_) => None,
    })
}

/// The one child node of `node`; an error if it has none or more than one
/// (which happens only on a tree the parser recovered from).
fn single_node(node: &SyntaxNode) -> Result<&SyntaxNode, Diagnostic> {
    let mut nodes = node.child_nodes();
    match (nodes.next(), nodes.next()) {
        (Some(only), None) => Ok(only),
        _ => Err(malformed(node, "expression is incomplete")),
    }
}

/// The two child nodes of a binary-shaped `node` (operands, or a subject
/// and a list); an error for any other count.
fn two_nodes(node: &SyntaxNode) -> Result<(&SyntaxNode, &SyntaxNode), Diagnostic> {
    let mut nodes = node.child_nodes();
    match (nodes.next(), nodes.next(), nodes.next()) {
        (Some(first), Some(second), None) => Ok((first, second)),
        _ => Err(malformed(node, "expression is incomplete")),
    }
}

/// Every child node of `node` as an [`Expr`], failing on the first that
/// does not convert. Used for list literals and call arguments.
fn items(node: &SyntaxNode) -> Result<Vec<Expr>, Diagnostic> {
    node.child_nodes().map(from_cst).collect()
}

/// The segments of a `Path` node (`a.b.c` gives `["a", "b", "c"]`), with
/// backtick quoting removed.
fn path_names(path: &SyntaxNode) -> Vec<String> {
    direct_tokens(path)
        .filter(|t| t.is_wordlike())
        .map(|t| t.name().to_owned())
        .collect()
}

/// The name held by a `Name` node, or by the first `Name` child of `node`.
fn name_of(node: &SyntaxNode) -> Option<String> {
    let name_node = if node.kind() == K::Name {
        node
    } else {
        node.child_nodes().find(|n| n.kind() == K::Name)?
    };
    direct_tokens(name_node).next().map(|t| t.name().to_owned())
}

/// A `Literal` node as [`Expr::Lit`]. String escapes are resolved; an
/// integer that overflows `i64` is reported as
/// `compile/int-out-of-range` rather than truncated.
fn literal(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let token = direct_tokens(node)
        .next()
        .ok_or_else(|| malformed(node, "empty literal"))?;
    let lit = match token.kind {
        TokenKind::Str => Lit::Str(unescape(&token.text)),
        TokenKind::RawStr => Lit::Str(raw_content(&token.text)),
        TokenKind::Int => token.text.parse::<i64>().map(Lit::Int).map_err(|_| {
            Diagnostic::new(
                DiagMeta::COMPILE_INT_OUT_OF_RANGE,
                token.span,
                format!("`{}` does not fit in a 64-bit integer", token.text),
            )
        })?,
        TokenKind::Float => token
            .text
            .parse::<f64>()
            .map(Lit::Float)
            .map_err(|_| malformed(node, "malformed number"))?,
        TokenKind::Keyword if token.is_word("true") => Lit::Bool(true),
        TokenKind::Keyword if token.is_word("false") => Lit::Bool(false),
        TokenKind::Keyword if token.is_word("null") => Lit::Null,
        _ => {
            return Err(malformed(
                node,
                format!("`{}` is not a literal", token.text),
            ))
        }
    };
    Ok(Expr::Lit(lit))
}

/// A `FieldRef` node: `this.a.b` gives [`Expr::This`], a bare `me` gives
/// [`Expr::Me`] (`me.x` is an error: the user has no fields here), and any
/// other path gives [`Expr::Field`].
fn field_ref(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let mut words = direct_tokens(node).filter(|t| t.is_wordlike());
    let head = words
        .next()
        .ok_or_else(|| malformed(node, "empty field reference"))?;
    let rest: Vec<String> = words.map(|t| t.name().to_owned()).collect();
    if head.is_word("this") {
        Ok(Expr::This(rest))
    } else if head.is_word("me") {
        if rest.is_empty() {
            Ok(Expr::Me)
        } else {
            Err(malformed(node, "`me` has no fields"))
        }
    } else {
        let mut path = vec![head.name().to_owned()];
        path.extend(rest);
        Ok(Expr::Field(path))
    }
}

/// A `BinaryExpr` node: its operator token and its two operands.
fn binary(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let op = direct_tokens(node)
        .find_map(|t| {
            if t.kind == TokenKind::Punct || t.is_word(&t.text) {
                BinOp::from_symbol(&t.text)
            } else {
                None
            }
        })
        .ok_or_else(|| malformed(node, "missing operator"))?;
    let (lhs, rhs) = two_nodes(node)?;
    Ok(Expr::Binary(
        op,
        Box::new(from_cst(lhs)?),
        Box::new(from_cst(rhs)?),
    ))
}

/// A `UnaryExpr` node: `not x` gives [`Expr::Not`], `-x` gives
/// [`Expr::Neg`].
fn unary(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let operand = Box::new(from_cst(single_node(node)?)?);
    if direct_tokens(node).any(|t| t.is_word("not")) {
        Ok(Expr::Not(operand))
    } else if direct_tokens(node).any(|t| t.is_punct("-")) {
        Ok(Expr::Neg(operand))
    } else {
        Err(malformed(node, "missing operator"))
    }
}

/// A `CallExpr` node as [`Expr::Call`]. The name must be an allowlisted
/// scalar function (`compile/closed-grammar` otherwise) and the argument
/// count must fit its arity (`compile/wrong-arity` otherwise).
fn call(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let name_token = direct_tokens(node)
        .next()
        .filter(|t| t.kind == TokenKind::Ident)
        .ok_or_else(|| malformed(node, "call without a function name"))?;
    let name = name_token.name();
    let func = Func::from_name(name).ok_or_else(|| {
        Diagnostic::new(
            DiagMeta::COMPILE_CLOSED_GRAMMAR,
            name_token.span,
            format!("`{name}(…)` is not a function of the Yoke language"),
        )
    })?;
    let args = node
        .child_nodes()
        .find(|n| n.kind() == K::ArgList)
        .map(items)
        .transpose()?
        .unwrap_or_default();
    let (min, max) = func.arity();
    if args.len() < min || args.len() > max {
        let wants = if min == max {
            format!("{min}")
        } else if max == usize::MAX {
            format!("at least {min}")
        } else {
            format!("{min} to {max}")
        };
        return Err(Diagnostic::new(
            DiagMeta::COMPILE_WRONG_ARITY,
            node.span(),
            format!("`{name}` takes {wants} argument(s), got {}", args.len()),
        ));
    }
    Ok(Expr::Call(func, args))
}

/// An `AggExpr` node as [`Expr::Agg`]: the aggregate, its target (`*` or a
/// path) and its optional `where` filter.
fn aggregate(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let name_token = direct_tokens(node)
        .next()
        .filter(|t| t.kind == TokenKind::Ident)
        .ok_or_else(|| malformed(node, "aggregate without a name"))?;
    let name = name_token.name();
    let func = AggFunc::from_name(name).ok_or_else(|| {
        Diagnostic::new(
            DiagMeta::COMPILE_CLOSED_GRAMMAR,
            name_token.span,
            format!("`{name}(…)` is not an aggregate of the Yoke language"),
        )
    })?;
    let target = if direct_tokens(node).any(|t| t.is_punct("*")) {
        AggTarget::Star
    } else {
        let path = node
            .child_nodes()
            .find(|n| n.kind() == K::Path)
            .ok_or_else(|| malformed(node, "aggregate without a target"))?;
        AggTarget::Path(path_names(path))
    };
    let filter = node
        .child_nodes()
        .find(|n| n.kind() == K::WhereClause)
        .map(|clause| from_cst(single_node(clause)?))
        .transpose()?
        .map(Box::new);
    Ok(Expr::Agg {
        func,
        target,
        filter,
    })
}

/// `all <entity> [where <expr>] are <state>`.
fn all_are(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let path = node
        .child_nodes()
        .find(|n| n.kind() == K::Path)
        .ok_or_else(|| malformed(node, "`all` without an entity"))?;
    let entity = match path_names(path).as_slice() {
        [one] => one.clone(),
        _ => return Err(malformed(node, "`all` takes an entity, not a field")),
    };
    let state = node
        .child_nodes()
        .find(|n| n.kind() == K::Name)
        .and_then(|n| direct_tokens(n).next())
        .map(|t| t.name().to_owned())
        .ok_or_else(|| malformed(node, "`all …` without `are` and a state"))?;
    let filter = node
        .child_nodes()
        .find(|n| n.kind() == K::WhereClause)
        .map(|clause| from_cst(single_node(clause)?))
        .transpose()?
        .map(Box::new);
    Ok(Expr::AllAre {
        entity,
        filter,
        state,
    })
}

/// `<comparison> as "<label>"`.
fn labeled(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let token = direct_tokens(node)
        .find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))
        .ok_or_else(|| malformed(node, "a label needs a string after `as`"))?;
    let label = match token.kind {
        TokenKind::RawStr => raw_content(&token.text),
        _ => unescape(&token.text),
    };
    Ok(Expr::Labeled {
        expr: Box::new(from_cst(single_node(node)?)?),
        label,
    })
}

/// An `InExpr` node: `x in [ … ]` gives [`Expr::In`], `x in ( select … )`
/// gives [`Expr::InSubquery`].
fn in_expr(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let (lhs, rhs) = two_nodes(node)?;
    let expr = Box::new(from_cst(lhs)?);
    match rhs.kind() {
        K::ListLit => Ok(Expr::In {
            expr,
            list: items(rhs)?,
        }),
        K::SubqueryExpr => Ok(Expr::InSubquery {
            expr,
            select: Box::new(subquery(rhs)?),
        }),
        _ => Err(malformed(rhs, "expected a list or a subquery after `in`")),
    }
}

/// An `IsNullExpr` node as [`Expr::IsNull`], negated when `not` is present.
fn is_null(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let negated = direct_tokens(node).any(|t| t.is_word("not"));
    Ok(Expr::IsNull {
        expr: Box::new(from_cst(single_node(node)?)?),
        negated,
    })
}

/// The [`Select`] inside a `SubqueryExpr` node's parentheses.
fn subquery(node: &SyntaxNode) -> Result<Select, Diagnostic> {
    let body = node
        .child_nodes()
        .find(|n| n.kind() == K::SelectBody)
        .ok_or_else(|| malformed(node, "subquery without a select"))?;
    select_from_cst(body)
}

/// An `ObjectLit` node as [`Expr::Object`], members in source order. String
/// keys are unescaped; identifier keys lose any backtick quoting.
fn object(node: &SyntaxNode) -> Result<Expr, Diagnostic> {
    let mut members = Vec::new();
    for member in node.child_nodes().filter(|n| n.kind() == K::ObjectMember) {
        let key_token = direct_tokens(member)
            .next()
            .ok_or_else(|| malformed(member, "member without a key"))?;
        let key = if key_token.kind == TokenKind::Str {
            unescape(&key_token.text)
        } else {
            key_token.name().to_owned()
        };
        let value = from_cst(single_node(member)?)?;
        members.push((key, value));
    }
    Ok(Expr::Object(members))
}

/// A `Projections` node: `*` alone gives `[Proj::Star]`, otherwise one
/// [`Proj`] per `Projection` child.
fn projections(node: &SyntaxNode) -> Result<Vec<Proj>, Diagnostic> {
    if direct_tokens(node).any(|t| t.is_punct("*")) {
        return Ok(vec![Proj::Star]);
    }
    node.child_nodes()
        .filter(|n| n.kind() == K::Projection)
        .map(projection)
        .collect()
}

/// One `Projection` node: an aggregate call when it starts with an
/// identifier token directly (`count(*)`, `sum(amount)`), otherwise an
/// arbitrary expression.
fn projection(node: &SyntaxNode) -> Result<Proj, Diagnostic> {
    if let Some(agg_token) = direct_tokens(node).find(|t| t.kind == TokenKind::Ident) {
        let func = AggFunc::from_name(agg_token.name()).ok_or_else(|| {
            malformed(node, format!("`{}` is not an aggregate", agg_token.name()))
        })?;
        let target = if direct_tokens(node).any(|t| t.is_punct("*")) {
            AggTarget::Star
        } else {
            let path = node
                .child_nodes()
                .find(|n| n.kind() == K::Path)
                .ok_or_else(|| malformed(node, "aggregate without a field"))?;
            AggTarget::Path(path_names(path))
        };
        return Ok(Proj::Agg(func, target));
    }
    Ok(Proj::Expr(from_cst(single_node(node)?)?))
}

/// The items of a `sort` clause as field names with their direction;
/// `asc` is the default when neither word is written.
fn order_items(clause: &SyntaxNode) -> Result<Vec<(String, Dir)>, Diagnostic> {
    clause
        .child_nodes()
        .filter(|n| n.kind() == K::OrderItem)
        .map(|item| {
            let name = name_of(item).ok_or_else(|| malformed(item, "sort item without a field"))?;
            let dir = if direct_tokens(item).any(|t| t.is_word("desc")) {
                Dir::Desc
            } else {
                Dir::Asc
            };
            Ok((name, dir))
        })
        .collect()
}

/// The row count of a `limit` or `offset` clause; a value beyond `u32` is
/// `compile/int-out-of-range`.
fn count_of(clause: &SyntaxNode) -> Result<u32, Diagnostic> {
    let token = direct_tokens(clause)
        .find(|t| t.kind == TokenKind::Int)
        .ok_or_else(|| malformed(clause, "expected a row count"))?;
    token.text.parse::<u32>().map_err(|_| {
        Diagnostic::new(
            DiagMeta::COMPILE_INT_OUT_OF_RANGE,
            token.span,
            format!("`{}` is not a valid row count", token.text),
        )
    })
}

// ── strings ──────────────────────────────────────────────────────────

/// The value of a `"…"` string token: the quotes removed and the escapes
/// `\"`, `\\`, `\n`, `\r`, `\t`, `\0`, `\u{…}` and `\uXXXX` resolved. Any
/// other escaped character stands for itself.
#[must_use]
pub fn unescape(quoted: &str) -> String {
    let inner = quoted
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(quoted);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('u') => out.push(unicode_escape(&mut chars).unwrap_or('\u{FFFD}')),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// `{XXXX}` (Rust style) or `XXXX` (JSON style, four hex digits) after
/// `\u`.
fn unicode_escape(chars: &mut Peekable<Chars<'_>>) -> Option<char> {
    let mut hex = String::new();
    if chars.peek() == Some(&'{') {
        chars.next();
        for c in chars.by_ref() {
            if c == '}' {
                break;
            }
            hex.push(c);
        }
    } else {
        for _ in 0..4 {
            hex.push(chars.next()?);
        }
    }
    char::from_u32(u32::from_str_radix(&hex, 16).ok()?)
}

/// The body of a raw-string token: `text` without its `"""` delimiters and
/// any `#` around them (`#"""a"""b"""#` gives `a"""b`). Text that is not a
/// well-formed raw string comes back unchanged.
#[must_use]
pub fn raw_content(text: &str) -> String {
    let hashes = text.bytes().take_while(|&b| b == b'#').count();
    let fence = "#".repeat(hashes);
    text.get(hashes..)
        .and_then(|t| t.strip_prefix("\"\"\""))
        .and_then(|t| t.strip_suffix(fence.as_str()))
        .and_then(|t| t.strip_suffix("\"\"\""))
        .unwrap_or(text)
        .to_owned()
}

/// `body` as a raw-string token that [`raw_content`] reads back exactly:
/// `"""body"""` when the body has no `"""` in it, else wrapped in one more
/// `#` than the longest `"""#…` run inside, so no closing delimiter appears
/// early. A body that ends in `"` is also fenced, since its last quote
/// would otherwise join the closing `"""`.
#[must_use]
pub fn raw_quote(body: &str) -> String {
    let mut hashes = 0;
    if body.contains("\"\"\"") || body.ends_with('"') {
        hashes = 1;
        // Every `"""`, overlapping ones included: in `""""#` the run that
        // matters starts at the second quote.
        let b = body.as_bytes();
        for at in 0..b.len() {
            if b.get(at..at + 3) == Some(b"\"\"\"".as_slice()) {
                let run = b
                    .get(at + 3..)
                    .map_or(0, |rest| rest.iter().take_while(|&&c| c == b'#').count());
                hashes = hashes.max(run + 1);
            }
        }
    }
    let fence = "#".repeat(hashes);
    format!("{fence}\"\"\"{body}\"\"\"{fence}")
}

/// `s` as a `"…"` string token, escaping exactly what [`unescape`] needs:
/// `"`, `\`, newline, carriage return, tab, and other control characters
/// as `\u{…}`.
#[must_use]
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `s` is shaped like an identifier of the language: a letter or
/// `_`, then letters, digits, `_` and `-`.
pub(crate) fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}
