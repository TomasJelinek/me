//! Bounded repairs of references back into patterns, clip paths, masks and filters,
//! before usvg converts the document.
//!
//! When usvg 0.48.1 has built its own tree (`builds`), it repairs the references that lead
//! back into the content they belong to (`fix_recursive_patterns` and `fix_recursive_links`
//! in `parser/svgtree/parse.rs`), in five passes: `fill` and `stroke` in patterns,
//! `clip-path` in clip paths, `mask` in masks and `filter` in filters. Each pass walks the
//! whole tree and, for every such container it built (also definitions that are never
//! drawn, and the copies that `use` elements make), every element of its content, the
//! container included, reading the pass's property. A reference to the container itself is
//! replaced with `none`. A reference to any other element, whatever its kind, walks all of
//! that element's content too, looking for a reference back to the container. After each
//! repair the pass starts again from the top of the tree. The other bounds do not charge
//! that work for content that is never drawn: an unused clip path of 20,000 rectangles
//! that each refer to another clip path of 20,000 (680 KB) took 2.4 s, the same with
//! patterns 1.5 s, and an unused pattern of 30,000 rectangles that each paint with it
//! (660 KB) took 5.3 s, a time that grows with the square of the count.
//!
//! This pass refuses every reference that usvg would repair, as the reference walk refuses
//! the cycles it draws: usvg only replaces such a reference with `none`, drawing nothing
//! for it, and each one would cost another scan of the whole tree. Without repairs, usvg
//! scans once per pass, and this pass charges that scan before it searches for references
//! back: the elements usvg built, and for every build of a container the nodes and
//! attributes of its content (`use` copies included) and of every element that its content
//! names with the pass's property. A document over `MAX_LINK_SCAN` is refused.
//!
//! The search follows usvg: the containers where they stand (copies have no ID, so nothing
//! can refer to them), the element usvg finds for an ID (the last one where it stands with
//! it), and `inherit` values copied from the nearest ancestor that declares the property
//! (only from the parent for clip paths, masks and filters, which are not inherited). Like
//! the reference walk it takes every candidate value of a property (attribute, style rules
//! and `style` attribute) where usvg's cascade takes one. The search walks each named
//! element's content once per pass, and charges what it visits against what the scan
//! leaves of the bound (`SEARCH_STEPS`).
use super::{
    builds::Builds,
    document::{kept_by_usvg, limit},
    references::{Declared, INHERITED, Property, cycle, known, text_content},
};
use resvg::usvg::roxmltree::{Document, Node};
use std::{
    collections::{HashMap, HashSet},
    io,
    rc::Rc,
};

/// Most repair scan steps: in each of usvg's five passes the elements it built, and for
/// every build of a container the nodes and attributes of its content and of every element
/// that content names. A step took 3.9 ns (plain rectangles in a pattern that another
/// pattern's content names) and 5.9 ns (the same with clip paths), and 14.6 ns where every
/// step reads a reference (rectangles that each clip with another clip path), so 2^24 steps
/// is 0.07 to 0.25 s: 4,000 rectangles that each refer to a clip path of 4,000 are drawn,
/// and usvg took 83 ms for them. An ordinary document needs about five steps per element
/// and the size of the few small definitions that pattern, clip path, mask and filter
/// content names (gradients, other patterns): the flowchart and map exports of the tests
/// (20,000 elements each, with a pattern, a filter, clip paths and a mask) need 36,000 and
/// 111,000.
pub(super) const MAX_LINK_SCAN: u64 = 1 << 24;

/// usvg's repair passes: the property it reads, and the kind of container it reads it in
/// (an index into `CONTAINERS`).
const PASSES: [(Property, usize); 5] = [
    (Property::Fill, 0),
    (Property::Stroke, 0),
    (Property::ClipPath, 1),
    (Property::Mask, 2),
    (Property::Filter, 3),
];

/// The containers usvg repairs references in. Patterns are compared by ID, the others by
/// the element usvg finds for the ID.
const CONTAINERS: [&str; 4] = ["pattern", "clipPath", "mask", "filter"];

/// Steps charged for each element that the search's own walks visit, against what usvg's
/// scan leaves of `MAX_LINK_SCAN`: a visit took about 60 ns here, against usvg's 4 to 15 ns
/// a step, so the search stops after at most a million visits (about 60 ms).
const SEARCH_STEPS: u64 = 16;

/// Refuse a document whose repair scans exceed `MAX_LINK_SCAN`, or in which usvg would
/// repair a reference; returns the steps of usvg's scans. `declared` gives an element's
/// declarations (the reference walk's).
pub(super) fn check<'a, 'input>(
    document: &'a Document<'input>,
    builds: &Builds,
    declared: impl FnMut(Node<'a, 'input>) -> io::Result<Rc<Declared<'a>>>,
) -> io::Result<u64> {
    let tree = Tree::new(document, builds, declared)?;
    let steps = tree.steps(builds);
    if steps > MAX_LINK_SCAN {
        return Err(scan_limit());
    }
    tree.search(MAX_LINK_SCAN - steps)?;
    Ok(steps)
}

fn scan_limit() -> io::Error {
    limit(format!(
        "This SVG's patterns, clip paths, masks and filters need more than {MAX_LINK_SCAN} \
         scan steps for references back into them, the limit for SVG images."
    ))
}

/// usvg's tree, as the XML elements it builds and the counts of `builds`.
struct Tree<'a, 'input> {
    document: &'a Document<'input>,
    nodes: Vec<Node<'a, 'input>>,
    /// The name of every element usvg builds, by node ID.
    names: Vec<Option<&'a str>>,
    /// The element each `use` copies, by node ID.
    targets: HashMap<usize, usize>,
    /// The declarations of every element usvg builds.
    declared: Vec<Option<Rc<Declared<'a>>>>,
    /// The element usvg finds for an ID: the last one with it where it stands.
    found: HashMap<&'a str, usize>,
    /// Containers where they stand outside other containers, in document order.
    tops: Vec<usize>,
    /// The IDs a reference back may name, by kind of container: those of patterns where
    /// they stand, and those for which usvg finds a container of the other kinds.
    keys: [HashSet<&'a str>; 4],
    /// The nodes and attributes of every element's content in usvg's tree, copies
    /// included, by node ID: what a walk of it that reads every element visits.
    content: Vec<u64>,
    /// The element's content has a value that names an element or is `inherit`, in any
    /// pass.
    refers: Vec<bool>,
    /// Per pass: the element's content has a value that names a container of the pass's
    /// kind (`keys`), so a reference back may be found in it.
    named: [Vec<bool>; 5],
    /// Per pass: an `inherit` in the element's content copies a value from above the
    /// element. Every other `inherit` copies a value found in the content.
    above: [Vec<bool>; 5],
    empty: Rc<[&'a str]>,
}

impl<'a, 'input> Tree<'a, 'input> {
    fn new(
        document: &'a Document<'input>,
        builds: &Builds,
        mut declare: impl FnMut(Node<'a, 'input>) -> io::Result<Rc<Declared<'a>>>,
    ) -> io::Result<Self> {
        let nodes: Vec<Node<'a, 'input>> = document.descendants().collect();
        let count = nodes.len();
        let mut names = vec![None; count];
        let mut declared = vec![None; count];
        // Elements where they stand (not copies), and those inside a container there.
        let mut standing = vec![false; count];
        let mut contained = vec![false; count];
        let mut found = HashMap::new();
        let mut tops = Vec::new();
        let mut keys: [HashSet<&'a str>; 4] = Default::default();
        for node in document.descendants().filter(Node::is_element) {
            let index = node.id().get_usize();
            let Some(name) = built(node) else {
                continue;
            };
            names[index] = Some(name);
            declared[index] = Some(declare(node)?);
            let (stands, inside) = match node.parent_element() {
                None => (true, false),
                Some(parent) => {
                    let above = parent.id().get_usize();
                    let parent_name = names[above].unwrap_or_default();
                    (
                        standing[above] && builds_child(parent_name, name),
                        contained[above] || CONTAINERS.contains(&parent_name),
                    )
                }
            };
            if stands {
                standing[index] = true;
                contained[index] = inside;
                if let Some(id) = id(node) {
                    found.insert(id, index);
                    if name == CONTAINERS[0] {
                        keys[0].insert(id);
                    }
                }
                if !inside && CONTAINERS.contains(&name) {
                    tops.push(index);
                }
            }
        }
        for (&id, &index) in &found {
            if let Some(kind) = kind(names[index]) {
                keys[kind].insert(id);
            }
        }
        let targets = builds.uses.iter().copied().collect();
        let mut tree = Self {
            document,
            nodes,
            names,
            targets,
            declared,
            found,
            tops,
            keys,
            content: vec![0; count],
            refers: vec![false; count],
            named: std::array::from_fn(|_| vec![false; count]),
            above: std::array::from_fn(|_| vec![false; count]),
            empty: Rc::from(Vec::new()),
        };
        tree.measure(builds);
        Ok(tree)
    }

    /// Fill `content`, `refers`, `named` and `above`, every element after its content.
    fn measure(&mut self, builds: &Builds) {
        for &index in builds.order.iter().rev() {
            let Some(name) = self.names[index] else {
                continue;
            };
            let node = self.nodes[index];
            let mut content = 1 + node.attributes().len() as u64;
            if text_content(name) {
                content += node.children().filter(Node::is_text).count() as u64;
            }
            let mut refers = false;
            let mut named = [false; 5];
            let mut above = [false; 5];
            // Below an element that declares an inherited property, an `inherit` copies its
            // value; below one that does not, what is above it. A property that is not
            // inherited copies from the parent only.
            let mut passes_above = [false; 5];
            if let Some(declared) = &self.declared[index] {
                for (pass, &(property, kind)) in PASSES.iter().enumerate() {
                    let property = property as usize;
                    if declared.declared[property] {
                        let targets = &declared.targets[property];
                        let inherit = declared.inherit[property];
                        refers |= inherit || !targets.is_empty();
                        named[pass] = targets
                            .iter()
                            .any(|target| self.keys[kind].contains(target));
                        above[pass] = inherit;
                    } else {
                        passes_above[pass] = property < INHERITED;
                    }
                }
            }
            for child in self.children(index) {
                content = content.saturating_add(self.content[child]);
                refers |= self.refers[child];
                for pass in 0..PASSES.len() {
                    named[pass] |= self.named[pass][child];
                    above[pass] |= passes_above[pass] && self.above[pass][child];
                }
            }
            self.content[index] = content;
            self.refers[index] = refers;
            for pass in 0..PASSES.len() {
                self.named[pass][index] = named[pass];
                self.above[pass][index] = above[pass];
            }
        }
    }

    /// The steps of usvg's five scans when it repairs nothing.
    fn steps(&self, builds: &Builds) -> u64 {
        let built = (0..self.nodes.len())
            .filter(|&index| self.names[index].is_some())
            .fold(0u64, |total, index| total.saturating_add(builds.all[index]));
        let mut total = 0u64;
        for &(property, kind) in &PASSES {
            let property = property as usize;
            // Content that a value names: the element usvg finds for each candidate, and
            // for `inherit` the largest that any value of the property names.
            let named = |declared: &Declared<'a>| {
                declared.targets[property]
                    .iter()
                    .filter_map(|target| self.found.get(target))
                    .map(|&index| self.content[index])
                    .max()
                    .unwrap_or(0)
            };
            let largest = self
                .declared
                .iter()
                .flatten()
                .filter(|declared| declared.declared[property])
                .map(|declared| named(declared))
                .max()
                .unwrap_or(0);
            let mut linked = vec![0u64; self.nodes.len()];
            for &index in builds.order.iter().rev() {
                let Some(declared) = &self.declared[index] else {
                    continue;
                };
                let mut sum = 0u64;
                if declared.declared[property] {
                    sum = named(declared);
                    if declared.inherit[property] {
                        sum = sum.max(largest);
                    }
                }
                for child in self.children(index) {
                    sum = sum.saturating_add(linked[child]);
                }
                linked[index] = sum;
            }
            let mut steps = built;
            for (index, linked) in linked.into_iter().enumerate() {
                if self.names[index] == Some(CONTAINERS[kind]) {
                    let scanned = self.content[index].saturating_add(linked);
                    steps = steps.saturating_add(builds.all[index].saturating_mul(scanned));
                }
            }
            total = total.saturating_add(steps);
        }
        total
    }

    /// The elements usvg builds below an element: its children, or the target of a `use`.
    fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let name = self.names[index].unwrap_or_default();
        let copied = if name == "use" {
            self.targets.get(&index).copied()
        } else {
            None
        };
        let children = (name != "use")
            .then_some(self.nodes[index])
            .into_iter()
            .flat_map(|node| node.children())
            .map(|child| child.id().get_usize())
            .filter(move |&child| {
                self.names[child].is_some_and(|child_name| builds_child(name, child_name))
            });
        copied
            .filter(|&target| self.names[target].is_some())
            .into_iter()
            .chain(children)
    }

    /// Refuse the first reference that usvg would repair: in the content of a container
    /// where it stands, one that names it, or one that names another element whose
    /// content names it. `left` is what the search's own walks of named content may cost.
    fn search(&self, left: u64) -> io::Result<()> {
        let mut search = Search {
            named: HashMap::new(),
            seen: vec![0; self.nodes.len()],
            walks: 0,
            left,
        };
        for &top in &self.tops {
            let values = std::array::from_fn(|pass| self.inherited(top, pass));
            let mut open = Default::default();
            self.enter(top, false, &values, &mut open, &mut search)?;
        }
        Ok(())
    }

    /// Search an element and its content, `values` being what an `inherit` there copies
    /// in each pass and `open` the IDs of the containers it is in, by kind.
    fn enter(
        &self,
        index: usize,
        copy: bool,
        values: &[Rc<[&'a str]>; 5],
        open: &mut [Vec<&'a str>; 4],
        search: &mut Search<'a>,
    ) -> io::Result<()> {
        let (Some(name), Some(declared)) = (self.names[index], &self.declared[index]) else {
            return Ok(());
        };
        if !self.refers[index] {
            return Ok(());
        }
        let node = self.nodes[index];
        // A container where it stands, which a reference can name: patterns by ID, the
        // others when usvg finds this one for the ID.
        let opened = match (copy, kind(Some(name)), id(node)) {
            (false, Some(kind), Some(id)) if kind == 0 || self.found.get(id) == Some(&index) => {
                open[kind].push(id);
                Some(kind)
            }
            _ => None,
        };
        let mut below = values.clone();
        for (pass, &(property, kind)) in PASSES.iter().enumerate() {
            let own = self.value(declared, property, &values[pass]);
            if !open[kind].is_empty() {
                for &target in own.iter() {
                    let back = open[kind].contains(&target)
                        || match self.found.get(target) {
                            Some(&linked) => {
                                let named = self.names_in(pass, linked, search)?;
                                open[kind].iter().any(|id| named.contains(id))
                            }
                            None => false,
                        };
                    if back {
                        return Err(cycle(self.document, node));
                    }
                }
            }
            below[pass] = self.passed(declared, property, own, &values[pass]);
        }
        let copies = copy || name == "use";
        for child in self.children(index) {
            self.enter(child, copies, &below, open, search)?;
        }
        if let Some(kind) = opened {
            open[kind].pop();
        }
        Ok(())
    }

    /// The container IDs (`keys`) that an element and its content name in the pass, which
    /// usvg searches when a container's content refers to the element. Walked once per
    /// pass and element, each element once, and charged against what is left.
    fn names_in(
        &self,
        pass: usize,
        linked: usize,
        search: &mut Search<'a>,
    ) -> io::Result<Rc<HashSet<&'a str>>> {
        if let Some(named) = search.named.get(&(pass, linked)) {
            return Ok(named.clone());
        }
        let (property, kind) = PASSES[pass];
        let mut named = HashSet::new();
        if self.above[pass][linked] {
            let inherited = self.inherited(linked, pass);
            named.extend(inherited.iter().filter(|id| self.keys[kind].contains(*id)));
        }
        search.walks += 1;
        let mut pending = vec![linked];
        while let Some(index) = pending.pop() {
            if !self.named[pass][index] || search.seen[index] == search.walks {
                continue;
            }
            search.seen[index] = search.walks;
            search.left = search
                .left
                .checked_sub(SEARCH_STEPS)
                .ok_or_else(scan_limit)?;
            if let Some(declared) = &self.declared[index] {
                let targets = &declared.targets[property as usize];
                named.extend(targets.iter().filter(|id| self.keys[kind].contains(*id)));
            }
            pending.extend(self.children(index));
        }
        let named = Rc::new(named);
        search.named.insert((pass, linked), named.clone());
        Ok(named)
    }

    /// An element's candidate values of a property in usvg's tree: its declared
    /// references, and for `inherit` what it copies.
    fn value(
        &self,
        declared: &Declared<'a>,
        property: Property,
        inherited: &Rc<[&'a str]>,
    ) -> Rc<[&'a str]> {
        let index = property as usize;
        if !declared.declared[index] {
            return self.empty.clone();
        }
        let targets = &declared.targets[index];
        if declared.inherit[index] {
            targets.iter().chain(inherited.iter()).copied().collect()
        } else if targets.is_empty() {
            self.empty.clone()
        } else {
            Rc::from(targets.as_slice())
        }
    }

    /// What an `inherit` copies below an element: its own value of an inherited property
    /// where it declares one, or else what it inherits; the parent's own value of the
    /// others.
    fn passed(
        &self,
        declared: &Declared<'a>,
        property: Property,
        own: Rc<[&'a str]>,
        inherited: &Rc<[&'a str]>,
    ) -> Rc<[&'a str]> {
        let index = property as usize;
        if index < INHERITED && !declared.declared[index] {
            inherited.clone()
        } else {
            own
        }
    }

    /// What an `inherit` copies at an element where it stands, from its ancestors.
    fn inherited(&self, index: usize, pass: usize) -> Rc<[&'a str]> {
        let property = PASSES[pass].0 as usize;
        let mut values = Vec::new();
        let mut node = self.nodes[index];
        loop {
            let declares = |ancestor: &Node<'_, '_>| {
                self.declared[ancestor.id().get_usize()]
                    .as_ref()
                    .is_some_and(|declared| declared.declared[property])
            };
            let provider = if property < INHERITED {
                node.ancestors().skip(1).find(declares)
            } else {
                node.parent_element().filter(declares)
            };
            let Some(provider) = provider else {
                break;
            };
            let Some(declared) = &self.declared[provider.id().get_usize()] else {
                break;
            };
            values.extend(declared.targets[property].iter().copied());
            if !declared.inherit[property] {
                break;
            }
            node = provider;
        }
        if values.is_empty() {
            self.empty.clone()
        } else {
            Rc::from(values)
        }
    }
}

/// The search's state.
struct Search<'a> {
    /// The container IDs named by each element and its content, by pass and element.
    named: HashMap<(usize, usize), Rc<HashSet<&'a str>>>,
    /// The walk that last visited each element: each walk visits an element once.
    seen: Vec<u32>,
    walks: u32,
    /// Steps left for the search's own walks.
    left: u64,
}

/// The element's name when usvg builds it: `style` elements are read, not built.
fn built<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    known(node).filter(|name| *name != "style")
}

/// Whether usvg builds a child named `child` under an element named `parent`: a `use`
/// builds only its target, and text only its text content.
fn builds_child(parent: &str, child: &str) -> bool {
    match parent {
        "use" => false,
        "text" | "tspan" | "textPath" | "tref" => {
            matches!(child, "tspan" | "tref" | "textPath" | "a")
        }
        _ => true,
    }
}

/// The kind of container an element is (`CONTAINERS`).
fn kind(name: Option<&str>) -> Option<usize> {
    CONTAINERS
        .iter()
        .position(|container| Some(*container) == name)
}

/// The ID usvg keeps for an element where it stands: the first attribute named `id` in a
/// namespace it keeps.
fn id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == "id" && kept_by_usvg(attribute.namespace()))
        .map(|attribute| attribute.value())
        .filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::{document, references};

    /// The repair scan steps of a document whose definitions are `defs`, or why it is
    /// refused.
    fn scan(defs: &str) -> Result<u64, String> {
        let mut text = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs>{defs}</defs></svg>"#
        );
        let document = document::parse(&mut text).unwrap();
        references::check(&document)
            .map(|census| census.repair_scan)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn each_pass_scans_every_build_and_each_container_its_content_and_what_it_names() {
        // Nine elements, each built once, in each of five passes. In the clip-path pass, `c`
        // (itself with its ID and two rectangles with a value: 6) names `l` (itself with its
        // ID and three rectangles: 5) twice, and `l` is scanned too.
        let named = r##"<clipPath id="c"><rect clip-path="url(#l)"/><rect clip-path="url(#l)"/></clipPath><clipPath id="l"><rect/><rect/><rect/></clipPath>"##;
        assert_eq!(scan(named), Ok(5 * 9 + (6 + 2 * 5) + 5));
        // Copies count: the group with the clip path is built three times (where it
        // stands and for two uses), so 13 builds per pass, and the clip path (itself, its
        // ID and a rectangle) is scanned three times.
        let copied = r##"<g id="g"><clipPath id="c"><rect/></clipPath></g><use href="#g"/><use href="#g"/>"##;
        assert_eq!(scan(copied), Ok(5 * 13 + 3 * 3));
        // A pattern is scanned in the `fill` and in the `stroke` pass.
        assert_eq!(
            scan(r#"<pattern id="p"><rect/></pattern>"#),
            Ok(5 * 4 + 2 * 3)
        );
    }

    #[test]
    fn a_reference_back_is_found_where_usvg_finds_it() {
        let back = "This SVG is invalid: the reference on line 1 leads back to itself.";
        for defs in [
            // A copy made inside the container, and a copy of the container: copies have
            // no ID, but what they copy into the container does.
            r##"<mask id="m"><use href="#r"/></mask><rect id="r" mask="url(#m)"/>"##,
            // The element that `inherit` copies from, where the container stands.
            r##"<g stroke="url(#p)"><g><pattern id="p"><rect stroke="inherit"/></pattern></g></g>"##,
            r##"<clipPath id="c" clip-path="inherit"/>"##,
            // Through an element that inherits from above it.
            r##"<pattern id="p"><rect fill="url(#g)"/></pattern><g fill="url(#p)"><g id="g"><rect fill="inherit"/></g></g>"##,
        ] {
            let defs = if defs.contains(r#"clip-path="inherit""#) {
                format!(r##"<g clip-path="url(#c)">{defs}</g>"##)
            } else {
                defs.to_owned()
            };
            assert_eq!(scan(&defs), Err(back.to_owned()), "{defs}");
        }
        for defs in [
            // A clip path's `inherit` copies the parent's own value only.
            r##"<g clip-path="url(#c)"><g><clipPath id="c"><rect clip-path="inherit"/></clipPath></g></g>"##,
            // usvg finds the last clip path with an ID, so the first is not the one named.
            r##"<clipPath id="c"><rect clip-path="url(#c)"/></clipPath><clipPath id="c"/>"##,
            // Copies of a container have no ID that anything could name: the copy's
            // `inherit` copies the pattern's ID from the `use`, the pattern's does not.
            r##"<g id="g"><pattern id="p"><rect fill="inherit"/></pattern></g><g fill="url(#p)"><use href="#g"/></g>"##,
        ] {
            assert!(scan(defs).is_ok(), "{defs}");
        }
    }
}
