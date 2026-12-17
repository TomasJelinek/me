//! PresentationML catalog in relationship order, never ZIP-member order.
use crate::{
    OfficeCatalog, OfficeError, OfficeFormat, SlideDescriptor, SlideId,
    document::{Block, Collector, ListItem},
    model::optional,
    package::Package,
    presentation::{Dialect, scan},
    word_styles::{Format, LEVELS, bullet_symbol, counter},
    workbook::related_parts,
    xml::{Element, Namespace, Token},
};
pub(crate) struct Pptx {
    pub catalog: OfficeCatalog,
    pub parts: Vec<String>,
}
impl Pptx {
    pub fn load(package: &mut Package) -> Result<Self, OfficeError> {
        let part = crate::workbook::office_part(package, crate::workbook::PRESENTATION)?;
        let relation_path = crate::workbook::relationships_path(&part);
        let relations = crate::workbook::relationships(package, &relation_path, &part)?;
        let mut xml = package.xml(&part)?;
        let mut stack: Vec<(Namespace, String)> = Vec::new();
        let mut slides = Vec::new();
        let mut parts = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        let mut numeric_ids = std::collections::BTreeSet::new();
        let mut list_seen = false;
        loop {
            match xml.next()? {
                Token::Start(element) => {
                    if stack.is_empty() && !element.is(Namespace::Presentation, "presentation") {
                        return Err(OfficeError::Malformed("presentation root"));
                    }
                    if element.is(Namespace::Presentation, "sldIdLst") {
                        if list_seen || stack.len() != 1 {
                            return Err(OfficeError::Malformed("presentation slide list"));
                        }
                        list_seen = true;
                    }
                    if element.is(Namespace::Presentation, "sldId") {
                        if stack
                            .last()
                            .is_none_or(|(ns, n)| *ns != Namespace::Presentation || n != "sldIdLst")
                        {
                            return Err(OfficeError::Malformed("slide outside slide list"));
                        }
                        if slides.len() >= 4096 {
                            return Err(OfficeError::LimitExceeded("slide descriptors"));
                        }
                        let id = element
                            .attr_ns(Namespace::Relationships, "id")
                            .ok_or(OfficeError::Malformed("slide relationship ID"))?;
                        let number = element
                            .required("id")?
                            .parse::<u32>()
                            .map_err(|_| OfficeError::Malformed("slide numeric ID"))?;
                        if id.is_empty()
                            || id.len() > 1024
                            || number < 256
                            || !ids.insert(id.to_owned())
                            || !numeric_ids.insert(number)
                        {
                            return Err(OfficeError::Malformed("duplicate/invalid slide ID"));
                        }
                        let relationship = relations
                            .iter()
                            .find(|relation| relation.id == id)
                            .ok_or(OfficeError::Malformed("missing slide relationship"))?;
                        if !crate::workbook::kind(&relationship.kind, "slide") {
                            return Err(OfficeError::Malformed(
                                "slide list names a non-slide relationship",
                            ));
                        }
                        let target = relationship
                            .target
                            .as_ref()
                            .ok_or(OfficeError::Malformed("external slide"))?;
                        slides.push(SlideDescriptor {
                            id: SlideId(slides.len() as u16),
                            name: format!("Slide {}", slides.len() + 1),
                        });
                        parts.push(target.clone());
                    }
                    stack.push((element.ns, element.name));
                }
                Token::End(_, _) => {
                    stack.pop();
                }
                Token::Eof => break,
                Token::Text(_) => (),
            }
        }
        drop(xml);
        for part in &parts {
            if !package.contains(part) {
                return Err(OfficeError::Malformed("missing slide member"));
            }
        }
        Ok(Self {
            catalog: OfficeCatalog {
                format: OfficeFormat::Pptx,
                sheets: Vec::new(),
                document: None,
                slides,
            },
            parts,
        })
    }
}
/// A slide reads as PowerPoint's outline does: its title, then the other shapes in
/// the order of the shape tree, then the speaker notes.
///
/// The notes page is optional. Without one, or when the slide's relationships or the
/// notes part cannot be read or the part is not a notes page, the slide shows without
/// notes; a notes part that fails partway adds none of its paragraphs.
pub(crate) fn window(
    package: &mut Package,
    part: &str,
    start: u32,
) -> Result<crate::document::Window, OfficeError> {
    let mut output = Collector::new(start)?;
    for pass in [Pass::Titles, Pass::Body] {
        if output.open() {
            scan(package.xml(part)?, Dialect::Drawing(pass), &mut output)?;
        }
    }
    if output.open()
        && let [Some(notes)] = related_parts(package, part, ["notesSlide"])?
    {
        let mut with_notes = output.clone();
        let scanned = package
            .xml(&notes)
            .and_then(|xml| scan(xml, Dialect::Drawing(Pass::Notes), &mut with_notes));
        if optional(scanned.map(|()| true), || false)? {
            output = with_notes;
        }
    }
    output.finish()
}

/// Which shapes one reading of a slide or notes part shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    /// The title placeholders, shown first as the slide's heading.
    Titles,
    /// Every other shape, table and object, in shape-tree order.
    Body,
    /// The text placeholder of the notes page.
    Notes,
}

/// The bullet a paragraph's own properties set; inherited bullets come from the
/// layout and master, which the preview does not read.
#[derive(Clone, Default)]
enum Bullet {
    #[default]
    Inherited,
    None,
    Symbol(String),
    Number(Numbering),
}

/// An automatic numbering scheme such as `arabicPeriod` or `alphaLcParenR`.
#[derive(Clone, Copy, PartialEq)]
struct Numbering {
    format: Format,
    open: &'static str,
    close: &'static str,
    start: u32,
}
impl Numbering {
    fn parse(element: &Element) -> Self {
        let kind = element.attr("type").unwrap_or("arabicPeriod");
        let format = if kind.starts_with("alphaLc") {
            Format::LowerLetter
        } else if kind.starts_with("alphaUc") {
            Format::UpperLetter
        } else if kind.starts_with("romanLc") {
            Format::LowerRoman
        } else if kind.starts_with("romanUc") {
            Format::UpperRoman
        } else {
            Format::Decimal
        };
        let (open, close) = if kind.ends_with("ParenBoth") {
            ("(", ")")
        } else if kind.ends_with("ParenR") {
            ("", ")")
        } else if kind.ends_with("Period") {
            ("", ".")
        } else if kind.ends_with("Minus") {
            ("", "-")
        } else {
            ("", "")
        };
        let start = element
            .attr("startAt")
            .and_then(|value| value.parse::<u32>().ok())
            .map_or(1, |value| value.clamp(1, 32_767));
        Self {
            format,
            open,
            close,
            start,
        }
    }
}

/// Shape and paragraph state of one pass: which placeholder the open shape is, and
/// the level, bullet and visibility of the open paragraph.
pub(crate) struct Shapes {
    pass: Pass,
    /// Depth of the open `p:sp` and its placeholder type, `obj` when unnamed.
    shape: Option<(usize, Option<String>)>,
    /// The open shape is the slide's title: its first title placeholder.
    title: bool,
    /// A title placeholder came before the open shape; later ones are body text.
    title_seen: bool,
    level: u8,
    bullet: Bullet,
    visible: bool,
    /// The scheme and next value of each level's automatic numbering in the shape.
    numbers: [Option<(Numbering, u32)>; LEVELS],
    notes_started: bool,
    /// The title pass has read the slide's title and stops there.
    finished: bool,
}
impl Shapes {
    pub fn new(pass: Pass) -> Self {
        Self {
            pass,
            shape: None,
            title: false,
            title_seen: false,
            level: 0,
            bullet: Bullet::Inherited,
            visible: false,
            numbers: [None; LEVELS],
            notes_started: false,
            finished: false,
        }
    }
    pub fn root(&self) -> &'static str {
        if self.pass == Pass::Notes {
            "notes"
        } else {
            "sld"
        }
    }
    /// Pictures, charts and other objects count as omitted only in the body pass.
    pub fn shows_objects(&self) -> bool {
        self.pass == Pass::Body
    }
    pub fn shows_paragraph(&self) -> bool {
        self.emits()
    }
    fn placeholder(&self) -> Option<&str> {
        self.shape.as_ref().and_then(|(_, kind)| kind.as_deref())
    }
    fn emits(&self) -> bool {
        let placeholder = self.placeholder();
        match self.pass {
            Pass::Titles => self.title,
            // The title came first, and the slide number repeats the slide's name.
            // Further title placeholders are body text.
            Pass::Body => !self.title && placeholder != Some("sldNum"),
            Pass::Notes => placeholder == Some("body"),
        }
    }
    /// Tracks an element; true when this pass skips it silently.
    pub fn start(&mut self, element: &Element, stack: &[(Namespace, String)]) -> bool {
        let parent = |ns, name| {
            stack
                .last()
                .is_some_and(|(n, value)| *n == ns && value == name)
        };
        match (element.ns, element.name.as_str()) {
            (Namespace::Presentation, "sp") => {
                self.shape = Some((stack.len(), None));
                self.title = false;
                self.numbers = [None; LEVELS];
            }
            (Namespace::Presentation, "ph") if parent(Namespace::Presentation, "nvPr") => {
                if let Some((_, kind @ None)) = &mut self.shape {
                    let placeholder: String = element
                        .attr("type")
                        .unwrap_or("obj")
                        .chars()
                        .take(32)
                        .collect();
                    if matches!(placeholder.as_str(), "title" | "ctrTitle") {
                        self.title = !self.title_seen;
                        self.title_seen = true;
                    }
                    *kind = Some(placeholder);
                }
            }
            (Namespace::Presentation, "txBody") => return !self.emits(),
            // Tables and objects belong to the body pass.
            (Namespace::Presentation, "graphicFrame" | "pic" | "cxnSp" | "contentPart") => {
                return self.pass != Pass::Body;
            }
            (Namespace::Drawing, "p") => {
                self.level = 0;
                self.bullet = Bullet::Inherited;
                self.visible = false;
            }
            (Namespace::Drawing, "pPr") if parent(Namespace::Drawing, "p") => {
                self.level = element
                    .attr("lvl")
                    .and_then(|value| value.parse::<u8>().ok())
                    .map_or(0, |value| value.min(LEVELS as u8 - 1));
            }
            (Namespace::Drawing, name) if parent(Namespace::Drawing, "pPr") => match name {
                "buNone" => self.bullet = Bullet::None,
                "buChar" => {
                    let symbol: String =
                        element.attr("char").unwrap_or("").chars().take(4).collect();
                    self.bullet = Bullet::Symbol(bullet_symbol(&symbol));
                }
                "buBlip" => self.bullet = Bullet::Symbol("\u{2022}".to_owned()),
                "buAutoNum" => self.bullet = Bullet::Number(Numbering::parse(element)),
                _ => (),
            },
            _ => (),
        }
        false
    }
    pub fn text(&mut self, value: &str) {
        self.visible |= value.chars().any(|character| !character.is_whitespace());
    }
    pub fn end(&mut self, depth: usize) {
        if self.shape.as_ref().is_some_and(|(open, _)| *open == depth) {
            // A slide has one title: the rest of the shape tree is the body's.
            self.finished |= self.pass == Pass::Titles && self.title;
            self.shape = None;
            self.title = false;
        }
    }
    pub fn finished(&self) -> bool {
        self.finished
    }
    /// The blocks of a finished paragraph: the notes heading before the first note.
    pub fn paragraph(&mut self, text: String) -> [Option<Block>; 2] {
        if !self.emits() {
            return [None, None];
        }
        let visible = std::mem::take(&mut self.visible);
        let block = |heading, list| {
            Some(Block::Paragraph {
                text,
                heading,
                list,
            })
        };
        match self.pass {
            // Empty title lines and notes before the first note line add nothing.
            Pass::Titles if !visible => [None, None],
            Pass::Titles => [None, block(2, None)],
            Pass::Notes if !visible && !self.notes_started => [None, None],
            Pass::Notes if !self.notes_started => {
                self.notes_started = true;
                let heading = Some(Block::Paragraph {
                    text: "Speaker notes".to_owned(),
                    heading: 2,
                    list: None,
                });
                let list = self.label(visible);
                [heading, block(0, list)]
            }
            Pass::Notes | Pass::Body => {
                let list = self.label(visible);
                [None, block(0, list)]
            }
        }
    }
    /// The bullet or number PowerPoint draws before a paragraph. Content
    /// placeholders bullet every level by default; text boxes bullet nothing.
    fn label(&mut self, visible: bool) -> Option<ListItem> {
        let level = usize::from(self.level);
        let bullet = std::mem::take(&mut self.bullet);
        if !visible {
            return (level > 0).then(|| ListItem {
                label: String::new(),
                level: self.level,
            });
        }
        // A paragraph ends the numbering of deeper levels, and of its own level
        // unless it continues the same scheme.
        for deeper in &mut self.numbers[level + 1..] {
            *deeper = None;
        }
        let label = match bullet {
            Bullet::Number(scheme) => {
                let value = match self.numbers[level] {
                    Some((previous, next)) if previous == scheme => next,
                    _ => scheme.start,
                };
                self.numbers[level] = Some((scheme, value.saturating_add(1)));
                format!(
                    "{}{}{}",
                    scheme.open,
                    counter(value, scheme.format),
                    scheme.close
                )
            }
            other => {
                self.numbers[level] = None;
                match other {
                    Bullet::Symbol(symbol) => symbol,
                    Bullet::Inherited
                        if self.pass == Pass::Body && self.placeholder() == Some("obj") =>
                    {
                        "\u{2022}".to_owned()
                    }
                    _ => String::new(),
                }
            }
        };
        (!label.is_empty() || level > 0).then_some(ListItem {
            label,
            level: self.level,
        })
    }
}
