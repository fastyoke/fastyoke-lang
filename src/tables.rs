// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The fixed tables that make the grammar closed.
//!
//! Every `do` verb, every block sugar head and every expression operator
//! comes from a table here; a construct without a row is a compile error,
//! which is what makes "the language has no construct outside its tables"
//! a parse-time guarantee rather than a convention.

/// Where an effect lands in the compiled form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectTarget {
    /// One `transitions[].actions[]` item with this engine action type.
    Action {
        /// The action type the FSM engine's outbox dispatches on.
        action_type: &'static str,
    },
    /// One `primitive_bindings[]` entry with this primitive slug.
    Primitive {
        /// The primitive's slug in the server's primitive registry.
        slug: &'static str,
    },
}

/// One row of the effect table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectRow {
    /// The verb after `do`.
    pub verb: &'static str,
    /// Where it compiles to.
    pub target: EffectTarget,
    /// Whether the verb carries a DAL statement as its payload.
    pub statement_shaped: bool,
}

/// Engine-owned action types that exist in the outbox today.
pub const EXISTING_ACTIONS: &[&str] = &[
    "UPDATE_ENTITY",
    "BATCH_SPAWN",
    "ALGORITHM_EXECUTE",
    "WASM_EXECUTE",
    "WEBHOOK",
    "INVENTORY_RECEIPT",
];

/// Action types the language introduces on top of [`EXISTING_ACTIONS`].
/// `LEDGER_APPEND` is `DAL_EXEC` over an insert into a
/// ledger-kind entity and is listed for the reference only.
pub const NEW_ACTIONS: &[&str] = &["DAL_EXEC", "ROLLUP_RECOMPUTE", "LEDGER_APPEND", "INFER"];

/// The seven registered primitives.
pub const PRIMITIVES: &[&str] = &[
    "fastyoke.notifier",
    "fastyoke.scheduler",
    "fastyoke.cross_entity_transition",
    "fastyoke.record_spawner",
    "fastyoke.field_mutator",
    "fastyoke.field_compute",
    "fastyoke.aggregator",
];

/// The `using sdk` grant words and the extension scopes each one adds: the
/// sandbox boundary as a grammar rule. The server's extension manifest
/// derives `required_scopes` from this table, never by hand.
pub const SDK_GRANTS: &[(&str, &[&str])] = &[
    ("read", &["data:read", "workflow:read"]),
    ("write", &["data:write"]),
    ("fsm", &["workflow:execute"]),
    ("files", &["files:read", "files:write"]),
    ("forms", &["forms:read", "forms:write"]),
];

/// The scopes a `using sdk` grant list resolves to, in table order, each
/// once; `read` is implied by every other word.
#[must_use]
pub fn sdk_scopes(words: &[&str]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let implied_read = !words.is_empty();
    for (word, scopes) in SDK_GRANTS {
        if (implied_read && *word == "read") || words.contains(word) {
            for scope in *scopes {
                if !out.contains(scope) {
                    out.push(scope);
                }
            }
        }
    }
    out
}

/// The effect table: effects are the engine's vocabulary, so every `do`
/// verb maps to exactly one engine action type or primitive.
pub const EFFECTS: &[EffectRow] = &[
    EffectRow {
        verb: "append",
        target: EffectTarget::Action {
            action_type: "DAL_EXEC",
        },
        statement_shaped: true,
    },
    EffectRow {
        verb: "update",
        target: EffectTarget::Action {
            action_type: "DAL_EXEC",
        },
        statement_shaped: true,
    },
    EffectRow {
        verb: "delete",
        target: EffectTarget::Action {
            action_type: "DAL_EXEC",
        },
        statement_shaped: true,
    },
    EffectRow {
        verb: "transition",
        target: EffectTarget::Action {
            action_type: "DAL_EXEC",
        },
        statement_shaped: true,
    },
    EffectRow {
        verb: "spawn",
        target: EffectTarget::Action {
            action_type: "BATCH_SPAWN",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "webhook",
        target: EffectTarget::Action {
            action_type: "WEBHOOK",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "run",
        target: EffectTarget::Action {
            action_type: "WASM_EXECUTE",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "algorithm",
        target: EffectTarget::Action {
            action_type: "ALGORITHM_EXECUTE",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "recompute",
        target: EffectTarget::Action {
            action_type: "ROLLUP_RECOMPUTE",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "notify",
        target: EffectTarget::Primitive {
            slug: "fastyoke.notifier",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "schedule",
        target: EffectTarget::Primitive {
            slug: "fastyoke.scheduler",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "infer",
        target: EffectTarget::Action {
            action_type: "INFER",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "classify",
        target: EffectTarget::Action {
            action_type: "INFER",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "extract",
        target: EffectTarget::Action {
            action_type: "INFER",
        },
        statement_shaped: false,
    },
    EffectRow {
        verb: "summarize",
        target: EffectTarget::Action {
            action_type: "INFER",
        },
        statement_shaped: false,
    },
];

/// `classify`, `extract`, and `summarize`. Each compiles to the same
/// `INFER` action as `infer`. The prompt string stays on `do infer`.
pub const NAMED_INFER_VERBS: &[&str] = &["classify", "extract", "summarize"];

/// Whether `verb` is one of [`NAMED_INFER_VERBS`].
#[must_use]
pub fn is_named_infer(verb: &str) -> bool {
    NAMED_INFER_VERBS.contains(&verb)
}

/// Look up an effect verb.
#[must_use]
pub fn effect(verb: &str) -> Option<&'static EffectRow> {
    EFFECTS.iter().find(|row| row.verb == verb)
}

/// Where a block may be rendered, matching the two runtime renderers of the
/// web client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// List and landing pages (the workspace block renderer).
    List,
    /// Detail templates (the entity detail renderer).
    Detail,
    /// Either.
    Both,
}

/// The value shape of a block option or a sugar's subject (the visual
/// builder's property schema, see [`crate::schema`]). The inspector
/// switches on this and nothing else, so a new control means a new kind
/// here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    /// A quoted string.
    Str,
    /// An integer.
    Num,
    /// `on | off`.
    Bool,
    /// One of a closed word list.
    Enum(&'static [&'static str]),
    /// An identifier the language does not close (the renderer's registry is the authority).
    Word,
    /// A JSONLogic-compiled expression (`when <expr>`).
    Expr,
    /// A browser-evaluated value expression (`text <expr>`, `card title <expr>`).
    Value,
    /// A set-valued expression (reserved for view elements).
    SetExpr,
    /// One field name of the subject entity.
    FieldRef,
    /// `[field, …]`.
    FieldList,
    /// An entity name.
    EntityRef,
    /// A page slug.
    PageRef,
    /// A view name.
    ViewRef,
    /// A query name (with its `(args)`).
    QueryRef,
    /// A workflow event name.
    EventRef,
    /// A workflow (board) name.
    SchemaRef,
    /// A dotted permission id.
    Permission,
    /// A script's `inputs (…)` list.
    Inputs,
    /// An arbitrary JSON literal.
    Json,
    /// `<field> [asc | desc]` — one word writing a field key and a direction key.
    Sort,
}

impl PropKind {
    /// The schema's spelling of the kind (a property spec's `kind`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Str => "string",
            Self::Num => "number",
            Self::Bool => "boolean",
            Self::Enum(_) => "enum",
            Self::Word => "word",
            Self::Expr => "expr",
            Self::Value => "value",
            Self::SetExpr => "set-expr",
            Self::FieldRef => "field-ref",
            Self::FieldList => "field-list",
            Self::EntityRef => "entity-ref",
            Self::PageRef => "page-ref",
            Self::ViewRef => "view-ref",
            Self::QueryRef => "query-ref",
            Self::EventRef => "event-ref",
            Self::SchemaRef => "schema-ref",
            Self::Permission => "permission",
            Self::Inputs => "inputs",
            Self::Json => "json",
            Self::Sort => "sort",
        }
    }

    /// The value's shape as the reference shows it.
    #[must_use]
    pub fn shape(self) -> String {
        match self {
            Self::Str => "\"…\"".to_owned(),
            Self::Num => "n".to_owned(),
            Self::Bool => "on | off".to_owned(),
            Self::Enum(words) => words.join(" | "),
            Self::Word => "word".to_owned(),
            Self::Expr => "when expr".to_owned(),
            Self::Value | Self::SetExpr => "expr".to_owned(),
            Self::FieldRef => "field".to_owned(),
            Self::FieldList => "[field, …]".to_owned(),
            Self::EntityRef => "Entity".to_owned(),
            Self::PageRef => "page".to_owned(),
            Self::ViewRef => "view".to_owned(),
            Self::QueryRef => "query(args)".to_owned(),
            Self::EventRef => "event".to_owned(),
            Self::SchemaRef => "schema".to_owned(),
            Self::Permission => "dotted.id".to_owned(),
            Self::Inputs => "(name: type, …)".to_owned(),
            Self::Json => "{ … }".to_owned(),
            Self::Sort => "field [asc | desc]".to_owned(),
        }
    }
}

/// The shape of a container slot (an element spec's `slots` entry in the
/// property schema).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotShape {
    /// One array of child elements (`children`).
    Array,
    /// An array of arrays (`columns`).
    Array2d,
    /// An array of `{ label, children }` (`tabs`).
    Tabs,
}

impl SlotShape {
    /// The schema's spelling.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Array => "array",
            Self::Array2d => "array2d",
            Self::Tabs => "tabs",
        }
    }
}

/// A sugar head's positional argument and the config key it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subject {
    /// The value's shape.
    pub kind: PropKind,
    /// The config key the subject writes.
    pub config_key: &'static str,
}

/// One block sugar head and the config keys it can express. A block whose
/// config uses keys outside `keys` decompiles to the generic `block` form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockSugar {
    /// The head word inside a `page { … }` body.
    pub keyword: &'static str,
    /// The compiled block `type`.
    pub block_type: &'static str,
    /// Where the block renders.
    pub placement: Placement,
    /// Config keys the sugar covers.
    pub keys: &'static [&'static str],
    /// The positional argument after the head, when the head takes one.
    pub subject: Option<Subject>,
    /// The option words the head accepts, in the canonical print order
    /// (the decompiler's; `decompile::tests` pins it).
    pub options: &'static [&'static str],
    /// The container slots the head's body fills.
    pub slots: &'static [(&'static str, SlotShape)],
    /// One line for the schema and the reference.
    pub doc: &'static str,
}

/// The block sugar table. Every block has a generic form
/// (`block <type> { … }`); a row here gives a block type its sugar head.
pub const BLOCK_SUGAR: &[BlockSugar] = &[
    BlockSugar {
        keyword: "list",
        block_type: "entity_list",
        placement: Placement::List,
        keys: &[
            "entity_name",
            "columns",
            "label",
            "page_size",
            "enable_search",
            "default_sort_field",
            "default_sort_dir",
            "layout",
            "fixed_filter",
            "base_filters",
            "link_columns",
            "query",
            "args",
            "visible_when",
        ],
        subject: Some(Subject {
            kind: PropKind::EntityRef,
            config_key: "entity_name",
        }),
        options: &["columns", "label", "size", "search", "sort", "layout"],
        slots: &[],
        doc: "A table of an entity's records, or of a query's rows (`list from <query>`).",
    },
    BlockSugar {
        keyword: "board",
        block_type: "job_list",
        placement: Placement::List,
        keys: &[
            "schema_id",
            "schema_name",
            "label",
            "summary_fields",
            "exclude_terminal",
            "page_size",
            "layout",
            "visible_when",
        ],
        subject: Some(Subject {
            kind: PropKind::SchemaRef,
            config_key: "schema_name",
        }),
        options: &["summary", "label", "hide", "size", "layout"],
        slots: &[],
        doc: "A workflow's jobs, grouped by state.",
    },
    BlockSugar {
        keyword: "section",
        block_type: "section",
        placement: Placement::Detail,
        keys: &["label", "children", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Str,
            config_key: "label",
        }),
        options: &[],
        slots: &[("children", SlotShape::Array)],
        doc: "A labelled group of detail blocks.",
    },
    BlockSugar {
        keyword: "field",
        block_type: "entity_field",
        placement: Placement::Both,
        keys: &["field_key", "label", "display_type", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::FieldRef,
            config_key: "field_key",
        }),
        options: &["label", "display"],
        slots: &[],
        doc: "One field of the record.",
    },
    BlockSugar {
        keyword: "related",
        block_type: "entity_related_list",
        placement: Placement::Detail,
        keys: &[
            "related_entity_name",
            "filter_field",
            "source_field",
            "columns",
            "label",
            "sum_field",
            "job_state",
            "empty_message",
            "sort_field",
            "sort_dir",
            "query",
            "args",
            "visible_when",
        ],
        subject: Some(Subject {
            kind: PropKind::EntityRef,
            config_key: "related_entity_name",
        }),
        options: &["columns", "label", "sum", "state", "empty", "sort"],
        slots: &[],
        doc: "Records of another entity that point at this one (`where <field> = this`).",
    },
    BlockSugar {
        keyword: "jobs",
        block_type: "entity_job_list",
        placement: Placement::Detail,
        keys: &["schema_id", "label", "summary_fields", "show_updated_at", "visible_when"],
        subject: None,
        options: &["label", "summary", "updated"],
        slots: &[],
        doc: "The record's jobs.",
    },
    BlockSugar {
        keyword: "action",
        block_type: "action_button",
        placement: Placement::Both,
        keys: &[
            "label",
            "schema_id",
            "schema_name",
            "event_type",
            "action",
            "inputs",
            "confirm",
            "help",
            "requires_permission",
            "visible_when",
            "enabled_when",
        ],
        subject: Some(Subject {
            kind: PropKind::Str,
            config_key: "label",
        }),
        options: &["on", "confirm", "help", "permission", "visible", "enabled"],
        slots: &[],
        doc: "A button that fires a workflow event or runs a script.",
    },
    BlockSugar {
        keyword: "stat",
        block_type: "stat",
        placement: Placement::Both,
        keys: &["label", "query", "args", "value", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Str,
            config_key: "label",
        }),
        options: &[],
        slots: &[],
        doc: "One number: an aggregate expression or a query's single value.",
    },
    BlockSugar {
        keyword: "chart",
        block_type: "chart",
        placement: Placement::Both,
        keys: &["label", "query", "args", "kind", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Str,
            config_key: "label",
        }),
        options: &["kind"],
        slots: &[],
        doc: "A chart over an aggregate expression or a query.",
    },
    // ── view elements; every one takes a trailing `when` ──
    BlockSugar {
        keyword: "card",
        block_type: "card",
        placement: Placement::Both,
        keys: &["title", "children", "visible_when"],
        subject: None,
        options: &["title"],
        slots: &[("children", SlotShape::Array)],
        doc: "A card with an optional title expression around its children.",
    },
    BlockSugar {
        keyword: "columns",
        block_type: "columns",
        placement: Placement::Both,
        keys: &["columns", "visible_when"],
        subject: None,
        options: &[],
        slots: &[("columns", SlotShape::Array2d)],
        doc: "Side-by-side columns, each a `column { … }` of elements.",
    },
    BlockSugar {
        keyword: "tabs",
        block_type: "tabs",
        placement: Placement::Both,
        keys: &["tabs", "visible_when"],
        subject: None,
        options: &[],
        slots: &[("tabs", SlotShape::Tabs)],
        doc: "Tabs, each a `tab \"…\" { … }` of elements.",
    },
    BlockSugar {
        keyword: "text",
        block_type: "text",
        placement: Placement::Both,
        keys: &["value", "style", "format", "currency", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Value,
            config_key: "value",
        }),
        options: &["style", "format"],
        slots: &[],
        doc: "A value expression rendered as text.",
    },
    BlockSugar {
        keyword: "badge",
        block_type: "badge",
        placement: Placement::Both,
        keys: &["value", "colour_by", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Value,
            config_key: "value",
        }),
        options: &["colour"],
        slots: &[],
        doc: "A value expression rendered as a coloured badge.",
    },
    BlockSugar {
        keyword: "image",
        block_type: "image",
        placement: Placement::Both,
        keys: &["src", "alt", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Value,
            config_key: "src",
        }),
        options: &["alt"],
        slots: &[],
        doc: "An image whose source is a value expression.",
    },
    BlockSugar {
        keyword: "link",
        block_type: "link",
        placement: Placement::Both,
        keys: &["label", "page", "record", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::Value,
            config_key: "label",
        }),
        options: &[],
        slots: &[],
        doc: "A link to a page, with the record it opens (`link <label> to <page> (<record>)`).",
    },
    BlockSugar {
        keyword: "each",
        block_type: "each",
        placement: Placement::Both,
        keys: &[
            "var",
            "source",
            "query",
            "args",
            "layout",
            "columns",
            "param_paths",
            "children",
            "visible_when",
        ],
        subject: Some(Subject {
            kind: PropKind::Word,
            config_key: "var",
        }),
        options: &["layout", "columns"],
        slots: &[("children", SlotShape::Array)],
        doc: "The children once per row of a set the server resolves (`each <var> in <Entity where …> { … }`).",
    },
    BlockSugar {
        keyword: "use",
        block_type: "view",
        placement: Placement::Both,
        keys: &["view", "args", "visible_when"],
        subject: Some(Subject {
            kind: PropKind::ViewRef,
            config_key: "view",
        }),
        options: &[],
        slots: &[],
        doc: "A view mounted with its arguments (`use <view> (<args>)`).",
    },
];

/// One `<option> <value>` pair a sugar block may carry after its subject
/// (the parser's option vocabulary; `emit::page` maps each to its keys).
/// A word may have several rows when its config keys differ by head
/// (`sort`); [`block_option`] finds the row for a head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockOption {
    /// The option word.
    pub word: &'static str,
    /// The value's shape.
    pub kind: PropKind,
    /// The config key (or keys, for `sort`) it writes.
    pub config_keys: &'static [&'static str],
    /// The sugar heads that accept it (empty: reserved, accepted by none).
    pub heads: &'static [&'static str],
    /// One line for the schema and the reference.
    pub doc: &'static str,
}

/// The block option table.
pub const BLOCK_OPTIONS: &[BlockOption] = &[
    BlockOption {
        word: "columns",
        kind: PropKind::FieldList,
        config_keys: &["columns"],
        heads: &["list", "related", "each"],
        doc: "The fields shown as columns.",
    },
    BlockOption {
        word: "label",
        kind: PropKind::Str,
        config_keys: &["label"],
        heads: &["list", "board", "field", "related", "jobs"],
        doc: "The heading shown over the block.",
    },
    BlockOption {
        word: "size",
        kind: PropKind::Num,
        config_keys: &["page_size"],
        heads: &["list", "board"],
        doc: "Rows per page.",
    },
    BlockOption {
        word: "search",
        kind: PropKind::Bool,
        config_keys: &["enable_search"],
        heads: &["list"],
        doc: "Whether a search box is shown.",
    },
    BlockOption {
        word: "sort",
        kind: PropKind::Sort,
        config_keys: &["default_sort_field", "default_sort_dir"],
        heads: &["list"],
        doc: "The default ordering.",
    },
    BlockOption {
        word: "sort",
        kind: PropKind::Sort,
        config_keys: &["sort_field", "sort_dir"],
        heads: &["related"],
        doc: "The default ordering.",
    },
    BlockOption {
        word: "layout",
        kind: PropKind::Word,
        config_keys: &["layout"],
        heads: &["list", "board", "each"],
        doc: "How the rows are laid out.",
    },
    BlockOption {
        word: "summary",
        kind: PropKind::FieldList,
        config_keys: &["summary_fields"],
        heads: &["board", "jobs"],
        doc: "The payload fields shown on each job card.",
    },
    BlockOption {
        word: "hide",
        kind: PropKind::Enum(&["terminal"]),
        config_keys: &["exclude_terminal"],
        heads: &["board"],
        doc: "`hide terminal` leaves finished jobs off the board.",
    },
    BlockOption {
        word: "display",
        kind: PropKind::Word,
        config_keys: &["display_type"],
        heads: &["field"],
        doc: "How the value is rendered.",
    },
    BlockOption {
        word: "updated",
        kind: PropKind::Bool,
        config_keys: &["show_updated_at"],
        heads: &["jobs"],
        doc: "Whether each job shows when it last changed.",
    },
    BlockOption {
        word: "sum",
        kind: PropKind::FieldRef,
        config_keys: &["sum_field"],
        heads: &["related"],
        doc: "A field totalled under the list.",
    },
    BlockOption {
        word: "state",
        kind: PropKind::Word,
        config_keys: &["job_state"],
        heads: &["related"],
        doc: "Only records whose job is in this state.",
    },
    BlockOption {
        word: "empty",
        kind: PropKind::Str,
        config_keys: &["empty_message"],
        heads: &["related"],
        doc: "The text shown when there are no records.",
    },
    BlockOption {
        word: "kind",
        kind: PropKind::Word,
        config_keys: &["kind"],
        heads: &["chart"],
        doc: "The chart type.",
    },
    BlockOption {
        word: "confirm",
        kind: PropKind::Str,
        config_keys: &["confirm"],
        heads: &["action"],
        doc: "A confirmation asked before the action runs.",
    },
    BlockOption {
        word: "help",
        kind: PropKind::Str,
        config_keys: &["help"],
        heads: &["action"],
        doc: "Help text shown beside the button.",
    },
    BlockOption {
        word: "on",
        kind: PropKind::SchemaRef,
        config_keys: &["schema_name"],
        heads: &["action"],
        doc: "The workflow the event fires on (else the block binds by an empty `schema_id`).",
    },
    BlockOption {
        word: "permission",
        kind: PropKind::Permission,
        config_keys: &["requires_permission"],
        heads: &["action"],
        doc: "The permission a user needs to see the button.",
    },
    BlockOption {
        word: "visible",
        kind: PropKind::Expr,
        config_keys: &["visible_when"],
        heads: &["action"],
        doc: "A browser-evaluated gate on showing the button.",
    },
    BlockOption {
        word: "enabled",
        kind: PropKind::Expr,
        config_keys: &["enabled_when"],
        heads: &["action"],
        doc: "A browser-evaluated gate on enabling the button.",
    },
    BlockOption {
        word: "types",
        kind: PropKind::FieldList,
        config_keys: &["types"],
        heads: &[],
        doc: "Reserved for forms.",
    },
    // ── element options (views) ──
    BlockOption {
        word: "style",
        kind: PropKind::Enum(&["heading", "muted", "mono", "strong"]),
        config_keys: &["style"],
        heads: &["text"],
        doc: "How the text is styled.",
    },
    BlockOption {
        word: "format",
        kind: PropKind::Word,
        config_keys: &["format", "currency"],
        heads: &["text"],
        doc: "How the value is formatted (`money USD`, `date`, `datetime`, `relative`, `percent`, `number`).",
    },
    BlockOption {
        word: "colour",
        kind: PropKind::Enum(&["state", "enum", "none"]),
        config_keys: &["colour_by"],
        heads: &["badge"],
        doc: "`colour by state` tints the badge by the workflow state; `by enum` by the value.",
    },
    BlockOption {
        word: "alt",
        kind: PropKind::Value,
        config_keys: &["alt"],
        heads: &["image"],
        doc: "The image's alternative text, a value expression.",
    },
    BlockOption {
        word: "title",
        kind: PropKind::Value,
        config_keys: &["title"],
        heads: &["card"],
        doc: "The card's title, a value expression.",
    },
];

/// Look up a block sugar head.
#[must_use]
pub fn block_sugar(keyword: &str) -> Option<&'static BlockSugar> {
    BLOCK_SUGAR.iter().find(|row| row.keyword == keyword)
}

/// The option row for `word` on `head`.
#[must_use]
pub fn block_option(word: &str, head: &str) -> Option<&'static BlockOption> {
    BLOCK_OPTIONS
        .iter()
        .find(|row| row.word == word && row.heads.contains(&head))
}

/// The option rows `head` accepts, in its canonical print order.
pub fn block_options(head: &str) -> impl Iterator<Item = &'static BlockOption> + '_ {
    block_sugar(head)
        .map(|row| row.options)
        .unwrap_or_default()
        .iter()
        .filter_map(move |word| block_option(word, head))
}

/// Block types observed in the shipped layouts and the two renderers as of
/// 2026-09-17, plus the two generic blocks the language introduces (`stat`,
/// `chart`). A hand-kept list, not a generated registry.
pub const KNOWN_BLOCK_TYPES: &[&str] = &[
    "action_button",
    "availability_calendar",
    "badge",
    "booking_portal_link",
    "calendar",
    "captable_overview",
    "captable_table",
    "card",
    "chart",
    "client_portal_settings",
    "columns",
    "data_grid",
    "document_viewer",
    "each",
    "entity_card",
    "entity_field",
    "entity_job_list",
    "entity_list",
    "entity_notes",
    "entity_ref",
    "entity_related_list",
    "export_button",
    "external_launch",
    "fleet_map",
    "foresight_sim",
    "form",
    "form_field",
    "fsm_dashboard",
    "heading",
    "image",
    "job_list",
    "line_item_editor",
    "link",
    "location_picker",
    "paragraph",
    "payroll_review",
    "pos_dashboard",
    "pos_inventory_settings",
    "pos_locations",
    "pos_loyalty_program",
    "pos_print_feed",
    "pos_processing",
    "pos_tax_config",
    "pos_transfers",
    "record_compare",
    "review_due_badge",
    "roster_grid",
    "route_map",
    "section",
    "selected_record",
    "service_report",
    "shift_claims",
    "shift_time_setup",
    "signature_view",
    "split_pane",
    "staff_access",
    "stat",
    "stat_strip",
    "tab_container",
    "tabs",
    "template_updates",
    "text",
    "timeline",
    "turn_by_turn",
    "view",
    "workflow_overview",
    "xero_payroll",
];

/// One row of the lexicon, which holds the language to one word per concept:
/// the keyword is the canonical noun in the grammar, the compiled field's
/// description, the canvas label and the rule id family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexiconRow {
    /// The keyword(s) as written in source.
    pub keywords: &'static str,
    /// What the keyword names.
    pub concept: &'static str,
    /// Where it lands in the compiled form.
    pub compiled: &'static str,
    /// The canvas label.
    pub canvas: &'static str,
    /// The ruleset's rule id family.
    pub rules: &'static str,
}

/// The lexicon, in the order a source reads.
pub const LEXICON: &[LexiconRow] = &[
    LexiconRow {
        keywords: "app",
        concept: "the Yoke",
        compiled: "meta, branding, tier",
        canvas: "App",
        rules: "meta/*",
    },
    LexiconRow {
        keywords: "catalog",
        concept: "the marketplace listing metadata",
        compiled: "catalog",
        canvas: "Catalog",
        rules: "meta/*",
    },
    LexiconRow {
        keywords: "recipe",
        concept: "the vertical recipe an app was scaffolded from",
        compiled: "recipe",
        canvas: "Recipe",
        rules: "meta/*",
    },
    LexiconRow {
        keywords: "entity",
        concept: "a record kind",
        compiled: "entities[]",
        canvas: "Entity",
        rules: "entity/*",
    },
    LexiconRow {
        keywords: "<name>: <type>",
        concept: "a typed attribute",
        compiled: "entities[].fields[]",
        canvas: "Field",
        rules: "entity/*",
    },
    LexiconRow {
        keywords: "ref",
        concept: "a relationship",
        compiled: "entities[].fields[] (type relationship, entity, on_delete)",
        canvas: "Relationship",
        rules: "entity/*",
    },
    LexiconRow {
        keywords: "ledger, rollup",
        concept: "storage archetypes",
        compiled: "entities[].kind, entities[].rollup",
        canvas: "Ledger, Rollup",
        rules: "entity/*",
    },
    LexiconRow {
        keywords: "workflow",
        concept: "a board (the entity's FSM)",
        compiled: "boards[]",
        canvas: "Workflow",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "initial, states, terminal, guarantee, idempotency, enforce actors",
        concept: "states, the optional spine, the optional key, and whether `by` lists are enforced",
        compiled: "boards[].states[], boards[].terminal_states, boards[].guarantee, boards[].idempotency, boards[].enforce_actors",
        canvas: "State",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "<event>: A -> B [aside] [by] [idempotency]",
        concept: "a transition",
        compiled: "boards[].transitions[], transitions[].aside, transitions[].actors, transitions[].idempotency",
        canvas: "Transition",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "invariant",
        concept: "a contract over the record",
        compiled: "entities[].invariants[], boards[].invariants[]",
        canvas: "Invariant",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "state, color, sla",
        concept: "a state's lane colour and escalation timer",
        compiled: "boards[].states[].color, boards[].states[].sla",
        canvas: "State",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "signature",
        concept: "an edge the operator must sign",
        compiled: "transitions[].requires_signature",
        canvas: "Transition",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "requires, when, guard",
        concept: "guard sugar and expression",
        compiled: "transitions[].guard",
        canvas: "Guard",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "do",
        concept: "a pipeline effect",
        compiled: "transitions[].actions[] or primitive_bindings[]",
        canvas: "Effect",
        rules: "effect/*",
    },
    LexiconRow {
        keywords: "page, list, detail, custom",
        concept: "a page and its kind",
        compiled: "pages[]",
        canvas: "Page",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "block",
        concept: "a layout block",
        compiled: "pages[].blocks[]",
        canvas: "Block",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "action",
        concept: "an action button",
        compiled: "blocks[] (type action_button)",
        canvas: "Action",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "nav, home",
        concept: "navigation",
        compiled: "navigation, home",
        canvas: "Navigation",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "contribute",
        concept: "a surface contribution",
        compiled: "contributions[]",
        canvas: "Contribution",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "bridge",
        concept: "a cross-app bridge",
        compiled: "bridges[]",
        canvas: "Bridge",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "seed",
        concept: "demo or starter data",
        compiled: "seed",
        canvas: "Seed",
        rules: "seed/*",
    },
    LexiconRow {
        keywords: "rule",
        concept: "a named predicate or decision table",
        compiled: "rules[]",
        canvas: "Rule",
        rules: "fsm/*",
    },
    LexiconRow {
        keywords: "script",
        concept: "JavaScript in the sandbox",
        compiled: "scripts[]",
        canvas: "Script",
        rules: "effect/*",
    },
    LexiconRow {
        keywords: "using",
        concept: "a script's data-access grant",
        compiled: "scripts[].grants",
        canvas: "Grant",
        rules: "effect/*",
    },
    LexiconRow {
        keywords: "use",
        concept: "an installed extension",
        compiled: "extensions[]",
        canvas: "Extension",
        rules: "page/*",
    },
    LexiconRow {
        keywords: "use package",
        concept: "a versioned package dependency, recorded and not inlined",
        compiled: "dependencies[]",
        canvas: "Package",
        rules: "package/*",
    },
    LexiconRow {
        keywords: "data",
        concept: "import and export hints",
        compiled: "data_io",
        canvas: "Data",
        rules: "entity/*",
    },
    LexiconRow {
        keywords: "query, select",
        concept: "a named, tenant-scoped statement",
        compiled: "queries[] (a DAL Stmt as JSON)",
        canvas: "Query",
        rules: "query/*",
    },
];

/// The `JSONLogic` operator allowlist, copied from the server's
/// `KNOWN_JSONLOGIC_OPERATORS`. A server test asserts the two lists are
/// equal.
pub const JSONLOGIC_OPS: &[&str] = &[
    "==",
    "!=",
    "===",
    "!==",
    "!",
    "!!",
    "<",
    "<=",
    ">",
    ">=",
    "+",
    "-",
    "*",
    "/",
    "%",
    "max",
    "min",
    "merge",
    "in",
    "cat",
    "substr",
    "log",
    "var",
    "missing",
    "missing_some",
    "if",
    "?:",
    "or",
    "and",
    "map",
    "filter",
    "reduce",
    "all",
    "some",
    "none",
];

/// DAL `BinOpKind` variants, as the kernel's DAL syntax tree names them.
pub const DAL_BIN_OPS: &[&str] = &[
    "Eq", "Ne", "Lt", "Le", "Gt", "Ge", "And", "Or", "In", "NotIn", "Like",
];

/// DAL `UnaryOpKind` variants.
pub const DAL_UNARY_OPS: &[&str] = &["Not", "IsNull", "IsNotNull"];

/// DAL `FuncKind` variants.
pub const DAL_FUNCS: &[&str] = &["Lower", "Upper", "Coalesce", "Length", "Substr"];

/// DAL `AggFn` variants.
pub const DAL_AGGS: &[&str] = &["Count", "Sum", "Avg", "Min", "Max"];

/// The most aggregate comparisons one guard may hold. Mirrors the engine's
/// `fastyoke_fsm::core::MAX_RELATED_CLAUSES` (the hub tests they agree;
/// this crate doesn't depend on the engine).
pub const MAX_RELATED_CLAUSES: usize = 8;

/// DAL built-in sources: the language word and the `BuiltInTable` variant.
pub const DAL_BUILTINS: &[(&str, &str)] = &[
    ("jobs", "Jobs"),
    ("event_log", "EventLog"),
    ("fsm_schemas", "FsmSchemas"),
    ("gl_journal_entries", "GlJournalEntries"),
    ("gl_journal_lines", "GlJournalLines"),
    ("inventory_movements", "InventoryMovements"),
    ("inventory_stock", "InventoryStock"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keywords;
    use std::collections::BTreeSet;

    #[test]
    fn every_option_word_a_head_lists_has_a_row_for_that_head_and_back() {
        for sugar in BLOCK_SUGAR {
            for word in sugar.options {
                let row = block_option(word, sugar.keyword);
                assert!(
                    row.is_some(),
                    "`{}` lists `{word}` but no option row names it",
                    sugar.keyword
                );
                let row = row.map(|r| r.config_keys).unwrap_or_default();
                for key in row {
                    assert!(
                        sugar.keys.contains(key),
                        "`{word}` on `{}` writes `{key}`, which the sugar's keys omit",
                        sugar.keyword
                    );
                }
            }
            let listed: BTreeSet<&str> = sugar.options.iter().copied().collect();
            assert_eq!(
                listed.len(),
                sugar.options.len(),
                "`{}` lists an option twice",
                sugar.keyword
            );
        }
        for option in BLOCK_OPTIONS {
            for head in option.heads {
                let sugar = block_sugar(head);
                assert!(
                    sugar.is_some_and(|s| s.options.contains(&option.word)),
                    "`{}` names `{head}` but the head's options omit it",
                    option.word
                );
            }
            assert!(
                !option.config_keys.is_empty(),
                "`{}` writes no key",
                option.word
            );
            assert_eq!(
                option.config_keys.len() > 1,
                option.kind == PropKind::Sort || option.word == "format",
                "only `sort` and `format` write two keys"
            );
        }
        // A word has at most one row per head.
        for option in BLOCK_OPTIONS {
            for head in option.heads {
                let rows = BLOCK_OPTIONS
                    .iter()
                    .filter(|o| o.word == option.word && o.heads.contains(head))
                    .count();
                assert_eq!(rows, 1, "`{}` has {rows} rows for `{head}`", option.word);
            }
        }
    }

    #[test]
    fn every_subject_writes_a_key_of_its_sugar() {
        for sugar in BLOCK_SUGAR {
            if let Some(subject) = sugar.subject {
                assert!(
                    sugar.keys.contains(&subject.config_key),
                    "`{}`'s subject writes `{}`, which its keys omit",
                    sugar.keyword,
                    subject.config_key
                );
            }
        }
    }

    #[test]
    fn effect_verbs_are_unique_contextual_words() {
        let set: BTreeSet<&str> = EFFECTS.iter().map(|r| r.verb).collect();
        assert_eq!(set.len(), EFFECTS.len(), "duplicate effect verb");
        for row in EFFECTS {
            assert!(
                keywords::is_contextual(row.verb) && !keywords::is_reserved(row.verb),
                "{} must be a contextual word",
                row.verb
            );
        }
    }

    #[test]
    fn every_effect_target_is_a_known_action_or_primitive() {
        for row in EFFECTS {
            match row.target {
                EffectTarget::Action { action_type } => assert!(
                    EXISTING_ACTIONS.contains(&action_type) || NEW_ACTIONS.contains(&action_type),
                    "{} targets unknown action {action_type}",
                    row.verb
                ),
                EffectTarget::Primitive { slug } => assert!(
                    PRIMITIVES.contains(&slug),
                    "{} targets unknown primitive {slug}",
                    row.verb
                ),
            }
        }
    }

    #[test]
    fn statement_shaped_effects_compile_to_dal_exec() {
        for row in EFFECTS.iter().filter(|r| r.statement_shaped) {
            assert_eq!(
                row.target,
                EffectTarget::Action {
                    action_type: "DAL_EXEC"
                },
                "{} is statement-shaped",
                row.verb
            );
        }
    }

    #[test]
    fn block_sugar_types_are_known_and_heads_are_contextual() {
        let heads: BTreeSet<&str> = BLOCK_SUGAR.iter().map(|r| r.keyword).collect();
        assert_eq!(heads.len(), BLOCK_SUGAR.len(), "duplicate sugar head");
        for row in BLOCK_SUGAR {
            assert!(
                KNOWN_BLOCK_TYPES.contains(&row.block_type),
                "{} → unknown block type {}",
                row.keyword,
                row.block_type
            );
            assert!(
                keywords::is_contextual(row.keyword) || row.keyword == "use",
                "{} must be contextual",
                row.keyword
            );
            assert!(!row.keys.is_empty(), "{} has no keys", row.keyword);
        }
    }

    #[test]
    fn known_block_types_are_sorted_and_unique() {
        let mut sorted = KNOWN_BLOCK_TYPES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, KNOWN_BLOCK_TYPES);
    }

    #[test]
    fn operator_sets_are_unique() {
        for (name, list) in [
            ("JSONLOGIC_OPS", JSONLOGIC_OPS),
            ("DAL_BIN_OPS", DAL_BIN_OPS),
            ("DAL_UNARY_OPS", DAL_UNARY_OPS),
            ("DAL_FUNCS", DAL_FUNCS),
            ("DAL_AGGS", DAL_AGGS),
        ] {
            let set: BTreeSet<&str> = list.iter().copied().collect();
            assert_eq!(set.len(), list.len(), "{name} has duplicates");
        }
        assert_eq!(JSONLOGIC_OPS.len(), 35, "hub list has 35 operators");
    }

    #[test]
    fn lookups_find_rows() {
        assert!(effect("append").is_some_and(|r| r.statement_shaped));
        assert!(effect("frobnicate").is_none());
        assert!(block_sugar("related").is_some_and(|b| b.placement == Placement::Detail));
        assert!(block_sugar("heading").is_none());
    }
}
