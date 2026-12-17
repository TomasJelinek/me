use crate::{
    OfficeError, OfficeTarget,
    document::{TRUNCATED, Text},
    html::escaped_character_len,
    model::optional,
    numfmt::{NumberFormats, stored_number},
    package::Package,
    workbook::{kind, scan_relationships},
    xml::{Namespace, Token},
};
use std::collections::{BTreeMap, BTreeSet};

const CELL_BYTES: usize = 32 * 1024;
/// Escaped text of one window: see [`Budget`].
const WINDOW_BYTES: usize = 512 * 1024;
/// Selected shared strings retained for one page: see `shared_strings`.
const SHARED_BYTES: usize = 8 * 1024 * 1024;
const WINDOW_ROWS: u32 = 128;
/// Relationship types of what a worksheet holds besides cells: charts, pictures and
/// shapes; VML drawings (comments, form controls, header and footer pictures); a
/// background picture; OLE objects and embedded packages; controls; comments.
const OBJECTS: &[&str] = &[
    "drawing",
    "vmlDrawing",
    "image",
    "oleObject",
    "package",
    "ctrlProp",
    "control",
    "comments",
];

pub(crate) struct Cell {
    pub row: u32,
    pub column: u16,
    pub text: String,
    /// A number, which a sheet aligns to the right.
    pub numeric: bool,
}
pub(crate) struct Window {
    pub row: u32,
    pub column: u16,
    pub cells: Vec<Cell>,
    pub next: Option<(u32, u16)>,
    /// The sheet holds charts, pictures, comments or other contents not shown here.
    pub omitted: bool,
}
struct Pending {
    row: u32,
    column: u16,
    kind: String,
    /// The cell format (`s`), an index into the style sheet's `cellXfs`.
    style: u32,
    value: Text,
    formula: Text,
    inline: Text,
    selected: bool,
    has_value: bool,
    has_formula: bool,
    has_inline: bool,
}
/// The escaped HTML bytes of one window's cell texts, in cell order. A text is kept
/// whole while it fits in `WINDOW_BYTES` (512 KiB); past that a cell keeps the longest
/// prefix that fits, possibly none, and " [truncated]". A window of at most 4,096 cells
/// thus holds at most 512 KiB of escaped text plus one 12-byte label per cell (48 KiB).
/// Its page's other markup stays under 128 KiB: 19 bytes of tags per cell (76 KiB for
/// 4,096 cells, empty ones included), 128 row headings, the column headings, the
/// links and the escaped sheet name. The page thus stays under the 1 MiB HTML limit.
#[derive(Clone, Copy)]
pub(crate) struct Budget(usize);
impl Default for Budget {
    fn default() -> Self {
        Self(WINDOW_BYTES)
    }
}
impl Budget {
    pub fn admit(&mut self, text: String) -> String {
        let cost: usize = text.chars().map(escaped_character_len).sum();
        if cost <= self.0 {
            self.0 -= cost;
            return text;
        }
        // A label the text already carries is replaced, not repeated.
        let body = text.strip_suffix(TRUNCATED).unwrap_or(&text);
        let room = self.0.saturating_sub(TRUNCATED.len());
        let (mut end, mut used) = (0, 0);
        for (offset, character) in body.char_indices() {
            let next = used + escaped_character_len(character);
            if next > room {
                break;
            }
            (end, used) = (offset + character.len_utf8(), next);
        }
        self.0 = self.0.saturating_sub(used + TRUNCATED.len());
        format!("{}{TRUNCATED}", &body[..end])
    }
}

/// Cells of one worksheet window. Only worksheet/sheetData/row/c and the cell's
/// value, formula, inline text and number format are read; views, formatting, print
/// settings and extension lists are skipped whole. Objects anchored on the sheet and
/// unknown markup in the cell path are skipped too, and the page says so.
///
/// Cell coordinates only increase, so reading stops at the first cell below the window
/// once the next region is known (the first populated cell after the anchor outside
/// the window, which may be that cell): no later cell can enter the window or change
/// the next region. The rest of the worksheet is never read, so a long sheet costs
/// each page only the rows down to its window, and its unread tail is not checked.
pub(crate) fn load(
    package: &mut Package,
    part: &str,
    shared: Option<&str>,
    formats: &NumberFormats,
    target: OfficeTarget,
) -> Result<Window, OfficeError> {
    let mut anchor = match target {
        OfficeTarget::SheetFirst { .. } => None,
        OfficeTarget::SheetWindow { row, column, .. } => Some((row, column)),
        _ => return Err(OfficeError::InvalidTarget),
    };
    let mut formats = formats.page();
    let mut xml = package.xml(part)?;
    let mut cells = Vec::new();
    let mut selected_ids = BTreeMap::new();
    let mut next = None;
    let mut pending: Option<Pending> = None;
    let mut stack: Vec<String> = Vec::new();
    let mut skipped = 0usize;
    let mut omitted = false;
    let mut previous = None;
    let mut row_number = None;
    // The row of the current `<row>`: its `r`, or the row after the previous one.
    let mut row_index = 0u32;
    // Shared-string cells cost nothing here; their texts are budgeted after the loop.
    let mut budget = Budget::default();
    let mut sheet_data = false;
    loop {
        match xml.next()? {
            Token::Start(element) => {
                if skipped > 0 {
                    skipped += 1;
                    continue;
                }
                let Some(parent) = stack.last().map(String::as_str) else {
                    if !element.is(Namespace::Sheet, "worksheet") {
                        return Err(OfficeError::Malformed("worksheet root"));
                    }
                    stack.push(element.name);
                    continue;
                };
                let name = (element.ns == Namespace::Sheet).then_some(element.name.as_str());
                match (parent, name) {
                    ("worksheet", Some("sheetData")) => {
                        if sheet_data {
                            return Err(OfficeError::Malformed("worksheet sheetData structure"));
                        }
                        sheet_data = true;
                    }
                    ("sheetData", Some("row")) => {
                        row_number = element
                            .attr("r")
                            .map(|r| {
                                r.parse::<u32>()
                                    .map_err(|_| OfficeError::Malformed("row coordinate"))
                            })
                            .transpose()?;
                        // `r` is optional (ECMA-376 CT_Row): a row without it follows the
                        // previous row, or the last cell seen.
                        row_index = match row_number {
                            Some(r) => r,
                            None => previous
                                .map_or(row_index, |(r, _): (u32, u16)| r.max(row_index))
                                .saturating_add(1),
                        };
                        if row_index == 0 || row_index > 1_048_576 {
                            return Err(OfficeError::Malformed("row outside worksheet"));
                        }
                    }
                    ("row", Some("c")) => {
                        if pending.is_some() {
                            return Err(OfficeError::Malformed("worksheet cell structure"));
                        }
                        let (row, column) = match element.attr("r") {
                            Some(r) => coordinate(r)?,
                            // `r` is optional (ECMA-376 CT_Cell): the cell follows the
                            // previous cell of its row, or starts the row in column A.
                            None => match previous {
                                Some((r, c)) if r == row_index => (
                                    row_index,
                                    c.checked_add(1).filter(|c| *c <= 16_384).ok_or(
                                        OfficeError::Malformed("cell outside XLSX coordinates"),
                                    )?,
                                ),
                                _ => (row_index, 1),
                            },
                        };
                        if row_number.is_some_and(|r| r != row)
                            || previous.is_some_and(|value| value >= (row, column))
                        {
                            return Err(OfficeError::Malformed(
                                "duplicate/unordered worksheet coordinates",
                            ));
                        }
                        previous = Some((row, column));
                        let kind = element.attr("t").unwrap_or("n");
                        if !["n", "s", "str", "inlineStr", "b", "e", "d"].contains(&kind) {
                            return Err(OfficeError::Malformed("cell value type"));
                        }
                        let selected = anchor.is_none_or(|(r, c)| inside(row, column, r, c));
                        // Without a usable cell format the cell is General (format 0).
                        let style = element
                            .attr("s")
                            .and_then(|style| style.parse::<u32>().ok())
                            .unwrap_or(0);
                        pending = Some(Pending {
                            row,
                            column,
                            kind: kind.to_owned(),
                            style,
                            value: Text::labelled(CELL_BYTES),
                            formula: Text::labelled(CELL_BYTES),
                            inline: Text::labelled(CELL_BYTES),
                            selected,
                            has_value: false,
                            has_formula: false,
                            has_inline: false,
                        });
                    }
                    ("c", Some("v" | "f" | "is")) => {
                        let cell = pending
                            .as_mut()
                            .ok_or(OfficeError::Malformed("cell value outside cell"))?;
                        let seen = match element.name.as_str() {
                            "v" => &mut cell.has_value,
                            "f" => &mut cell.has_formula,
                            _ => &mut cell.has_inline,
                        };
                        if *seen {
                            return Err(OfficeError::Malformed("duplicate cell value element"));
                        }
                        *seen = true;
                    }
                    ("is" | "r", Some("t")) | ("is", Some("r")) => (),
                    // Run formatting, phonetic runs (never cell text) and extensions.
                    ("row" | "c" | "is" | "r", Some("extLst"))
                    | ("is" | "r", Some("rPr" | "rPh" | "phoneticPr")) => {
                        skipped = 1;
                        continue;
                    }
                    // Charts, pictures, comments, form controls and OLE objects.
                    (
                        "worksheet",
                        Some(
                            "drawing" | "legacyDrawing" | "legacyDrawingHF" | "picture"
                            | "oleObjects" | "controls",
                        ),
                    ) => {
                        omitted = true;
                        skipped = 1;
                        continue;
                    }
                    // Excel wraps form controls and OLE objects in compatibility markup.
                    ("worksheet", None) if element.name == "AlternateContent" => {
                        omitted = true;
                        skipped = 1;
                        continue;
                    }
                    // Views, formatting, protection, filters, print settings, tables and
                    // extension lists hold no cell contents.
                    ("worksheet", _) => {
                        skipped = 1;
                        continue;
                    }
                    // Unknown markup in the cell path is never read as cell text.
                    _ => {
                        omitted = true;
                        skipped = 1;
                        continue;
                    }
                }
                stack.push(element.name);
            }
            Token::Text(text) => {
                if skipped > 0 {
                    continue;
                }
                if let Some(cell) = pending.as_mut() {
                    // Outside-window values only need a bounded populated marker.
                    let value = if cell.selected {
                        text.as_str()
                    } else if text.is_empty() {
                        ""
                    } else {
                        "x"
                    };
                    match stack.last().map(String::as_str) {
                        Some("v") => cell.value.push(value),
                        Some("f") => cell.formula.push(value),
                        Some("t") => cell.inline.push(value),
                        _ => (),
                    }
                }
            }
            Token::End(ns, name) => {
                if skipped > 0 {
                    skipped -= 1;
                    continue;
                }
                if ns == Namespace::Sheet && name == "c" {
                    let cell = pending.take().ok_or(OfficeError::Malformed("cell end"))?;
                    let populated = !cell.value.as_str().is_empty()
                        || !cell.inline.as_str().is_empty()
                        || cell.has_formula;
                    if populated {
                        let (start_row, start_column) =
                            *anchor.get_or_insert((cell.row, cell.column));
                        // Coordinates are unique, so at most 128 by 32 cells are inside.
                        if inside(cell.row, cell.column, start_row, start_column) {
                            // Only a stored number is formatted and aligned as a number.
                            let number = (cell.kind == "n" && !cell.value.is_truncated())
                                .then(|| stored_number(cell.value.as_str()))
                                .flatten();
                            let numeric = number.is_some();
                            let text = if cell.kind == "s" && !cell.value.as_str().is_empty() {
                                if cell.value.is_truncated() {
                                    return Err(OfficeError::Malformed("shared-string ID"));
                                }
                                let id = cell
                                    .value
                                    .as_str()
                                    .parse::<u32>()
                                    .map_err(|_| OfficeError::Malformed("shared-string ID"))?;
                                selected_ids.insert(cells.len(), id);
                                String::new()
                            } else if cell.kind == "inlineStr" {
                                cell.inline.finish()
                            } else if !cell.value.as_str().is_empty() {
                                if cell.kind == "b" {
                                    match cell.value.as_str() {
                                        "0" => "FALSE".to_owned(),
                                        "1" => "TRUE".to_owned(),
                                        _ => {
                                            return Err(OfficeError::Malformed(
                                                "boolean cell value",
                                            ));
                                        }
                                    }
                                } else if let Some(number) = number {
                                    formats
                                        .display(cell.style, number)
                                        .unwrap_or_else(|| cell.value.finish())
                                } else {
                                    cell.value.finish()
                                }
                            } else {
                                let mut text = Text::labelled(CELL_BYTES);
                                text.push("Formula (not evaluated): ");
                                if cell.formula.as_str().is_empty() {
                                    text.push("stored formula unavailable");
                                } else {
                                    text.push(&cell.formula.finish());
                                }
                                text.finish()
                            };
                            cells.push(Cell {
                                row: cell.row,
                                column: cell.column,
                                text: budget.admit(text),
                                numeric,
                            });
                        } else if (cell.row, cell.column) > (start_row, start_column)
                            && next.is_none()
                        {
                            next = Some((cell.row, cell.column));
                        }
                    }
                    if next.is_some()
                        && anchor
                            .is_some_and(|(row, _)| cell.row >= row.saturating_add(WINDOW_ROWS))
                    {
                        break;
                    }
                }
                if name == "row" {
                    row_number = None;
                }
                stack.pop();
            }
            Token::Eof => break,
        }
    }
    if !sheet_data {
        return Err(OfficeError::Malformed("worksheet has no sheetData"));
    }
    drop(xml);
    // The markup that refers to these may come after the cells where reading stopped.
    omitted |= related_objects(package, part)?;
    if !selected_ids.is_empty() {
        let part = shared.ok_or(OfficeError::Malformed("missing shared-string table"))?;
        let needed: BTreeSet<u32> = selected_ids.values().copied().collect();
        let strings = shared_strings(package, part, &needed)?;
        // The window budget starts over, in cell order, with every cell's final text.
        let mut budget = Budget::default();
        for (index, cell) in cells.iter_mut().enumerate() {
            let text = match selected_ids.get(&index) {
                Some(id) => strings
                    .get(id)
                    .ok_or(OfficeError::Malformed("shared-string ID outside table"))?
                    .clone(),
                None => std::mem::take(&mut cell.text),
            };
            cell.text = budget.admit(text);
        }
    }
    let (row, column) = anchor.unwrap_or((1, 1));
    Ok(Window {
        row,
        column,
        cells,
        next,
        omitted,
    })
}

/// Whether the worksheet's relationships name contents that the page does not show.
/// Only their types are read: no target is resolved or opened, and any number of
/// hyperlinks is fine. Without a relationships part there are none. A part that cannot
/// be read as relationships could name anything, so the page says that contents are
/// not shown; cancellation, a failing source and the page's work limit still end it.
fn related_objects(package: &mut Package, part: &str) -> Result<bool, OfficeError> {
    let mut found = false;
    let scanned = scan_relationships(package, part, |relation, _| {
        found = OBJECTS.iter().any(|suffix| kind(relation, suffix));
        found
    });
    optional(scanned.map(|()| found), || true)
}

/// The needed strings, each at most `CELL_BYTES`. Past `SHARED_BYTES` (8 MiB) retained
/// in all, further strings keep only what remains of it and are labelled truncated;
/// the window budget then shortens most of them anyway.
fn shared_strings(
    package: &mut Package,
    part: &str,
    needed: &BTreeSet<u32>,
) -> Result<BTreeMap<u32, String>, OfficeError> {
    let mut xml = package.xml(part)?;
    // Only sst/si with its text and runs is read; formatting, phonetic runs,
    // extension lists and other writers' markup are skipped whole.
    let mut stack: Vec<String> = Vec::new();
    let mut skipped = 0usize;
    let mut index = 0u32;
    let mut current = Text::labelled(CELL_BYTES);
    let mut strings = BTreeMap::new();
    let mut retained = 0;
    loop {
        match xml.next()? {
            Token::Start(element) => {
                if skipped > 0 {
                    skipped += 1;
                    continue;
                }
                let name = (element.ns == Namespace::Sheet).then_some(element.name.as_str());
                match (stack.last().map(String::as_str), name) {
                    (None, Some("sst")) => (),
                    (None, _) => return Err(OfficeError::Malformed("shared-string table root")),
                    (Some("sst"), Some("si")) => {
                        current =
                            Text::labelled(CELL_BYTES.min(SHARED_BYTES.saturating_sub(retained)));
                    }
                    (Some("si"), Some("t" | "r")) | (Some("r"), Some("t")) => (),
                    _ => {
                        skipped = 1;
                        continue;
                    }
                }
                stack.push(element.name);
            }
            Token::Text(text) => {
                if skipped == 0
                    && needed.contains(&index)
                    && stack.last().map(String::as_str) == Some("t")
                {
                    current.push(&text);
                }
            }
            Token::End(_, name) => {
                if skipped > 0 {
                    skipped -= 1;
                    continue;
                }
                stack.pop();
                if name == "si" {
                    if needed.contains(&index) {
                        let text =
                            std::mem::replace(&mut current, Text::labelled(CELL_BYTES)).finish();
                        retained += text.capacity();
                        strings.insert(index, text);
                        // A selected prefix is a preview, not whole-member CRC certification.
                        if strings.len() == needed.len() {
                            return Ok(strings);
                        }
                    }
                    index = index
                        .checked_add(1)
                        .ok_or(OfficeError::LimitExceeded("shared-string index"))?;
                }
            }
            Token::Eof => break,
        }
    }
    Err(OfficeError::Malformed("shared-string ID outside table"))
}

fn inside(row: u32, column: u16, first_row: u32, first_column: u16) -> bool {
    row >= first_row
        && row - first_row < WINDOW_ROWS
        && column >= first_column
        && column - first_column < 32
}

fn coordinate(value: &str) -> Result<(u32, u16), OfficeError> {
    if value.len() > 10 {
        return Err(OfficeError::Malformed("cell coordinate"));
    }
    let mut column = 0u16;
    let mut split = 0;
    for byte in value.bytes().take_while(u8::is_ascii_uppercase) {
        column = column
            .checked_mul(26)
            .and_then(|c| c.checked_add(u16::from(byte - b'A') + 1))
            .ok_or(OfficeError::Malformed("column coordinate overflow"))?;
        split += 1;
    }
    let row: u32 = value[split..]
        .parse()
        .map_err(|_| OfficeError::Malformed("row coordinate"))?;
    if !(1..=1_048_576).contains(&row)
        || !(1..=16_384).contains(&column)
        || !value[split..].bytes().all(|c| c.is_ascii_digit())
    {
        return Err(OfficeError::Malformed("cell outside XLSX coordinates"));
    }
    Ok((row, column))
}
