// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! The compiled form: a typed mirror of `YokeDoc`, the JSON document the
//! FastYoke server (the hub) installs, plus the additive fields the
//! grammar's productions compile to.
//!
//! Every addition is `#[serde(default, skip_serializing_if = …)]`, so a
//! document that uses none of them serializes byte for byte like a
//! `YokeDoc` 1.x document, and every 1.x document deserializes unchanged
//! (the corpus in `corpus/hub/` proves both). Unknown top-level keys are
//! kept in [`CompiledDoc::extra`] so a document from a newer minor
//! survives a pass through these types. Blocks, seed rows, seed jobs,
//! primitive bindings, actions, guards and the engine manifest stay
//! `serde_json::Value`: they are the renderer's, the engine's and the
//! materializer's shapes, carried verbatim.
//!
//! [`CompiledDoc::canonical_json`] is the comparison the crate's round-trip
//! guarantees are stated in (for example, compiling the decompiled source of
//! a document yields the same canonical JSON): keys sorted, defaulted
//! additions absent.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The format version a document gets when it names none (the server's
/// `default_spec_version`).
pub const DEFAULT_SPEC_VERSION: &str = "1.0";

/// Serde default for `Meta::spec_version`: [`DEFAULT_SPEC_VERSION`].
fn default_spec_version() -> String {
    DEFAULT_SPEC_VERSION.to_owned()
}

/// A compiled Yoke: the `YokeDoc` fields plus the additions the language
/// introduces (entities, rules, scripts, queries, views and the rest).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledDoc {
    /// Recipe metadata (slug, name, classification, versions).
    pub meta: Meta,
    /// Visual styling.
    pub branding: Branding,
    /// Pricing configuration, tagged on `kind`.
    pub tier: Tier,
    /// FSM boards, one per entity with a workflow.
    pub boards: Vec<Board>,
    /// UI pages.
    #[serde(default)]
    pub pages: Vec<Page>,
    /// Cross-app bridges.
    #[serde(default)]
    pub bridges: Vec<Bridge>,
    /// Demo or starter seed data.
    #[serde(default)]
    pub seed: Option<Seed>,
    /// Installed extensions this Yoke mounts.
    #[serde(default)]
    pub extensions: Vec<Extension>,
    /// Raw-integration manifest; internal mode only, carried verbatim.
    #[serde(default)]
    pub engine: Option<Value>,
    /// Engine primitive bindings, carried verbatim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primitive_bindings: Vec<Value>,
    /// Per-entity import/export hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_io: Option<DataIo>,

    // ── additions the language introduces ───────────────────────────
    /// Entities with typed fields (`entity … { … }`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<Entity>,
    /// Blocks contributed to another app's entity (`contribute …`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributions: Vec<Contribution>,
    /// Navigation page slugs (`nav [ … ]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub navigation: Vec<String>,
    /// The landing page slug (`home …`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// Shared predicates and decision tables (`rule …`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
    /// Scripts with their data grants (`script …`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<Script>,
    /// Declared queries (`query …`), each a DAL `Stmt` with `Param` nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queries: Vec<Query>,
    /// Declared views (`view …`): parameterised element trees mounted with
    /// `use`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<View>,
    /// Marketplace catalog fields (`app { catalog { … } }`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<Catalog>,
    /// The vertical recipe this app was scaffolded from (`recipe …`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    /// The app's doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// Versioned package dependencies (`use package`). The package source
    /// is not inlined, so print and decompile stay the one clause.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<Dependency>,
    /// Top-level keys these types do not know, kept verbatim.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// `YokeMeta`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    /// Marketplace slug, `fastyoke.<name>`.
    pub slug: String,
    /// Human-readable name (the app's title).
    pub name: String,
    /// Short description.
    pub tagline: String,
    /// Category bucket.
    pub category: String,
    /// Industries targeted; may be empty.
    pub industries: Vec<String>,
    /// Lucide icon name.
    pub icon: String,
    /// Declarative or engine-backed.
    pub classification: Classification,
    /// Author names; may be empty.
    pub authors: Vec<String>,
    /// Per-Yoke content revision.
    pub version: u32,
    /// Format version, `MAJOR.MINOR`.
    #[serde(default = "default_spec_version")]
    pub spec_version: String,
}

/// `Classification`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    /// FSM and UI only.
    PureDeclarative,
    /// Carries an `engine` manifest.
    EngineBacked,
}

/// `YokeBranding`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Branding {
    /// Primary colour, `#rrggbb`.
    pub primary: String,
    /// Optional accent colour.
    pub accent: Option<String>,
    /// Colour mode.
    pub mode: ColorMode,
}

/// `ColorMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    /// Light theme.
    Light,
    /// Dark theme.
    Dark,
    /// Follow the viewer's preference.
    System,
}

/// `TierConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tier {
    /// Free for every tenant.
    Free,
    /// Time-limited Pro trial.
    ProTrial {
        /// Trial length in days.
        days: u32,
    },
    /// Paid install gated on a Stripe price.
    Paid {
        /// The Stripe price constant.
        stripe_price: String,
    },
}

/// `BoardDef`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    /// The entity this board runs.
    pub entity_name: String,
    /// Display labels.
    pub ui_aliases: UiAliases,
    /// States in declaration order.
    pub states: Vec<State>,
    /// Transitions in declaration order; a multi-source transition is one
    /// row per source state.
    pub transitions: Vec<Transition>,
    /// Terminal state names.
    pub terminal_states: Vec<String>,
    /// Display strings for state ids. Empty when the workflow has no `aliases` clause.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state_labels: BTreeMap<String, String>,
    /// The guarantee spine, initial state first and a terminal state last.
    /// Empty when the workflow does not name one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guarantee: Vec<String>,
    /// The workflow-wide idempotency atoms. Empty when the workflow does not name a key.
    #[serde(default, skip_serializing_if = "Idempotency::is_empty")]
    pub idempotency: Idempotency,
    /// Contracts written inside the workflow. Each value is the record-local
    /// expression. Empty when the workflow names none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariants: Vec<Value>,
    /// `enforce actors`: firing a transition that names `by` roles requires
    /// one of those roles (or admin). False keeps `by` as documentation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enforce_actors: bool,
}

/// The atoms of an idempotency key, in source order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Idempotency {
    /// `job`, `event`, `client_key`, or a field name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

impl Idempotency {
    /// No clause was written.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

/// `UiAliases`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiAliases {
    /// Singular label.
    pub singular: String,
    /// Plural label.
    pub plural: String,
}

/// `StateDef`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// State name.
    pub name: String,
    /// Whether this is the initial state.
    pub is_initial: bool,
    /// Lane colour, when the source decorated the state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// SLA block, when the source decorated the state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sla: Option<Sla>,
}

/// Per-state SLA. `threshold_secs` is what the sweep reads; the source
/// writes a duration (`48h`, `2d`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sla {
    /// Breach after this many seconds. Must be greater than zero.
    pub threshold_secs: u64,
    /// Engine actions the sweep can enqueue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Value>,
}

/// `TransitionDef` plus `actions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    /// Event name.
    pub event: String,
    /// Source state.
    pub from: String,
    /// Target state.
    pub to: String,
    /// The guard, tagged on `kind` (`json_logic` with the operator keys
    /// beside the tag, or a `related_count` / `related_sum` /
    /// `related_all` object).
    pub guard: Option<Value>,
    /// Engine actions (`do …`), each `{ action_type, payload_template }`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Value>,
    /// When true, firing this transition requires a Part 11 signature.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_signature: bool,
    /// When true, the edge leaves the guarantee or returns to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub aside: bool,
    /// This event's key. Absent means the workflow clause applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency: Option<Idempotency>,
    /// Where the job goes when `do infer` does not produce the schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_state: Option<String>,
    /// Roles that may fire the event (`by Role, …`). Empty when the
    /// transition names no actor. This list is not a guard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actors: Vec<String>,
}

/// `PageDef`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// Route slug.
    pub slug: String,
    /// `list_page`, `detail_template` or `custom`.
    pub kind: String,
    /// The entity the page renders, if any.
    #[serde(default)]
    pub entity_name: Option<String>,
    /// Layout blocks, verbatim.
    #[serde(default)]
    pub blocks: Vec<Value>,
    /// Extension to embed (custom pages).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext_id: Option<String>,
    /// Path within the extension (custom pages).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext_page_path: Option<String>,
    /// The SPA's directory relative to the source, with a trailing `/`
    /// (`spa` pages). `ext_id`/`ext_page_path` are derived
    /// from it by the hub, never authored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spa_dir: Option<String>,
    /// An SPA page's `using sdk …` grant, `sdk:`-prefixed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grant: Vec<String>,
    /// The SPA's sources by path relative to the source (`console/index.tsx`),
    /// inlined by the tools before install; the compiler leaves it empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spa_files: BTreeMap<String, String>,
    /// Human title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Catalog key of the page title. Written when the document names a
    /// listing. Decompile does not print it; compile fills it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_key: Option<String>,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// A `view` declaration: a named, parameterised
/// projection of one record or query row onto an element tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// The view name.
    pub name: String,
    /// The typed parameters, in declaration order.
    #[serde(default)]
    pub params: Vec<ViewParam>,
    /// The element tree, in the page-block shape (`{ id, type, config }`).
    #[serde(default)]
    pub root: Vec<Value>,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// One parameter of a view: an entity's record or a query's row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewParam {
    /// The parameter name.
    pub name: String,
    /// `entity` or `query`.
    pub kind: String,
    /// The entity or query name.
    pub of: String,
}

/// `BridgeDef` plus the subject entity and the paired app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bridge {
    /// `outgoing` or `incoming`.
    pub direction: String,
    /// The paired entity.
    pub paired_entity: String,
    /// The field carrying the link.
    pub link_field: String,
    /// How the bridged records are surfaced.
    pub view: String,
    /// The subject entity (`bridge <Entity> …`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// The paired app's listing id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired_app: Option<String>,
}

/// `SeedDef` plus `class` and `depends_on`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Seed {
    /// Rows per entity, verbatim, each with an `id`.
    #[serde(default)]
    pub entities: BTreeMap<String, Vec<Value>>,
    /// Jobs, verbatim (`id`, `schema_name`, `current_state`,
    /// `context_record_id`).
    #[serde(default)]
    pub jobs: Vec<Value>,
    /// `demo` or `starter`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// A listing the seed requires (`seed … requires <slug>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<String>,
    /// A sidecar seed file (`seed … from "…"`), resolved at install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// One `use package <slug> <version>` dependency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    /// Listing id, `fastyoke.hvac-core`.
    pub slug: String,
    /// Exact version. Ranges are not a version.
    pub version: String,
}

/// What a package publishes for dependents to name: entities, events,
/// guarantees, and the entities a contribution may target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PackageInterface {
    /// Entity names the package defines.
    #[serde(default)]
    pub entities: Vec<String>,
    /// `Entity.event` names the package's workflows export.
    #[serde(default)]
    pub events: Vec<String>,
    /// `Entity: State -> State` for each workflow that names a guarantee.
    #[serde(default)]
    pub guarantees: Vec<String>,
    /// Entities a dependent app may `contribute to`.
    #[serde(default)]
    pub contribution_points: Vec<String>,
}

/// A published interface paired with the slug and version a consumer names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageBinding {
    /// Listing id.
    pub slug: String,
    /// Exact version.
    pub version: String,
    /// The names that listing exports.
    pub interface: PackageInterface,
}

/// The interface `yokec` publishes from a package's compiled document.
/// The package source stays the listing's source; this is metadata.
#[must_use]
pub fn package_interface(doc: &CompiledDoc) -> PackageInterface {
    let mut entities = Vec::new();
    let mut events = Vec::new();
    let mut guarantees = Vec::new();
    for entity in &doc.entities {
        if !entities.contains(&entity.name) {
            entities.push(entity.name.clone());
        }
    }
    for board in &doc.boards {
        if !entities.contains(&board.entity_name) {
            entities.push(board.entity_name.clone());
        }
        for transition in &board.transitions {
            let name = format!("{}.{}", board.entity_name, transition.event);
            if !events.contains(&name) {
                events.push(name);
            }
        }
        if !board.guarantee.is_empty() {
            guarantees.push(format!(
                "{}: {}",
                board.entity_name,
                board.guarantee.join(" -> ")
            ));
        }
    }
    PackageInterface {
        contribution_points: entities.clone(),
        entities,
        events,
        guarantees,
    }
}

/// `ExtensionRef`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Extension {
    /// The extension's marketplace id.
    pub extension_id: String,
    /// Where it mounts, verbatim.
    pub mount_at: Value,
}

/// `DataIoConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DataIo {
    /// Hints keyed by entity name.
    pub per_entity: BTreeMap<String, EntityDataIo>,
}

/// `EntityDataIoConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EntityDataIo {
    /// Default upsert key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upsert_default_key: Option<String>,
    /// Fields omitted from exports.
    #[serde(default)]
    pub hidden_export_fields: Vec<String>,
    /// Saved export filters.
    #[serde(default)]
    pub export_quick_filters: Vec<QuickFilter>,
}

/// `QuickFilter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickFilter {
    /// Button label.
    pub label: String,
    /// Filter expression.
    pub filter: String,
}

// ── additions ────────────────────────────────────────────────────────

/// An entity with typed fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    /// Entity name.
    pub name: String,
    /// `ledger` or `rollup`; absent for a plain entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Fields in declaration order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// Catalog key of the entity's display name. Written when the document
    /// names a listing. Decompile does not print it; compile fills it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_key: Option<String>,
    /// The rollup definition of a `rollup` entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollup: Option<Rollup>,
    /// Where a device may keep a copy, and how a reconnect merges it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locality: Option<Locality>,
    /// Contracts written on the entity, outside the workflow. Each value is
    /// the record-local expression. Empty when the entity names none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariants: Vec<Value>,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// `place edge|replicated conflict lww|fsm|reject`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Locality {
    /// `edge` or `replicated`.
    pub place: String,
    /// `lww`, `fsm`, or `reject`.
    pub conflict: String,
}

/// A typed field.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Field {
    /// Field key.
    pub key: String,
    /// `text`, `longtext`, `number`, `money`, `boolean`, `date`, `datetime`,
    /// `enum`, `file`, `json`, `sequence`, `relationship` or `computed`.
    #[serde(rename = "type", default)]
    pub field_type: String,
    /// Currency code of a `money` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Options of an `enum` field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// Target entity of a `relationship` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// `restrict`, `nullify` or `cascade` on a `relationship` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_delete: Option<String>,
    /// The computation of a `computed` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computed: Option<Computed>,
    /// The scoping of a `sequence` field. Absent means one counter for the
    /// whole entity, which is the common case — `sequence` on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<Sequence>,
    /// `required`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// `pii`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_pii: bool,
    /// `mask except Role, …`. Empty means every role sees the value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask_except: Vec<String>,
    /// `allow Role, …`. Empty means every role may read and write the field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_roles: Vec<String>,
    /// `hidden`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// `readonly`: forms and grids show the value but never offer an editor.
    /// A display rule, not a write barrier: the platform's own automations
    /// still write the field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub readonly: bool,
    /// `label "…"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Catalog key of the field label (`…field.<field>.label`). Written when
    /// the document names a listing. Decompile does not print it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_key: Option<String>,
    /// `help "…"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// `validate <expr> "<message>"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validate: Option<Validate>,
    /// Keys these types do not know, kept verbatim.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The schema object an `INFER` action stores for one field: name, type,
/// and the options or currency the type carries.
#[must_use]
pub fn infer_schema_field(field: &Field) -> Value {
    let mut map = Map::new();
    map.insert("name".to_owned(), Value::String(field.key.clone()));
    map.insert("type".to_owned(), Value::String(field.field_type.clone()));
    if !field.options.is_empty() {
        map.insert(
            "options".to_owned(),
            Value::Array(field.options.iter().cloned().map(Value::String).collect()),
        );
    }
    if let Some(currency) = &field.currency {
        map.insert("currency".to_owned(), Value::String(currency.clone()));
    }
    Value::Object(map)
}

/// The scoping of a `sequence` field.
///
/// A sequence is a platform-issued number that is **gapless**: every value
/// it hands out is accounted for, and a record that is later voided keeps
/// its number rather than returning it to the pool. That is the difference
/// between "can you show me record 41?" and "can you account for every
/// number you issued?", and it is the second question an auditor asks.
///
/// It is not a database sequence. A rolled-back insert burns an autoincrement
/// value and nothing records that it was burned, which is exactly the gap a
/// regulated ledger may not have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    /// The sibling field whose value selects the counter. Each distinct
    /// value gets its own dense run of numbers.
    pub scope: String,
}

/// The computation of a `computed` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Computed {
    /// The value type.
    #[serde(rename = "type")]
    pub value_type: String,
    /// A record-local expression as `JSONLogic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expr: Option<Value>,
    /// A rule name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// A script name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
}

/// A field validation rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Validate {
    /// The predicate as `JSONLogic`.
    pub logic: Value,
    /// The message shown when it fails.
    pub message: String,
}

/// A rollup entity's definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rollup {
    /// The source entity.
    pub over: String,
    /// `count`, `sum`, `avg`, `min` or `max`.
    pub agg: String,
    /// The aggregated field.
    pub field: String,
    /// Grouping fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
    /// The filter as a DAL expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
}

/// Blocks contributed to another app's entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contribution {
    /// The entity receiving the blocks.
    pub target_entity: String,
    /// The listing that must be installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_installed: Option<String>,
    /// The blocks, verbatim.
    #[serde(default)]
    pub blocks: Vec<Value>,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// A shared rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// Rule name.
    pub name: String,
    /// `predicate` or `decision`.
    pub kind: String,
    /// A predicate's `JSONLogic`, or a decision table
    /// `{ params, rows: [{ when, then }], else }`.
    pub body: Value,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// A script and its data grant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Script {
    /// Script name.
    pub name: String,
    /// `guard`, `action`, `compute`, `process` or `component`.
    pub kind: String,
    /// `read`, `write`, `fsm` for a `using db` grant; `sdk:read`,
    /// `sdk:write`, `sdk:fsm`, `sdk:files`, `sdk:forms` for `using sdk`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<String>,
    /// The typed props of a `component` script, in declaration order; empty
    /// for every other kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<ScriptProp>,
    /// Sidecar path (`from "…"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Inline source (`js """…"""`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Content hash, stamped by the scripting tier at install.
    #[serde(default)]
    pub bundle_hash: Option<String>,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// One prop of a `component` script: a field type, or an entity whose
/// record the host delivers (`{ id, data_payload, current_state? }`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptProp {
    /// Prop name.
    pub name: String,
    /// `text`, `longtext`, `number`, `money`, `boolean`, `date`, `datetime`,
    /// `enum`, `file`, `json`, `relationship` (a `ref`) or `entity` (an
    /// entity name as the type).
    #[serde(rename = "type", default)]
    pub prop_type: String,
    /// The entity of an `entity` or `relationship` prop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// The options of an `enum` prop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// The currency of a `money` prop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Whether a `use` must pass it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// The label the inspector shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A declared query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Query {
    /// Query name.
    pub name: String,
    /// Typed parameters.
    #[serde(default)]
    pub params: Vec<Param>,
    /// The DAL `Stmt` (`{"Select": …}`), with `{"Param": …}` nodes.
    pub stmt: Value,
    /// Doc comment.
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// A query parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    /// Parameter name.
    pub name: String,
    /// Parameter type, in the field-type vocabulary.
    #[serde(rename = "type")]
    pub param_type: String,
}

/// Marketplace catalog fields (`app { catalog { … } }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Catalog {
    /// `app`, `yoke`, `connector`, `app_extension` or `playbook`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// `public` or `private`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// Acquisition model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
    /// Free-tier usage cap, verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_cap: Option<Value>,
    /// FSM schema names the listing owns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owned_schemas: Vec<String>,
    /// Catalog listing ids that must be installed first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// External launch URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_url: Option<String>,
    /// Listing version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// A listing's acquisition model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pricing {
    /// `free`, `recurring` or `one_time`.
    pub kind: String,
    /// The Stripe price constant of a paid model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
}

// ── canonical form ───────────────────────────────────────────────────

impl CompiledDoc {
    /// The document as JSON with every object's keys sorted, every
    /// defaulted addition absent and the set-like `primitive_bindings`
    /// ordered by id: the comparison the round-trip guarantees use.
    ///
    /// # Errors
    ///
    /// Serialization cannot fail for these types; the `Result` is kept so
    /// a future non-serializable value surfaces instead of panicking.
    pub fn canonical_json(&self) -> Result<Value, serde_json::Error> {
        let mut value = sort_keys(serde_json::to_value(self)?);
        // `primitive_bindings` is a set keyed by `binding_id`: the emitter
        // lists a transition's bindings with its transition and the app
        // clause's first, while a hub document may hold any order, so the
        // canonical form sorts them.
        if let Some(bindings) = value
            .get_mut("primitive_bindings")
            .and_then(Value::as_array_mut)
        {
            bindings.sort_by_cached_key(|b| {
                (
                    b.get("binding_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    b.to_string(),
                )
            });
        }
        Ok(value)
    }

    /// Build a document from its JSON form.
    ///
    /// # Errors
    ///
    /// A `serde_json::Error` when a required 1.x field is missing or has
    /// the wrong shape.
    pub fn from_value(value: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value)
    }
}

/// `value` with every object's keys sorted, recursively.
#[must_use]
pub fn sort_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: Vec<(String, Value)> = map.into_iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, sort_keys(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_keys).collect()),
        other => other,
    }
}

/// Helpers for the tagged guard value on a [`Transition`].
pub mod guard {
    use serde_json::{Map, Value};

    /// The `kind` of a `JSONLogic` guard.
    pub const JSON_LOGIC: &str = "json_logic";

    /// Tag a `JSONLogic` object as a guard: `{"kind":"json_logic", …}`.
    /// A `kind` already present (a `related_*` guard, or a literal that
    /// names its own kind) is kept.
    ///
    /// # Errors
    ///
    /// The value back, when it is not an object; the hub's tagged
    /// representation has no room for a bare literal.
    pub fn tag(logic: Value) -> Result<Value, Value> {
        match logic {
            Value::Object(mut map) => {
                if !map.contains_key("kind") {
                    map.insert("kind".to_owned(), Value::String(JSON_LOGIC.to_owned()));
                }
                Ok(Value::Object(map))
            }
            other => Err(other),
        }
    }

    /// The guard's `kind`.
    #[must_use]
    pub fn kind(guard: &Value) -> Option<&str> {
        guard.as_object()?.get("kind")?.as_str()
    }

    /// The guard without its tag: the `JSONLogic` value of a `json_logic`
    /// guard, or the whole object for any other kind.
    #[must_use]
    pub fn body(guard: &Value) -> Value {
        match guard {
            Value::Object(map) if kind(guard) == Some(JSON_LOGIC) => {
                let mut body = Map::new();
                for (k, v) in map {
                    if k != "kind" {
                        body.insert(k.clone(), v.clone());
                    }
                }
                Value::Object(body)
            }
            other => other.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(fastyoke_monorepo)]
    use crate::fixtures::hub_corpus;
    use serde_json::json;

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn hub_corpus_round_trips_through_the_types() -> Result<(), String> {
        let cases = hub_corpus()?;
        assert_eq!(cases.len(), 17, "the corpus copy has drifted");
        for (name, doc) in cases {
            let typed = CompiledDoc::from_value(doc.clone()).map_err(|e| format!("{name}: {e}"))?;
            let back = typed.canonical_json().map_err(|e| format!("{name}: {e}"))?;
            assert_eq!(back, sort_keys(doc), "{name}");
        }
        Ok(())
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn additions_are_invisible_when_empty() -> Result<(), String> {
        let (_, minimal) = hub_corpus()?
            .into_iter()
            .find(|(name, _)| name == "valid-minimal.json")
            .ok_or("no valid-minimal")?;
        let typed = CompiledDoc::from_value(minimal.clone()).map_err(|e| e.to_string())?;
        assert!(typed.entities.is_empty() && typed.queries.is_empty() && typed.extra.is_empty());
        let text = serde_json::to_string(&typed).map_err(|e| e.to_string())?;
        for key in [
            "entities",
            "queries",
            "navigation",
            "home",
            "_comment",
            "catalog",
        ] {
            assert!(
                !text.contains(&format!("\"{key}\"")),
                "{key} leaked into a 1.x document"
            );
        }
        Ok(())
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn unknown_top_level_keys_survive() -> Result<(), String> {
        let (_, doc) = hub_corpus()?
            .into_iter()
            .find(|(name, _)| name == "valid-unknown-field.json")
            .ok_or("no valid-unknown-field")?;
        let typed = CompiledDoc::from_value(doc).map_err(|e| e.to_string())?;
        assert_eq!(typed.extra.get("future_x"), Some(&json!(true)));
        Ok(())
    }

    #[test]
    fn canonical_json_sorts_keys_recursively() {
        let value = json!({ "b": [{ "z": 1, "a": 2 }], "a": null });
        let sorted = sort_keys(value);
        assert_eq!(sorted.to_string(), r#"{"a":null,"b":[{"a":2,"z":1}]}"#);
    }

    #[test]
    fn guard_helpers_tag_and_strip() {
        let logic = json!({ "!!": [{ "var": "company" }] });
        let tagged = guard::tag(logic.clone()).map_err(|v| v.to_string());
        assert_eq!(
            tagged,
            Ok(json!({ "kind": "json_logic", "!!": [{ "var": "company" }] }))
        );
        let tagged = tagged.unwrap_or(Value::Null);
        assert_eq!(guard::kind(&tagged), Some("json_logic"));
        assert_eq!(guard::body(&tagged), logic);
        let related =
            json!({ "kind": "related_count", "entity": "E", "where": null, "op": ">=", "n": 1 });
        assert_eq!(guard::tag(related.clone()), Ok(related.clone()));
        assert_eq!(guard::body(&related), related);
        assert_eq!(guard::tag(json!(true)), Err(json!(true)));
    }
}
