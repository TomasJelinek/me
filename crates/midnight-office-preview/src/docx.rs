//! WordprocessingML paragraph and table-row streaming, without layout evaluation.
use crate::{
    OfficeError,
    document::{Block, Collector, Row, Text, Window},
    model::optional,
    package::Package,
    word_styles::{Counters, Numbered, Numbering, Styles, numbered},
    workbook::{WORDPROCESSING, office_part, related_parts},
    xml::{Namespace, Token},
};

/// The main part, and the styles and list definitions its paragraphs use.
pub(crate) struct Docx {
    pub part: String,
    pub styles: Styles,
    pub numbering: Numbering,
}

/// Styles and list definitions are optional: a document without them, or with parts
/// that cannot be read, shows its paragraphs without what they define (list paragraphs
/// then show a plain bullet).
pub(crate) fn load(package: &mut Package) -> Result<Docx, OfficeError> {
    let part = office_part(package, WORDPROCESSING)?;
    let [styles, numbering] = related_parts(package, &part, ["styles", "numbering"])?;
    let styles = match styles {
        Some(target) => optional(Styles::load(package, &target), Styles::default)?,
        None => Styles::default(),
    };
    let mut numbering = match numbering {
        Some(target) => optional(Numbering::load(package, &target), Numbering::default)?,
        None => Numbering::default(),
    };
    numbering.link(&styles);
    Ok(Docx {
        part,
        styles,
        numbering,
    })
}

/// Word property containers: their children format, and never hold document text.
fn properties(name: &str) -> bool {
    name.ends_with("Pr") || name == "tblPrEx"
}

pub(crate) fn window(
    package: &mut Package,
    docx: &Docx,
    start: u32,
) -> Result<Window, OfficeError> {
    let mut output = Collector::new(start)?;
    let mut xml = package.xml(&docx.part)?;
    let mut stack: Vec<(Namespace, String)> = Vec::new();
    let mut body_seen = false;
    let mut in_body = false;
    let mut table_depth = 0u32;
    let mut row: Option<Row> = None;
    let mut grid_after = 0u32;
    let mut cell: Option<Text> = None;
    let mut cell_paragraphs = 0u32;
    let mut span = 1u32;
    let mut paragraph: Option<Text> = None;
    let mut style: Option<String> = None;
    let mut own = Numbered::default();
    let mut outline = None;
    let mut hidden = false;
    let mut counters = Counters::default();
    let mut skip = None;
    loop {
        match xml.next()? {
            Token::Start(element) => {
                if stack.is_empty() && !element.is(Namespace::Word, "document") {
                    return Err(OfficeError::Malformed("document root"));
                }
                let parent = stack
                    .last()
                    .filter(|(ns, _)| *ns == Namespace::Word)
                    .map(|(_, name)| name.as_str());
                if skip.is_none() && in_body {
                    match (element.ns, element.name.as_str()) {
                        (Namespace::Word, "tbl") => {
                            table_depth += 1;
                            if table_depth > 1 {
                                output.omit();
                                skip = Some(stack.len());
                            }
                        }
                        (Namespace::Word, "tr") => {
                            if table_depth != 1 || row.is_some() {
                                return Err(OfficeError::Malformed("document table row structure"));
                            }
                            row = Some(output.row(1)?);
                            grid_after = 0;
                        }
                        (Namespace::Word, "tc") => {
                            let cells = row
                                .as_ref()
                                .ok_or(OfficeError::Malformed("document cell outside row"))?;
                            if cell.is_some() {
                                return Err(OfficeError::Malformed("nested document cell"));
                            }
                            cell = Some(cells.text());
                            cell_paragraphs = 0;
                            span = 1;
                        }
                        // Merged and skipped grid columns keep the following cells
                        // under their own columns.
                        (Namespace::Word, "gridSpan") if parent == Some("tcPr") => {
                            span = grid_columns(&element).max(1);
                        }
                        (Namespace::Word, "gridBefore") if parent == Some("trPr") => {
                            if let Some(cells) = &mut row {
                                cells.append("", grid_columns(&element));
                            }
                        }
                        (Namespace::Word, "gridAfter") if parent == Some("trPr") => {
                            grid_after = grid_columns(&element);
                        }
                        (Namespace::Word, "p") => {
                            if table_depth > 0 && cell.is_none() {
                                return Err(OfficeError::Malformed(
                                    "document table paragraph outside cell",
                                ));
                            }
                            if paragraph.is_some() {
                                return Err(OfficeError::Malformed("nested document paragraph"));
                            }
                            if let Some(text) = &mut cell {
                                if cell_paragraphs > 0 {
                                    text.push("\n");
                                }
                                cell_paragraphs += 1;
                            }
                            paragraph = Some(Text::new(output.selected() && table_depth == 0));
                            style = None;
                            own = Numbered::default();
                            outline = None;
                        }
                        (Namespace::Word, "pStyle") if parent == Some("pPr") => {
                            style = element
                                .attr_ns(Namespace::Word, "val")
                                .filter(|id| id.len() <= 256)
                                .map(str::to_owned);
                        }
                        (Namespace::Word, "numId" | "ilvl") if parent == Some("numPr") => {
                            numbered(&element, &mut own);
                        }
                        (Namespace::Word, "outlineLvl") if parent == Some("pPr") => {
                            outline = element
                                .attr_ns(Namespace::Word, "val")
                                .and_then(|level| level.parse::<u8>().ok());
                        }
                        (Namespace::Word, "r") => hidden = false,
                        (Namespace::Word, "vanish") if parent == Some("rPr") => {
                            let run = stack
                                .len()
                                .checked_sub(2)
                                .is_some_and(|index| stack[index].1 == "r");
                            hidden |= run
                                && !matches!(
                                    element.attr_ns(Namespace::Word, "val"),
                                    Some("0" | "false" | "off")
                                );
                        }
                        // `w:pPr/w:tabs/w:tab` defines a tab stop, not a tab character.
                        (Namespace::Word, "tab") if parent == Some("tabs") => {}
                        (Namespace::Word, "tab" | "br" | "cr" | "noBreakHyphen" | "softHyphen")
                            if !hidden =>
                        {
                            let value = match element.name.as_str() {
                                "tab" => "\t",
                                "noBreakHyphen" => "\u{2011}",
                                "softHyphen" => "\u{ad}",
                                _ => "\n",
                            };
                            if let Some(text) = cell.as_mut().or(paragraph.as_mut()) {
                                text.push(value);
                            }
                        }
                        (Namespace::Word, "drawing" | "pict" | "object" | "altChunk") => {
                            output.omit();
                            skip = Some(stack.len());
                        }
                        // Deleted text and the earlier properties of tracked changes:
                        // Word shows the document as it is now.
                        (
                            Namespace::Word,
                            "del" | "moveFrom" | "pPrChange" | "rPrChange" | "sectPrChange"
                            | "tblPrChange" | "tblPrExChange" | "tblGridChange" | "tcPrChange"
                            | "trPrChange" | "numberingChange",
                        ) => skip = Some(stack.len()),
                        (Namespace::Word, _) => (),
                        // Newer Word versions' formatting inside property containers,
                        // such as ligatures or content-control appearance.
                        _ if parent.is_some_and(properties) => skip = Some(stack.len()),
                        _ => {
                            output.omit();
                            skip = Some(stack.len());
                        }
                    }
                }
                if element.is(Namespace::Word, "body") {
                    if body_seen || stack.len() != 1 {
                        return Err(OfficeError::Malformed("document body structure"));
                    }
                    body_seen = true;
                    in_body = true;
                }
                stack.push((element.ns, element.name));
            }
            Token::Text(value) => {
                if skip.is_none()
                    && !hidden
                    && stack
                        .last()
                        .is_some_and(|(ns, name)| *ns == Namespace::Word && name == "t")
                    && let Some(text) = cell.as_mut().or(paragraph.as_mut())
                {
                    text.push(&value);
                }
            }
            Token::End(ns, name) => {
                stack.pop();
                if let Some(depth) = skip {
                    if stack.len() == depth {
                        skip = None;
                        if ns == Namespace::Word && name == "tbl" {
                            table_depth -= 1;
                        }
                    }
                    continue;
                }
                if ns != Namespace::Word {
                    continue;
                }
                match name.as_str() {
                    "p" if in_body => {
                        let text = paragraph
                            .take()
                            .ok_or(OfficeError::Malformed("document paragraph end"))?;
                        // Every list paragraph counts, shown or not, in document order;
                        // only a shown one gets its label and heading level.
                        let top = cell.is_none() && table_depth == 0;
                        let shown = top && output.selected();
                        let numbering = docx.styles.numbering(style.as_deref(), own);
                        let list = docx.numbering.next(&mut counters, numbering, shown);
                        let heading = if shown {
                            docx.styles.heading(style.as_deref(), outline)
                        } else {
                            0
                        };
                        if top
                            && !output.push(
                                Block::Paragraph {
                                    text: text.finish(),
                                    heading,
                                    list,
                                },
                                1,
                            )?
                        {
                            break;
                        }
                    }
                    "r" => hidden = false,
                    "tc" => {
                        let text = cell
                            .take()
                            .ok_or(OfficeError::Malformed("document cell end"))?
                            .finish();
                        let cells = row
                            .as_mut()
                            .ok_or(OfficeError::Malformed("document row end"))?;
                        cells.append(&text, 1);
                        if span > 1 {
                            cells.append("", span - 1);
                        }
                    }
                    "tr" => {
                        let mut cells = row
                            .take()
                            .ok_or(OfficeError::Malformed("document row end"))?;
                        if grid_after > 0 {
                            cells.append("", grid_after);
                        }
                        let keep_reading = match cells.finish() {
                            Some(block) => output.push(block, 1)?,
                            None => output.skip(1)?,
                        };
                        if !keep_reading {
                            break;
                        }
                    }
                    "tbl" => {
                        table_depth = table_depth
                            .checked_sub(1)
                            .ok_or(OfficeError::Malformed("document table nesting"))?;
                    }
                    "body" => in_body = false,
                    _ => (),
                }
            }
            Token::Eof => break,
        }
    }
    if !body_seen {
        return Err(OfficeError::Malformed("missing document body"));
    }
    output.finish()
}

/// A grid column count; Word tables have at most 63 columns.
fn grid_columns(element: &crate::xml::Element) -> u32 {
    element
        .attr_ns(Namespace::Word, "val")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1)
        .min(64)
}
