//! Screen reader support, through [OSC 508](https://osc508.github.io).
//!
//! Tabs and tables describe themselves: Ratatui says what regions they have, and
//! [`regions::element`] turns those into elements. What's here is what only binsider knows, such
//! as what identifies a row, and the parts of the screen that are plain text.

use osc508::{
    split_text, Action, ActionKind, ActionName, Client, Element, Popup, Role, Selection, Tree,
};
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Region, RegionKind};

use super::hexdump;
use super::regions::{self, bounds};
use super::state::State;
use super::ui::{Tab, LIST_LIMIT, MAIN_TABS};
use crate::error::Result;

/// What the last frame drew.
#[derive(Debug, Default)]
pub struct Drawn {
    /// The main tabs.
    pub tabs: Option<Region>,
    /// The tabs above the table in static analysis.
    pub info_tabs: Option<Region>,
    /// The table.
    pub table: Option<Region>,
    /// The panels of text.
    pub panels: Vec<Panel>,
    /// The details, if they're open.
    pub details: Option<Vec<String>>,
}

/// A panel of text.
#[derive(Debug)]
pub struct Panel {
    title: &'static str,
    text: String,
    area: Rect,
}

impl Panel {
    /// A panel with a title and what's in it.
    pub fn new(title: &'static str, lines: &[Line<'_>], area: Rect) -> Self {
        let lines: Vec<_> = lines.iter().map(ToString::to_string).collect();
        Self {
            title,
            text: lines.join("\n"),
            area,
        }
    }
}

/// Sends what the last frame drew, if anything is reading it.
pub fn publish(client: &Client, state: &State<'_>) {
    if !client.wanted() {
        return;
    }
    // The terminal keeps the last tree that it could take, so there's nothing to do on errors.
    let _ = match tree(state) {
        Some(tree) => client.publish(&tree),
        // The terminal's own text is all there is.
        None => client.clear(),
    };
}

/// Describes the last frame. `None` for the logo.
fn tree(state: &State<'_>) -> Option<Tree> {
    let drawn = &state.drawn;

    // From regions.
    let tab_list = |region: &Region, key: &str, label: &str| {
        regions::element(region, key, &mut |region, element| match region.kind {
            RegionKind::Tabs => element.label = Some(label.into()),
            _ => element.actions = vec![ActionName::Click],
        })
    };
    let mut children = vec![tab_list(drawn.tabs.as_ref()?, "tabs", "Views")];
    if state.tab == Tab::Hexdump {
        let (hexdump, focus) = hexdump::describe(state);
        children.extend(hexdump);
        children.push(keys(state));
        return Some(program(children, focus));
    }
    let info_tabs = drawn.info_tabs.as_ref();
    let info_tabs = info_tabs.map(|region| tab_list(region, "info", "Tables"));
    let table = drawn.table.as_ref().map(|region| table(state, region));

    // By hand.
    children.extend(drawn.panels.iter().map(|panel| Element {
        label: Some(panel.title.into()),
        value: Some(panel.text.clone()),
        readonly: true,
        multiline: true,
        bounds: bounds(panel.area),
        ..Element::new(Role::Document, panel.title)
    }));
    let row = table.as_ref().and_then(regions::selected);
    // Where the focus is if nothing else has it.
    let mut listed = row.clone();
    let searchable = matches!(state.tab, Tab::StaticAnalysis | Tab::Strings);
    if searchable || state.system_calls_loaded {
        // It's on the bottom border of what it searches.
        let searched = drawn.table.as_ref().map(|table| table.area);
        let searched = searched.or(drawn.panels.first().map(|panel| panel.area));
        let search_area = searched.and_then(|area| area.rows().next_back());
        let mut search = Element {
            label: Some("Search".into()),
            value: Some(state.input.value().into()),
            selection: Some(Selection::caret(state.input.cursor())),
            actions: vec![ActionName::SetValue],
            bounds: search_area.and_then(bounds),
            ..Element::new(Role::Searchbox, "search")
        };
        let at = search.connect_list(table.as_ref(), row.as_deref(), !state.input_mode);
        if state.input_mode || row.is_some() {
            listed = Some(at);
        }
        children.push(search);
    }
    children.extend(info_tabs);
    children.extend(table);
    children.push(keys(state));
    if let Some(details) = &drawn.details {
        // A string can be longer than a label.
        let lines = details.iter().flat_map(|line| split_text(line));
        let lines = lines.enumerate().map(|(index, line)| Element {
            label: Some(line.into()),
            ..Element::new(Role::Text, format!("details {index}"))
        });
        children.push(Element {
            label: Some("Details".into()),
            children: lines.collect(),
            ..Element::new(Role::Dialog, "details")
        });
    }

    let panel = |index: usize| drawn.panels.get(index).map(|panel| panel.title.to_string());
    let focus = if drawn.details.is_some() {
        Some("details".into())
    } else if !state.input_mode && state.tab == Tab::StaticAnalysis && state.block_index < 2 {
        panel(state.block_index)
    } else {
        listed.or_else(|| panel(0))
    };
    Some(program(children, focus.unwrap_or_else(|| "tabs".into())))
}

fn program(children: Vec<Element>, focus: String) -> Tree {
    Tree {
        root: Element {
            label: Some("binsider".into()),
            children,
            ..Element::new(Role::Group, "binsider")
        },
        focus,
        ..Tree::default()
    }
}

/// The keys at the bottom.
fn keys(state: &State<'_>) -> Element {
    let keys = state.get_key_bindings();
    let keys = keys
        .iter()
        .map(|(key, does)| format!("{}: {does}", key.trim()));
    Element {
        label: Some(keys.collect::<Vec<_>>().join(", ")),
        ..Element::new(Role::Text, "keys")
    }
}

/// The table's element. The table only gets the page of items that the selected one is on, and
/// cuts what doesn't fit, so the counts and texts come from the list.
fn table(state: &State<'_>, region: &Region) -> Element {
    let items = &state.list.items;
    let page = first_on_page(state);
    let mut row = 0;
    regions::element(region, "table", &mut |region, element| match region.kind {
        RegionKind::Table => {
            element.label = Some(state.table_title().into());
            element.rows = Some(items.len());
        }
        RegionKind::Row => {
            row = page + region.index;
            element.key = key(state, row);
            element.label = Some(spoken(state, &items[row]));
            element.row = Some(row);
            element.actions = vec![ActionName::Focus, ActionName::Click];
            // The details.
            element.has_popup = Some(Popup::Dialog);
        }
        // The header's cells come before any row, and keep their own texts.
        RegionKind::Cell if element.key.starts_with(ROW) => {
            element.label = Some(match state.tab {
                Tab::Strings => spoken(state, &items[row]),
                _ => items[row][region.index].clone(),
            });
        }
        _ => {}
    })
}

/// How the keys of rows start.
const ROW: &str = "row ";

/// What identifies an item. The list has no better id than what's in the item, and items can be
/// identical, such as symbols of the same file, so this counts the ones before it.
fn key(state: &State<'_>, row: usize) -> String {
    let (before, items) = state.list.items.split_at(row);
    let same = before.iter().filter(|item| **item == items[0]).count();
    format!("{ROW}{} {same} {}", state.table_title(), items[0].join(" "))
}

/// An item as it's read out.
fn spoken(state: &State<'_>, item: &[String]) -> String {
    let mut parts: Vec<_> = item.iter().map(|part| part.trim()).collect();
    if state.tab == Tab::Strings {
        parts.reverse(); // the string is more interesting than where it is
    }
    parts.retain(|part| !part.is_empty());
    parts.join(", ")
}

/// The index of the first item on the page that the table shows.
fn first_on_page(state: &State<'_>) -> usize {
    if state.tab == Tab::General {
        return 0;
    }
    state.list.state.selected().unwrap_or_default() / LIST_LIMIT * LIST_LIMIT
}

/// Does what a screen reader asked for. Returns whether to open the selected item too.
pub fn act(state: &mut State<'_>, action: Action) -> Result<bool> {
    let index = |prefix: &str| -> Option<usize> { action.key.strip_prefix(prefix)?.parse().ok() };
    if let ActionKind::SetValue(value) = action.kind {
        state.input = value.into();
        state.handle_tab()?;
    } else if let Some(tab) = index("tabs/Tab ").filter(|tab| *tab < MAIN_TABS.len()) {
        state.tab = tab.into();
        state.handle_tab()?;
    } else if let Some(info) = index("info/Tab ") {
        state.info_index = info;
        state.handle_tab()?;
    } else if let Some(offset) = hexdump::offset(&action.key) {
        state.analyzer.heh.move_to(offset);
    } else if let Some(row) = shown_row(state, &action.key) {
        state.list.state.select(Some(row));
        state.block_index = 2;
        return Ok(action.kind == ActionKind::Click);
    }
    Ok(false)
}

/// Where the row with a key is in the list, if the last frame showed it.
fn shown_row(state: &State<'_>, key: &str) -> Option<usize> {
    let rows = state.drawn.table.iter().flat_map(|table| &table.children);
    let mut rows = rows.filter(|region| region.kind == RegionKind::Row);
    let page = first_on_page(state);
    let row = rows.find(|region| self::key(state, page + region.index) == key)?;
    Some(page + row.index)
}
