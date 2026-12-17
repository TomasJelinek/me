//! Bounded scans of `use` targets, before usvg converts the document.
//!
//! Every time usvg 0.48.1 builds a `use` (`parse_svg_use_element` in
//! `parser/svgtree/parse.rs`), it first walks every node below the target, looking for a
//! `use` there that leads back (reading the attributes of each such `use`), and then builds
//! the target, visiting every child of each element it builds and reading every attribute
//! of each. The reference walk and the tree bound charge what usvg builds and the bytes of
//! attribute values and text, but nodes it walks past cost nothing there: comments,
//! character data outside text, the content of unknown elements, and attributes without a
//! value. usvg took 1.7 s to build 1,000 copies of a group of 200,000 empty comments
//! (1.4 MB), so 50,000 copies (2.2 MB) would take about 90 s.
//!
//! This pass charges every build of a `use` (`builds`, which counts the builds inside
//! definitions that are never drawn too) the nodes and attributes of its target's subtree,
//! and refuses a document over `MAX_USE_SCAN`. The `tref` bound charges its lookups with
//! the same steps.
use super::{builds::Builds, document::limit};
use resvg::usvg::roxmltree::{Document, Node};
use std::io;

/// Most `use` scan steps: builds of `use` elements times the nodes and attributes of the
/// subtree each copies. usvg visits every node twice and looks up the name of every
/// element and attribute it may build, so a step took 4.6 ns (comments in a small target)
/// to 14.5 ns (unknown elements in a target of 200,000) here, and up to 48 ns while other
/// builds loaded the computer: 2^24 steps is about 0.25 s, at most 0.8 s. An ordinary
/// document stays far below: each element usvg copies costs about its attributes plus two
/// (itself and the whitespace after it), so the copies that the tree bound allows (at
/// most 262,144) need about 2^21.
pub(super) const MAX_USE_SCAN: u64 = 1 << 24;

/// The nodes and attributes of every node's subtree, the node included, indexed by node
/// ID: what a walk over its descendants that reads every attribute visits.
pub(super) fn steps(document: &Document<'_>) -> Vec<u64> {
    let nodes: Vec<Node<'_, '_>> = document.descendants().collect();
    let mut steps = vec![0u64; nodes.len()];
    for node in &nodes {
        steps[node.id().get_usize()] = 1 + node.attributes().len() as u64;
    }
    // Node IDs follow document order, so every descendant of a node comes after it.
    for node in nodes.iter().rev() {
        if let Some(parent) = node.parent() {
            let below = steps[node.id().get_usize()];
            let total = &mut steps[parent.id().get_usize()];
            *total = total.saturating_add(below);
        }
    }
    steps
}

/// Refuse a document whose `use` scans exceed `MAX_USE_SCAN`.
pub(super) fn check(builds: &Builds, steps: &[u64]) -> io::Result<()> {
    if scan(builds, steps) > MAX_USE_SCAN {
        return Err(limit(format!(
            "This SVG's use elements need more than {MAX_USE_SCAN} scan steps (copies times \
             the nodes and attributes they copy), the limit for SVG images."
        )));
    }
    Ok(())
}

/// The steps of every `use` build, summed over the document.
fn scan(builds: &Builds, steps: &[u64]) -> u64 {
    builds.uses.iter().fold(0u64, |total, &(element, target)| {
        total.saturating_add(builds.all[element].saturating_mul(steps[target]))
    })
}

#[cfg(test)]
mod tests {
    fn scan(body: &str) -> u64 {
        let mut found = 0;
        crate::svg::builds::tests::with_builds(body, |document, builds| {
            found = super::scan(builds, &super::steps(document));
        });
        found
    }

    #[test]
    fn steps_count_every_node_and_attribute_below_an_element() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="g" a="1"><!--c-->text<x b="2"><y/></x></g></svg>"#;
        let document = resvg::usvg::roxmltree::Document::parse(svg).unwrap();
        let steps = super::steps(&document);
        let node = |id: &str| {
            document
                .descendants()
                .find(|node| node.attribute("id") == Some(id))
                .unwrap()
                .id()
                .get_usize()
        };
        // g with two attributes, the comment, the text, x with one, y.
        assert_eq!(steps[node("g")], 3 + 1 + 1 + 2 + 1);
        // The root adds the svg element (its namespace declaration is no attribute).
        assert_eq!(steps[document.root().id().get_usize()], 8 + 1 + 1);
    }

    #[test]
    fn every_build_of_a_use_counts_its_target_also_in_unused_definitions() {
        // Two uses of a group of a comment and a text: 2 * 4 steps.
        assert_eq!(
            scan(r##"<g id="g"><!---->a</g><use href="#g"/><use href="#g"/>"##),
            8
        );
        // Unused: the inner use is built where it stands and in both copies of `o`.
        let nested = r##"<defs><g id="g"><!----></g><g id="o"><use href="#g"/></g><use href="#o"/><use href="#o"/></defs>"##;
        assert_eq!(scan(nested), 3 * 3 + 2 * (2 + 2));
        // A repeated ID copies the first element with it, as usvg does.
        let repeated = r##"<g id="x"/><g id="x"><!----><!----></g><use href="#x"/>"##;
        assert_eq!(scan(repeated), 2);
        // A missing target, or one in another file, costs nothing.
        assert_eq!(scan(r##"<use href="#none"/><use href="a.svg#g"/>"##), 0);
    }
}
