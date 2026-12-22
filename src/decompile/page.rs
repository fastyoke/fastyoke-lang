// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `pages[]`, blocks, `navigation`, `home`, `contributions[]`, `bridges[]`.

// Source generation appends many small formatted pieces; `write!` would
// only trade the allocation for a `Result` to ignore.
#![allow(clippy::format_push_string)]

use serde_json::Value;

use super::print::{expr, ident, json, json_without, key, select};
use super::Writer;
use crate::bind::implicit_block_id;
use crate::compiled::{CompiledDoc, Script, View};
use crate::expr::{dal, is_ident, jsonlogic, quote, AggTarget, Dir, Expr, Proj};
use crate::keywords::is_reserved;
use crate::tables;

/// Print each `page` declaration: its title, kind clause and block body.
pub(super) fn pages(w: &mut Writer, doc: &CompiledDoc) {
    for page in &doc.pages {
        w.blank();
        w.doc(page.comment.as_ref());
        let mut head = format!("page {}", ident(&page.slug));
        if let Some(title) = &page.title {
            head.push_str(&format!(" {}", quote(title)));
        }
        match page.kind.as_str() {
            "detail_template" => head.push_str(&format!(
                " detail {}",
                ident(page.entity_name.as_deref().unwrap_or("_"))
            )),
            // `ext_id`/`ext_page_path` on an SPA page are derived by the
            // platform, so the printer ignores them whenever `spa_dir` is set.
            "spa" => {
                head.push_str(&format!(
                    " spa from {}",
                    quote(page.spa_dir.as_deref().unwrap_or(""))
                ));
                if !page.grant.is_empty() {
                    // Same rule as a script's grants: a non-`sdk:` grant has
                    // no source form here and prints so the parser refuses it.
                    head.push_str(&super::logic::grant_clause(&page.grant));
                }
            }
            "custom" => head.push_str(&format!(
                " custom {} {}",
                page.ext_id.as_deref().unwrap_or("_"),
                quote(page.ext_page_path.as_deref().unwrap_or(""))
            )),
            "dashboard" => head.push_str(" dashboard"),
            "list_page" => {
                head.push_str(" list");
                if let Some(entity) = &page.entity_name {
                    head.push_str(&format!(" {}", ident(entity)));
                }
            }
            // A kind the language has no clause for (the empty kind
            // included) prints as itself, which the parser rejects at this
            // spot, rather than turning into a `list` page.
            other => head.push_str(&format!(" {}", ident(other))),
        }
        blocks(
            w,
            head,
            &page.slug,
            &page.blocks,
            &mut Vec::new(),
            &Ctx::of(doc),
        );
    }
}

/// What the block printer needs of the document besides the blocks: the
/// views (a `use`'s parameters), the component scripts and the app's short
/// slug (a `custom:<slug>.<name>` block prints as `use`).
pub(super) struct Ctx<'a> {
    /// The document's views.
    pub views: &'a [View],
    /// The document's `component` scripts.
    pub components: Vec<&'a Script>,
    /// The app's slug without the `fastyoke.` prefix.
    pub slug: String,
}

impl<'a> Ctx<'a> {
    /// The context of `doc`.
    pub(super) fn of(doc: &'a CompiledDoc) -> Self {
        let slug = doc
            .meta
            .slug
            .strip_prefix("fastyoke.")
            .unwrap_or(&doc.meta.slug)
            .to_owned();
        Self {
            views: &doc.views,
            components: doc
                .scripts
                .iter()
                .filter(|s| s.kind == "component")
                .collect(),
            slug,
        }
    }

    /// No views, no components: a block printed on its own.
    pub(super) fn empty() -> Self {
        Self {
            views: &[],
            components: Vec::new(),
            slug: String::new(),
        }
    }

    /// The component a block type names, when it is this app's.
    fn component(&self, block_type: &str) -> Option<&'a Script> {
        let name = block_type
            .strip_prefix("custom:")?
            .strip_prefix(self.slug.as_str())?
            .strip_prefix('.')?;
        self.components.iter().copied().find(|s| s.name == name)
    }
}

/// Print each `view <name> (<params>) { … }` declaration.
pub(super) fn views(w: &mut Writer, doc: &CompiledDoc) {
    for view in &doc.views {
        w.blank();
        w.doc(view.comment.as_ref());
        let params: Vec<String> = view
            .params
            .iter()
            .map(|p| format!("{}: {}", ident(&p.name), ident(&p.of)))
            .collect();
        let head = format!("view {} ({})", ident(&view.name), params.join(", "));
        let scope = format!("view:{}", view.name);
        blocks(w, head, &scope, &view.root, &mut Vec::new(), &Ctx::of(doc));
    }
}

/// Print `nav [ … ]` and `home <page>` when the document has them.
pub(super) fn nav_and_home(w: &mut Writer, doc: &CompiledDoc) {
    if !doc.navigation.is_empty() {
        w.blank();
        let slugs: Vec<String> = doc.navigation.iter().map(|s| ident(s)).collect();
        w.line(format!("nav [{}]", slugs.join(", ")));
    }
    if let Some(home) = &doc.home {
        if doc.navigation.is_empty() {
            w.blank();
        }
        w.line(format!("home {}", ident(home)));
    }
}

/// Print each `contribute to <Entity> [when installed <app>] { … }`.
pub(super) fn contributions(w: &mut Writer, doc: &CompiledDoc) {
    for contribution in &doc.contributions {
        w.blank();
        w.doc(contribution.comment.as_ref());
        let mut head = format!("contribute to {}", ident(&contribution.target_entity));
        if let Some(slug) = &contribution.when_installed {
            head.push_str(&format!(" when installed {slug}"));
        }
        let scope = format!("contribute:{}", contribution.target_entity);
        blocks(
            w,
            head,
            &scope,
            &contribution.blocks,
            &mut Vec::new(),
            &Ctx::of(doc),
        );
    }
}

/// Print each `bridge <Entity> with|from <app>.<Entity> via <field> view <view>`.
pub(super) fn bridges(w: &mut Writer, doc: &CompiledDoc) {
    for bridge in &doc.bridges {
        w.blank();
        let keyword = if bridge.direction == "incoming" {
            "from"
        } else {
            "with"
        };
        let paired = match &bridge.paired_app {
            Some(app) => format!("{app}.{}", ident(&bridge.paired_entity)),
            None => ident(&bridge.paired_entity),
        };
        w.line(format!(
            "bridge {} {keyword} {paired} via {} view {}",
            ident(bridge.entity.as_deref().unwrap_or("_")),
            ident(&bridge.link_field),
            ident(&bridge.view)
        ));
    }
}

// ── blocks ───────────────────────────────────────────────────────────

/// The block lines of `items` as the canonical source prints them inside
/// a page body: one level of indentation, `\n`-terminated, a `section`'s
/// children nested. An edit (`SetPageBlocks`) re-indents them for its
/// file; `scope` is the page slug the implicit ids derive from.
pub(crate) fn block_lines(scope: &str, items: &[Value]) -> String {
    let mut w = Writer {
        indent: 1,
        ..Writer::default()
    };
    let mut path = Vec::new();
    for (index, block) in items.iter().enumerate() {
        path.push(index);
        block_source(&mut w, scope, block, &mut path, &Ctx::empty());
        path.pop();
    }
    w.out
}

/// `head { blocks }`, or `head {}` when there are none; `gate` follows
/// the closing brace.
fn blocks(
    w: &mut Writer,
    head: String,
    scope: &str,
    items: &[Value],
    path: &mut Vec<usize>,
    ctx: &Ctx<'_>,
) {
    blocks_gated(w, head, scope, items, path, ctx, "");
}

/// [`blocks`] with `gate` (a ` when <expr>` suffix, or empty) after the
/// closing brace.
fn blocks_gated(
    w: &mut Writer,
    head: String,
    scope: &str,
    items: &[Value],
    path: &mut Vec<usize>,
    ctx: &Ctx<'_>,
    gate: &str,
) {
    if items.is_empty() {
        w.line(format!("{head} {{}}{gate}"));
        return;
    }
    w.open(head);
    for (index, block) in items.iter().enumerate() {
        path.push(index);
        block_source(w, scope, block, path, ctx);
        path.pop();
    }
    w.close_with(gate);
}

/// The slot items of a `columns`/`tabs` container: `column { … }` per
/// inner array, `tab "…" { … }` per tab object; the children take the
/// paths `[…, item, child]`.
fn slot_items(
    w: &mut Writer,
    scope: &str,
    items: &[(String, &[Value])],
    path: &mut Vec<usize>,
    ctx: &Ctx<'_>,
) {
    for (index, (head, children)) in items.iter().enumerate() {
        path.push(index);
        blocks(w, head.clone(), scope, children, path, ctx);
        path.pop();
    }
}

/// One block: its sugar, `block <type> [#id] { … }`, or `json { … }`.
fn block_source(w: &mut Writer, scope: &str, block: &Value, path: &mut Vec<usize>, ctx: &Ctx<'_>) {
    let Some((id, block_type, config)) = plain_block(block) else {
        w.line(format!("json {}", json(block)));
        return;
    };
    let implicit = implicit_block_id(scope, path, block_type);
    let pin = if id == implicit {
        String::new()
    } else {
        format!(" #{id}")
    };
    if let Some((sugar, gate)) = block_sugar(block_type, config, &pin, ctx) {
        match sugar {
            Sugar::Line(line) => w.line(format!("{line}{gate}")),
            Sugar::Body { head, children } => {
                blocks_gated(w, head, scope, children, path, ctx, &gate);
            }
            Sugar::Slots { head, items } => {
                if items.is_empty() {
                    w.line(format!("{head} {{}}{gate}"));
                } else {
                    w.open(head);
                    slot_items(w, scope, &items, path, ctx);
                    w.close_with(&gate);
                }
            }
        }
        return;
    }
    // A generic block's gate prints as the trailing `when` too, when it
    // lifts; otherwise it stays a key of the literal.
    let gate = config
        .get("visible_when")
        .and_then(jsonlogic::lift)
        .map(|e| format!(" when {}", expr(&e)));
    let config = without_nested_block_keys(&Value::Object(config.clone()));
    let literal = match &gate {
        Some(_) => json_without(&config, &["visible_when", "message_key"]),
        None => json_without(&config, &["message_key"]),
    };
    w.line(format!(
        "block {block_type}{pin} {literal}{}",
        gate.unwrap_or_default()
    ));
}

/// `(id, type, config)` of a block that has exactly those keys.
fn plain_block(block: &Value) -> Option<(&str, &str, &serde_json::Map<String, Value>)> {
    let map = block.as_object()?;
    if map.len() != 3 {
        return None;
    }
    let id = map.get("id")?.as_str()?;
    let block_type = map.get("type")?.as_str()?;
    let config = map.get("config")?.as_object()?;
    if !is_ident(id) || is_reserved(id) {
        return None;
    }
    let type_ok = block_type
        .split_once(':')
        .map_or(is_ident(block_type), |(a, b)| is_ident(a) && is_ident(b));
    if !type_ok {
        return None;
    }
    Some((id, block_type, config))
}

/// How a block's sugar prints.
enum Sugar<'a> {
    /// A single line with no body.
    Line(String),
    /// A head with one body of children (`section`, `card`, `each`).
    Body {
        /// The head, before `{`.
        head: String,
        /// The child blocks of the body.
        children: &'a [Value],
    },
    /// A head whose body is slot items (`columns`, `tabs`), each a head
    /// with its own children.
    Slots {
        /// The head, before `{`.
        head: String,
        /// Each slot's head (`column`, `tab "…"`) and its child blocks.
        items: Vec<(String, &'a [Value])>,
    },
}

/// The sugar line for a block whose config is in the sugar's image, with
/// its trailing ` when <expr>` gate (empty when it has none).
fn block_sugar<'a>(
    block_type: &str,
    config: &'a serde_json::Map<String, Value>,
    pin: &str,
    ctx: &Ctx<'_>,
) -> Option<(Sugar<'a>, String)> {
    if let Some(component) = ctx.component(block_type) {
        let mut options = Options {
            config,
            used: Vec::new(),
            text: String::new(),
        };
        let gate = options.trailing_gate()?;
        // `component_args` accounts for every key itself (the props are the
        // config), so the generic `done` check is not run here.
        let args = options.component_args(component)?;
        return Some((
            Sugar::Line(format!("use {} ({args}){pin}", ident(&component.name))),
            gate,
        ));
    }
    let row = tables::BLOCK_SUGAR
        .iter()
        .find(|r| r.block_type == block_type)?;
    if !config
        .keys()
        .all(|k| k == "message_key" || row.keys.contains(&k.as_str()))
    {
        return None;
    }
    let mut options = Options {
        config,
        used: Vec::new(),
        text: String::new(),
    };
    // Every element but `action` (whose `visible when` is an option) ends
    // with its gate.
    let gate = if row.keyword == "action" {
        String::new()
    } else {
        options.trailing_gate()?
    };
    match element_sugar(row.keyword, &mut options, pin, ctx) {
        ElementSugar::Element(sugar) => {
            let sugar = sugar?;
            options.done()?;
            return Some((sugar, gate));
        }
        ElementSugar::NotAnElement => {}
    }
    let head = match row.keyword {
        "list" => list_head(&mut options, pin)?,
        "board" => {
            if !options.str("schema_id")?.is_empty() {
                return None;
            }
            let entity = ident(options.str("schema_name")?);
            options.names("summary_fields", "summary")?;
            options.string("label", "label")?;
            options.flag("exclude_terminal", "hide terminal")?;
            options.int("page_size", "size")?;
            options.word("layout", "layout")?;
            format!("board {entity}{pin}")
        }
        "section" => {
            let label = quote(options.str("label")?);
            let children = config.get("children")?.as_array()?;
            options.used.push("children");
            options.done()?;
            return Some((
                Sugar::Body {
                    head: format!("section {label}{pin}"),
                    children,
                },
                gate,
            ));
        }
        "field" => {
            let key = ident(options.str("field_key")?);
            options.string("label", "label")?;
            options.word("display_type", "display")?;
            format!("field {key}{pin}")
        }
        "related" => related_head(&mut options, pin)?,
        "jobs" => {
            if !options.str("schema_id")?.is_empty() {
                return None;
            }
            options.string("label", "label")?;
            options.names("summary_fields", "summary")?;
            options.switch("show_updated_at", "updated")?;
            format!("jobs{pin}")
        }
        "action" => action_head(&mut options, pin)?,
        "stat" | "chart" => stat_head(row.keyword, &mut options, pin)?,
        _ => return None,
    };
    options.done()?;
    Some((Sugar::Line(format!("{head}{}", options.text)), gate))
}

/// What [`element_sugar`] found for a head.
enum ElementSugar<'a> {
    /// A view element head: its sugar, or `None` when the config is
    /// outside the sugar's image.
    Element(Option<Sugar<'a>>),
    /// One of the older heads; the caller prints it.
    NotAnElement,
}

/// The view elements' sugar: `card`, `columns`, `tabs`, `text`, `badge`,
/// `image`, `link`, `each` and `use`.
fn element_sugar<'a>(
    keyword: &str,
    options: &mut Options<'a>,
    pin: &str,
    ctx: &Ctx<'_>,
) -> ElementSugar<'a> {
    if !matches!(
        keyword,
        "card" | "columns" | "tabs" | "text" | "badge" | "image" | "link" | "each" | "use"
    ) {
        return ElementSugar::NotAnElement;
    }
    ElementSugar::Element(element_sugar_of(keyword, options, pin, ctx))
}

/// The sugar of a view element head, or `None` when the config is
/// outside the sugar's image.
fn element_sugar_of<'a>(
    keyword: &str,
    options: &mut Options<'a>,
    pin: &str,
    ctx: &Ctx<'_>,
) -> Option<Sugar<'a>> {
    let config = options.config;
    let sugar = match keyword {
        "card" => {
            options.value("title", "title")?;
            let children = config.get("children")?.as_array()?;
            options.used.push("children");
            Sugar::Body {
                head: format!("card{}{pin}", options.text),
                children,
            }
        }
        "columns" => {
            let columns = config.get("columns")?.as_array()?;
            options.used.push("columns");
            let items = columns
                .iter()
                .map(|column| {
                    column
                        .as_array()
                        .map(|c| ("column".to_owned(), c.as_slice()))
                })
                .collect::<Option<Vec<_>>>()?;
            Sugar::Slots {
                head: format!("columns{pin}"),
                items,
            }
        }
        "tabs" => {
            let tabs = config.get("tabs")?.as_array()?;
            options.used.push("tabs");
            let items = tabs
                .iter()
                .enumerate()
                .map(|(i, tab)| tab_item(i, tab))
                .collect::<Option<Vec<_>>>()?;
            Sugar::Slots {
                head: format!("tabs{pin}"),
                items,
            }
        }
        "text" => {
            let value = options.subject_value("value")?;
            options.enum_word("style", "style")?;
            options.format()?;
            Sugar::Line(format!("text {value}{pin}{}", options.text))
        }
        "badge" => {
            let value = options.subject_value("value")?;
            options.enum_word("colour_by", "colour by")?;
            Sugar::Line(format!("badge {value}{pin}{}", options.text))
        }
        "image" => {
            let src = options.subject_value("src")?;
            options.value("alt", "alt")?;
            Sugar::Line(format!("image {src}{pin}{}", options.text))
        }
        "link" => {
            let label = options.subject_value("label")?;
            let page = ident(options.str("page")?);
            let record = match config.get("record") {
                Some(record) => {
                    options.used.push("record");
                    param_name(record)?
                }
                None => String::new(),
            };
            Sugar::Line(format!("link {label}{pin} to {page} ({record})"))
        }
        "each" => {
            let var = ident(options.str("var")?);
            let set = options.set_source()?;
            options.word("layout", "layout")?;
            options.names("columns", "columns")?;
            options.used.push("param_paths");
            let children = config.get("children")?.as_array()?;
            options.used.push("children");
            Sugar::Body {
                head: format!("each {var} in {set}{}{pin}", options.text),
                children,
            }
        }
        "use" => {
            let view = options.str("view")?.to_owned();
            let args = options.use_args(&view, ctx)?;
            Sugar::Line(format!("use {} ({args}){pin}", ident(&view)))
        }
        _ => return None,
    };
    Some(sugar)
}

/// `tab "<label>" { … }` from `{ id: "tab-<n>", label, children }`.
fn tab_item(index: usize, tab: &Value) -> Option<(String, &[Value])> {
    let map = tab.as_object()?;
    if map.len() != 3 || map.get("id")?.as_str()? != format!("tab-{}", index + 1) {
        return None;
    }
    let label = quote(map.get("label")?.as_str()?);
    let children = map.get("children")?.as_array()?;
    Some((format!("tab {label}"), children.as_slice()))
}

/// `this` or a binding name from `{"Param": …}`.
fn param_name(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    if map.len() != 1 {
        return None;
    }
    let name = map.get("Param")?.as_str()?;
    if name == "this" {
        return Some(name.to_owned());
    }
    is_ident(name).then(|| ident(name))
}

/// `list <Entity>` or `list from <query>(…)`, with the list options.
fn list_head(options: &mut Options<'_>, pin: &str) -> Option<String> {
    let subject = if options.config.contains_key("query") {
        format!("from {}", options.query_reference()?)
    } else {
        ident(options.str("entity_name")?)
    };
    options.names("columns", "columns")?;
    options.string("label", "label")?;
    options.int("page_size", "size")?;
    options.switch("enable_search", "search")?;
    options.sort("default_sort_field", "default_sort_dir")?;
    options.word("layout", "layout")?;
    Some(format!("list {subject}{pin}"))
}

/// `related <Entity> [where <field> = this[.<field>]]`, with its options.
fn related_head(options: &mut Options<'_>, pin: &str) -> Option<String> {
    let entity = ident(options.str("related_entity_name")?);
    let mut head = format!("related {entity}{pin}");
    match (
        options.config.get("filter_field"),
        options.config.get("source_field"),
    ) {
        (Some(filter), Some(source)) => {
            let filter = ident(filter.as_str()?);
            let source = source.as_str()?;
            options.used.push("filter_field");
            options.used.push("source_field");
            if source == "id" {
                head.push_str(&format!(" where {filter} = this"));
            } else {
                head.push_str(&format!(" where {filter} = this.{}", ident(source)));
            }
        }
        (None, None) => {}
        _ => return None,
    }
    options.names("columns", "columns")?;
    options.string("label", "label")?;
    options.word("sum_field", "sum")?;
    options.word("job_state", "state")?;
    options.string("empty_message", "empty")?;
    options.sort("sort_field", "sort_dir")?;
    Some(head)
}

/// `action "<label>" event <ev> | script <name> [inputs (…)]`, with its
/// options.
fn action_head(options: &mut Options<'_>, pin: &str) -> Option<String> {
    let label = quote(options.str("label")?);
    let target = if options.config.contains_key("event_type") {
        let mut text = format!("event {}", ident(options.str("event_type")?));
        // `on <schema>` names the board; otherwise the block binds by an
        // empty `schema_id`, and any other shape is the generic block's.
        if options.config.contains_key("schema_name") {
            if options.config.contains_key("schema_id") {
                return None;
            }
            text.push_str(&format!(" on {}", ident(options.str("schema_name")?)));
        } else if !options.str("schema_id")?.is_empty() {
            return None;
        }
        text
    } else {
        let mut text = format!("script {}", ident(options.str("action")?));
        if let Some(inputs) = options.config.get("inputs") {
            options.used.push("inputs");
            text.push_str(&format!(" inputs ({})", inputs_source(inputs)?));
        }
        text
    };
    options.string("confirm", "confirm")?;
    options.string("help", "help")?;
    options.word("requires_permission", "permission")?;
    options.gate("visible_when", "visible")?;
    options.gate("enabled_when", "enabled")?;
    Some(format!("action {label}{pin} {target}"))
}

/// `stat "<label>" = <aggregate> | from <query>(…)` and the same for
/// `chart`, with its options.
fn stat_head(keyword: &str, options: &mut Options<'_>, pin: &str) -> Option<String> {
    let label = quote(options.str("label")?);
    let value = if options.config.contains_key("query") {
        format!("from {}", options.query_reference()?)
    } else {
        options.used.push("value");
        format!("= {}", expr(&aggregate_of(options.config.get("value")?)?))
    };
    if keyword == "chart" {
        options.word("kind", "kind")?;
    }
    Some(format!("{keyword} {label}{pin} {value}"))
}

/// Config keys consumed by a sugar, with the options text they became.
struct Options<'a> {
    /// The block's config.
    config: &'a serde_json::Map<String, Value>,
    /// The keys the sugar has consumed; [`Options::done`] fails when a key
    /// is left over.
    used: Vec<&'static str>,
    /// The option text to append after the head.
    text: String,
}

impl Options<'_> {
    /// The string under `key`, marking it consumed; `None` when it is
    /// absent or not a string.
    fn str(&mut self, key: &'static str) -> Option<&str> {
        self.used.push(key);
        self.config.get(key)?.as_str()
    }

    /// `<word> [a, b]` from an array of identifier strings.
    fn names(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        let names: Vec<String> = value
            .as_array()?
            .iter()
            .map(|v| v.as_str().filter(|s| is_ident(s)).map(ident))
            .collect::<Option<Vec<_>>>()?;
        self.text
            .push_str(&format!(" {word} [{}]", names.join(", ")));
        Some(())
    }

    /// ` <word> <n>` from an unsigned integer under `key`, when present.
    fn int(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        self.text.push_str(&format!(" {word} {}", value.as_u64()?));
        Some(())
    }

    /// `<word> on|off` from a bool.
    fn switch(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        self.text.push_str(&format!(
            " {word} {}",
            if value.as_bool()? { "on" } else { "off" }
        ));
        Some(())
    }

    /// `<text>` when the bool is true; false has no spelling.
    fn flag(&mut self, key: &'static str, text: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        if !value.as_bool()? {
            return None;
        }
        self.text.push_str(&format!(" {text}"));
        Some(())
    }

    /// ` <word> "<text>"` from a string under `key`, when present.
    fn string(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        self.text
            .push_str(&format!(" {word} {}", quote(value.as_str()?)));
        Some(())
    }

    /// `<word> <path>` from a dotted identifier string.
    fn word(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        let text = value.as_str()?;
        if !text.split('.').all(|s| is_ident(s) && !is_reserved(s)) {
            return None;
        }
        self.text.push_str(&format!(" {word} {text}"));
        Some(())
    }

    /// `sort <field> asc|desc` from the pair of sort keys.
    fn sort(&mut self, field_key: &'static str, dir_key: &'static str) -> Option<()> {
        match (self.config.get(field_key), self.config.get(dir_key)) {
            (None, None) => Some(()),
            (Some(field), Some(dir)) => {
                self.used.push(field_key);
                self.used.push(dir_key);
                let dir = dir.as_str()?;
                if dir != "asc" && dir != "desc" {
                    return None;
                }
                self.text
                    .push_str(&format!(" sort {} {dir}", ident(field.as_str()?)));
                Some(())
            }
            _ => None,
        }
    }

    /// `<word> when <expr>` from a `JSONLogic` gate.
    fn gate(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        self.text
            .push_str(&format!(" {word} when {}", expr(&jsonlogic::lift(value)?)));
        Some(())
    }

    /// ` <word> <expr>` from a browser value.
    fn value(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        self.text
            .push_str(&format!(" {word} {}", expr(&jsonlogic::lift(value)?)));
        Some(())
    }

    /// The subject's browser value as source.
    fn subject_value(&mut self, key: &'static str) -> Option<String> {
        self.used.push(key);
        Some(expr(&jsonlogic::lift(self.config.get(key)?)?))
    }

    /// ` <word> <value>` from a string of a closed word list.
    fn enum_word(&mut self, key: &'static str, word: &str) -> Option<()> {
        let Some(value) = self.config.get(key) else {
            return Some(());
        };
        self.used.push(key);
        let text = value.as_str()?;
        if !is_ident(text) {
            return None;
        }
        self.text.push_str(&format!(" {word} {text}"));
        Some(())
    }

    /// ` format <word> [<CCY>]` from `format` and `currency`.
    fn format(&mut self) -> Option<()> {
        let Some(format) = self.config.get("format") else {
            return self
                .config
                .contains_key("currency")
                .then_some(())
                .map_or(Some(()), |()| None);
        };
        self.used.push("format");
        let format = format.as_str()?;
        if !is_ident(format) {
            return None;
        }
        self.text.push_str(&format!(" format {format}"));
        if let Some(currency) = self.config.get("currency") {
            self.used.push("currency");
            let currency = currency.as_str()?;
            if !is_ident(currency) {
                return None;
            }
            self.text.push_str(&format!(" {currency}"));
        }
        Some(())
    }

    /// The set an `each` iterates, from its `source` statement (a
    /// `select *` over an entity with a `where`, one `sort` and a `limit`)
    /// or its `query` reference.
    fn set_source(&mut self) -> Option<String> {
        if self.config.contains_key("query") {
            return self.query_reference();
        }
        let source = self.config.get("source")?;
        self.used.push("source");
        let select = dal::lift_select(source)?;
        if select.projections != vec![Proj::Star]
            || !select.group_by.is_empty()
            || select.having.is_some()
            || select.offset.is_some()
            || select.order.len() > 1
        {
            return None;
        }
        let mut text = ident(&select.from);
        if let Some(filter) = &select.filter {
            text.push_str(&format!(" where {}", expr(filter)));
        }
        if let Some((field, dir)) = select.order.first() {
            let dir = match dir {
                Dir::Asc => "asc",
                Dir::Desc => "desc",
            };
            text.push_str(&format!(" sort {} {dir}", ident(field)));
        }
        if let Some(limit) = select.limit {
            text.push_str(&format!(" limit {limit}"));
        }
        Some(text)
    }

    /// The arguments of a `use`: positional in the view's parameter order
    /// when the view is known and every parameter is given, named
    /// (`<param>: <ref>`) otherwise.
    fn use_args(&mut self, view: &str, ctx: &Ctx<'_>) -> Option<String> {
        let Some(args) = self.config.get("args") else {
            return Some(String::new());
        };
        self.used.push("args");
        let args = args.as_object()?;
        let params: Vec<&str> = ctx
            .views
            .iter()
            .find(|v| v.name == view)
            .map(|v| v.params.iter().map(|p| p.name.as_str()).collect())
            .unwrap_or_default();
        let positional = !params.is_empty()
            && params.len() == args.len()
            && params.iter().all(|p| args.contains_key(*p));
        let mut items = Vec::new();
        if positional {
            for param in params {
                items.push(param_name(args.get(param)?)?);
            }
        } else {
            for (name, value) in args {
                items.push(format!("{}: {}", ident(name), param_name(value)?));
            }
        }
        Some(items.join(", "))
    }

    /// The `use` arguments of a component mount: every config key is a
    /// prop, printed `name: value` in declaration order; a record reference
    /// prints as its name (`this`, an `each` variable), an enum option as a
    /// bare word, anything else as a literal.
    fn component_args(&mut self, component: &Script) -> Option<String> {
        let mut items = Vec::new();
        for prop in &component.props {
            let Some(value) = self.config.get(prop.name.as_str()) else {
                continue;
            };
            let printed = match (prop.prop_type.as_str(), value) {
                ("entity" | "relationship", v) => param_name(v)?,
                ("enum", Value::String(word)) if is_ident(word) => ident(word),
                (_, Value::String(text)) => quote(text),
                (_, Value::Bool(b)) => b.to_string(),
                (_, Value::Number(n)) => n.to_string(),
                _ => return None,
            };
            items.push(format!("{}: {printed}", ident(&prop.name)));
        }
        if self.config.keys().any(|k| {
            k != "message_key"
                && k != "visible_when"
                && !component.props.iter().any(|p| p.name == *k)
        }) {
            return None;
        }
        Some(items.join(", "))
    }

    /// ` when <expr>` from the element's `visible_when` gate, consumed here
    /// so the head does not print it as an option.
    fn trailing_gate(&mut self) -> Option<String> {
        let Some(value) = self.config.get("visible_when") else {
            return Some(String::new());
        };
        self.used.push("visible_when");
        Some(format!(" when {}", expr(&jsonlogic::lift(value)?)))
    }

    /// `<query>(<name>: <expr>, …)` from `query` and `args`.
    fn query_reference(&mut self) -> Option<String> {
        let query = ident(self.str("query")?);
        let Some(args) = self.config.get("args") else {
            return Some(query);
        };
        self.used.push("args");
        let args = args.as_object()?;
        if args.is_empty() {
            return Some(query);
        }
        let mut items = Vec::new();
        for (name, value) in args {
            items.push(format!("{}: {}", ident(name), expr(&dal::lift(value)?)));
        }
        Some(format!("{query}({})", items.join(", ")))
    }

    /// Every config key must have been spoken for. `message_key` is a
    /// catalog pointer compile writes beside `label`; the source has no
    /// word for it, and the next compile fills it again.
    fn done(&self) -> Option<()> {
        self.config
            .keys()
            .all(|k| k == "message_key" || self.used.contains(&k.as_str()))
            .then_some(())
    }
}

/// `<name>: <type> [required] [label "…"] [help "…"], …`
fn inputs_source(inputs: &Value) -> Option<String> {
    let mut out = Vec::new();
    for input in inputs.as_array()? {
        let map = input.as_object()?;
        let mut text = format!(
            "{}: {}",
            ident(map.get("name")?.as_str()?),
            ident(map.get("type")?.as_str()?)
        );
        for k in map.keys() {
            if !matches!(k.as_str(), "name" | "type" | "required" | "label" | "help") {
                return None;
            }
        }
        if map
            .get("required")
            .is_some_and(|r| r.as_bool() == Some(true))
        {
            text.push_str(" required");
        }
        if let Some(label) = map.get("label") {
            text.push_str(&format!(" label {}", quote(label.as_str()?)));
        }
        if let Some(help) = map.get("help") {
            text.push_str(&format!(" help {}", quote(help.as_str()?)));
        }
        out.push(text);
    }
    Some(out.join(", "))
}

/// The aggregate expression whose counting select is `stmt`.
fn aggregate_of(stmt: &Value) -> Option<Expr> {
    let select = dal::lift_select(stmt)?;
    if !select.group_by.is_empty()
        || select.having.is_some()
        || !select.order.is_empty()
        || select.limit.is_some()
        || select.offset.is_some()
    {
        return None;
    }
    let [projection] = select.projections.as_slice() else {
        return None;
    };
    let (func, target) = match projection {
        Proj::Agg(func, AggTarget::Star) => (*func, AggTarget::Path(vec![select.from.clone()])),
        Proj::Agg(func, AggTarget::Path(fields)) => {
            let [field] = fields.as_slice() else {
                return None;
            };
            (
                *func,
                AggTarget::Path(vec![select.from.clone(), field.clone()]),
            )
        }
        Proj::Star | Proj::Expr(_) => return None,
    };
    Some(Expr::Agg {
        func,
        target,
        filter: select.filter.map(Box::new),
    })
}

/// Keeps the printers imported here referenced; never called.
#[allow(dead_code)]
fn unused(v: &Value) -> String {
    format!(
        "{}{}{}",
        json_without(v, &[]),
        key("k"),
        select(&crate::expr::Select {
            projections: Vec::new(),
            from: String::new(),
            filter: None,
            group_by: Vec::new(),
            having: None,
            order: Vec::new(),
            limit: None,
            offset: None,
        })
    )
}

/// `value` with `config.message_key` removed from every block nested in it (a
/// form's `children`, a layout's `columns` or `tabs`). The compiler stamps
/// those keys on every compile, overwriting what is there, so printing them
/// would only put generated text in the source; the block's own key is
/// dropped by the caller. Only objects shaped like a block (`type` plus an
/// object `config`) are touched, so an arbitrary `message_key` elsewhere in a
/// config survives.
fn without_nested_block_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let is_block = map.get("type").is_some_and(Value::is_string)
                && map.get("config").is_some_and(Value::is_object);
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let mut v = without_nested_block_keys(v);
                if is_block && k == "config" {
                    if let Value::Object(config) = &mut v {
                        config.remove("message_key");
                    }
                }
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(without_nested_block_keys).collect()),
        other => other.clone(),
    }
}
