//! Describes the hexdump to screen readers. It's drawn by heh, which says what it shows.

use heh::app::View;
use heh::windows::{PopupOutput, Window};
use osc508::{ActionName, Element, Role, Selection};
use ratatui::layout::Rect;

use super::regions::bounds;
use super::state::State;

/// How the keys of bytes start.
const BYTE: &str = "byte ";

/// The elements of the hexdump, and the key of the one with the focus.
pub fn describe(state: &State<'_>) -> (Vec<Element>, String) {
    let heh = &state.analyzer.heh;
    let Some(view) = heh.view() else {
        let too_small = Element {
            label: Some("The terminal is too small for the hexdump".into()),
            ..Element::new(Role::Alert, "too small")
        };
        return (vec![too_small], "too small".into());
    };

    let (grid, mut focus) = grid(&view, state.analyzer.file.is_read_only);
    let mut elements = vec![grid];
    if let Some(area) = view.popup {
        let (popup, field) = popup(state, area);
        focus = field;
        elements.push(popup);
    }

    let (messages, values): (Vec<_>, Vec<_>) = view
        .labels
        .into_iter()
        .partition(|(title, ..)| *title == "Notifications");
    elements.push(Element {
        label: Some("At the cursor".into()),
        children: values
            .into_iter()
            .filter(|(_, text, _)| !text.is_empty())
            .map(|(title, text, area)| Element {
                label: Some(format!("{title}: {text}")),
                bounds: bounds(area),
                ..Element::new(Role::Text, title)
            })
            .collect(),
        ..Element::new(Role::Group, "values")
    });
    elements.extend(messages.into_iter().map(|(title, text, area)| Element {
        value: Some(text.into()),
        bounds: bounds(area),
        ..Element::new(Role::Status, title)
    }));
    (elements, focus)
}

/// The byte that an element stands for.
pub fn offset(key: &str) -> Option<usize> {
    key.strip_prefix(BYTE)?.split(' ').next()?.parse().ok()
}

/// A row for each line, and a cell for each byte.
fn grid(view: &View<'_>, readonly: bool) -> (Element, String) {
    let width = view.bytes_per_line;
    let mut focus = "hexdump".to_string();
    let lines = view.bytes.chunks(width).enumerate();
    let rows = lines.map(|(line, bytes)| {
        let start = view.start + line * width;
        let row = start / width;
        let cells = bytes.iter().enumerate().map(|(col, &byte)| {
            let offset = start + col;
            let mut cell = cell(view, line, col, byte);
            cell.key = format!("{BYTE}{offset}");
            cell.row = Some(row);
            cell.col = Some(col);
            if offset == view.offset {
                cell.selected = Some(true);
                if view.on_second_digit {
                    // Another element, or else a screen reader wouldn't say that it moved.
                    cell.key += " second";
                    cell.label = Some(format!("second digit, {:X}", byte & 0xF));
                    cell.description = None;
                }
                focus = cell.key.clone();
            }
            cell
        });
        Element {
            label: Some(format!("{start:X}")),
            row: Some(row),
            children: cells.collect(),
            ..Element::new(Role::Row, format!("line {start}"))
        }
    });
    let grid = Element {
        label: Some("Hex".into()),
        children: rows.collect(),
        rows: Some(view.len.div_ceil(width)),
        cols: Some(width),
        readonly,
        bounds: bounds(view.hex),
        ..Element::new(Role::Grid, "hexdump")
    };
    (grid, focus)
}

/// A byte: its digits, with its character as detail.
fn cell(view: &View<'_>, line: usize, col: usize, byte: u8) -> Element {
    let character = match byte {
        b' ' => Some("space".to_string()),
        _ => byte
            .is_ascii_graphic()
            .then(|| char::from(byte).to_string()),
    };
    // Each takes two columns and a space.
    let (x, y) = (view.hex.x + 3 * col as u16, view.hex.y + line as u16);
    Element {
        label: Some(format!("{byte:02X}")),
        description: character,
        actions: vec![ActionName::Focus],
        bounds: bounds(Rect::new(x, y, 2, 1)),
        ..Element::new(Role::GridCell, "")
    }
}

/// What heh asks for, and the key of the field, which has the focus.
fn popup(state: &State<'_>, area: Rect) -> (Element, String) {
    let handler = &state.analyzer.heh.key_handler;
    let (title, role, label) = if handler.is_focusing(Window::Search) {
        ("Search", Role::Searchbox, "Search")
    } else {
        ("Jump to byte", Role::Textbox, "Offset")
    };
    let text = match handler.get_user_input() {
        PopupOutput::Str(text) => text,
        _ => "",
    };
    let field = Element {
        label: Some(label.into()),
        value: Some(text.into()),
        selection: Some(Selection::caret(text.chars().count())),
        ..Element::new(role, title)
    };
    let popup = Element {
        label: Some(title.into()),
        children: vec![field],
        bounds: bounds(area),
        ..Element::new(Role::Dialog, "popup")
    };
    (popup, title.into())
}
