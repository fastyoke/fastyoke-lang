// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The outline of a source: every declaration and every
//! item the canvas selects (fields, states, transitions, blocks), in
//! source order, each with the span of its head and of its whole text.
//!
//! The Studio maps a canvas selection to a source range and a cursor
//! position to a canvas node through it, so it is computed from the
//! lossless tree alone: a source with syntax errors still has an outline
//! for everything that parsed. Blocks carry the id the compiler gives
//! them (a `#pin`, else the implicit id of their position), which is how
//! the canvas names them.

use serde::{Deserialize, Serialize};

use crate::bind::implicit_block_id;
use crate::cst::{Element, SyntaxKind as K, SyntaxNode};
use crate::lexer::TokenKind;
use crate::{tables, walk, Parsed, Span};

/// What an [`OutlineItem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutlineKind {
    /// The `app` clause.
    App,
    /// An `entity` declaration.
    Entity,
    /// A field of an entity.
    Field,
    /// The `workflow` of an entity.
    Workflow,
    /// A state named in a workflow's `states` list.
    State,
    /// A transition declaration.
    Transition,
    /// A `page` declaration.
    Page,
    /// A block of a page or a contribution (sugar, generic or `json`).
    Block,
    /// The `nav` declaration.
    Nav,
    /// The `home` declaration.
    Home,
    /// A `rule` declaration.
    Rule,
    /// A `script` declaration.
    Script,
    /// A `query` declaration.
    Query,
    /// The `seed` declaration.
    Seed,
    /// A `bridge` declaration.
    Bridge,
    /// A `contribute` declaration.
    Contribute,
    /// A `use extension` declaration.
    Use,
    /// A `data` declaration.
    Data,
    /// A `view` declaration.
    View,
    /// One parameter of a view: `parent` is the view name, `name` the
    /// parameter, `id` what it binds (`entity:Lead`, `query:open_leads`).
    ViewParam,
    /// A block as the tree editor addresses it: `parent` is
    /// `<scope>/<parent index path>` (`<scope>/` at the top level), `path`
    /// its own index path, `id` its compiled id, `name` its head word
    /// (`block` or `json` for the generic forms). Follows the `Block` item
    /// of the same node; nested elements follow their container.
    Element,
    /// One `<option> <value>` of a sugar element: `parent` is the element's
    /// key (`<scope>/<path>`), `name` the option word, the spans cover the
    /// word and its value.
    Prop,
}

/// One declaration or canvas-selectable item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineItem {
    /// What the item is.
    pub kind: OutlineKind,
    /// The item's name: the app's compiled slug; an entity, field, state
    /// or event name; a page slug; a block's compiled type; a rule, query,
    /// script or data entity name; a bridge's or contribution's entity;
    /// an extension id; `nav`; the seed's class or `seed`.
    pub name: String,
    /// The enclosing item: the entity of a field, workflow, state or
    /// transition; the page slug or `contribute:<Entity>` scope of a block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// A block's compiled id (its `#pin`, else the implicit id of its
    /// position); `None` for every other item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The head: the item's text up to its body brace (the whole item
    /// when it has no body; the name's token for a state).
    pub head: Span,
    /// The whole item, leading trivia (comments, blank lines) excluded.
    pub body: Span,
    /// An element's index path within its scope ([`OutlineKind::Element`]
    /// and [`OutlineKind::Prop`]); `None` for every other item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<usize>>,
}

/// The outline of a source: its items in source order.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Outline {
    /// Every item, in source order; a nested item follows its parent.
    pub items: Vec<OutlineItem>,
}

/// The outline of a parsed source.
#[must_use]
pub fn outline(parsed: &Parsed) -> Outline {
    let mut collector = Collector::default();
    collector.root(&parsed.cst);
    Outline {
        items: collector.items,
    }
}

/// Accumulates outline items while walking the tree in source order.
#[derive(Default)]
struct Collector {
    /// Items found so far; a nested item is pushed right after its parent.
    items: Vec<OutlineItem>,
}

impl Collector {
    /// Push an item whose spans come from `node`: the head up to its body
    /// brace and the whole node, leading trivia excluded. `path` is left
    /// `None`; element items are pushed elsewhere.
    fn push(
        &mut self,
        kind: OutlineKind,
        name: String,
        parent: Option<String>,
        id: Option<String>,
        node: &SyntaxNode,
    ) {
        self.items.push(OutlineItem {
            kind,
            name,
            parent,
            id,
            head: head_span(node),
            body: node.span(),
            path: None,
        });
    }

    /// Outline each top-level declaration; declaration kinds the outline
    /// does not cover are skipped. A `use package` declaration is outlined
    /// as [`OutlineKind::Use`] with the package slug as its name.
    fn root(&mut self, root: &SyntaxNode) {
        for node in root.child_nodes() {
            match node.kind() {
                K::AppDecl => self.push(OutlineKind::App, app_slug(node), None, None, node),
                K::EntityDecl => self.entity(node),
                K::PageDecl => {
                    let slug = first_name(node);
                    self.push(OutlineKind::Page, slug.clone(), None, None, node);
                    self.blocks(&slug, node, &mut Vec::new());
                }
                K::NavDecl => self.push(OutlineKind::Nav, "nav".to_owned(), None, None, node),
                K::HomeDecl => self.push(OutlineKind::Home, first_name(node), None, None, node),
                K::ContributeDecl => {
                    let target = first_name(node);
                    self.push(OutlineKind::Contribute, target.clone(), None, None, node);
                    self.blocks(&format!("contribute:{target}"), node, &mut Vec::new());
                }
                K::BridgeDecl => self.push(OutlineKind::Bridge, first_name(node), None, None, node),
                K::RuleDecl => self.push(OutlineKind::Rule, first_name(node), None, None, node),
                K::QueryDecl => self.push(OutlineKind::Query, first_name(node), None, None, node),
                K::ScriptDecl => self.push(OutlineKind::Script, first_name(node), None, None, node),
                K::DataDecl => self.push(OutlineKind::Data, first_name(node), None, None, node),
                K::UseDecl => {
                    let extension = walk::path_text(node).map(|(s, _)| s).unwrap_or_default();
                    self.push(OutlineKind::Use, extension, None, None, node);
                }
                K::PackageDecl => {
                    let slug = walk::path_text(node).map(|(s, _)| s).unwrap_or_default();
                    self.push(OutlineKind::Use, slug, None, None, node);
                }
                K::SeedDecl => {
                    let class = walk::tokens(node)
                        .find(|t| t.is_word("demo") || t.is_word("starter"))
                        .map_or_else(|| "seed".to_owned(), |t| t.name().to_owned());
                    self.push(OutlineKind::Seed, class, None, None, node);
                }
                K::ViewDecl => self.view(node),
                _ => {}
            }
        }
    }

    /// Outline an entity, its fields and its workflow. An entity without a
    /// name (a parse that stopped early) yields nothing.
    fn entity(&mut self, node: &SyntaxNode) {
        let Some(name) = walk::nth_name(node, 0) else {
            return;
        };
        let entity = name.text;
        self.push(OutlineKind::Entity, entity.clone(), None, None, node);
        for child in node.child_nodes() {
            match child.kind() {
                K::FieldDecl => {
                    if let Some(key) = walk::nth_name(child, 0) {
                        self.push(
                            OutlineKind::Field,
                            key.text,
                            Some(entity.clone()),
                            None,
                            child,
                        );
                    }
                }
                K::WorkflowDecl => self.workflow(&entity, child),
                _ => {}
            }
        }
    }

    /// Outline a workflow (named after its entity), each state of its
    /// `states` list (head and body are the name's span) and each
    /// transition.
    fn workflow(&mut self, entity: &str, node: &SyntaxNode) {
        self.push(
            OutlineKind::Workflow,
            entity.to_owned(),
            Some(entity.to_owned()),
            None,
            node,
        );
        for clause in node.child_nodes() {
            match clause.kind() {
                K::StatesClause => {
                    for state in walk::list_names(clause) {
                        self.items.push(OutlineItem {
                            kind: OutlineKind::State,
                            name: state.text,
                            parent: Some(entity.to_owned()),
                            id: None,
                            head: state.span,
                            body: state.span,
                            path: None,
                        });
                    }
                }
                K::TransitionDecl => {
                    if let Some(event) = walk::nth_name(clause, 0) {
                        self.push(
                            OutlineKind::Transition,
                            event.text,
                            Some(entity.to_owned()),
                            None,
                            clause,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// `view <name> (<params>) { … }`: the declaration, its parameters and
    /// its elements under the scope `view:<name>`.
    fn view(&mut self, node: &SyntaxNode) {
        let name = first_name(node);
        self.push(OutlineKind::View, name.clone(), None, None, node);
        if let Some(list) = walk::child(node, K::ViewParams) {
            for param in walk::children(list, K::ViewParam) {
                let (Some(pname), Some(ptype)) =
                    (walk::nth_name(param, 0), walk::nth_name(param, 1))
                else {
                    continue;
                };
                self.push(
                    OutlineKind::ViewParam,
                    pname.text,
                    Some(name.clone()),
                    Some(ptype.text),
                    param,
                );
            }
        }
        self.blocks(&format!("view:{name}"), node, &mut Vec::new());
    }

    /// The blocks directly under `container`, with the ids the emitter
    /// gives them; a body's children (`section`, `card`, `each`) follow it,
    /// and a `columns`/`tabs` container's slot items nest theirs one level
    /// deeper (`[…, item, child]`).
    fn blocks(&mut self, scope: &str, container: &SyntaxNode, path: &mut Vec<usize>) {
        let items: Vec<&SyntaxNode> = container
            .child_nodes()
            .filter(|n| matches!(n.kind(), K::BlockDecl | K::GenericBlock | K::JsonBlock))
            .collect();
        for (index, item) in items.into_iter().enumerate() {
            path.push(index);
            let (block_type, id) = match item.kind() {
                K::BlockDecl => {
                    let head = walk::first_word(item)
                        .map(|t| t.name().to_owned())
                        .unwrap_or_default();
                    let block_type =
                        tables::block_sugar(&head).map_or(head, |row| row.block_type.to_owned());
                    let id = pinned_id(item)
                        .unwrap_or_else(|| implicit_block_id(scope, path, &block_type));
                    (block_type, Some(id))
                }
                K::GenericBlock => {
                    let block_type: String = walk::child(item, K::Name)
                        .map(|n| walk::tokens(n).map(|t| t.name().to_owned()).collect())
                        .unwrap_or_default();
                    let id = pinned_id(item)
                        .unwrap_or_else(|| implicit_block_id(scope, path, &block_type));
                    (block_type, Some(id))
                }
                _ => {
                    let object = walk::child(item, K::ObjectLit);
                    let block_type = object
                        .and_then(|o| member_string(o, "type"))
                        .unwrap_or_else(|| "json".to_owned());
                    (block_type, object.and_then(|o| member_string(o, "id")))
                }
            };
            self.push(
                OutlineKind::Block,
                block_type,
                Some(scope.to_owned()),
                id.clone(),
                item,
            );
            self.element(scope, item, path, id);
            let head = walk::first_word(item).map_or("", |t| t.name());
            match head {
                _ if item.kind() != K::BlockDecl => {}
                "columns" | "tabs" => {
                    let slot_head = if head == "columns" { "column" } else { "tab" };
                    let slots: Vec<&SyntaxNode> = item
                        .child_nodes()
                        .filter(|n| {
                            n.kind() == K::BlockDecl
                                && walk::first_word(n).is_some_and(|t| t.is_word(slot_head))
                        })
                        .collect();
                    for (slot, node) in slots.into_iter().enumerate() {
                        path.push(slot);
                        self.blocks(scope, node, path);
                        path.pop();
                    }
                }
                _ if tables::block_sugar(head).is_some_and(|row| !row.slots.is_empty()) => {
                    self.blocks(scope, item, path);
                }
                _ => {}
            }
            path.pop();
        }
    }
}

impl Collector {
    /// The `Element` item of a block at `path`, then a `Prop` item per
    /// option word it carries.
    fn element(&mut self, scope: &str, item: &SyntaxNode, path: &[usize], id: Option<String>) {
        let head = walk::first_word(item)
            .map(|t| t.name().to_owned())
            .unwrap_or_default();
        let parent_path = path.get(..path.len().saturating_sub(1)).unwrap_or_default();
        self.items.push(OutlineItem {
            kind: OutlineKind::Element,
            name: head,
            parent: Some(format!("{scope}/{}", path_text(parent_path))),
            id,
            head: head_span(item),
            body: item.span(),
            path: Some(path.to_vec()),
        });
        let key = format!("{scope}/{}", path_text(path));
        for arg in walk::children(item, K::BlockArg) {
            let Some(word) = walk::first_word(arg) else {
                continue;
            };
            self.items.push(OutlineItem {
                kind: OutlineKind::Prop,
                name: word.name().to_owned(),
                parent: Some(key.clone()),
                id: None,
                head: arg.span(),
                body: arg.span(),
                path: Some(path.to_vec()),
            });
        }
    }
}

/// `0.2.1` for an index path.
fn path_text(path: &[usize]) -> String {
    path.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// The item's text up to its body: the byte before a direct `{` token or
/// an effect block, or the whole item when it has neither.
fn head_span(node: &SyntaxNode) -> Span {
    let start = node.span().start;
    let mut end = None;
    for child in node.children() {
        let opens_body = match child {
            Element::Token(t) => t.is_punct("{"),
            Element::Node(n) => n.kind() == K::EffectBlock,
        };
        if opens_body {
            break;
        }
        end = Some(child.span().end);
    }
    match end {
        Some(end) if end > start => Span::new(start, end),
        _ => node.span(),
    }
}

/// The first name of a declaration, or an empty string when it has none
/// (a declaration that stopped at a syntax error).
fn first_name(node: &SyntaxNode) -> String {
    walk::nth_name(node, 0).map(|n| n.text).unwrap_or_default()
}

/// The compiled slug of the app: `fastyoke.<name>` for a bare name, the
/// name verbatim when it is dotted or backticked (as the emitter does).
fn app_slug(node: &SyntaxNode) -> String {
    let Some(name) = walk::nth_name(node, 0) else {
        return String::new();
    };
    let verbatim = name.text.contains('.')
        || walk::children(node, K::Name)
            .next()
            .and_then(|n| walk::tokens(n).next())
            .is_some_and(|t| t.text.starts_with('`'));
    if verbatim {
        name.text
    } else {
        format!("fastyoke.{}", name.text)
    }
}

/// The `#id` pin of a block, without the `#`.
fn pinned_id(block: &SyntaxNode) -> Option<String> {
    walk::child(block, K::IdPin)
        .and_then(|pin| walk::tokens(pin).next())
        .and_then(|t| t.text.strip_prefix('#').map(str::to_owned))
}

/// The string value of the member `key` of an object literal.
fn member_string(object: &SyntaxNode, key: &str) -> Option<String> {
    walk::children(object, K::ObjectMember).find_map(|member| {
        let name = walk::tokens(member).next()?;
        let member_key = if name.kind == TokenKind::Str {
            crate::expr::unescape(&name.text)
        } else {
            name.name().to_owned()
        };
        if member_key != key {
            return None;
        }
        let value = walk::expr_child(member)?;
        let token =
            walk::tokens(value).find(|t| matches!(t.kind, TokenKind::Str | TokenKind::RawStr))?;
        Some(walk::string_value(token))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::tests::FIXTURE;
    use crate::fixtures::compile_src;

    fn items_of(src: &str) -> Vec<OutlineItem> {
        outline(&crate::parse(src)).items
    }

    fn text(src: &str, span: Span) -> &str {
        src.get(span.start..span.end).unwrap_or_default()
    }

    #[test]
    fn the_fixture_outlines_every_declaration_and_item_in_order() {
        let items = items_of(FIXTURE);
        // Elements and props ride beside the blocks; their own test is below.
        let summary: Vec<(OutlineKind, &str, Option<&str>)> = items
            .iter()
            .filter(|i| !matches!(i.kind, OutlineKind::Element | OutlineKind::Prop))
            .map(|i| (i.kind, i.name.as_str(), i.parent.as_deref()))
            .collect();
        let expected: Vec<(OutlineKind, &str, Option<&str>)> = vec![
            (OutlineKind::App, "fastyoke.crm", None),
            (OutlineKind::Entity, "Lead", None),
            (OutlineKind::Field, "company", Some("Lead")),
            (OutlineKind::Field, "email", Some("Lead")),
            (OutlineKind::Workflow, "Lead", Some("Lead")),
            (OutlineKind::State, "New", Some("Lead")),
            (OutlineKind::State, "Contacted", Some("Lead")),
            (OutlineKind::State, "Qualified", Some("Lead")),
            (OutlineKind::State, "Converted", Some("Lead")),
            (OutlineKind::Transition, "contact", Some("Lead")),
            (OutlineKind::Transition, "qualify", Some("Lead")),
            (OutlineKind::Transition, "convert", Some("Lead")),
            (OutlineKind::Entity, "Activity", None),
            (OutlineKind::Field, "lead", Some("Activity")),
            (OutlineKind::Field, "subject", Some("Activity")),
            (OutlineKind::Page, "dashboard", None),
            (OutlineKind::Block, "job_list", Some("dashboard")),
            (OutlineKind::Block, "entity_list", Some("dashboard")),
            (OutlineKind::Block, "heading", Some("dashboard")),
            (OutlineKind::Block, "entity_list", Some("dashboard")),
            (OutlineKind::Page, "lead-detail", None),
            (OutlineKind::Block, "section", Some("lead-detail")),
            (OutlineKind::Block, "entity_field", Some("lead-detail")),
            (
                OutlineKind::Block,
                "entity_related_list",
                Some("lead-detail"),
            ),
            (OutlineKind::Page, "extra", None),
            (OutlineKind::Nav, "nav", None),
            (OutlineKind::Home, "dashboard", None),
            (OutlineKind::Query, "open_leads", None),
            (OutlineKind::Query, "stale", None),
            (OutlineKind::Script, "refund", None),
            (OutlineKind::Seed, "demo", None),
        ];
        assert_eq!(summary, expected);
    }

    #[test]
    fn heads_and_bodies_print_back_to_their_text() {
        let items = items_of(FIXTURE);
        let head_of = |kind: OutlineKind, name: &str| {
            items
                .iter()
                .find(|i| i.kind == kind && i.name == name)
                .map(|i| text(FIXTURE, i.head))
                .unwrap_or_default()
        };
        assert_eq!(head_of(OutlineKind::App, "fastyoke.crm"), "app crm \"CRM\"");
        assert_eq!(
            head_of(OutlineKind::Entity, "Lead"),
            "entity Lead \"Lead\" plural \"Leads\""
        );
        assert_eq!(head_of(OutlineKind::Workflow, "Lead"), "workflow");
        assert_eq!(head_of(OutlineKind::State, "Qualified"), "Qualified");
        assert_eq!(
            head_of(OutlineKind::Transition, "convert"),
            "convert:  Qualified -> Converted"
        );
        assert_eq!(
            head_of(OutlineKind::Transition, "qualify"),
            "qualify:  Contacted -> Qualified   requires company"
        );
        assert_eq!(
            head_of(OutlineKind::Page, "dashboard"),
            "page dashboard \"Dashboard\" list"
        );
        assert_eq!(
            head_of(OutlineKind::Block, "section"),
            "section \"Details\""
        );
        assert_eq!(
            head_of(OutlineKind::Field, "company"),
            "company:  text required"
        );
        let convert = items
            .iter()
            .find(|i| i.kind == OutlineKind::Transition && i.name == "convert")
            .map(|i| text(FIXTURE, i.body))
            .unwrap_or_default();
        assert!(
            convert.starts_with("convert:") && convert.ends_with('}'),
            "{convert:?}"
        );
        let page = items
            .iter()
            .find(|i| i.kind == OutlineKind::Page && i.name == "extra")
            .map(|i| (text(FIXTURE, i.head), text(FIXTURE, i.body)));
        assert_eq!(page, Some(("page extra list", "page extra list {}")));
    }

    /// `(scope, id)` of every compiled block, a section's children after it.
    fn collect(scope: &str, blocks: &[serde_json::Value], out: &mut Vec<(String, String)>) {
        for block in blocks {
            let id = block.get("id").and_then(|v| v.as_str()).unwrap_or_default();
            out.push((scope.to_owned(), id.to_owned()));
            if let Some(children) = block
                .get("config")
                .and_then(|c| c.get("children"))
                .and_then(|c| c.as_array())
            {
                collect(scope, children, out);
            }
        }
    }

    #[test]
    fn block_ids_are_the_compiled_ones() -> Result<(), String> {
        let doc = compile_src(FIXTURE)?;
        let mut compiled: Vec<(String, String)> = Vec::new();
        for page in &doc.pages {
            collect(&page.slug, &page.blocks, &mut compiled);
        }
        let outlined: Vec<(String, String)> = items_of(FIXTURE)
            .into_iter()
            .filter(|i| i.kind == OutlineKind::Block)
            .map(|i| (i.parent.unwrap_or_default(), i.id.unwrap_or_default()))
            .collect();
        assert_eq!(outlined, compiled);
        Ok(())
    }

    #[test]
    fn pins_and_json_blocks_keep_their_own_ids() {
        let src = "app a \"A\" {}\nentity L { a: text }\npage p list {\n  list L #mine columns [a]\n  block heading #h { text: \"x\" }\n  json { id: \"raw-1\", type: \"paragraph\", text: \"p\" }\n  json { text: \"no id\" }\n}\n";
        let ids: Vec<(String, Option<String>)> = items_of(src)
            .into_iter()
            .filter(|i| i.kind == OutlineKind::Block)
            .map(|i| (i.name, i.id))
            .collect();
        assert_eq!(
            ids,
            vec![
                ("entity_list".to_owned(), Some("mine".to_owned())),
                ("heading".to_owned(), Some("h".to_owned())),
                ("paragraph".to_owned(), Some("raw-1".to_owned())),
                ("json".to_owned(), None),
            ]
        );
    }

    #[test]
    fn a_broken_source_still_outlines_what_parsed() {
        let src = "app a \"A\" {}\nentity L {\n  a: text\n}\nentity { nope\npage p list {}\n";
        let names: Vec<(OutlineKind, String)> = items_of(src)
            .into_iter()
            .map(|i| (i.kind, i.name))
            .collect();
        assert!(names.contains(&(OutlineKind::Entity, "L".to_owned())));
        assert!(names.contains(&(OutlineKind::Field, "a".to_owned())));
        assert!(names.iter().all(|(_, n)| n != "nope"));
    }

    #[cfg(fastyoke_monorepo)]
    #[test]
    fn spans_nest_and_stay_in_bounds_over_the_corpus() -> Result<(), String> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus");
        let mut checked = 0;
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().is_none_or(|x| x != "yoke") {
                continue;
            }
            let src = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let items = items_of(&src);
            if items.is_empty() {
                return Err(format!("{}: no outline", path.display()));
            }
            let mut last_start = 0;
            for item in &items {
                let ok = item.head.start == item.body.start
                    && item.head.end <= item.body.end
                    && item.body.end <= src.len()
                    && src.is_char_boundary(item.body.start)
                    && src.is_char_boundary(item.body.end)
                    && item.body.start >= last_start;
                if !ok {
                    return Err(format!("{}: {item:?}", path.display()));
                }
                last_start = item.body.start;
                checked += 1;
            }
        }
        assert!(checked > 100, "{checked} items");
        Ok(())
    }

    /// Elements carry the paths `Planner::element_at` resolves, in the
    /// same order, and every option word is a prop with its span.
    #[test]
    fn elements_and_props_follow_the_edit_ops_paths() {
        use crate::edit::tests::ELEMENT_FIXTURE as SRC;
        let items = items_of(SRC);
        let elements: Vec<(&str, &str, Vec<usize>, &str)> = items
            .iter()
            .filter(|i| i.kind == OutlineKind::Element)
            .map(|i| {
                (
                    i.parent.as_deref().unwrap_or_default(),
                    i.name.as_str(),
                    i.path.clone().unwrap_or_default(),
                    text(SRC, i.head),
                )
            })
            .collect();
        assert_eq!(
            elements,
            vec![
                (
                    "dashboard/",
                    "board",
                    vec![0],
                    "board Lead summary [company] label \"Pipeline\""
                ),
                (
                    "dashboard/",
                    "list",
                    vec![1],
                    "list  Lead columns [company, email] size 20 sort company desc"
                ),
                (
                    "dashboard/",
                    "block",
                    vec![2],
                    "block heading { text: \"Hi\", level: 1 }"
                ),
                ("lead-detail/", "section", vec![0], "section \"Details\""),
                ("lead-detail/0", "field", vec![0, 0], "field company"),
                (
                    "lead-detail/0",
                    "section",
                    vec![0, 1],
                    "section \"Contact\""
                ),
                (
                    "lead-detail/0.1",
                    "field",
                    vec![0, 1, 0],
                    "field email label \"Email\""
                ),
                (
                    "lead-detail/",
                    "related",
                    vec![1],
                    "related Activity where lead = this columns [subject]"
                ),
                ("lead-detail/", "jobs", vec![2], "jobs"),
            ]
        );
        // Each element's id is the block item's id for the same node.
        let blocks: Vec<Option<String>> = items
            .iter()
            .filter(|i| i.kind == OutlineKind::Block)
            .map(|i| i.id.clone())
            .collect();
        let ids: Vec<Option<String>> = items
            .iter()
            .filter(|i| i.kind == OutlineKind::Element)
            .map(|i| i.id.clone())
            .collect();
        assert_eq!(ids, blocks);
        // The paths resolve through the planner to nodes with the same span.
        let parsed = crate::parse(SRC);
        let printed = parsed.cst.print();
        let planner = crate::edit::ops::Planner::new(&parsed.cst, &printed);
        for item in items.iter().filter(|i| i.kind == OutlineKind::Element) {
            let scope = item
                .parent
                .as_deref()
                .and_then(|p| p.split_once('/'))
                .map(|(scope, _)| scope)
                .unwrap_or_default();
            let path = item.path.clone().unwrap_or_default();
            let node = planner.element_at(scope, &path);
            assert_eq!(
                node.map(SyntaxNode::span),
                Ok(item.body),
                "element {scope}/{path:?}"
            );
        }
    }

    #[test]
    fn every_option_word_is_a_prop_with_its_span() {
        use crate::edit::tests::ELEMENT_FIXTURE as SRC;
        let items = items_of(SRC);
        let props: Vec<(&str, &str, &str)> = items
            .iter()
            .filter(|i| i.kind == OutlineKind::Prop)
            .map(|i| {
                (
                    i.parent.as_deref().unwrap_or_default(),
                    i.name.as_str(),
                    text(SRC, i.body),
                )
            })
            .collect();
        assert_eq!(
            props,
            vec![
                ("dashboard/0", "summary", "summary [company]"),
                ("dashboard/0", "label", "label \"Pipeline\""),
                ("dashboard/1", "columns", "columns [company, email]"),
                ("dashboard/1", "size", "size 20"),
                ("dashboard/1", "sort", "sort company desc"),
                ("lead-detail/0.1.0", "label", "label \"Email\""),
                ("lead-detail/1", "columns", "columns [subject]"),
            ]
        );
    }
}
