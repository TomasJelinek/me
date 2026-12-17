//! How often usvg builds each element of the document into its own tree.
//!
//! Before converting, usvg 0.48.1 builds its own tree from the XML
//! (`parser/svgtree/parse.rs`): every known SVG element where it stands, and the target of
//! every `use` again under that `use` (`parse_svg_use_element`), wherever the `use` stands.
//! A `use` inside definitions that are never drawn is built too, so `use` elements that
//! double their target at each of 17 levels of an unused `defs` built 131,072 copies of a
//! `text` of 4,000 letters from a 5 KB file (0.9 s, 560 MiB). usvg's own limit, a million
//! nodes, does not bound the bytes each copy keeps.
//!
//! The reference walk counts the builds it reaches: elements drawn where they stand and
//! everything a `use` it reaches copies, but not the content of a definition reached where
//! it stands. This pass counts every build in topological order (Kahn), so a long chain of
//! `use` elements needs no recursion, and separates the builds that the walk does not
//! reach ("hidden"). A `use` copies the element usvg resolves for it: the first in
//! document order whose first attribute named `id` has the ID (its `id_map`), so a
//! thousand uses of an ID that a thousand elements repeat link a thousand pairs, not a
//! million. It over-approximates where usvg skips content (text children other than text
//! content, a `use` element's own children).
//!
//! The same order gives the deepest level of every build: usvg nests each copy under its
//! `use` and allows 1,024 levels, which hidden chains of `use` elements reach while the
//! reference walk, which limits nesting to `MAX_DEPTH`, never sees them. usvg resolves an
//! `inherit` value by walking up the ancestors of each build, so 100 copies of a hidden
//! chain of 330 `use` elements ending in 1,000 rectangles with 20 such values (469 KB) took
//! 2.9 s. The count refuses a build deeper than `MAX_DEPTH`, as the walk does; within it,
//! copies of 29 levels of that chain took at most 0.6 s before the tree bound refused more.
//! Each such lookup compares every attribute of the ancestors it passes, so the same order
//! also sums the attributes above every build (`Builds::ancestor_attributes`), which the
//! reference pass charges per `inherit` value.
use super::references::{Href, MAX_DEPTH, definition, href, known};
use resvg::usvg::roxmltree::{Document, Node, NodeId};
use std::collections::HashMap;

/// Builds per element, indexed by node ID.
pub(super) struct Builds {
    /// Every build of the element.
    pub(super) all: Vec<u64>,
    /// The builds that the reference walk does not reach.
    pub(super) hidden: Vec<u64>,
    /// Every `use` element with the element it copies, by node ID.
    pub(super) uses: Vec<(usize, usize)>,
    /// Every element by node ID, each before its children and the target of its `use`.
    pub(super) order: Vec<usize>,
}

impl Builds {
    /// The attributes above every build, summed over the builds of each element, by node
    /// ID: usvg builds each element under a build of its parent, and a copy under its `use`,
    /// so a build sees the attributes of the builds above it. `attributes` holds what usvg
    /// keeps on each element. One pass in `order`, with no walk up the ancestors.
    pub(super) fn ancestor_attributes(
        &self,
        document: &Document<'_>,
        attributes: &[u64],
    ) -> Vec<u64> {
        let targets: HashMap<usize, usize> = self.uses.iter().copied().collect();
        let mut above = vec![0u64; self.all.len()];
        for &index in &self.order {
            let Some(node) = document.get_node(NodeId::new(index as u32)) else {
                continue;
            };
            // usvg drops unknown elements with their content.
            if known(node).is_none() {
                continue;
            }
            let below =
                above[index].saturating_add(self.all[index].saturating_mul(attributes[index]));
            let children = node.children().filter(Node::is_element);
            for next in children
                .map(|child| child.id().get_usize())
                .chain(targets.get(&index).copied())
            {
                above[next] = above[next].saturating_add(below);
            }
        }
        above
    }
}

/// Why the builds have no bound.
pub(super) enum Refusal<'a, 'input> {
    /// A `use` element on a cycle of references.
    Cycle(Node<'a, 'input>),
    /// An element built more than `MAX_DEPTH` levels deep.
    Depth(Node<'a, 'input>),
}

/// Count the builds of every element. Fails with a `use` element on a cycle of
/// references, or the first element built deeper than `MAX_DEPTH`.
pub(super) fn count<'a, 'input>(
    document: &'a Document<'input>,
) -> Result<Builds, Refusal<'a, 'input>> {
    let count = document.descendants().count();
    // usvg's map from an ID to the element a `use` copies.
    let mut ids = HashMap::new();
    for node in document.descendants() {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
    }
    let mut inputs = vec![0u32; count];
    let mut targets: HashMap<usize, Node<'a, 'input>> = HashMap::new();
    for node in document.descendants().filter(Node::is_element) {
        if node.parent_element().is_some() {
            inputs[node.id().get_usize()] += 1;
        }
        if node.has_tag_name("use")
            && let Some(Href::Local(id)) = href(node)
            && let Some(&target) = ids.get(id)
        {
            targets.insert(node.id().get_usize(), target);
            let input = &mut inputs[target.id().get_usize()];
            *input = input.saturating_add(1);
        }
    }
    // Builds that the walk reaches where the element stands (as a child), through a
    // `use`, and builds it does not reach.
    let mut placed = vec![0u64; count];
    let mut copied = vec![0u64; count];
    let mut hidden = vec![0u64; count];
    let root = document.root_element();
    placed[root.id().get_usize()] = 1;
    let mut ready = Vec::new();
    if inputs[root.id().get_usize()] == 0 {
        ready.push(root);
    }
    let mut done = vec![false; count];
    // The deepest level of every build: the root at 0, a child or a copy one below.
    let mut levels = vec![0usize; count];
    let mut order = Vec::new();
    while let Some(node) = ready.pop() {
        let index = node.id().get_usize();
        done[index] = true;
        order.push(index);
        // usvg drops unknown elements with their content.
        let (placed_here, copied_here, hidden_here) = match known(node) {
            Some(_) => (placed[index], copied[index], hidden[index]),
            None => (0, 0, 0),
        };
        // Elements that are never built add no level.
        let below = if placed_here > 0 || copied_here > 0 || hidden_here > 0 {
            if levels[index] > MAX_DEPTH {
                return Err(Refusal::Depth(node));
            }
            levels[index] + 1
        } else {
            0
        };
        // The walk stops at a definition where it stands and enters it where it is used.
        let (walked, unwalked) = if known(node).is_some_and(definition) {
            (copied_here, hidden_here.saturating_add(placed_here))
        } else {
            (placed_here.saturating_add(copied_here), hidden_here)
        };
        for child in node.children().filter(Node::is_element) {
            let child_index = child.id().get_usize();
            placed[child_index] = placed[child_index].saturating_add(walked);
            hidden[child_index] = hidden[child_index].saturating_add(unwalked);
            levels[child_index] = levels[child_index].max(below);
            inputs[child_index] -= 1;
            if inputs[child_index] == 0 {
                ready.push(child);
            }
        }
        if let Some(&target) = targets.get(&index) {
            let target_index = target.id().get_usize();
            copied[target_index] =
                copied[target_index].saturating_add(placed_here.saturating_add(copied_here));
            hidden[target_index] = hidden[target_index].saturating_add(hidden_here);
            levels[target_index] = levels[target_index].max(below);
            inputs[target_index] -= 1;
            if inputs[target_index] == 0 {
                ready.push(target);
            }
        }
    }
    // Every cycle passes through a `use`: parent links alone form a tree.
    if let Some(node) = document
        .descendants()
        .find(|node| node.is_element() && !done[node.id().get_usize()] && node.has_tag_name("use"))
    {
        return Err(Refusal::Cycle(node));
    }
    let all = (0..count)
        .map(|index| {
            placed[index]
                .saturating_add(copied[index])
                .saturating_add(hidden[index])
        })
        .collect();
    let uses = targets
        .into_iter()
        .map(|(index, target)| (index, target.id().get_usize()))
        .collect();
    Ok(Builds {
        all,
        hidden,
        uses,
        order,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use resvg::usvg::roxmltree::Document;

    /// Run `check` on the builds of an SVG document with `body`, which has no cycle.
    pub(in crate::svg) fn with_builds(
        body: &str,
        mut check: impl FnMut(&Document<'_>, &super::Builds),
    ) {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">{body}</svg>"#
        );
        let document = Document::parse(&svg).unwrap();
        let Ok(builds) = super::count(&document) else {
            panic!("no cycle and no deep nesting expected");
        };
        check(&document, &builds);
    }

    fn of_x(body: &str) -> (u64, u64) {
        let mut found = (0, 0);
        with_builds(body, |document, builds| {
            let x = document
                .descendants()
                .find(|node| node.attribute("id") == Some("x"))
                .unwrap()
                .id()
                .get_usize();
            found = (builds.all[x], builds.hidden[x]);
        });
        found
    }

    #[test]
    fn builds_through_unused_definitions_are_hidden_from_the_walk() {
        // Drawn where it stands and through two drawn uses.
        assert_eq!(
            of_x(r##"<rect id="x"/><use href="#x"/><use href="#x"/>"##),
            (3, 0)
        );
        // In `defs`: its own build is hidden, the uses that the walk reaches are not.
        assert_eq!(
            of_x(r##"<defs><rect id="x"/></defs><use href="#x"/>"##),
            (2, 1)
        );
        // A symbol's content where it stands is hidden; through a use it is walked.
        assert_eq!(
            of_x(r##"<symbol id="s"><rect id="x"/></symbol><use href="#s"/>"##),
            (2, 1)
        );
        // Uses inside an unused group in `defs` are all hidden: 1 + 3 + 2 * 3 builds.
        let nested = r##"<defs><rect id="x"/><g id="g"><use href="#x"/><use href="#x"/><use href="#x"/></g><g><use href="#g"/><use href="#g"/></g></defs>"##;
        assert_eq!(of_x(nested), (10, 10));
        // Unknown elements are dropped with their content.
        assert_eq!(
            of_x(r##"<foreignObject><rect id="x"/></foreignObject>"##),
            (0, 0)
        );
        // Sixteen copies at each of 17 levels (2^68) saturate instead of overflowing.
        assert_eq!(
            of_x(&format!("<defs>{}</defs>", chain(17, 16))),
            (u64::MAX, u64::MAX)
        );
    }

    /// `levels` groups in a chain, each with `copies` uses of the one below, the first
    /// with a use of a rectangle with the ID `x`.
    fn chain(levels: usize, copies: usize) -> String {
        let mut chain = String::from(r##"<rect id="x"/><g id="l0"><use href="#x"/></g>"##);
        for level in 1..levels {
            let below = level - 1;
            let uses = format!(r##"<use href="#l{below}"/>"##).repeat(copies);
            chain.push_str(&format!(r##"<g id="l{level}">{uses}</g>"##));
        }
        chain
    }

    #[test]
    fn builds_deeper_than_the_walk_allows_are_refused_also_in_unused_definitions() {
        let depth = |body: &str| {
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#);
            let document = Document::parse(&svg).unwrap();
            match super::count(&document) {
                Ok(_) => None,
                Err(super::Refusal::Depth(node)) => Some(node.tag_name().name().to_owned()),
                Err(super::Refusal::Cycle(_)) => panic!("no cycle expected"),
            }
        };
        // Each level nests a use and its copy: 2 + 2 * 31 levels, then the rectangle.
        assert_eq!(depth(&format!("<defs>{}</defs>", chain(31, 1))), None);
        assert!(depth(&format!("<defs>{}</defs>", chain(32, 1))).is_some());
        // A chain inside unknown elements, which usvg drops where they stand, is built
        // through the uses that copy it.
        let hidden = (0..40)
            .map(|level| match level {
                0 => r#"<x><g id="l0"><rect/></g></x>"#.to_owned(),
                _ => format!(
                    r##"<x><g id="l{level}"><use href="#l{}"/></g></x>"##,
                    level - 1
                ),
            })
            .collect::<String>();
        assert_eq!(depth(&format!("<defs>{hidden}</defs>")), None);
        assert!(depth(&format!(r##"<defs>{hidden}<use href="#l39"/></defs>"##)).is_some());
    }

    #[test]
    fn every_build_sees_the_attributes_of_the_builds_above_it() {
        let body = r##"<defs a=""><g id="g" b="" c=""><rect id="x"/></g></defs><use href="#g" d=""/><use href="#g"/><foreignObject e=""><rect id="y"/></foreignObject>"##;
        with_builds(body, |document, builds| {
            let attributes: Vec<u64> = document
                .descendants()
                .map(|node| node.attributes().len() as u64)
                .collect();
            let above = builds.ancestor_attributes(document, &attributes);
            let of = |id: &str| {
                let node = document
                    .descendants()
                    .find(|node| node.attribute("id") == Some(id))
                    .unwrap();
                above[node.id().get_usize()]
            };
            // The group where it stands (under `defs`), and under each `use`.
            assert_eq!(of("g"), 1 + 2 + 1);
            // The rectangle under each of those builds of the group, with its attributes.
            assert_eq!(of("x"), (1 + 3) + (2 + 3) + (1 + 3));
            // usvg drops unknown elements with their content.
            assert_eq!(of("y"), 0);
        });
    }

    #[test]
    fn a_use_cycle_is_found_even_in_unused_definitions() {
        for body in [
            r##"<defs><g id="g"><use id="u" href="#g"/></g></defs>"##,
            r##"<g id="a"><use id="u" href="#b"/></g><g id="b"><use href="#a"/></g>"##,
        ] {
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#);
            let document = Document::parse(&svg).unwrap();
            let Err(super::Refusal::Cycle(node)) = super::count(&document) else {
                panic!("a cycle expected");
            };
            assert_eq!(node.attribute("id"), Some("u"));
        }
    }
}
