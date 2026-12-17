//! Excel number formats for stored numeric cell values: the built-in format IDs and
//! the custom codes of `styles.xml`. Values are shown as a cell shows them, not as
//! stored: dates, times, percentages, separators, fixed decimals and literal text.
//!
//! The output uses the format code's own separators ("." decimal, "," thousands) and
//! English month and day names, because the workbook does not say which locale its
//! reader uses. The system short date (ID 14) and date-time (ID 22) are shown in ISO
//! order. Fractions and conditions beyond the first two sections fall back to General.
//!
//! A page parses each code it uses once, in time linear in the code's length, and
//! formats its cells from the parsed code.
use crate::{
    OfficeError,
    package::Package,
    xml::{Namespace, Token},
};
use std::collections::BTreeMap;

/// Excel allows about 64,000 cell formats; more are not kept.
const MAX_CELL_FORMATS: usize = 65_536;
/// Custom number formats kept; Excel itself allows a few hundred per workbook.
const MAX_CUSTOM_FORMATS: usize = 4096;
/// Bytes of one custom format code; Excel limits a code to 255 characters.
const MAX_CODE: usize = 1024;
/// Parsed codes one page keeps; the cells of further codes parse theirs each time.
const MAX_PARSED: usize = 64;
/// Last day Excel shows as a date, 31 December 9999, in the 1900 date system.
const LAST_DAY: i64 = 2_958_465;
/// Days from the 1900 system's day 0 to the 1904 system's, 1 January 1904.
const DAYS_1904: i64 = 1462;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The number format of every cell format (`cellXfs/xf`) and the date system.
#[derive(Default)]
pub(crate) struct NumberFormats {
    cell_formats: Vec<u32>,
    custom: BTreeMap<u32, String>,
    date1904: bool,
}

impl NumberFormats {
    pub fn new(date1904: bool) -> Self {
        Self {
            date1904,
            ..Self::default()
        }
    }

    /// Reads `numFmts/numFmt` and `cellXfs/xf/@numFmtId`; everything else in the
    /// style sheet (fonts, fills, borders, cell styles, extensions) is skipped whole.
    /// Definitions past the fixed counts, formats without a numeric ID or a code, and
    /// cell formats whose ID is not a number are not kept: such cells show General.
    pub fn load(package: &mut Package, part: &str, date1904: bool) -> Result<Self, OfficeError> {
        let mut formats = Self::new(date1904);
        let mut xml = package.xml(part)?;
        let mut stack: Vec<String> = Vec::new();
        let mut skipped = 0usize;
        loop {
            match xml.next()? {
                Token::Start(element) => {
                    if skipped > 0 {
                        skipped += 1;
                        continue;
                    }
                    let name = (element.ns == Namespace::Sheet).then_some(element.name.as_str());
                    match (stack.last().map(String::as_str), name) {
                        (None, Some("styleSheet")) => (),
                        (None, _) => return Err(OfficeError::Malformed("style sheet root")),
                        (Some("styleSheet"), Some("numFmts" | "cellXfs")) => (),
                        (Some("numFmts"), Some("numFmt")) => {
                            let id = element
                                .attr("numFmtId")
                                .and_then(|id| id.parse::<u32>().ok());
                            if let (Some(id), Some(code)) = (id, element.attr("formatCode"))
                                && formats.custom.len() < MAX_CUSTOM_FORMATS
                                && code.len() <= MAX_CODE
                            {
                                formats.custom.insert(id, code.to_owned());
                            }
                            skipped = 1;
                            continue;
                        }
                        (Some("cellXfs"), Some("xf")) => {
                            // A missing ID is General (ECMA-376 CT_Xf), and so is one
                            // that is not a number. The cell format keeps its index.
                            let id = element
                                .attr("numFmtId")
                                .and_then(|id| id.parse::<u32>().ok())
                                .unwrap_or(0);
                            if formats.cell_formats.len() < MAX_CELL_FORMATS {
                                formats.cell_formats.push(id);
                            }
                            skipped = 1;
                            continue;
                        }
                        _ => {
                            skipped = 1;
                            continue;
                        }
                    }
                    stack.push(element.name);
                }
                Token::End(_, _) => {
                    if skipped > 0 {
                        skipped -= 1;
                    } else {
                        stack.pop();
                    }
                }
                Token::Text(_) => (),
                Token::Eof => break,
            }
        }
        Ok(formats)
    }

    /// These formats as one page uses them.
    pub fn page(&self) -> PageFormats<'_> {
        PageFormats {
            formats: self,
            parsed: BTreeMap::new(),
        }
    }

    /// The code of number format `id`: custom, built in, or else General.
    fn code(&self, id: u32) -> &str {
        self.custom
            .get(&id)
            .map(String::as_str)
            .or_else(|| builtin(id))
            .unwrap_or("General")
    }
}

/// The finite number a numeric cell stores; `None` when it holds something else, and
/// the cell shows its stored text.
pub(crate) fn stored_number(stored: &str) -> Option<f64> {
    stored
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// The number formats of one page: a format's code is parsed when a cell first needs
/// it and kept for the page's other cells, up to `MAX_PARSED` codes.
pub(crate) struct PageFormats<'a> {
    formats: &'a NumberFormats,
    parsed: BTreeMap<u32, Code>,
}
impl PageFormats<'_> {
    /// The text a numeric cell of cell format `style` shows for `value`; `None` for a
    /// date outside Excel's calendar, where the cell keeps its stored text.
    pub fn display(&mut self, style: u32, value: f64) -> Option<String> {
        let formats = self.formats;
        let id = formats
            .cell_formats
            .get(style as usize)
            .copied()
            .unwrap_or(0);
        if let Some(code) = self.parsed.get(&id) {
            return code.show(value, formats.date1904);
        }
        let code = Code::parse(formats.code(id));
        let text = code.show(value, formats.date1904);
        if self.parsed.len() < MAX_PARSED {
            self.parsed.insert(id, code);
        }
        text
    }
}

/// Built-in format codes (ECMA-376 §18.8.30). Locale-dependent currency forms are
/// shown without a currency symbol, and the system dates in ISO order.
fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 | 37 => "#,##0 ;(#,##0)",
        6 | 38 => "#,##0 ;[Red](#,##0)",
        7 | 39 => "#,##0.00;(#,##0.00)",
        8 | 40 => "#,##0.00;[Red](#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 | 27..=31 | 34..=36 | 50..=58 => "yyyy-mm-dd",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 | 32 => "h:mm",
        21 | 33 => "h:mm:ss",
        22 => "yyyy-mm-dd h:mm",
        41 | 42 => r#"_(* #,##0_);_(* \(#,##0\);_(* "-"_);_(@_)"#,
        43 | 44 => r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#,
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Literal(String),
    /// `0`, `#` or `?`.
    Digit(char),
    Point,
    Comma,
    Percent,
    /// `E+` (true) or `E-`.
    Exponent(bool),
    Year(usize),
    /// Month, or minutes after hours or before seconds.
    Month(usize),
    Minute(usize),
    Day(usize),
    Hour(usize),
    Second(usize),
    /// `[h]`, `[m]` or `[s]`, with the letter count.
    Elapsed(char, usize),
    /// `AM/PM` (true) or `A/P`.
    Meridiem(bool),
    General,
    Text,
}
impl Part {
    fn is_time(&self) -> bool {
        matches!(
            self,
            Self::Year(_)
                | Self::Month(_)
                | Self::Minute(_)
                | Self::Day(_)
                | Self::Hour(_)
                | Self::Second(_)
                | Self::Elapsed(..)
                | Self::Meridiem(_)
        )
    }
}

struct Section {
    parts: Vec<Part>,
    condition: Option<(String, f64)>,
    kind: Kind,
}

/// How a section shows its value, worked out when the code is parsed.
enum Kind {
    /// No parts: the value is hidden, as in ";;;" or a zero section "0;-0;".
    Empty,
    Date,
    /// `General`, and fractions, which the preview shows as General.
    General,
    Number(Layout),
}

/// Where a number section's digits go, worked out when the code is parsed.
struct Layout {
    /// Index of the decimal point; without one, of the exponent or the end.
    integer_end: usize,
    exponent_at: Option<usize>,
    /// Integer digit placeholders, how many of them are `0`, and whether the first is
    /// `#` (an exponent then steps by their count, as in `##0.0E+0`).
    integer: usize,
    zeros: usize,
    hash_first: bool,
    /// The fraction's digit placeholders, in order.
    fraction: Vec<char>,
    /// Digit placeholders of the exponent.
    exponent: usize,
    /// Commas between integer digits group thousands.
    grouping: bool,
    /// Divisions by 1000 (scaling commas) and multiplications by 100 (percent signs).
    scale: i32,
    percent: i32,
}

/// A format code, parsed once: up to four sections.
struct Code {
    sections: Vec<Section>,
}
impl Code {
    fn parse(code: &str) -> Self {
        Self {
            sections: split(code).iter().map(|text| section(text)).collect(),
        }
    }

    /// Formats `value`; `None` for a date Excel cannot show.
    fn show(&self, value: f64, date1904: bool) -> Option<String> {
        let negative = value < 0.0;
        let (section, value, sign) = choose(&self.sections, value)?;
        let text = match &section.kind {
            // Excel fills a cell with "#" for a negative date or time.
            Kind::Date if negative => return None,
            Kind::Date => return date(value, &section.parts, date1904),
            Kind::Empty => String::new(),
            Kind::General => general(value),
            Kind::Number(layout) => number(value, &section.parts, layout),
        };
        let text = text.trim();
        Some(if sign && !text.is_empty() {
            format!("-{text}")
        } else {
            text.to_owned()
        })
    }
}

/// Sections split at `;` outside quotes, escapes and brackets.
fn split(code: &str) -> Vec<String> {
    let mut sections = vec![String::new()];
    let mut characters = code.chars();
    let mut quoted = false;
    let mut bracket = false;
    while let Some(character) = characters.next() {
        let current = sections.last_mut().expect("one section");
        match character {
            '"' if !bracket => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            '\\' | '_' | '*' if !quoted && !bracket => {
                current.push(character);
                if let Some(next) = characters.next() {
                    current.push(next);
                }
                continue;
            }
            ';' if !quoted && !bracket => {
                if sections.len() == 4 {
                    break;
                }
                sections.push(String::new());
                continue;
            }
            _ => (),
        }
        current.push(character);
    }
    sections
}

/// Picks the section for `value`: positive; negative (shown without its sign); zero;
/// or the sections' own conditions. Returns the section, the value it formats and
/// whether a minus sign is added in front.
fn choose(sections: &[Section], value: f64) -> Option<(&Section, f64, bool)> {
    let first = sections.first()?;
    if first.condition.is_some() {
        let holds = |section: &Section| {
            section.condition.as_ref().is_none_or(|(operator, limit)| {
                let limit = *limit;
                match operator.as_str() {
                    "<" => value < limit,
                    "<=" => value <= limit,
                    ">" => value > limit,
                    ">=" => value >= limit,
                    "=" => value == limit,
                    "<>" => value != limit,
                    _ => false,
                }
            })
        };
        let section = sections
            .iter()
            .take(3)
            .find(|section| holds(section))
            .unwrap_or(first);
        return Some((section, value.abs(), value < 0.0));
    }
    let numeric: Vec<&Section> = sections.iter().take(3).collect();
    Some(match numeric.as_slice() {
        [first, negative, ..] if value < 0.0 => (*negative, -value, false),
        [_, _, zero] if value == 0.0 => (*zero, 0.0, false),
        _ => (first, value.abs(), value < 0.0),
    })
}

fn section(text: &str) -> Section {
    let mut parts = Vec::new();
    let mut condition = None;
    let characters: Vec<char> = text.chars().collect();
    let mut index = 0;
    let literal = |parts: &mut Vec<Part>, text: &str| match parts.last_mut() {
        Some(Part::Literal(previous)) => previous.push_str(text),
        _ => parts.push(Part::Literal(text.to_owned())),
    };
    while index < characters.len() {
        let character = characters[index];
        index += 1;
        match character {
            '"' => {
                let end = characters[index..]
                    .iter()
                    .position(|other| *other == '"')
                    .map_or(characters.len(), |end| index + end);
                literal(
                    &mut parts,
                    &characters[index..end].iter().collect::<String>(),
                );
                index = end + 1;
            }
            '\\' => {
                if let Some(next) = characters.get(index) {
                    literal(&mut parts, &next.to_string());
                }
                index += 1;
            }
            '_' => {
                literal(&mut parts, " ");
                index += 1;
            }
            '*' => index += 1,
            '[' => {
                let end = characters[index..]
                    .iter()
                    .position(|other| *other == ']')
                    .map_or(characters.len(), |end| index + end);
                let inner: String = characters[index..end].iter().collect();
                index = end + 1;
                let lower = inner.to_ascii_lowercase();
                if let Some(currency) = inner.strip_prefix('$') {
                    let symbol = currency.split('-').next().unwrap_or("");
                    if !symbol.is_empty() {
                        literal(&mut parts, symbol);
                    }
                } else if !lower.is_empty()
                    && lower.chars().all(|c| c == lower.as_bytes()[0] as char)
                    && matches!(lower.as_bytes()[0], b'h' | b'm' | b's')
                {
                    parts.push(Part::Elapsed(lower.as_bytes()[0] as char, lower.len()));
                } else if let Some(operator) = ["<>", "<=", ">=", "<", ">", "="]
                    .into_iter()
                    .find(|operator| inner.starts_with(operator))
                {
                    condition = inner[operator.len()..]
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .map(|limit| (operator.to_owned(), limit));
                }
                // Colours ([Red], [Color10]) and other bracketed codes show nothing.
            }
            '0' | '#' | '?' => parts.push(Part::Digit(character)),
            '.' => parts.push(Part::Point),
            ',' => parts.push(Part::Comma),
            '%' => parts.push(Part::Percent),
            '@' => parts.push(Part::Text),
            'E' | 'e' if matches!(characters.get(index), Some('+' | '-')) => {
                parts.push(Part::Exponent(characters[index] == '+'));
                index += 1;
            }
            'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => {
                // A run of the same letter is one part, read once.
                let run = characters[index - 1..]
                    .iter()
                    .take_while(|other| other.eq_ignore_ascii_case(&character))
                    .count();
                index += run - 1;
                parts.push(match character.to_ascii_lowercase() {
                    'y' => Part::Year(run),
                    'm' => Part::Month(run),
                    'd' => Part::Day(run),
                    'h' => Part::Hour(run),
                    _ => Part::Second(run),
                });
            }
            'A' | 'a' => {
                let long: String = characters[index - 1..].iter().take(5).collect();
                let short: String = characters[index - 1..].iter().take(3).collect();
                if long.eq_ignore_ascii_case("AM/PM") {
                    parts.push(Part::Meridiem(true));
                    index += 4;
                } else if short.eq_ignore_ascii_case("A/P") {
                    parts.push(Part::Meridiem(false));
                    index += 2;
                } else {
                    literal(&mut parts, &character.to_string());
                }
            }
            'G' | 'g' => {
                let rest: String = characters[index - 1..].iter().take(7).collect();
                if rest.eq_ignore_ascii_case("General") {
                    parts.push(Part::General);
                    index += 6;
                } else {
                    literal(&mut parts, &character.to_string());
                }
            }
            _ => literal(&mut parts, &character.to_string()),
        }
    }
    minutes(&mut parts);
    let kind = if parts.is_empty() {
        Kind::Empty
    } else if parts.iter().any(Part::is_time) {
        Kind::Date
    } else if parts == [Part::General] || fraction(&parts) {
        Kind::General
    } else {
        Kind::Number(layout(&mut parts))
    };
    Section {
        parts,
        condition,
        kind,
    }
}

/// A fraction such as `# ?/?`: digit placeholders and a `/`.
fn fraction(parts: &[Part]) -> bool {
    parts
        .iter()
        .any(|part| matches!(part, Part::Literal(text) if text == "/"))
        && parts.iter().any(|part| matches!(part, Part::Digit(_)))
}

/// The layout of a number section. Commas between integer digits group thousands; a
/// comma that follows the last integer or fraction digit, directly or after other
/// such commas, scales by 1000 (`#,##0,"k"`, `0.0,,"M"`), and so does any other comma
/// after the integer digits and before the point. These print nothing and leave
/// `parts`; other commas print as they are.
fn layout(parts: &mut Vec<Part>) -> Layout {
    let digit = |part: &Part| matches!(part, Part::Digit(_));
    let positions = |parts: &[Part]| {
        let point = parts.iter().position(|part| *part == Part::Point);
        let exponent_at = parts
            .iter()
            .position(|part| matches!(part, Part::Exponent(_)));
        let end = exponent_at.unwrap_or(parts.len());
        (point, exponent_at, end, point.unwrap_or(end))
    };
    let (point, _, end, integer_end) = positions(parts.as_slice());
    let mut silent = vec![false; parts.len()];
    let mut grouping = false;
    let mut scale = 0;
    let integer = &parts[..integer_end];
    if let (Some(first), Some(last)) = (
        integer.iter().position(digit),
        integer.iter().rposition(digit),
    ) {
        for (index, part) in integer.iter().enumerate().skip(first + 1) {
            if *part == Part::Comma {
                silent[index] = true;
                if index < last {
                    grouping = true;
                } else {
                    scale += 1;
                }
            }
        }
    }
    if let Some(point) = point.filter(|point| *point < end)
        && let Some(last) = parts[point + 1..end].iter().rposition(digit)
    {
        let after = point + 1 + last + 1;
        for (index, part) in parts.iter().enumerate().take(end).skip(after) {
            if *part != Part::Comma {
                break;
            }
            silent[index] = true;
            scale += 1;
        }
    }
    let mut index = 0;
    parts.retain(|_| {
        index += 1;
        !silent[index - 1]
    });
    let (point, exponent_at, end, integer_end) = positions(parts.as_slice());
    let kinds = |range: std::ops::Range<usize>| -> Vec<char> {
        parts[range]
            .iter()
            .filter_map(|part| match part {
                Part::Digit(kind) => Some(*kind),
                _ => None,
            })
            .collect()
    };
    let integer = kinds(0..integer_end);
    Layout {
        integer_end,
        exponent_at,
        integer: integer.len(),
        zeros: integer.iter().filter(|kind| **kind == '0').count(),
        hash_first: integer.first() == Some(&'#'),
        fraction: point
            .filter(|point| *point < end)
            .map_or(Vec::new(), |point| kinds(point + 1..end)),
        exponent: exponent_at.map_or(0, |at| {
            parts[at + 1..].iter().filter(|part| digit(part)).count()
        }),
        grouping,
        scale,
        percent: parts.iter().filter(|part| **part == Part::Percent).count() as i32,
    }
}

/// `m` after hours or before seconds is minutes, not the month.
fn minutes(parts: &mut [Part]) {
    let timed: Vec<usize> = (0..parts.len()).filter(|i| parts[*i].is_time()).collect();
    for (position, &index) in timed.iter().enumerate() {
        let Part::Month(count) = parts[index] else {
            continue;
        };
        if count > 2 {
            continue;
        }
        let after_hour = position.checked_sub(1).is_some_and(|previous| {
            matches!(
                parts[timed[previous]],
                Part::Hour(_) | Part::Elapsed('h', _)
            )
        });
        let before_second = timed
            .get(position + 1)
            .is_some_and(|next| matches!(parts[*next], Part::Second(_) | Part::Elapsed('s', _)));
        if after_hour || before_second {
            parts[index] = Part::Minute(count);
        }
    }
}

/// Excel's General format as a standard-width column shows it: at most 11 characters
/// besides the minus sign. Fixed notation keeps up to ten significant digits, rounded
/// to fit; numbers of twelve or more integer digits, and numbers below 0.0001 whose
/// digits do not fit, are shown in scientific notation with six significant digits
/// (`1.23457E-05`).
fn general(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let magnitude = value.abs();
    let exponent: i32 = format!("{magnitude:.9e}")
        .split_once('e')
        .and_then(|(_, exponent)| exponent.parse().ok())
        .unwrap_or(0);
    if (-9..11).contains(&exponent) {
        let text = fixed(magnitude, (9 - exponent).max(0) as usize);
        if text.len() <= 11 {
            return format!("{sign}{text}");
        }
        // "0." and nine decimals still show six significant digits from 0.0001.
        if exponent >= -4 {
            return format!("{sign}{}", fixed(magnitude, 9));
        }
    }
    let text = format!("{magnitude:.5e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign_e = if exponent < 0 { '-' } else { '+' };
    format!("{sign}{mantissa}E{sign_e}{:02}", exponent.abs())
}

/// `value` (not negative) at `decimals`, without trailing fraction zeros.
fn fixed(value: f64, decimals: usize) -> String {
    let (integer, fraction) = decimal(value, decimals);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        integer
    } else {
        format!("{integer}.{fraction}")
    }
}

/// `value` (not negative) rounded half away from zero at `decimals`, from the 15
/// significant digits Excel keeps: its integer and fraction digits.
fn decimal(value: f64, decimals: usize) -> (String, String) {
    let decimals = decimals.min(30);
    let text = format!("{value:.14e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let digits: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|byte| byte - b'0')
        .collect();
    let kept = exponent + 1 + decimals as i64;
    let mut scaled: Vec<u8> = if kept <= 0 {
        Vec::new()
    } else {
        (0..kept as usize)
            .map(|index| digits.get(index).copied().unwrap_or(0))
            .collect()
    };
    let round_up = kept >= 0 && digits.get(kept as usize).is_some_and(|digit| *digit >= 5);
    if round_up {
        let mut carry = true;
        for digit in scaled.iter_mut().rev() {
            if *digit == 9 {
                *digit = 0;
            } else {
                *digit += 1;
                carry = false;
                break;
            }
        }
        if carry {
            scaled.insert(0, 1);
        }
    }
    let scaled: String = scaled
        .iter()
        .map(|digit| char::from(b'0' + digit))
        .collect();
    let scaled = format!("{scaled:0>width$}", width = decimals + 1);
    let (integer, fraction) = scaled.split_at(scaled.len() - decimals);
    let integer = integer.trim_start_matches('0');
    (
        if integer.is_empty() { "0" } else { integer }.to_owned(),
        fraction.to_owned(),
    )
}

fn group(integer: &str) -> String {
    let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
    for (index, digit) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn number(value: f64, parts: &[Part], layout: &Layout) -> String {
    let mut value = value * 100f64.powi(layout.percent) / 1000f64.powi(layout.scale);
    let decimals = layout.fraction.len();
    let mut power = 0i32;
    if layout.exponent_at.is_some() && value != 0.0 {
        let step = if layout.integer > 1 && layout.hash_first {
            layout.integer as i32
        } else {
            1
        };
        power = value.abs().log10().floor() as i32;
        power -= power.rem_euclid(step);
        if step == 1 {
            power -= layout.integer.saturating_sub(1) as i32;
        }
        value /= 10f64.powi(power);
        // Rounding the mantissa can reach the next power of ten.
        let (whole, _) = decimal(value, decimals);
        if whole.len() > layout.integer.max(1) {
            value /= 10.0;
            power += 1;
        }
    }
    let (mut whole, digits) = decimal(value, decimals);
    if whole == "0" && layout.zeros == 0 {
        whole.clear();
    }
    // ASCII digits only, so placeholders index bytes.
    let whole = format!("{whole:0>width$}", width = layout.zeros);
    let length = whole.len();
    // Trailing fraction zeros vanish under `#` and become spaces under `?`.
    let mut shown: Vec<Option<char>> = digits.chars().map(Some).collect();
    for (position, kind) in layout.fraction.iter().enumerate().rev() {
        if shown.get(position) != Some(&Some('0')) {
            break;
        }
        match kind {
            '#' => shown[position] = None,
            '?' => shown[position] = Some(' '),
            _ => break,
        }
    }
    let mut output = String::new();
    let mut integer_seen = 0;
    let mut fraction_seen = 0;
    let mut exponent_done = false;
    for (index, part) in parts.iter().enumerate() {
        match part {
            Part::Digit(kind) if index < layout.integer_end => {
                if layout.grouping {
                    if integer_seen == 0 {
                        output.push_str(&group(&whole));
                    }
                } else {
                    // Digits fill placeholders from the right; the first takes the rest.
                    let from_right = layout.integer - 1 - integer_seen;
                    if integer_seen == 0 && length > from_right {
                        output.push_str(&whole[..length - from_right]);
                    } else if length > from_right {
                        output.push(char::from(whole.as_bytes()[length - 1 - from_right]));
                    } else if *kind == '?' {
                        output.push(' ');
                    }
                }
                integer_seen += 1;
            }
            Part::Digit(_) if layout.exponent_at.is_some_and(|at| index > at) => {
                if !exponent_done {
                    let width = layout.exponent;
                    output.push_str(&format!("{:0>width$}", power.abs()));
                    exponent_done = true;
                }
            }
            Part::Digit(_) => {
                if let Some(Some(character)) = shown.get(fraction_seen) {
                    output.push(*character);
                }
                fraction_seen += 1;
            }
            Part::Point => output.push('.'),
            Part::Comma => output.push(','),
            Part::Percent => output.push('%'),
            Part::Exponent(plus) => {
                output.push('E');
                if power < 0 {
                    output.push('-');
                } else if *plus {
                    output.push('+');
                }
            }
            Part::Literal(text) => output.push_str(text),
            Part::General | Part::Text => output.push_str(&general(value)),
            _ => (),
        }
    }
    output
}

/// A date and time from Excel's serial day count, 1900 or 1904 system, up to the end
/// of 31 December 9999.
fn date(serial: f64, parts: &[Part], date1904: bool) -> Option<String> {
    let last = LAST_DAY - if date1904 { DAYS_1904 } else { 0 };
    if !(0.0..(last + 1) as f64).contains(&serial) {
        return None;
    }
    let after_seconds = parts
        .iter()
        .position(|part| matches!(part, Part::Second(_) | Part::Elapsed('s', _)));
    let subsecond = after_seconds
        .and_then(|seconds| {
            let rest = &parts[seconds + 1..];
            (rest.first() == Some(&Part::Point)).then(|| {
                rest[1..]
                    .iter()
                    .take_while(|part| **part == Part::Digit('0'))
                    .count()
                    .min(3)
            })
        })
        .unwrap_or(0);
    let units = 10i64.pow(subsecond as u32);
    let mut days = serial.floor() as i64;
    let mut ticks = ((serial - serial.floor()) * 86_400.0 * units as f64).round() as i64;
    if ticks >= 86_400 * units {
        days += 1;
        ticks = 0;
    }
    if days > last {
        return None;
    }
    let seconds_total = ticks / units;
    let (hour, minute, second) = (
        seconds_total / 3600,
        seconds_total / 60 % 60,
        seconds_total % 60,
    );
    let (year, month, day, weekday) = calendar(days, date1904);
    let twelve = parts.iter().any(|part| matches!(part, Part::Meridiem(_)));
    let mut output = String::new();
    let mut index = 0;
    while index < parts.len() {
        match &parts[index] {
            Part::Year(count) if *count <= 2 => output.push_str(&format!("{:02}", year % 100)),
            Part::Year(_) => output.push_str(&format!("{year:04}")),
            Part::Month(1) => output.push_str(&month.to_string()),
            Part::Month(2) => output.push_str(&format!("{month:02}")),
            Part::Month(count) => {
                let name = MONTHS[(month as usize).clamp(1, 12) - 1];
                match count {
                    3 => output.push_str(&name[..3]),
                    4 => output.push_str(name),
                    _ => output.push_str(&name[..1]),
                }
            }
            Part::Day(1) => output.push_str(&day.to_string()),
            Part::Day(2) => output.push_str(&format!("{day:02}")),
            Part::Day(3) => output.push_str(&DAYS[weekday][..3]),
            Part::Day(_) => output.push_str(DAYS[weekday]),
            Part::Hour(count) => {
                let hour = if twelve { (hour + 11) % 12 + 1 } else { hour };
                output.push_str(&pad(hour, *count));
            }
            Part::Minute(count) => output.push_str(&pad(minute, *count)),
            Part::Second(count) => output.push_str(&pad(second, *count)),
            Part::Elapsed(unit, count) => {
                let total = match unit {
                    'h' => days * 24 + hour,
                    'm' => (days * 24 + hour) * 60 + minute,
                    _ => days * 86_400 + seconds_total,
                };
                output.push_str(&pad(total, *count));
            }
            Part::Meridiem(full) => output.push_str(match (hour < 12, full) {
                (true, true) => "AM",
                (false, true) => "PM",
                (true, false) => "A",
                (false, false) => "P",
            }),
            Part::Point if subsecond > 0 && Some(index) > after_seconds => {
                let fraction = ticks % units;
                output.push('.');
                output.push_str(&format!("{fraction:0>subsecond$}"));
                index += subsecond;
            }
            Part::Point => output.push('.'),
            Part::Comma => output.push(','),
            Part::Percent => output.push('%'),
            Part::Literal(text) => output.push_str(text),
            Part::Digit(character) => output.push(*character),
            _ => (),
        }
        index += 1;
    }
    Some(output.trim().to_owned())
}

fn pad(value: i64, count: usize) -> String {
    format!("{value:0>width$}", width = count.min(2))
}

/// (year, month, day, weekday from Sunday) of a serial day. The 1900 system keeps
/// Excel's day 0 (January 0) and 29 February 1900, which never existed.
fn calendar(days: i64, date1904: bool) -> (i64, i64, i64, usize) {
    if !date1904 && days == 0 {
        return (1900, 1, 0, 6);
    }
    if !date1904 && days == 60 {
        return (1900, 2, 29, 3);
    }
    let unix = if date1904 {
        days - 24_107
    } else if days < 60 {
        days - 25_568
    } else {
        days - 25_569
    };
    // Days to civil date (proleptic Gregorian), after Howard Hinnant's algorithm.
    let shifted = unix + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let weekday = (unix + 4).rem_euclid(7) as usize;
    (year, month, day, weekday)
}

#[cfg(test)]
#[path = "numfmt_tests.rs"]
mod tests;
