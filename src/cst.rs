// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The lossless concrete syntax tree the parser produces and the formatter,
//! outline and structural editor read.
//!
//! A tree holds every byte of its source: tokens carry their own text and
//! their leading trivia (see [`crate::lexer`]), and inner nodes are just
//! ordered lists of children. Printing a tree is concatenation, which is
//! what makes edits formatting-preserving: an edit replaces some children,
//! and everything outside them prints exactly as before.
//!
//! The parser behind [`crate::parse`] builds the tree through
//! [`TreeBuilder`]; every inner node is labelled with a [`SyntaxKind`], one
//! per grammar production.

use crate::lexer::{self, Token};
use crate::Span;

/// A leaf of the tree: exactly a lexer token.
pub type SyntaxToken = Token;

/// Kinds of inner nodes: one per production of the reference grammar, plus
/// [`SyntaxKind::Root`] for the whole file and [`SyntaxKind::Error`] for a
/// region the parser recovered from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SyntaxKind {
    /// The whole file.
    Root,
    /// A region the parser could not understand; still printed verbatim.
    Error,
    // ── app ──────────────────────────────────────────────────────────
    /// `app <name> "<title>" { … }`
    AppDecl,
    /// One field inside `app { … }` (`tagline "…"`, `tier free`, …).
    AppField,
    /// `catalog { … }` inside `app`.
    CatalogClause,
    /// One field inside `catalog { … }`.
    CatalogField,
    // ── entities ─────────────────────────────────────────────────────
    /// `entity <Name> … { … }` or the rollup form.
    EntityDecl,
    /// `place edge|replicated conflict lww|fsm|reject`
    LocalityClause,
    /// `rollup over <Entity> <agg> <field> [by <field>] [where <expr>]`
    RollupClause,
    /// `<name>: <type> <modifier>*`
    FieldDecl,
    /// A field type (`text`, `money USD`, `ref Order on delete nullify`, …).
    TypeRef,
    /// A field modifier (`required`, `label "…"`, `validate <expr> "…"`, …).
    Modifier,
    // ── workflow ─────────────────────────────────────────────────────
    /// `workflow { … }`
    WorkflowDecl,
    /// `initial <State>`
    InitialClause,
    /// `states <A>, <B>, …`
    StatesClause,
    /// `terminal <A>, <B>, …`
    TerminalClause,
    /// `guarantee <A> -> <B> -> …`
    GuaranteeClause,
    /// `idempotency job, event, client_key`
    IdempotencyClause,
    /// `enforce actors`: the workflow's `by` lists are enforced.
    EnforceActorsClause,
    /// `aliases { State "Label" … }`
    AliasesClause,
    /// One `State "Label"` pair.
    AliasEntry,
    /// `state <Name> [color …] [sla <duration> [{ do … }]]`
    StateDecl,
    /// `sla <duration> [{ do … }]`
    SlaClause,
    /// `<event>: <From>, … -> <To> [guard] [signature] [aside] [by] [idempotency] [{ effects }]`
    TransitionDecl,
    /// `by <Role>, …` on a transition. The actor list, not a guard.
    ActorClause,
    /// `invariant <expr>` on an entity or inside its workflow.
    InvariantClause,
    /// The comma list of source states of a transition.
    FromList,
    /// `requires …`, `when <expr>` or `guard jsonlogic { … }`
    GuardClause,
    /// `{ do … }` after a transition.
    EffectBlock,
    /// One `do <verb> …` line.
    EffectStmt,
    /// `from <field>, …` on `do infer`.
    InferFrom,
    /// `into <field>, …` on `do infer`.
    InferInto,
    /// `<field> = <expr>` inside `do update … set`.
    Assignment,
    // ── pages ────────────────────────────────────────────────────────
    /// `page <slug> ["<title>"] <kind> { … }`
    PageDecl,
    /// `list`, `detail <Entity>` or `custom <ext> "<path>"`.
    PageKind,
    /// A sugar block (`list …`, `board …`, `section "…" { … }`, …).
    BlockDecl,
    /// `block <type> [#id] { … }`
    GenericBlock,
    /// `json { … }`: a block carried verbatim.
    JsonBlock,
    /// `#id` pin on a block.
    IdPin,
    /// One `<option> <value>` pair after a block's subject.
    BlockArg,
    /// `event <name>` or `script <name> [inputs (…)]` on an `action`.
    ActionTarget,
    /// `(<name>: <type> <modifier>*, …)` on an action.
    InputList,
    /// One input of an action.
    InputDecl,
    /// `(<name>: <expr>, …)` bound to a query reference.
    ArgList,
    /// One `<name>: <expr>` argument.
    Arg,
    /// `nav [ … ]`
    NavDecl,
    /// `home <slug>`
    HomeDecl,
    /// `contribute to <Entity> [when installed <slug>] { … }`
    ContributeDecl,
    /// `bridge <Entity> with <slug>.<Entity> via <field> view <view>`
    BridgeDecl,
    // ── views ────────────────────────────────────────────────────────
    /// `view <name> ( <params> ) { <element>* }`
    ViewDecl,
    /// `( <name>: <Entity|query>, … )` on a view.
    ViewParams,
    /// One `<name>: <Entity|query>` parameter of a view.
    ViewParam,
    /// A trailing `when <expr>` gate on an element.
    ElementGate,
    /// The set an `each` iterates: `<Entity> [where …] [sort …] [limit n]`
    /// or `<query> ( <args> )`.
    SetExpr,
    /// `( <arg>, … )` on a `use` or a `link`.
    UseArgs,
    /// One argument of a `use`/`link`: `<name>`, `this`, or `<param>: <name|this>`.
    UseArg,
    // ── logic and data ───────────────────────────────────────────────
    /// `rule <name> predicate <expr>` or the decision form.
    RuleDecl,
    /// `decision (<params>) { … }`
    DecisionTable,
    /// `<expr> -> <value>` inside a decision table.
    DecisionRow,
    /// `else <value>` inside a decision table.
    DecisionElse,
    /// `query <name>[(params)] = select … | dal { … }`
    QueryDecl,
    /// `(<name>: <type>, …)` on a query.
    ParamList,
    /// One query parameter.
    Param,
    /// `select … from … [where …] …`
    SelectBody,
    /// The projection list of a select.
    Projections,
    /// One projection (`<field>` or `<agg>(<field> | *)`).
    Projection,
    /// `from <source>`
    FromClause,
    /// `where <expr>`
    WhereClause,
    /// `by <field>, …`
    ByClause,
    /// `having <expr>`
    HavingClause,
    /// `sort <field> [asc|desc], …`
    OrderClause,
    /// One `<field> [asc|desc]` of a sort clause.
    OrderItem,
    /// `limit <n>`
    LimitClause,
    /// `offset <n>`
    OffsetClause,
    /// `dal { … }` literal query.
    DalLiteral,
    /// `script <name> <kind> [using db …] (from "…" | js """…""")`
    ScriptDecl,
    /// `using db <grant>, …`
    GrantList,
    /// `props ( <prop>, … )` on a `component` script.
    PropsList,
    /// One `<name>: <type> [required] [label "…"]` prop of a component.
    PropDecl,
    /// `use extension <slug> [at page <slug> path "…"]`
    UseDecl,
    /// `use package <slug> <version>`: a dependency, not an include.
    PackageDecl,
    /// `seed demo|starter [requires <slug>] (from "…" | { rows })`
    SeedDecl,
    /// One `<Entity> [<name>] { … } [state <State>]` seed row.
    SeedRow,
    /// `job { … }`: a seed job carried verbatim.
    SeedJob,
    /// `data <Entity> { … }`
    DataDecl,
    /// One field inside `data { … }`.
    DataField,
    // ── shared ───────────────────────────────────────────────────────
    /// A bare identifier in a naming position.
    Name,
    /// `<ident>(.<ident>)*`
    Path,
    /// `<name>, <name>, …`
    IdentList,
    /// `{ <key>: <expr>, … }`
    ObjectLit,
    /// One `<key>: <expr>` of an object literal.
    ObjectMember,
    /// `[ <expr>, … ]`
    ListLit,
    // ── expressions ──────────────────────────────────────────────────
    /// `<lhs> <op> <rhs>`
    BinaryExpr,
    /// `not <expr>` or `- <expr>`
    UnaryExpr,
    /// `( <expr> )`
    ParenExpr,
    /// `<func>( <args> )`
    CallExpr,
    /// `<agg>( * | <path> [where <expr>] )`
    AggExpr,
    /// `<expr> in [ … ]` or `<expr> in ( select … )`
    InExpr,
    /// `<expr> is [not] null`
    IsNullExpr,
    /// `<comparison> as "<label>"`: a labeled guard condition.
    LabeledExpr,
    /// `all <entity> [where <expr>] are <state>`: a guard condition.
    AllAreExpr,
    /// `exists ( select … )`
    ExistsExpr,
    /// `( select … )` used as a value.
    SubqueryExpr,
    /// A field reference: a path, or `this`/`me` with an optional path.
    FieldRef,
    /// A literal token wrapped as an expression.
    Literal,
}

/// A child of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Element {
    /// An inner node.
    Node(SyntaxNode),
    /// A leaf token.
    Token(SyntaxToken),
}

impl Element {
    /// Byte range of the element's own text (leading trivia excluded).
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Self::Node(n) => n.span(),
            Self::Token(t) => t.span,
        }
    }

    /// Byte range including the leading trivia of the first token.
    #[must_use]
    pub fn full_span(&self) -> Span {
        match self {
            Self::Node(n) => n.full_span(),
            Self::Token(t) => t.full_span(),
        }
    }

    /// Append this element's trivia and text (recursively for a node) to
    /// `out`.
    fn print_into(&self, out: &mut String) {
        match self {
            Self::Node(n) => n.print_into(out),
            Self::Token(t) => {
                for trivia in &t.leading {
                    out.push_str(&trivia.text);
                }
                out.push_str(&t.text);
            }
        }
    }
}

/// An inner node of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxNode {
    /// What production this node is.
    kind: SyntaxKind,
    /// Child tokens and nodes in source order.
    children: Vec<Element>,
    /// Byte range from the first child's own text (excluding its leading
    /// trivia) to the end of the last child, computed once by
    /// [`SyntaxNode::new`].
    span: Span,
}

impl SyntaxNode {
    /// Build a node; its span runs from the first child's own text to the
    /// end of the last child. A node with no children has an empty span.
    #[must_use]
    pub fn new(kind: SyntaxKind, children: Vec<Element>) -> Self {
        let start = children.first().map_or(0, |c| c.span().start);
        let end = children.last().map_or(start, |c| c.span().end);
        Self {
            kind,
            children,
            span: Span::new(start, end),
        }
    }

    /// A root whose children are the lexer's tokens, in order. This is the
    /// placeholder parser's output and the shape every real parse refines:
    /// `print` of it is the input, byte for byte.
    #[must_use]
    pub fn from_tokens(tokens: Vec<Token>) -> Self {
        Self::new(
            SyntaxKind::Root,
            tokens.into_iter().map(Element::Token).collect(),
        )
    }

    /// Lex `src` and build a flat root.
    #[must_use]
    pub fn flat(src: &str) -> Self {
        Self::from_tokens(lexer::lex(src))
    }

    /// The node's kind.
    #[must_use]
    pub const fn kind(&self) -> SyntaxKind {
        self.kind
    }

    /// Byte range of the node's own text (leading trivia of its first
    /// token excluded).
    #[must_use]
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Byte range including the leading trivia of the first token.
    #[must_use]
    pub fn full_span(&self) -> Span {
        let start = self
            .children
            .first()
            .map_or(self.span.start, |c| c.full_span().start);
        Span::new(start, self.span.end)
    }

    /// The children in source order.
    #[must_use]
    pub fn children(&self) -> &[Element] {
        &self.children
    }

    /// The child nodes in source order.
    pub fn child_nodes(&self) -> impl Iterator<Item = &SyntaxNode> {
        self.children.iter().filter_map(|c| match c {
            Element::Node(n) => Some(n),
            Element::Token(_) => None,
        })
    }

    /// Every token under this node, depth-first, in source order.
    #[must_use]
    pub fn tokens(&self) -> Vec<&SyntaxToken> {
        let mut out = Vec::new();
        self.collect_tokens(&mut out);
        out
    }

    /// Push every token under this node onto `out`, depth-first.
    fn collect_tokens<'a>(&'a self, out: &mut Vec<&'a SyntaxToken>) {
        for child in &self.children {
            match child {
                Element::Node(n) => n.collect_tokens(out),
                Element::Token(t) => out.push(t),
            }
        }
    }

    /// The first token under this node.
    #[must_use]
    pub fn first_token(&self) -> Option<&SyntaxToken> {
        self.children.iter().find_map(|c| match c {
            Element::Node(n) => n.first_token(),
            Element::Token(t) => Some(t),
        })
    }

    /// The last token under this node.
    #[must_use]
    pub fn last_token(&self) -> Option<&SyntaxToken> {
        self.children.iter().rev().find_map(|c| match c {
            Element::Node(n) => n.last_token(),
            Element::Token(t) => Some(t),
        })
    }

    /// Print every token and every piece of trivia in order.
    #[must_use]
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(self.full_span().len());
        self.print_into(&mut out);
        out
    }

    /// Append the printed form of every child to `out`.
    fn print_into(&self, out: &mut String) {
        for child in &self.children {
            child.print_into(out);
        }
    }
}

/// An incremental builder the parser drives: open a node, push tokens and
/// child nodes, close it. Closing more nodes than were opened is ignored,
/// and [`TreeBuilder::finish`] closes anything left open, so a parser that
/// bails out mid-production still yields a complete, printable tree.
#[derive(Debug)]
pub struct TreeBuilder {
    /// Open nodes, innermost last, each with the children pushed so far.
    /// The first entry is the root and is only popped by
    /// [`TreeBuilder::finish`].
    stack: Vec<(SyntaxKind, Vec<Element>)>,
}

impl TreeBuilder {
    /// Start a tree whose root has `kind`.
    #[must_use]
    pub fn new(root: SyntaxKind) -> Self {
        Self {
            stack: vec![(root, Vec::new())],
        }
    }

    /// Open a child node.
    pub fn start_node(&mut self, kind: SyntaxKind) {
        self.stack.push((kind, Vec::new()));
    }

    /// Close the innermost open node (never the root).
    pub fn finish_node(&mut self) {
        if self.stack.len() < 2 {
            return;
        }
        if let Some((kind, children)) = self.stack.pop() {
            let node = SyntaxNode::new(kind, children);
            self.push_element(Element::Node(node));
        }
    }

    /// Push a token into the innermost open node.
    pub fn token(&mut self, token: Token) {
        self.push_element(Element::Token(token));
    }

    /// Remember how many children the innermost open node has, so that a
    /// node started later with [`TreeBuilder::start_node_at`] can wrap
    /// everything pushed since. This is how a left-associative binary
    /// expression wraps its already-parsed left operand.
    #[must_use]
    pub fn checkpoint(&self) -> usize {
        self.stack.last().map_or(0, |(_, children)| children.len())
    }

    /// Open a node that adopts every child pushed since `checkpoint`.
    pub fn start_node_at(&mut self, checkpoint: usize, kind: SyntaxKind) {
        let moved = match self.stack.last_mut() {
            Some((_, children)) => children.split_off(checkpoint.min(children.len())),
            None => Vec::new(),
        };
        self.stack.push((kind, moved));
    }

    /// Append `element` to the innermost open node.
    fn push_element(&mut self, element: Element) {
        if let Some((_, children)) = self.stack.last_mut() {
            children.push(element);
        }
    }

    /// Close every open node and return the root.
    #[must_use]
    pub fn finish(mut self) -> SyntaxNode {
        while self.stack.len() > 1 {
            self.finish_node();
        }
        let (kind, children) = self.stack.pop().unwrap_or((SyntaxKind::Root, Vec::new()));
        SyntaxNode::new(kind, children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::{lex, TokenKind};

    #[test]
    fn flat_tree_prints_its_source() {
        let src = "app crm \"CRM\" {\r\n  tier free // free tier\n}\n";
        assert_eq!(SyntaxNode::flat(src).print(), src);
    }

    #[test]
    fn builder_nests_and_still_prints_everything() {
        let src = "entity Lead { company: text }  // tail";
        let mut b = TreeBuilder::new(SyntaxKind::Root);
        let mut tokens = lex(src).into_iter();
        // Put the first token in the root, wrap the next three in an Error
        // node, and leave the rest (including Eof) at the root.
        if let Some(t) = tokens.next() {
            b.token(t);
        }
        b.start_node(SyntaxKind::Error);
        for t in tokens.by_ref().take(3) {
            b.token(t);
        }
        b.finish_node();
        for t in tokens {
            b.token(t);
        }
        let tree = b.finish();
        assert_eq!(tree.print(), src);
        assert_eq!(tree.child_nodes().count(), 1);
        let error = tree.child_nodes().next();
        assert!(error.is_some_and(|n| n.kind() == SyntaxKind::Error && n.tokens().len() == 3));
        assert!(tree.last_token().is_some_and(|t| t.kind == TokenKind::Eof));
    }

    #[test]
    fn spans_exclude_leading_trivia_but_full_spans_include_it() {
        let src = "  // c\n  app";
        let tree = SyntaxNode::flat(src);
        let app = tree.first_token().map(|t| (t.span, t.full_span()));
        assert_eq!(app, Some((Span::new(9, 12), Span::new(0, 12))));
        assert_eq!(tree.span(), Span::new(9, 12));
        assert_eq!(tree.full_span(), Span::new(0, 12));
    }

    #[test]
    fn unbalanced_builder_calls_are_harmless() {
        let mut b = TreeBuilder::new(SyntaxKind::Root);
        b.finish_node();
        b.start_node(SyntaxKind::Error);
        b.start_node(SyntaxKind::Error);
        for t in lex("x") {
            b.token(t);
        }
        let tree = b.finish();
        assert_eq!(tree.kind(), SyntaxKind::Root);
        assert_eq!(tree.print(), "x");
    }
}
