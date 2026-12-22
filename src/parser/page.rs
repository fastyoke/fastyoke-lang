// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `page`, blocks and view elements, `nav`, `home`, `contribute` and
//! `bridge`.

use super::{describe, Parser};
use crate::cst::SyntaxKind as K;
use crate::diagnostics::DiagMeta;
use crate::lexer::TokenKind;

/// Option words a block may carry after its subject, each followed by one
/// value. None of them is a block head, so an option list always ends at
/// the next block.
pub(crate) const OPTIONS: &[&str] = &[
    "columns",
    "size",
    "search",
    "sort",
    "layout",
    "label",
    "summary",
    "hide",
    "sum",
    "state",
    "kind",
    "confirm",
    "permission",
    "visible",
    "enabled",
    "types",
    "display",
    "updated",
    "empty",
    "help",
    "on",
    // element options (views): `text … style muted format money USD`,
    // `badge … colour by state`, `image … alt expr`, `card title expr`
    "style",
    "format",
    "colour",
    "alt",
    "title",
];

/// Where a body's items sit, for the two heads that exist only to give
/// their parent a slot: `column` inside `columns`, `tab` inside `tabs`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyCtx {
    /// A page, view, section, card, column, tab or each body.
    General,
    /// Columns: only `column { … }` items belong here.
    Columns,
    /// Tabs: only `tab "<label>" { … }` items belong here.
    Tabs,
}

impl Parser {
    /// `page <slug> ["<title>"] <kind> { block* }` — a page declaration, as a
    /// `PageDecl` node.
    pub(super) fn page_decl(&mut self) {
        self.start(K::PageDecl);
        self.bump();
        self.name("the page slug");
        if self.kind() == TokenKind::Str {
            self.bump();
        }
        self.page_kind();
        self.blocks();
        self.finish();
    }

    /// The page kind after the slug and optional title, as a `PageKind` node:
    /// `list [<Entity>]`, `detail <Entity>`, `custom <extension> "<path>"`,
    /// `spa from "<dir>/" [using sdk …]` or `dashboard`.
    fn page_kind(&mut self) {
        self.start(K::PageKind);
        if self.eat_word("list") {
            if self.at_ident() {
                self.name("the entity");
            }
        } else if self.eat_word("detail") {
            self.name("the entity");
        } else if self.eat_word("custom") {
            self.path("the extension id");
            self.string("the page path");
        } else if self.eat_word("spa") {
            // `spa from "<dir>/" [using sdk …]`: the page is
            // a directory of React beside the source; its grant is a
            // component's.
            self.expect_word("from");
            self.string("the SPA directory");
            self.grant_list();
        } else if self.eat_word("dashboard") {
            // Declarative full-page ops dashboard (object layout at install).
            // Body stays empty in the language until widget sugar lands.
        } else {
            self.expected(
                "`list`, `detail <Entity>`, `custom <extension> \"<path>\"`, `spa from \"<dir>/\"` or `dashboard`",
            );
        }
        self.finish();
    }

    /// `{ block* }`
    pub(super) fn blocks(&mut self) {
        self.body(|p| p.block_item(BodyCtx::General));
    }

    /// The items of a body on their own, without the braces: what a
    /// `ReplaceBody` edit or an assistant reply carries.
    pub(super) fn element_items(&mut self) {
        while !self.at_eof() {
            let before = self.pos;
            if !self.block_item(BodyCtx::General) || self.pos == before {
                let message = format!("unexpected {}", describe(self.current()));
                self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, message);
            }
        }
        self.bump();
    }

    /// `column` belongs in `columns`, `tab` in `tabs`, and nothing else does.
    fn check_body_ctx(&mut self, ctx: BodyCtx, word: &str) {
        let span = self.span();
        match (ctx, word) {
            (BodyCtx::General, "column" | "tab") => self.diag(
                DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
                span,
                format!("`{word}` is only valid inside `{word}s {{ … }}`"),
            ),
            (BodyCtx::Columns, "column") | (BodyCtx::Tabs, "tab") | (BodyCtx::General, _) => {}
            (BodyCtx::Columns, _) => self.diag(
                DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
                span,
                "a `columns` body holds only `column { … }` items",
            ),
            (BodyCtx::Tabs, _) => self.diag(
                DiagMeta::SYNTAX_UNEXPECTED_TOKEN,
                span,
                "a `tabs` body holds only `tab \"…\" { … }` items",
            ),
        }
    }

    /// One item of a page, view or element body: a view element (tried first)
    /// or a block-sugar head (`list`, `board`, `section`, `related`, `jobs`,
    /// `columns`, `tabs`, `use`, …). `ctx` says which heads the enclosing body
    /// admits; a misplaced `column` or `tab` is reported but still parsed.
    /// Returns `false` when the current word starts no item.
    fn block_item(&mut self, ctx: BodyCtx) -> bool {
        let word = self.current().text.clone();
        self.check_body_ctx(ctx, &word);
        if self.element_item(&word) {
            return true;
        }
        match word.as_str() {
            "list" => self.sugar(|p| {
                if p.eat_word("from") {
                    p.name("a query");
                    p.query_args();
                } else {
                    p.name("an entity");
                }
                p.id_pin();
                p.options();
            }),
            "board" | "field" => self.sugar(|p| {
                p.name("a name");
                p.id_pin();
                p.options();
            }),
            "section" => self.sugar(|p| {
                p.string("the section label");
                p.id_pin();
                p.blocks();
            }),
            "related" => self.sugar(|p| {
                p.name("the related entity");
                p.id_pin();
                if p.at_word("where") {
                    p.start(K::WhereClause);
                    p.bump();
                    p.expr();
                    p.finish();
                }
                p.options();
            }),
            "jobs" => self.sugar(|p| {
                p.id_pin();
                p.options();
            }),
            "action" => self.sugar(|p| {
                p.string("the action label");
                p.id_pin();
                p.action_target();
                p.options();
            }),
            "stat" => self.sugar(|p| {
                p.string("the stat label");
                p.id_pin();
                if p.eat_word("from") {
                    p.name("a query");
                    p.query_args();
                } else if p.expect_punct("=") {
                    p.expr();
                }
                p.options();
            }),
            "chart" => self.sugar(|p| {
                p.string("the chart label");
                p.id_pin();
                if p.eat_word("from") {
                    p.name("a query");
                    p.query_args();
                } else if p.expect_punct("=") {
                    p.expr();
                }
                p.options();
            }),
            "block" => {
                self.start(K::GenericBlock);
                self.bump();
                self.block_type();
                self.id_pin();
                self.object_lit();
                self.element_gate();
                self.finish();
                true
            }
            "json" => {
                self.start(K::JsonBlock);
                self.bump();
                self.object_lit();
                self.element_gate();
                self.finish();
                true
            }
            _ => false,
        }
    }

    /// The element heads the view grammar adds (valid on pages too).
    fn element_item(&mut self, word: &str) -> bool {
        match word {
            // ── elements (views; also valid on pages) ──
            "card" => self.sugar(|p| {
                p.id_pin();
                p.options();
                p.id_pin();
                p.blocks();
            }),
            "columns" => self.sugar(|p| {
                p.id_pin();
                p.body(|q| q.block_item(BodyCtx::Columns));
            }),
            "column" => self.sugar(|p| {
                p.id_pin();
                p.blocks();
            }),
            "tabs" => self.sugar(|p| {
                p.id_pin();
                p.body(|q| q.block_item(BodyCtx::Tabs));
            }),
            "tab" => self.sugar(|p| {
                p.string("the tab label");
                p.id_pin();
                p.blocks();
            }),
            "text" | "badge" | "image" => self.sugar(|p| {
                p.expr();
                p.id_pin();
                p.options();
                p.id_pin();
            }),
            "link" => self.sugar(|p| {
                p.expr();
                p.expect_word("to");
                p.name("a page");
                p.use_args();
                p.id_pin();
                p.options();
            }),
            "each" => self.sugar(|p| {
                p.name("the loop variable");
                p.expect_word("in");
                p.set_expr();
                p.options();
                p.id_pin();
                p.blocks();
            }),
            "use" => self.sugar(|p| {
                p.name("a view");
                p.use_args();
                p.id_pin();
            }),
            _ => false,
        }
    }

    /// Shared shape of a block-sugar item: a `BlockDecl` node around the head
    /// word, whatever `rest` parses, and an optional trailing `when` gate.
    /// Always returns `true`.
    fn sugar(&mut self, rest: impl FnOnce(&mut Self)) -> bool {
        self.start(K::BlockDecl);
        self.bump();
        rest(self);
        self.element_gate();
        self.finish();
        true
    }

    /// A trailing `when <expr>` on any element.
    fn element_gate(&mut self) {
        if self.at_word("when") {
            self.start(K::ElementGate);
            self.bump();
            self.expr();
            self.finish();
        }
    }

    /// `( <arg>, … )` on a `use` or a `link`: `<name>`, `this`, or
    /// `<param>: <name|this>`. Required; may be empty.
    fn use_args(&mut self) {
        self.start(K::UseArgs);
        if self.expect_punct("(") {
            while !self.at_punct(")") && !self.at_eof() {
                let before = self.pos;
                self.start(K::UseArg);
                if self.at_ident() && self.nth(1).is_punct(":") {
                    self.name("a parameter name");
                    self.bump();
                }
                if self.at_word("this")
                    || self.at_any_word(&["true", "false"])
                    || matches!(
                        self.kind(),
                        TokenKind::Str | TokenKind::Int | TokenKind::Float
                    )
                {
                    self.bump();
                } else {
                    self.name("a name, a literal or `this`");
                }
                self.finish();
                if !self.eat_punct(",") && !self.at_punct(")") {
                    self.expected("`,` or `)`");
                }
                if self.pos == before {
                    self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected an argument");
                }
            }
            self.expect_punct(")");
        }
        self.finish();
    }

    /// `<Entity> [where <expr>] [sort <field> [asc|desc]] [limit <n>]` or
    /// `<query> ( <args> )`.
    fn set_expr(&mut self) {
        self.start(K::SetExpr);
        if self.name("an entity or a query") {
            if self.at_punct("(") {
                self.query_args();
            } else {
                if self.at_word("where") {
                    self.start(K::WhereClause);
                    self.bump();
                    self.expr();
                    self.finish();
                }
                if self.at_word("sort") {
                    self.start(K::OrderClause);
                    self.bump();
                    self.start(K::OrderItem);
                    if self.name("a field") && self.at_any_word(&["asc", "desc"]) {
                        self.bump();
                    }
                    self.finish();
                    self.finish();
                }
                if self.at_word("limit") {
                    self.start(K::LimitClause);
                    self.bump();
                    self.int("a number");
                    self.finish();
                }
            }
        }
        self.finish();
    }

    /// A block type: `ident` or `ident:ident` (the `custom:` prefix).
    fn block_type(&mut self) {
        if !self.at_ident() {
            self.expected("a block type");
            return;
        }
        self.start(K::Name);
        self.bump();
        if self.at_punct(":") && self.nth(1).kind == TokenKind::Ident {
            self.bump();
            self.bump();
        }
        self.finish();
    }

    /// `(<name>: <expr>, …)` after a query reference; optional.
    fn query_args(&mut self) {
        if !self.at_punct("(") {
            return;
        }
        self.start(K::ArgList);
        self.bump();
        while !self.at_punct(")") && !self.at_eof() {
            let before = self.pos;
            self.start(K::Arg);
            if self.name("an argument name") && self.expect_punct(":") {
                self.expr();
            }
            self.finish();
            if !self.eat_punct(",") && !self.at_punct(")") {
                self.expected("`,` or `)`");
            }
            if self.pos == before {
                self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected an argument");
            }
        }
        self.expect_punct(")");
        self.finish();
    }

    /// `event <name>` or `script <name> [inputs (…)]`.
    fn action_target(&mut self) {
        self.start(K::ActionTarget);
        if self.eat_word("event") {
            self.name("an event");
        } else if self.eat_word("script") {
            self.name("a script");
            if self.at_word("inputs") {
                self.bump();
                self.input_list();
            }
        } else {
            self.expected("`event <name>` or `script <name>`");
        }
        self.finish();
    }

    /// `(<name>: <type> <modifier>*, …)`
    fn input_list(&mut self) {
        self.start(K::InputList);
        if self.expect_punct("(") {
            while !self.at_punct(")") && !self.at_eof() {
                let before = self.pos;
                self.start(K::InputDecl);
                if self.name("an input name") && self.expect_punct(":") {
                    self.type_ref(false);
                    while self.at_any_word(&["required", "label", "help"]) {
                        self.bump();
                        if self.kind() == TokenKind::Str {
                            self.bump();
                        }
                    }
                }
                self.finish();
                if !self.eat_punct(",") && !self.at_punct(")") {
                    self.expected("`,` or `)`");
                }
                if self.pos == before {
                    self.bump_error(DiagMeta::SYNTAX_UNEXPECTED_TOKEN, "expected an input");
                }
            }
            self.expect_punct(")");
        }
        self.finish();
    }

    /// Zero or more `<option> <value>` pairs. A `columns` followed by a body
    /// (or a pin) is the next element's head, not this block's option.
    fn options(&mut self) {
        while self.at_any_word(OPTIONS) {
            let word = self.current().text.clone();
            if word == "columns"
                && (self.nth(1).is_punct("{") || self.nth(1).kind == TokenKind::IdPin)
            {
                break;
            }
            self.start(K::BlockArg);
            self.bump();
            match word.as_str() {
                "columns" | "summary" => self.bracket_ident_list("a field"),
                "size" => {
                    self.int("a number");
                }
                "label" | "confirm" | "empty" | "help" => {
                    self.string("a string");
                }
                "visible" | "enabled" => {
                    self.expect_word("when");
                    self.expr();
                }
                "sort" => {
                    self.name("a field");
                    if self.at_any_word(&["asc", "desc"]) {
                        self.bump();
                    }
                }
                "types" => self.bracket_ident_list("a type"),
                "title" | "alt" => self.expr(),
                "colour" => {
                    self.expect_word("by");
                    self.name("`state`, `enum` or `none`");
                }
                "format" => {
                    // `format money USD` carries the currency as a second word.
                    let money = self.at_word("money");
                    if self.name("a format")
                        && money
                        && self.at_ident()
                        && !self.at_any_word(OPTIONS)
                    {
                        self.bump();
                    }
                }
                _ => {
                    // search on|off, updated on|off, layout <ident>, hide <ident>,
                    // sum <field>, state <ident>, kind <ident>, display <ident>,
                    // on <schema>, permission <dotted.id>
                    self.path("a value");
                }
            }
            self.finish();
        }
    }

    /// `nav [ <page slug>, … ]` — the app's navigation order.
    pub(super) fn nav_decl(&mut self) {
        self.start(K::NavDecl);
        self.bump();
        self.bracket_ident_list("a page slug");
        self.finish();
    }

    /// `home <page slug>` — the page the app opens on.
    pub(super) fn home_decl(&mut self) {
        self.start(K::HomeDecl);
        self.bump();
        self.name("a page slug");
        self.finish();
    }

    /// `contribute to <Entity> [when installed <listing>] { block* }` — blocks
    /// an app adds to another entity's detail page, optionally only while the
    /// named Marketplace listing is installed.
    pub(super) fn contribute_decl(&mut self) {
        self.start(K::ContributeDecl);
        self.bump();
        self.expect_word("to");
        self.name("the target entity");
        if self.eat_word("when") {
            self.expect_word("installed");
            self.path("a listing id");
        }
        self.blocks();
        self.finish();
    }

    /// `bridge <Entity> with|from <listing.Entity> via <field> view <view>` —
    /// pairs an entity with one in another listing (`with` for an outgoing
    /// link, `from` for an incoming one) through a link field, rendered by the
    /// named view.
    pub(super) fn bridge_decl(&mut self) {
        self.start(K::BridgeDecl);
        self.bump();
        self.name("the subject entity");
        if !self.eat_word("with") && !self.eat_word("from") {
            self.expected("`with` (outgoing) or `from` (incoming)");
        }
        self.path("the paired listing and entity");
        self.expect_word("via");
        self.name("the link field");
        self.expect_word("view");
        self.name("a view");
        self.finish();
    }
}
