//! Bounded expansion of references, before usvg converts the document.
//!
//! usvg copies the target of every `use` into its tree, converts marker content once per
//! vertex of each shape that refers to it, and converts or draws pattern, clip-path, mask
//! and filter content once per element that refers to it (`feImage` filter inputs
//! included). This pass walks the document the same way and counts the instantiated
//! elements, the attribute and text bytes the converter parses for them, and the style
//! rules it checks for them. A small file therefore cannot make the converter build an
//! exponential tree. The pass also refuses reference cycles and nesting beyond a depth
//! limit, and names content that is skipped instead of drawn (see `Omission`).
//!
//! usvg also reads presentation values again for every element they apply to: an element
//! looks up inherited values on its ancestors (and walks all of them for `font-size` and
//! `text-decoration`), and a style rule's declarations are copied onto every element it
//! matches, also onto definitions that are never drawn. The pass charges every converted
//! element the presentation values of itself and all its ancestors as data read for it,
//! once per text run for text, and counts copied declarations as attribute data of every
//! element that gets them, so one long value cannot be parsed or copied for thousands of
//! elements. usvg reads presentation attributes in the XLink and XML namespaces too
//! (`xml:fill` paints like `fill`), and so does this pass.
//!
//! Each such lookup compares every attribute of each ancestor it passes, values or not:
//! about 3 ns per ancestor attribute for each element converted and 9 ns per text run, and
//! 0.4 to 0.6 ns per ancestor attribute for each `inherit` value of every element usvg
//! builds, also in definitions that are never drawn. 50,000 rectangles in 60 groups of 60
//! empty attributes took 0.75 s instead of 0.18 s, a never-drawn chain of `use` elements
//! with 60 empty attributes at each of 29 levels, copied 160 times, around 1,000 rectangles
//! with 20 `inherit` values (494 KB) 8.1 s. The pass therefore also charges every converted
//! element one data byte per attribute of itself and its ancestors (`TEXT_ATTRIBUTE_WEIGHT`
//! per text run), and every build one per ancestor attribute for each of its `inherit`
//! values (`builds::Builds::ancestor_attributes`).
//!
//! The pass over-approximates where usvg shares work (cached clip paths, a cascade that
//! picks one of several declarations): it charges every candidate. Its own work is charged
//! too: every element with a referenced ID that it examines, every missing reference and
//! every reference it copies into an inherited list, once per element, and the attributes
//! and child nodes of every instance it walks (`STEP_BYTES`), even those that add no data
//! (comments, unknown elements, empty values): 200,000 comments in a clip path that 500
//! shapes refer to kept the walk busy for 1.8 s, while usvg, which converts the clip path
//! once, needed 7 ms, and 60,000 shapes would have taken minutes.
use super::{
    Omission,
    builds::{self, Refusal},
    document::{SVG_NAMESPACE, kept_by_usvg, limit},
    repairs,
    text_layout::TextLayout,
    tref, use_scan,
};
use resvg::usvg::roxmltree::{Document, Node};
use std::{
    collections::{BTreeSet, HashMap},
    io,
    rc::Rc,
};

/// Deepest nesting, counting elements and the references entered on the way.
pub(super) const MAX_DEPTH: usize = 64;
/// Most memory for the converted tree after expanding references, estimated per converted
/// element (counting each reference to shared content and each marker vertex again) and
/// per byte of attributes, text and presentation values parsed for them. Measured with
/// resvg 0.48.1: about 0.6 to 0.9 KiB per element and 3.5 bytes per byte of path data,
/// rounded up here. So at most 262,144 elements, or 64 MiB of attribute and text data.
pub(super) const MAX_TREE_BYTES: u64 = 256 * 1024 * 1024;
const TREE_BYTES_PER_ELEMENT: u64 = 1024;
const TREE_BYTES_PER_DATA_BYTE: u64 = 4;
/// Data bytes of one reference beyond its ID: the `url(#` and `)` around it.
const REFERENCE_SYNTAX_BYTES: u64 = 6;
/// Most style rule checks: rules in the document's style sheets times converted elements.
pub(super) const MAX_RULE_CHECKS: u64 = 1 << 27;
/// Most bytes the style parser scans: declarations times the bytes of the style sheet or
/// `style` attribute that holds them. simplecss, which usvg parses styles with, ends every
/// declaration value with an error whose line and column it counts from the start of the
/// text, so parsing is quadratic: a 4 MiB style sheet would take hours. 2^32 is a few
/// seconds of release work for a sheet on one line, far less for one with line breaks.
pub(super) const MAX_STYLE_SCAN: u64 = 1 << 32;
/// Data bytes charged for each attribute and child node that the walk steps over when it
/// reaches an element. With one byte a step, `use` elements reaching a group of 200,000
/// comments were refused after 67 million steps and 1.2 s. With four, the 2^26 data bytes
/// of `MAX_TREE_BYTES` allow 2^24 steps: such documents were refused after 0.16 s, and
/// after 0.34 s for 200,000 unknown elements, which take the longest to step over.
const STEP_BYTES: u64 = 4;
/// Weight of a `font-family` or `font` byte read for a text run, against one for other
/// presentation values. usvg keeps a list of family names for every run and matches each
/// name against the fonts: measured 57 bytes of memory and 75 ns per name of a list of
/// one-letter names, against 4 bytes and 11 ns per number of an inherited `stroke-dasharray`.
const TEXT_VALUE_WEIGHT: u64 = 8;

/// Weight of an ancestor attribute for a text run, against one for another element: usvg
/// looks up about three times as many inherited values for a text run (9 ns against 3 ns
/// per ancestor attribute, measured with 60 groups of 60 empty attributes).
const TEXT_ATTRIBUTE_WEIGHT: u64 = 3;

/// What the expansion found.
pub(super) struct Census {
    pub(super) omissions: BTreeSet<Omission>,
    /// The document has text, so the converter needs fonts.
    pub(super) text: bool,
    /// Elements, and their attribute and text bytes, after expanding references.
    pub(super) instances: u64,
    pub(super) data: u64,
    /// Estimated text layout work (`text_layout::MAX_TEXT_LAYOUT`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) text_layout: u64,
    /// Steps of usvg's repair scans (`repairs::MAX_LINK_SCAN`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) repair_scan: u64,
}

impl Census {
    /// Estimated memory of the converted tree.
    pub(super) fn tree_bytes(&self) -> u64 {
        tree_bytes(self.instances, self.data)
    }
}

fn tree_bytes(instances: u64, data: u64) -> u64 {
    instances
        .saturating_mul(TREE_BYTES_PER_ELEMENT)
        .saturating_add(data.saturating_mul(TREE_BYTES_PER_DATA_BYTE))
}

/// The data bytes charged for one reference that the walk looks up or copies for an
/// element. usvg parses an inherited or referenced value again for each element it
/// applies to; charging the walk's own lookups and copies the same way bounds its work by
/// the expansion budget, even for one long value inherited by many elements or one ID
/// repeated on many elements.
fn reference_bytes(id: &str) -> u64 {
    (id.len() as u64).saturating_add(REFERENCE_SYNTAX_BYTES)
}

/// Walk the document as usvg instantiates it. Fails with the exact bound that is exceeded.
pub(super) fn check(document: &Document<'_>) -> io::Result<Census> {
    let mut walk = Walk::new(document)?;
    let context = walk.blank();
    walk.visit(document.root_element(), &context, Reached::Structure, 0)?;
    // usvg also builds what the walk does not reach: definitions where they stand and
    // everything a `use` inside them copies, each copy with its attributes, text and
    // copied style-rule declarations.
    let builds = builds::count(document).map_err(|refusal| match refusal {
        Refusal::Cycle(node) => cycle(document, node),
        Refusal::Depth(node) => depth_limit(document, node),
    })?;
    let steps = use_scan::steps(document);
    tref::check(document, &builds, &steps)?;
    use_scan::check(&builds, &steps)?;
    for node in document.descendants().filter(Node::is_element) {
        let hidden = builds.hidden[node.id().get_usize()];
        if hidden > 0
            && let Some(name) = known(node)
        {
            let copied = walk.declared(node)?.copied;
            let data = data_bytes(node, name).saturating_add(copied);
            walk.charge(hidden, data.saturating_mul(hidden))?;
        }
    }
    // usvg copies style-rule declarations onto every element it keeps, also definitions
    // that nothing refers to, which the walk does not reach.
    if !walk.rules.is_empty() {
        for node in document.descendants().filter(Node::is_element) {
            if !walk.copied[node.id().get_usize()] && known(node).is_some() {
                let copied = walk.declared(node)?.copied;
                walk.charge(0, copied)?;
            }
        }
    }
    inherit_lookups(&mut walk, document, &builds)?;
    // Every build is now within the tree bound, which bounds the repair check's own walk.
    let repair_scan = repairs::check(document, &builds, |node| walk.declared(node))?;
    let checks = walk.instances.saturating_mul(walk.rule_count);
    if checks > MAX_RULE_CHECKS {
        return Err(rule_limit());
    }
    Ok(Census {
        omissions: walk.omissions,
        text: walk.text,
        instances: walk.instances,
        data: walk.data,
        text_layout: walk.layout.total(),
        repair_scan,
    })
}

/// Charge every build of every element one data byte per attribute of its ancestors for
/// each `inherit` value it has, and a `text` element one more: usvg resolves such a value
/// (and the `xml:space` of text) by comparing every attribute of each ancestor in turn,
/// for every build, also in definitions that are never drawn.
fn inherit_lookups<'a, 'input>(
    walk: &mut Walk<'a, 'input>,
    document: &'a Document<'input>,
    builds: &builds::Builds,
) -> io::Result<()> {
    let mut lookups = Vec::new();
    for node in document.descendants().filter(Node::is_element) {
        let index = node.id().get_usize();
        let Some(name) = known(node) else {
            continue;
        };
        if builds.all[index] == 0 {
            continue;
        }
        // Also records the attributes usvg keeps on the element.
        let count = walk.declared(node)?.inherits + u64::from(name == "text");
        if count > 0 {
            lookups.push((index, count));
        }
    }
    if lookups.is_empty() {
        return Ok(());
    }
    let above = builds.ancestor_attributes(document, &walk.attributes);
    let data = lookups.iter().fold(0u64, |total, &(index, count)| {
        total.saturating_add(count.saturating_mul(above[index]))
    });
    walk.charge(0, data)
}

/// The bytes simplecss scans to parse `css`: at most one error per declaration, each
/// counting its line and column from the start of the text.
fn style_scan(css: &str) -> u64 {
    let declarations = css.bytes().filter(|byte| *byte == b':').count() as u64 + 1;
    declarations.saturating_mul(css.len() as u64)
}

fn style_limit() -> io::Error {
    limit(
        "This SVG's style sheets and style attributes are too large to parse, the limit \
         for SVG images."
            .into(),
    )
}

fn rule_limit() -> io::Error {
    limit(format!(
        "This SVG needs more than {MAX_RULE_CHECKS} style rule checks (rules times drawn \
         elements), the limit for SVG images."
    ))
}

/// Presentation properties whose values can refer to elements. Inherited ones come first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Property {
    Fill,
    Stroke,
    MarkerStart,
    MarkerMid,
    MarkerEnd,
    ClipPath,
    Mask,
    Filter,
}

const PROPERTIES: usize = 8;
pub(super) const INHERITED: usize = 5;

fn properties(name: &str) -> &'static [Property] {
    use Property::*;
    match name {
        "fill" => &[Fill],
        "stroke" => &[Stroke],
        "marker-start" => &[MarkerStart],
        "marker-mid" => &[MarkerMid],
        "marker-end" => &[MarkerEnd],
        "marker" => &[MarkerStart, MarkerMid, MarkerEnd],
        "clip-path" => &[ClipPath],
        "mask" => &[Mask],
        "filter" => &[Filter],
        _ => &[],
    }
}

/// What usvg does with a presentation value beyond reading it for its own element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Presentation {
    /// Read by descendants that inherit it or walk their ancestors.
    Value,
    /// Also matched against the fonts for every text run below.
    Text,
}

/// The presentation properties usvg 0.48.1 knows (`AId::is_presentation`), the `font` and
/// `marker` shorthands it expands, and `kerning`, which it looks up on ancestors.
fn presentation(name: &str) -> Option<Presentation> {
    match name {
        "font" | "font-family" => Some(Presentation::Text),
        "alignment-baseline"
        | "background-color"
        | "baseline-shift"
        | "clip-path"
        | "clip-rule"
        | "color"
        | "color-interpolation"
        | "color-interpolation-filters"
        | "color-rendering"
        | "direction"
        | "display"
        | "dominant-baseline"
        | "fill"
        | "fill-opacity"
        | "fill-rule"
        | "filter"
        | "flood-color"
        | "flood-opacity"
        | "font-kerning"
        | "font-optical-sizing"
        | "font-size"
        | "font-size-adjust"
        | "font-stretch"
        | "font-style"
        | "font-variant"
        | "font-variation-settings"
        | "font-weight"
        | "glyph-orientation-horizontal"
        | "glyph-orientation-vertical"
        | "image-rendering"
        | "isolation"
        | "kerning"
        | "letter-spacing"
        | "lighting-color"
        | "marker"
        | "marker-end"
        | "marker-mid"
        | "marker-start"
        | "mask"
        | "mask-type"
        | "mix-blend-mode"
        | "opacity"
        | "overflow"
        | "paint-order"
        | "shape-rendering"
        | "stop-color"
        | "stop-opacity"
        | "stroke"
        | "stroke-dasharray"
        | "stroke-dashoffset"
        | "stroke-linecap"
        | "stroke-linejoin"
        | "stroke-miterlimit"
        | "stroke-opacity"
        | "stroke-width"
        | "text-anchor"
        | "text-decoration"
        | "text-overflow"
        | "text-rendering"
        | "transform"
        | "transform-origin"
        | "unicode-bidi"
        | "vector-effect"
        | "visibility"
        | "white-space"
        | "word-spacing"
        | "writing-mode" => Some(Presentation::Value),
        _ => None,
    }
}

/// Where a declaration comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// A presentation attribute or the element's `style` attribute, whose bytes the
    /// element's attribute data already counts.
    Element,
    /// A style rule: usvg copies the declaration onto every element the rule matches.
    Rule,
}

/// One element's declared reference values: presentation attributes, matching style rules
/// and its `style` attribute. Every declaration's references count.
#[derive(Default)]
pub(super) struct Declared<'a> {
    /// Bytes of the element's presentation declarations (name and value), which usvg reads
    /// for the element and its descendants.
    values: u64,
    /// The part of `values` that text matches against the fonts.
    text_values: u64,
    /// Bytes of style-rule declarations that usvg copies onto the element.
    copied: u64,
    pub(super) targets: [Vec<&'a str>; PROPERTIES],
    /// The property is declared, so it does not inherit unless a value says so.
    pub(super) declared: [bool; PROPERTIES],
    /// A value is `inherit`.
    pub(super) inherit: [bool; PROPERTIES],
    /// Declarations whose value is `inherit`, each resolved on the ancestors.
    inherits: u64,
    /// A value is `context-fill` or `context-stroke` (SVG 2): the paint of the element
    /// that refers to a marker or `use` content.
    context: [bool; PROPERTIES],
}

impl<'a> Declared<'a> {
    /// Record one declaration; returns whether it is a presentation property.
    fn add(
        &mut self,
        name: &str,
        value: &'a str,
        source: Source,
        omissions: &mut BTreeSet<Omission>,
    ) -> bool {
        let name = name.trim();
        let Some(kind) = presentation(name) else {
            return false;
        };
        let bytes = (name.len() + value.len()) as u64;
        self.values = self.values.saturating_add(bytes);
        if kind == Presentation::Text {
            self.text_values = self.text_values.saturating_add(bytes);
        }
        if source == Source::Rule {
            self.copied = self.copied.saturating_add(bytes);
        }
        let properties = properties(name);
        let value = value.trim();
        if value == "inherit" {
            // The `marker` shorthand sets three properties.
            self.inherits = self.inherits.saturating_add(properties.len().max(1) as u64);
        }
        for &property in properties {
            let index = property as usize;
            self.declared[index] = true;
            match value {
                "inherit" => self.inherit[index] = true,
                "context-fill" | "context-stroke" => self.context[index] = true,
                _ => {
                    for url in urls(value) {
                        match url {
                            Some(id) => self.targets[index].push(id),
                            None => {
                                omissions.insert(Omission::OtherFiles);
                            }
                        }
                    }
                }
            }
        }
        true
    }
}

/// The `url(...)` references in a value: `Some(id)` for a local `#id`, `None` for one
/// into another file. Matching is case-insensitive, like CSS functions.
fn urls(value: &str) -> Vec<Option<&str>> {
    let mut found = Vec::new();
    let mut rest = value;
    while let Some(start) = rest
        .as_bytes()
        .windows(4)
        .position(|window| window.eq_ignore_ascii_case(b"url("))
    {
        let inner = &rest[start + 4..];
        let end = inner.find(')').unwrap_or(inner.len());
        let target = inner[..end]
            .trim()
            .trim_matches(|character| character == '"' || character == '\'')
            .trim();
        rest = &inner[end..];
        if !target.is_empty() {
            found.push(target.strip_prefix('#'));
        }
    }
    found
}

/// Reference values that descendants see: the effective values of inherited properties,
/// the element's own values of the others (for a child's `inherit`), and the paint of the
/// element whose marker or `use` content this is (for `context-fill`).
#[derive(Clone)]
struct Context<'a> {
    values: [Rc<[&'a str]>; PROPERTIES],
    paint: Rc<[&'a str]>,
    /// Presentation bytes of the element and all its ancestors (`Declared::values`).
    reads: u64,
    /// The part of `reads` that text matches against the fonts.
    text_reads: u64,
    /// Attributes that usvg keeps on the element and all its ancestors, which every lookup
    /// of an inherited value may compare.
    attributes: u64,
    /// The element is reused content (or inside it), whose use site may set its font size.
    instanced: bool,
}

/// How a walk reached an element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reached {
    /// As a child of a drawn element: definitions are not drawn there.
    Structure,
    /// As the target of a `use`, `feImage` or another reference that draws it.
    Reference,
}

/// What a property reference needs at its target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Paint,
    Marker,
    Effect(Property),
}

struct Walk<'a, 'input> {
    document: &'a Document<'input>,
    ids: HashMap<&'a str, Vec<Node<'a, 'input>>>,
    /// Style rules that declare a presentation property, with those declarations.
    rules: Vec<(simplecss::Selector<'a>, Vec<(&'a str, &'a str)>)>,
    rule_count: u64,
    /// Elements matched against `rules` so far: the walk's own style work.
    matched: u64,
    declared: Vec<Option<Rc<Declared<'a>>>>,
    /// The attributes usvg keeps on each element, by node ID, once `declared` has seen it:
    /// those in its namespaces and the presentation declarations of `style` and style rules.
    attributes: Vec<u64>,
    /// Every element's name when usvg converts it (`known`), by node ID: the walk reaches
    /// some elements many times.
    names: Vec<Option<&'a str>>,
    ancestors: HashMap<usize, Context<'a>>,
    active: Vec<bool>,
    /// Elements whose copied style-rule declarations are charged.
    copied: Vec<bool>,
    nothing: Rc<Declared<'a>>,
    empty: Rc<[&'a str]>,
    omissions: BTreeSet<Omission>,
    text: bool,
    layout: TextLayout,
    instances: u64,
    data: u64,
}

impl<'a, 'input> Walk<'a, 'input> {
    /// One pass over every node: nesting depth, IDs, style rules, scripts and text.
    fn new(document: &'a Document<'input>) -> io::Result<Self> {
        let count = document.descendants().count();
        let mut depth = vec![0u32; count];
        let mut names = vec![None; count];
        let mut ids: HashMap<&'a str, Vec<Node<'a, 'input>>> = HashMap::new();
        let mut sheet = simplecss::StyleSheet::new();
        let mut omissions = BTreeSet::new();
        let mut text = false;
        let mut scan = 0u64;
        for node in document.descendants().filter(Node::is_element) {
            let level = node
                .parent_element()
                .map_or(0, |parent| depth[parent.id().get_usize()])
                + 1;
            depth[node.id().get_usize()] = level;
            names[node.id().get_usize()] = known(node);
            if level as usize > MAX_DEPTH {
                return Err(depth_limit(document, node));
            }
            for attribute in node.attributes() {
                if attribute.name() == "id" {
                    ids.entry(attribute.value()).or_default().push(node);
                }
                if attribute.name() == "style" {
                    scan = scan.saturating_add(style_scan(attribute.value()));
                }
            }
            let svg = node
                .tag_name()
                .namespace()
                .is_none_or(|namespace| namespace == SVG_NAMESPACE);
            let name = node.tag_name().name();
            // usvg reads every element named `style`, whatever its namespace.
            if name == "style"
                && node.attribute("type").is_none_or(|kind| kind == "text/css")
                && let Some(css) = node.text()
            {
                scan = scan.saturating_add(style_scan(css));
                if scan > MAX_STYLE_SCAN {
                    return Err(style_limit());
                }
                sheet.parse_more(css);
            }
            if !svg {
                continue;
            }
            // Scripts and event handlers never run; say so when a document has them.
            if name == "script"
                || node.attributes().any(|attribute| {
                    attribute.namespace().is_none() && attribute.name().starts_with("on")
                })
            {
                omissions.insert(Omission::Scripts);
            }
            text |= name == "text";
        }
        if scan > MAX_STYLE_SCAN {
            return Err(style_limit());
        }
        let rule_count = sheet.rules.len() as u64;
        let layout = TextLayout::new(&sheet);
        let mut rules = Vec::new();
        for rule in sheet.rules {
            let declarations: Vec<_> = rule
                .declarations
                .iter()
                .filter(|declaration| presentation(declaration.name.trim()).is_some())
                .map(|declaration| (declaration.name, declaration.value))
                .collect();
            if !declarations.is_empty() {
                rules.push((rule.selector, declarations));
            }
        }
        let empty: Rc<[&'a str]> = Rc::from(Vec::new());
        Ok(Self {
            document,
            ids,
            rules,
            rule_count,
            matched: 0,
            declared: vec![None; count],
            attributes: vec![0; count],
            names,
            ancestors: HashMap::new(),
            active: vec![false; count],
            copied: vec![false; count],
            nothing: Rc::default(),
            empty,
            omissions,
            text,
            layout,
            instances: 0,
            data: 0,
        })
    }

    fn blank(&self) -> Context<'a> {
        Context {
            values: std::array::from_fn(|_| self.empty.clone()),
            paint: self.empty.clone(),
            reads: 0,
            text_reads: 0,
            attributes: 0,
            instanced: false,
        }
    }

    /// Instantiate `node` and the subtree that the converter instantiates with it.
    fn visit(
        &mut self,
        node: Node<'a, 'input>,
        parent: &Context<'a>,
        reached: Reached,
        depth: usize,
    ) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(depth_limit(self.document, node));
        }
        // usvg drops elements outside the SVG namespace and unknown ones, with their
        // content; `foreignObject` is one of them.
        let Some(name) = self.names[node.id().get_usize()] else {
            return Ok(());
        };
        let index = node.id().get_usize();
        let copied = self.declared(node)?.copied;
        self.copied[index] = true;
        let data = data_bytes(node, name).saturating_add(stepped(node));
        self.charge(1, data.saturating_add(copied))?;
        if reached == Reached::Structure && definition(name) {
            return Ok(());
        }
        self.active[index] = true;
        let mut own = self.context(node, parent)?;
        own.instanced |= reached == Reached::Reference;
        self.read(node, name, &own)?;
        if name == "text" {
            self.layout.charge(&self.ids, node, own.instanced)?;
        }
        let none = self.empty.clone();
        if shape(name) || text_content(name) {
            for property in [Property::Fill, Property::Stroke] {
                for &id in own.values[property as usize].iter() {
                    self.reference(node, id, Use::Paint, depth, 1, &none)?;
                }
            }
        }
        if shape(name) {
            let vertices = vertices(node, name);
            // Marker content may paint with this shape's fill and stroke.
            let paint = self.paint_of(&own)?;
            for (property, count) in [
                (Property::MarkerStart, 1),
                (Property::MarkerMid, vertices),
                (Property::MarkerEnd, 1),
            ] {
                for &id in own.values[property as usize].iter() {
                    self.reference(node, id, Use::Marker, depth, count, &paint)?;
                }
            }
        }
        for property in [Property::ClipPath, Property::Mask, Property::Filter] {
            for &id in own.values[property as usize].iter() {
                self.reference(node, id, Use::Effect(property), depth, 1, &none)?;
            }
        }
        match (name, href(node)) {
            ("use", Some(Href::Local(id))) => {
                // The copy inherits from the `use` element, like a child.
                let mut context = own.clone();
                context.paint = self.paint_of(&own)?;
                for target in self.targets(id)? {
                    if self.active[target.id().get_usize()] {
                        return Err(cycle(self.document, node));
                    }
                    self.visit(target, &context, Reached::Reference, depth + 1)?;
                }
            }
            ("use", Some(Href::Other)) => {
                self.omissions.insert(Omission::OtherFiles);
            }
            ("image" | "feImage", Some(Href::Other)) => {
                self.omissions.insert(Omission::LinkedImages);
            }
            (
                "feImage" | "linearGradient" | "radialGradient" | "pattern" | "filter",
                Some(Href::Local(id)),
            ) => {
                for target in self.targets(id)? {
                    if self.active[target.id().get_usize()] {
                        return Err(cycle(self.document, node));
                    }
                    let context = self.ancestor_context(target)?;
                    self.visit(target, &context, Reached::Reference, depth + 1)?;
                }
            }
            ("textPath" | "tref", Some(Href::Local(id))) => {
                // Text follows the path, or copies the text, of the target element.
                for target in self.targets(id)? {
                    let bytes = data_bytes(target, known(target).unwrap_or_default());
                    self.charge(0, bytes.saturating_add(stepped(target)))?;
                }
            }
            _ => {}
        }
        // A `foreignObject` inside a `switch` with a drawable child shows that child. Decided
        // once per `switch`, not once per child: a switch can have many children.
        let fallback = name == "switch"
            && node
                .children()
                .any(|child| child.is_element() && known(child).is_some());
        for child in node.children().filter(Node::is_element) {
            if child.tag_name().name() == "foreignObject" && !fallback {
                self.omissions.insert(Omission::HtmlContent);
            }
            self.visit(child, &own, Reached::Structure, depth + 1)?;
        }
        self.active[index] = false;
        Ok(())
    }

    /// Instantiate the elements with `id` that the property accepts, `count` times.
    /// Content of a definition inherits from the definition's own ancestors, not from the
    /// referring element; `paint` is the referring element's, for `context-fill`.
    fn reference(
        &mut self,
        from: Node<'a, 'input>,
        id: &'a str,
        usage: Use,
        depth: usize,
        count: u64,
        paint: &Rc<[&'a str]>,
    ) -> io::Result<()> {
        for target in self.targets(id)? {
            let accepted = matches!(
                (usage, known(target)),
                (
                    Use::Paint,
                    Some("pattern" | "linearGradient" | "radialGradient")
                ) | (Use::Marker, Some("marker"))
                    | (Use::Effect(Property::ClipPath), Some("clipPath"))
                    | (Use::Effect(Property::Mask), Some("mask"))
                    | (Use::Effect(Property::Filter), Some("filter"))
            );
            if !accepted {
                continue;
            }
            if self.active[target.id().get_usize()] {
                // usvg skips a marker within its own content; any other cycle is refused.
                if usage == Use::Marker {
                    continue;
                }
                return Err(cycle(self.document, from));
            }
            let mut context = self.ancestor_context(target)?;
            context.paint = paint.clone();
            self.repeat(count, |walk| {
                walk.visit(target, &context, Reached::Reference, depth + 1)
            })?;
        }
        Ok(())
    }

    /// Run `visit` once and charge its cost `count - 1` more times.
    fn repeat(
        &mut self,
        count: u64,
        visit: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> io::Result<()> {
        if count == 0 {
            return Ok(());
        }
        let (instances, data) = (self.instances, self.data);
        visit(self)?;
        let more = count - 1;
        self.charge(
            (self.instances - instances).saturating_mul(more),
            (self.data - data).saturating_mul(more),
        )
    }

    fn charge(&mut self, instances: u64, data: u64) -> io::Result<()> {
        self.instances = self.instances.saturating_add(instances);
        self.data = self.data.saturating_add(data);
        if tree_bytes(self.instances, self.data) > MAX_TREE_BYTES {
            return Err(limit(format!(
                "This SVG needs more than {} MiB for its elements and their data once its \
                 references and inherited values are expanded, the limit for SVG images.",
                MAX_TREE_BYTES >> 20
            )));
        }
        Ok(())
    }

    /// Charge the presentation values that usvg may read, and keep parsed, to convert
    /// `node` as its data: its own and its ancestors', once per text run of text, whose font
    /// lists weigh more. Every attribute of the element and its ancestors adds a byte (more
    /// for text), for the lookups that compare it.
    fn read(&mut self, node: Node<'a, 'input>, name: &str, own: &Context<'a>) -> io::Result<()> {
        if !text_content(name) {
            return self.charge(0, own.reads.saturating_add(own.attributes));
        }
        let runs = node.children().filter(Node::is_text).count().max(1) as u64;
        let weighted = own
            .text_reads
            .saturating_mul(TEXT_VALUE_WEIGHT - 1)
            .saturating_add(own.reads)
            .saturating_add(own.attributes.saturating_mul(TEXT_ATTRIBUTE_WEIGHT));
        self.charge(0, weighted.saturating_mul(runs))
    }

    /// The elements with `id`, each charged as an examined reference (a missing one once).
    fn targets(&mut self, id: &str) -> io::Result<Vec<Node<'a, 'input>>> {
        let targets = self.ids.get(id).cloned().unwrap_or_default();
        self.charge(
            0,
            reference_bytes(id).saturating_mul(targets.len().max(1) as u64),
        )?;
        Ok(targets)
    }

    /// A reference list without repeats, charged for every value it copies. Repeats would
    /// otherwise double with each `use` or marker level that passes `context-fill` and
    /// `context-stroke` on, and an element refers to each target once.
    fn list(&mut self, mut values: Vec<&'a str>) -> io::Result<Rc<[&'a str]>> {
        let bytes = values
            .iter()
            .fold(0u64, |bytes, id| bytes.saturating_add(reference_bytes(id)));
        self.charge(0, bytes)?;
        values.sort_unstable();
        values.dedup();
        Ok(Rc::from(values))
    }

    /// The paint of an element, for `context-fill` and `context-stroke` in its marker or
    /// `use` content.
    fn paint_of(&mut self, own: &Context<'a>) -> io::Result<Rc<[&'a str]>> {
        let fill = &own.values[Property::Fill as usize];
        let stroke = &own.values[Property::Stroke as usize];
        if stroke.is_empty() {
            return Ok(fill.clone());
        }
        self.list(fill.iter().chain(stroke.iter()).copied().collect())
    }

    /// The values `node` declares, combined with the parent's.
    fn context(&mut self, node: Node<'a, 'input>, parent: &Context<'a>) -> io::Result<Context<'a>> {
        let declared = self.declared(node)?;
        let mut own = parent.clone();
        own.reads = parent.reads.saturating_add(declared.values);
        own.text_reads = parent.text_reads.saturating_add(declared.text_values);
        own.attributes = parent
            .attributes
            .saturating_add(self.attributes[node.id().get_usize()]);
        for index in 0..PROPERTIES {
            if !declared.declared[index] {
                if index >= INHERITED {
                    own.values[index] = self.empty.clone();
                }
                continue;
            }
            let mut values = declared.targets[index].clone();
            if declared.inherit[index] {
                values.extend(parent.values[index].iter());
            }
            if declared.context[index] {
                values.extend(parent.paint.iter());
            }
            own.values[index] = self.list(values)?;
        }
        Ok(own)
    }

    /// The context that a definition's content inherits: its document ancestors' values.
    fn ancestor_context(&mut self, node: Node<'a, 'input>) -> io::Result<Context<'a>> {
        let Some(parent) = node.parent_element() else {
            return Ok(self.blank());
        };
        let index = parent.id().get_usize();
        if let Some(context) = self.ancestors.get(&index) {
            return Ok(context.clone());
        }
        let above = self.ancestor_context(parent)?;
        let context = self.context(parent, &above)?;
        self.ancestors.insert(index, context.clone());
        Ok(context)
    }

    fn declared(&mut self, node: Node<'a, 'input>) -> io::Result<Rc<Declared<'a>>> {
        let index = node.id().get_usize();
        if let Some(declared) = &self.declared[index] {
            return Ok(declared.clone());
        }
        // The final check bounds rules times drawn elements only after the walk; matching
        // here is bounded as it goes, or a small file with many rules and elements would
        // keep this pass busy for minutes before that check refuses it.
        if !self.rules.is_empty() {
            self.matched += 1;
            if self.matched.saturating_mul(self.rule_count) > MAX_RULE_CHECKS {
                return Err(rule_limit());
            }
        }
        let mut declared = Declared::default();
        let mut any = false;
        let mut kept = 0u64;
        for attribute in node.attributes() {
            if !kept_by_usvg(attribute.namespace()) {
                continue;
            }
            kept += 1;
            if attribute.name() == "style" {
                for declaration in simplecss::DeclarationTokenizer::from(attribute.value()) {
                    let added = declared.add(
                        declaration.name,
                        declaration.value,
                        Source::Element,
                        &mut self.omissions,
                    );
                    any |= added;
                    kept += u64::from(added);
                }
            } else {
                any |= declared.add(
                    attribute.name(),
                    attribute.value(),
                    Source::Element,
                    &mut self.omissions,
                );
            }
        }
        for (selector, declarations) in &self.rules {
            if selector.matches(&XmlNode(node)) {
                for (name, value) in declarations {
                    let added = declared.add(name, value, Source::Rule, &mut self.omissions);
                    any |= added;
                    kept += u64::from(added);
                }
            }
        }
        self.attributes[index] = kept;
        let declared = if any {
            Rc::new(declared)
        } else {
            self.nothing.clone()
        };
        self.declared[index] = Some(declared.clone());
        Ok(declared)
    }
}

/// The element's name when usvg converts it: SVG namespace (or none) and a known name.
pub(super) fn known<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    if !node
        .tag_name()
        .namespace()
        .is_none_or(|namespace| namespace == SVG_NAMESPACE)
    {
        return None;
    }
    let name = node.tag_name().name();
    matches!(
        name,
        "a" | "circle"
            | "clipPath"
            | "defs"
            | "ellipse"
            | "feBlend"
            | "feColorMatrix"
            | "feComponentTransfer"
            | "feComposite"
            | "feConvolveMatrix"
            | "feDiffuseLighting"
            | "feDisplacementMap"
            | "feDistantLight"
            | "feDropShadow"
            | "feFlood"
            | "feFuncA"
            | "feFuncB"
            | "feFuncG"
            | "feFuncR"
            | "feGaussianBlur"
            | "feImage"
            | "feMerge"
            | "feMergeNode"
            | "feMorphology"
            | "feOffset"
            | "fePointLight"
            | "feSpecularLighting"
            | "feSpotLight"
            | "feTile"
            | "feTurbulence"
            | "filter"
            | "g"
            | "image"
            | "line"
            | "linearGradient"
            | "marker"
            | "mask"
            | "path"
            | "pattern"
            | "polygon"
            | "polyline"
            | "radialGradient"
            | "rect"
            | "stop"
            | "style"
            | "svg"
            | "switch"
            | "symbol"
            | "text"
            | "textPath"
            | "tref"
            | "tspan"
            | "use"
    )
    .then_some(name)
}

/// Elements drawn only through a reference, never where they stand.
pub(super) fn definition(name: &str) -> bool {
    matches!(
        name,
        "clipPath"
            | "defs"
            | "filter"
            | "linearGradient"
            | "marker"
            | "mask"
            | "pattern"
            | "radialGradient"
            | "style"
            | "symbol"
    )
}

fn shape(name: &str) -> bool {
    matches!(
        name,
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
    )
}

/// Elements whose text usvg lays out; a link inside text paints like a `tspan`.
pub(super) fn text_content(name: &str) -> bool {
    matches!(name, "text" | "tspan" | "textPath" | "tref" | "a")
}

/// A bound on a shape's vertices, where a mid marker is drawn. In path data every vertex
/// needs two numbers or a closing `z`, except horizontal and vertical lines (one number)
/// and arcs (at least five numbers as written, for up to four curves).
fn vertices(node: Node<'_, '_>, name: &str) -> u64 {
    match name {
        "path" => {
            let data = node.attribute("d").unwrap_or_default();
            let closes = data
                .bytes()
                .filter(|byte| matches!(byte, b'z' | b'Z'))
                .count() as u64;
            let numbers = numbers(data);
            let per_vertex = if data.contains(['H', 'h', 'V', 'v', 'A', 'a']) {
                numbers
            } else {
                numbers.div_ceil(2)
            };
            per_vertex + closes + 1
        }
        "polyline" | "polygon" => {
            numbers(node.attribute("points").unwrap_or_default()).div_ceil(2) + 2
        }
        "line" => 2,
        // Rectangles with rounded corners, circles and ellipses become a few curves.
        _ => 16,
    }
}

/// Numbers in a number list or path data: an optional sign, digits with at most one
/// decimal point and an optional exponent. Arc flags written together with the next
/// number count once with it, which still leaves at least five numbers per arc.
fn numbers(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let (mut count, mut index) = (0, 0);
    while index < bytes.len() {
        let start = index;
        if matches!(bytes[index], b'+' | b'-') {
            index += 1;
        }
        let (mut digits, mut point) = (false, false);
        while let Some(&byte) = bytes.get(index) {
            match byte {
                b'0'..=b'9' => digits = true,
                b'.' if !point => point = true,
                _ => break,
            }
            index += 1;
        }
        if digits {
            count += 1;
            if bytes
                .get(index)
                .is_some_and(|byte| matches!(byte, b'e' | b'E'))
            {
                let mut exponent = index + 1;
                if bytes
                    .get(exponent)
                    .is_some_and(|byte| matches!(byte, b'+' | b'-'))
                {
                    exponent += 1;
                }
                if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
                    index = exponent;
                    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                        index += 1;
                    }
                }
            }
        } else if index == start {
            index += 1;
        }
    }
    count
}

/// What the walk steps over for one instance of an element, charged as data: its
/// attributes and its child nodes of every kind, `STEP_BYTES` each.
fn stepped(node: Node<'_, '_>) -> u64 {
    ((node.attributes().len() + node.children().count()) as u64).saturating_mul(STEP_BYTES)
}

/// Bytes the converter parses for one instance: attribute values and direct text.
fn data_bytes(node: Node<'_, '_>, name: &str) -> u64 {
    let attributes: usize = node
        .attributes()
        .map(|attribute| attribute.value().len())
        .sum();
    let text: usize = if text_content(name) {
        node.children()
            .filter(Node::is_text)
            .filter_map(|child| child.text())
            .map(str::len)
            .sum()
    } else {
        0
    };
    (attributes + text) as u64
}

pub(super) enum Href<'a> {
    Local(&'a str),
    Other,
}

/// The reference usvg follows: an unprefixed `href` wins over `xlink:href` in any
/// attribute order; other namespaces are ignored. `data:` images are embedded, not links.
pub(super) fn href<'a>(node: Node<'a, '_>) -> Option<Href<'a>> {
    const XLINK: &str = "http://www.w3.org/1999/xlink";
    let value = node
        .attributes()
        .find(|attribute| attribute.name() == "href" && attribute.namespace().is_none())
        .or_else(|| {
            node.attributes().find(|attribute| {
                attribute.name() == "href" && attribute.namespace() == Some(XLINK)
            })
        })?
        .value()
        .trim();
    if value.is_empty()
        || value
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
    {
        return None;
    }
    Some(match value.strip_prefix('#') {
        Some(id) => Href::Local(id),
        None => Href::Other,
    })
}

fn line(document: &Document<'_>, node: Node<'_, '_>) -> u32 {
    document.text_pos_at(node.range().start).row
}

fn depth_limit(document: &Document<'_>, node: Node<'_, '_>) -> io::Error {
    limit(format!(
        "This SVG nests elements and references more than {MAX_DEPTH} levels deep (line {}), \
         the limit for SVG images.",
        line(document, node)
    ))
}

pub(super) fn cycle(document: &Document<'_>, node: Node<'_, '_>) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "This SVG is invalid: the reference on line {} leads back to itself.",
            line(document, node)
        ),
    )
}

#[cfg(test)]
thread_local! {
    /// Attribute comparisons made by style-rule matching on this thread.
    static MATCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Style-rule matching exactly as usvg does it, so the same rules apply.
struct XmlNode<'a, 'input>(Node<'a, 'input>);

impl simplecss::Element for XmlNode<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(XmlNode)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(XmlNode)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, name: &str, operator: simplecss::AttributeOperator) -> bool {
        #[cfg(test)]
        MATCHES.set(MATCHES.get() + 1);
        self.0
            .attribute(name)
            .is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild)
            && self.0.prev_sibling_element().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::{check, numbers};

    fn instances(body: &str) -> u64 {
        let mut text = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#
        );
        let document = super::super::document::parse(&mut text).unwrap();
        check(&document).unwrap().instances
    }

    #[test]
    fn markers_count_per_vertex_with_the_paint_and_rules_they_take() {
        const DEFS: &str = r##"<pattern id="p" width="1" height="1"><rect width="1" height="1"/><rect width="1" height="1"/><rect width="1" height="1"/><rect width="1" height="1"/></pattern><marker id="m"><path d="M0 0h1" fill="context-fill"/></marker>"##;
        let plain = instances(&format!(
            r##"{DEFS}<path d="M0 0L1 0L2 0L3 0L4 0" fill="url(#p)"/>"##
        ));
        let marked = instances(&format!(
            r##"{DEFS}<path d="M0 0L1 0L2 0L3 0L4 0" fill="url(#p)" marker-mid="url(#m)"/>"##
        ));
        // At least the three middle vertices draw the marker, and each marker path paints
        // with the pattern of the shape (context-fill): five elements per vertex.
        assert!(marked >= plain + 3 * 7, "{plain} {marked}");
        let styled = instances(&format!(
            r##"<style>.arrow {{ marker-mid: url(#m) }}</style>{DEFS}<path class="arrow" d="M0 0L1 0L2 0L3 0L4 0" fill="url(#p)"/>"##
        ));
        assert!(styled >= marked, "{marked} {styled}");
    }

    fn refusal(svg: String) -> String {
        let mut text = svg;
        let document = super::super::document::parse(&mut text).unwrap();
        match check(&document) {
            Ok(_) => panic!("the document was not refused"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn style_rule_matching_is_bounded_while_walking() {
        // 200 rules that declare a reference among 15,000, against 20,000 elements: four
        // million selector matches if the walk matched every element before its final
        // check, and 15,000 x 262,144 at the element limit. The walk stops matching once
        // the elements it matched times the rules exceed the bound.
        let rules = format!(
            "{}{}",
            ".c{fill:url(#a)}\n".repeat(200),
            ".d{x:y}\n".repeat(14_800)
        );
        let elements = "<g/>".repeat(20_000);
        super::MATCHES.set(0);
        let error = refusal(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><style>{rules}</style>{elements}</svg>"#
        ));
        assert!(error.contains("style rule checks"), "{error}");
        let bound = super::MAX_RULE_CHECKS / 15_000 * 200 + 200;
        let matches = super::MATCHES.get();
        assert!(matches <= bound, "{matches} > {bound}");
    }

    #[test]
    fn quadratic_style_parsing_is_refused_before_parsing() {
        // simplecss counts each declaration's line and column from the start of the
        // text: 30,000 declarations on one 210 KB line scan 6.3 billion bytes.
        let rules = ".d{x:y}".repeat(30_000);
        let error = refusal(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><style>{rules}</style></svg>"#
        ));
        assert!(error.contains("too large to parse"), "{error}");
        let declarations = "x:y;".repeat(40_000);
        let error = refusal(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><g style="{declarations}"/></svg>"#
        ));
        assert!(error.contains("too large to parse"), "{error}");
        // An ordinary style sheet stays well inside the bound.
        let rules = ".d{fill:red;stroke:blue}\n".repeat(2_000);
        let mut text = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><style>{rules}</style><g class="d"/></svg>"#
        );
        let document = super::super::document::parse(&mut text).unwrap();
        assert!(check(&document).is_ok());
    }

    #[test]
    fn numbers_are_counted_like_an_svg_number_parser() {
        for (text, count) in [
            ("", 0),
            ("M0 0L10-5", 4),
            ("0.5.5", 2),
            ("-.5e-3+2E2", 2),
            ("1e", 1),
            ("--5", 1),
            ("12.25,600.0 13,4", 4),
            ("a1 1 0 0110 10", 5),
        ] {
            assert_eq!(numbers(text), count, "{text}");
        }
    }
}
