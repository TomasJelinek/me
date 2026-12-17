use std::io::{self, Cursor, Read, Seek, SeekFrom};

fn decode(body: &str) -> io::Result<image::RgbaImage> {
    let svg =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">{body}</svg>"#);
    midnight_image_decoder::decode(&mut Cursor::new(svg), Some((20, 20)))
}

fn with_note(svg: &str) -> io::Result<midnight_image_decoder::Decoded> {
    midnight_image_decoder::decode_with_note(&mut Cursor::new(svg), None)
}

fn refusal(svg: &str) -> io::Error {
    with_note(svg).expect_err("the SVG must be refused")
}

#[test]
fn local_reuse_and_gradients_render_real_pixels() {
    let image = decode(r##"<defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect id="r" width="40" height="20" fill="url(#g)"/></defs><use href="#r"/>"##).unwrap();
    assert_eq!(image.dimensions(), (20, 10));
    assert!(image.get_pixel(0, 5)[0] > 200);
    assert!(image.get_pixel(19, 5)[2] > 200);
}

#[test]
fn scripts_html_and_links_are_skipped_and_named_while_the_rest_is_drawn() {
    // usvg ignores elements outside the SVG namespace (here an explicitly empty one) with
    // their content, so nothing in them is drawn, opened or named.
    let ignored = with_note(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><g xmlns=""><image href="file:///private/image.png" width="40" height="20"/><rect width="40" height="20" fill="red"/></g></svg>"#,
    )
    .unwrap();
    assert_eq!(ignored.note, None);
    assert_eq!(ignored.pixels.get_pixel(10, 10).0[3], 0);
    for (body, note) in [
        (r#"<script>alert(1)</script>"#, "Not shown: scripts."),
        (
            r#"<foreignObject width="40" height="20"><div/></foreignObject>"#,
            "Not shown: HTML content (foreignObject).",
        ),
        (
            r#"<image href="file:///private/image.png" width="40" height="20"/>"#,
            "Not shown: linked images.",
        ),
        (
            r#"<image href="https://example.invalid/image.png" width="40" height="20"/>"#,
            "Not shown: linked images.",
        ),
        (
            r#"<image href="data:image/svg+xml,%3Csvg/%3E" width="40" height="20"/>"#,
            "Not shown: embedded images that cannot be decoded.",
        ),
        (
            r#"<use href="file:///private/image.svg#x"/>"#,
            "Not shown: references to other files.",
        ),
        (
            r#"<rect width="10" height="20" fill="url(other.svg#paint) red"/>"#,
            "Not shown: references to other files.",
        ),
        (
            r#"<rect width="10" height="20" fill="red" onload="alert(1)"/>"#,
            "Not shown: scripts.",
        ),
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">{body}<rect x="30" width="10" height="20" fill="blue"/></svg>"#
        );
        let decoded = with_note(&svg).unwrap_or_else(|error| panic!("{body}: {error}"));
        assert_eq!(decoded.note.as_deref(), Some(note), "{body}");
        assert_eq!(
            decoded.pixels.get_pixel(35, 10).0,
            [0, 0, 255, 255],
            "{body}"
        );
    }
}

#[test]
fn a_huge_blur_is_drawn_at_a_cost_independent_of_its_radius() {
    let image = decode(r##"<filter id="f"><feGaussianBlur stdDeviation="100000"/></filter><rect width="40" height="20" fill="red" filter="url(#f)"/>"##).unwrap();
    assert_eq!(image.dimensions(), (20, 10));
}

#[test]
fn entity_declarations_cycles_deep_xml_and_exponential_reuse_fail_before_render() {
    let dtd = r#"<!DOCTYPE svg [<!ENTITY x "boom">]><svg xmlns="http://www.w3.org/2000/svg"><text>&x;</text></svg>"#;
    assert_eq!(
        refusal(dtd).to_string(),
        "This SVG declares XML entities (a DOCTYPE internal subset), which are not supported."
    );
    let cycle = refusal(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
<g id="a"><use href="#a"/></g></svg>"##,
    );
    assert_eq!(cycle.kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        cycle.to_string(),
        "This SVG is invalid: the reference on line 2 leads back to itself."
    );
    let paint_cycle = refusal(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><defs><pattern id="p" width="4" height="4"><rect width="4" height="4" fill="url(#q)"/></pattern><pattern id="q" width="4" height="4"><rect width="4" height="4" fill="url(#p)"/></pattern></defs><rect width="40" height="20" fill="url(#p)"/></svg>"##,
    );
    assert!(paint_cycle.to_string().contains("leads back to itself"));
    let deep = refusal(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg">{}{}</svg>"#,
        "<g>".repeat(66),
        "</g>".repeat(66)
    ));
    assert_eq!(
        deep.to_string(),
        "This SVG nests elements and references more than 64 levels deep (line 1), the limit \
         for SVG images."
    );
    let mut body = String::from(r#"<defs><rect id="n0" width="1" height="1"/>"#);
    for level in 1..20 {
        body.push_str(&format!(
            r##"<g id="n{level}"><use href="#n{}"/><use href="#n{}"/></g>"##,
            level - 1,
            level - 1
        ));
    }
    body.push_str(r##"</defs><use href="#n19"/>"##);
    let error = decode(&body).expect_err("exponential reuse");
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(
        error.to_string(),
        "This SVG needs more than 256 MiB for its elements and their data once its references \
         and inherited values are expanded, the limit for SVG images."
    );
}

#[test]
fn a_repeated_id_and_a_missing_reference_do_not_refuse_the_drawing() {
    let image = decode(r##"<g id="a"/><g id="a"/><use href="#missing"/><rect width="40" height="20" fill="url(#none) red"/>"##).unwrap();
    assert_eq!(image.get_pixel(10, 5).0, [255, 0, 0, 255]);
}

#[test]
fn markers_patterns_masks_clip_paths_and_filters_count_every_instance() {
    // A two-node marker on every vertex of a long path.
    let path = "l1 0".repeat(150_000);
    let markers = refusal(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><marker id="m"><path d="M0 0h1"/></marker><path d="M0 0{path}" marker-mid="url(#m)"/></svg>"##
    ));
    assert!(
        markers
            .to_string()
            .starts_with("This SVG needs more than 256 MiB for its elements")
    );
    // Each level of patterns, clip paths and masks doubles the content of the previous one.
    let kind = |level: usize| ["pattern", "clipPath", "mask"][level % 3];
    let attribute = |level: usize| ["fill", "clip-path", "mask"][level % 3];
    let mut defs = String::from(
        r#"<pattern id="r0" width="1" height="1"><rect width="1" height="1"/></pattern>"#,
    );
    for level in 1..20 {
        let (previous, reference) = (level - 1, attribute(level - 1));
        defs.push_str(&format!(
            r##"<{0} id="r{level}" width="1" height="1"><rect width="1" height="1" {reference}="url(#r{previous})"/><rect width="1" height="1" {reference}="url(#r{previous})"/></{0}>"##,
            kind(level)
        ));
    }
    let error = refusal(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><defs>{defs}</defs><rect width="40" height="20" {}="url(#r19)"/></svg>"##,
        attribute(19)
    ));
    assert!(
        error
            .to_string()
            .starts_with("This SVG needs more than 256 MiB for its elements")
    );
    // Style sheets apply references too.
    let styled = refusal(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><style>path {{ marker-mid: url(#m) }}</style><marker id="m"><path d="M0 0h1"/></marker><path d="M0 0{path}"/></svg>"##
    ));
    assert!(
        styled
            .to_string()
            .starts_with("This SVG needs more than 256 MiB for its elements")
    );
}

#[test]
fn repeated_attribute_data_is_bounded() {
    let path = format!("M0 0{}", "l1 0".repeat(700_000));
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><defs><path id="p" d="{path}"/></defs>"##
    );
    for _ in 0..30 {
        svg.push_str(r##"<use href="#p"/>"##);
    }
    svg.push_str("</svg>");
    assert_eq!(
        refusal(&svg).to_string(),
        "This SVG needs more than 256 MiB for its elements and their data once its references \
         and inherited values are expanded, the limit for SVG images."
    );
}

/// The reference pass looked up every element with a referenced ID, and every value of an
/// inherited list, for each element without charging for it: a 1.3 MB document of 40,000
/// equal IDs and 40,000 references took 5 to 8 seconds there, and the time grew with the
/// square of the size. Each lookup now counts against the expansion budget.
#[test]
fn repeated_ids_and_long_inherited_reference_lists_are_bounded() {
    let svg = |body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#)
    };
    let mut documents = Vec::new();
    for (target, reference) in [
        // Paint that refers to elements of another kind, which are never drawn.
        (r#"<g id="a"/>"#, r##"<rect fill="url(#a)"/>"##),
        // `use` of elements that usvg does not know.
        (r#"<foo id="a"/>"#, r##"<use href="#a"/>"##),
        // Text paths to elements without attribute data.
        (r#"<g id=""/>"#, r##"<textPath href="#"/>"##),
    ] {
        documents.push(svg(format!(
            "{}{}",
            target.repeat(40_000),
            reference.repeat(40_000)
        )));
    }
    // 20,000 missing paint servers inherited by 20,000 shapes.
    let list: String = (0..20_000).map(|id| format!("url(#m{id})")).collect();
    documents.push(svg(format!(
        r#"<g fill="{list}">{}</g>"#,
        "<rect/>".repeat(20_000)
    )));
    for document in documents {
        assert!(document.len() < 4 << 20);
        let error = refusal(&document);
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge, "{error}");
        assert!(
            error
                .to_string()
                .starts_with("This SVG needs more than 256 MiB for its elements"),
            "{error}"
        );
    }
    // A few repeated IDs and a missing reference stay well inside the budget.
    let ordinary = svg(format!(
        r##"<linearGradient id="a"/><linearGradient id="a"/>{}"##,
        r##"<rect width="10" height="10" fill="url(#a) red" stroke="url(#none)"/>"##.repeat(1000)
    ));
    assert!(with_note(&ordinary).is_ok());
}

/// `context-fill` and `context-stroke` copied the referring element's fill and stroke
/// together into both, so the lists doubled at every level: 20 levels of a 1.7 KB
/// document built lists of a million entries, and 28 levels would need 4 GiB.
#[test]
fn context_paint_passed_through_many_levels_stays_one_reference() {
    let mut body = String::from(
        r##"<pattern id="p" width="1" height="1"><rect width="1" height="1" fill="red"/></pattern><use href="#t0" fill="url(#p)" stroke="url(#p)"/>"##,
    );
    for level in 0..28 {
        body.push_str(&format!(
            r##"<g id="t{level}"><use href="#t{}" fill="context-fill" stroke="context-stroke"/></g>"##,
            level + 1
        ));
    }
    body.push_str(r#"<g id="t28"><rect width="40" height="20" fill="context-fill"/></g>"#);
    let image = decode(&body).expect("28 levels of context paint");
    assert_eq!(image.dimensions(), (20, 10));
}

/// Each `foreignObject` child of a `switch` searched its siblings for a fallback, so a
/// switch of n such children took n^2 steps (14.6 s for 80,000).
#[test]
fn many_html_children_of_a_switch_are_checked_in_linear_time() {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><switch>{}</switch></svg>"#,
        "<foreignObject/>".repeat(200_000)
    );
    let start = std::time::Instant::now();
    let decoded = with_note(&svg).expect("a switch of HTML content");
    assert_eq!(
        decoded.note.as_deref(),
        Some("Not shown: HTML content (foreignObject).")
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(10));
}

fn expansion_limit(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::FileTooLarge
        && error.to_string()
            == "This SVG needs more than 256 MiB for its elements and their data once its \
                references and inherited values are expanded, the limit for SVG images."
}

/// usvg builds every `use` into its own tree, also inside definitions that are never
/// drawn, which the reference walk did not reach: a `text` of 4,000 letters doubled by
/// `use` at each of 17 levels of an unused `defs` (5 KB) took 0.9 s and 560 MiB, twice that
/// per further level, up to usvg's own limit of a million nodes. Those copies now count
/// against the converted-tree bound, and a `use` cycle there is refused like a drawn one.
#[test]
fn use_copies_inside_unused_definitions_count_against_the_tree_bound() {
    let chain = |levels: usize, leaf: &str| {
        let mut defs = format!(r#"<g id="l0">{leaf}</g>"#);
        for level in 1..levels {
            let below = level - 1;
            defs.push_str(&format!(
                r##"<g id="l{level}"><use href="#l{below}"/><use href="#l{below}"/></g>"##
            ));
        }
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs>{defs}</defs><rect width="5" height="5"/></svg>"#
        )
    };
    let text = format!("<text>{}</text>", "a".repeat(4_000));
    for document in [chain(17, &text), chain(18, "<rect/>")] {
        let start = std::time::Instant::now();
        let error = with_note(&document).expect_err("copies over the tree bound");
        assert!(expansion_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
    let cycle = refusal(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
<defs><g id="g"><use href="#g"/></g></defs><rect width="5" height="5"/></svg>"##,
    );
    assert_eq!(
        cycle.to_string(),
        "This SVG is invalid: the reference on line 2 leads back to itself."
    );
    // A small library of unused symbols that use one another is drawn.
    let library = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs><path id="p" d="M0 0h4v4z"/>{}</defs><rect width="5" height="5"/></svg>"##,
        (0..200)
            .map(|index| format!(
                r##"<symbol id="s{index}"><use href="#p"/><use href="#p"/></symbol>"##
            ))
            .collect::<String>()
    );
    assert!(with_note(&library).is_ok());
}

/// usvg parses an inherited or style-rule value again for every element it applies to, and
/// keeps the parsed list for each: a `stroke-dasharray` of 20,000 numbers inherited by
/// 20,000 paths (400 KB) took 8.4 s, and a `font-family` of 10,000 names inherited by
/// 10,000 texts (160 KB) 14.5 s, growing with the square of the size. Every element is now
/// charged the presentation values of itself and its ancestors as its data.
#[test]
fn long_values_inherited_by_many_elements_are_refused_before_conversion() {
    let svg = |body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#)
    };
    let numbers = "1 ".repeat(8_000);
    let paths = r#"<path d="M0 0h1"/>"#.repeat(8_000);
    let names = "a,".repeat(3_000);
    let texts = "<text>a</text>".repeat(3_000);
    for document in [
        svg(format!(
            r#"<g stroke="red" stroke-dasharray="{numbers}">{paths}</g>"#
        )),
        svg(format!(
            r#"<g stroke="red" style="stroke-dasharray: {numbers}">{paths}</g>"#
        )),
        svg(format!(
            r#"<style>g {{ stroke-dasharray: {numbers} }}</style><g stroke="red">{paths}</g>"#
        )),
        svg(format!(r#"<g font-family="{names}serif">{texts}</g>"#)),
        svg(format!(
            r#"<style>g {{ font: 12px {names}serif }}</style><g>{texts}</g>"#
        )),
    ] {
        let start = std::time::Instant::now();
        let error = refusal(&document);
        assert!(expansion_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}

/// usvg copies a style rule's declarations onto every element the rule matches, also onto
/// definitions that nothing draws: those copies count as the elements' attribute data.
/// 8,000 copies of a 16 KB `stroke-dasharray` took 0.13 GB before.
#[test]
fn style_rule_values_copied_onto_many_elements_count_as_their_data() {
    let numbers = "1 ".repeat(8_000);
    for elements in [
        r#"<path d="M0 0h1" stroke="red"/>"#.repeat(8_000),
        format!("<defs>{}</defs>", "<path/>".repeat(8_000)),
    ] {
        let document = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><style>path {{ stroke-dasharray: {numbers} }}</style>{elements}</svg>"#
        );
        let error = refusal(&document);
        assert!(expansion_limit(&error), "{error}");
    }
}

/// Ordinary shared styles stay far inside the bound: 4,000 dashed paths and 4,000 labels
/// under groups and a style sheet with a font list, a dash pattern and a decoration.
#[test]
fn ordinary_inherited_and_style_sheet_values_are_drawn() {
    let mut body = String::from(
        r#"<style>.label { font: italic 9px "Segoe UI", Arial, sans-serif; text-decoration: underline } path { stroke-dasharray: 4 2 1 2 }</style><g font-family="Segoe UI, Helvetica Neue, Arial, Noto Sans, sans-serif" font-size="9" stroke="black" stroke-width="0.5"><g fill="none" stroke-dasharray="6 3">"#,
    );
    for index in 0..4_000 {
        let (x, y) = (index % 40, index / 40);
        body.push_str(&format!(
            r#"<path d="M{x} {y}h1"/><text class="label" x="{x}" y="{y}">L{index}</text>"#
        ));
    }
    body.push_str("</g></g>");
    assert!(decode(&body).is_ok());
}

fn text_limit(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::FileTooLarge
        && error.to_string()
            == "This SVG's text needs more than 16777216 layout steps (text runs times \
                characters of each line), the limit for SVG images."
}

/// usvg shapes a whole line (chunk) of a `text` element again for every text run in it,
/// looks each glyph of the later runs up by a linear search, and counts the characters
/// before every glyph cluster, so a line took time growing with its runs times its
/// characters and with the square of its characters: 6,000 one-letter runs (48 KB) took
/// 5 s, 100,000 letters in one run 2.2 s, and one letter followed by a `tspan` of 100,000
/// letters 6.8 s. Line starts that usvg skips (a hidden `tspan`, a size of zero) do not
/// end a line. Such documents are now refused before conversion.
#[test]
fn many_text_runs_or_characters_in_one_line_are_refused_before_layout() {
    let svg = |body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#)
    };
    let runs = |count: usize| format!("<text>{}</text>", "a<!---->".repeat(count));
    for document in [
        svg(runs(6_000)),
        svg(format!("<text>{}</text>", "<tspan>a</tspan>".repeat(6_000))),
        svg(format!(
            "<text>{}</text>",
            r#"<tspan x="1" display="none">a</tspan>b"#.repeat(6_000)
        )),
        svg(format!(
            "<text>{}</text>",
            r#"<tspan x="1" font-size="0">a</tspan>b"#.repeat(6_000)
        )),
        svg(format!("<text>{}</text>", "b".repeat(100_000))),
        svg(format!(
            "<text>a<tspan>{}</tspan></text>",
            "b".repeat(100_000)
        )),
        // Elements and reuses add up.
        svg(runs(1_000).repeat(40)),
        svg(format!(
            "<defs>{}</defs>{}",
            runs(1_500).replace("<text>", r#"<text id="t">"#),
            r##"<use href="#t"/>"##.repeat(20)
        )),
    ] {
        let start = std::time::Instant::now();
        let error = with_note(&document).expect_err("text over the layout bound");
        assert!(text_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}

/// Real text stays far inside the layout bound: a label of 48 lines with a bold word in
/// each, a line of 60 coloured words, and an editor's paragraph of 3,000 lines of 80
/// characters, one positioned `tspan` per line.
#[test]
fn multi_line_labels_and_long_paragraphs_are_drawn() {
    let mut label = String::from(r#"<text x="2" y="10" font-size="8">"#);
    for line in 0..48 {
        label.push_str(&format!(
            "\n  <tspan x=\"2\" dy=\"1.2em\">Line {line} with <tspan font-weight=\"bold\">\
             bold</tspan> text</tspan>"
        ));
    }
    label.push_str("\n</text>");
    let words = format!(
        r#"<text x="0" y="40">{}</text>"#,
        r##"<tspan fill="#c00">word</tspan> "##.repeat(60)
    );
    let mut paragraph = String::from(
        r#"<text xml:space="preserve" style="font-size:10px;line-height:1.25;font-family:sans-serif">"#,
    );
    for line in 0..3_000 {
        paragraph.push_str(&format!(
            r#"<tspan sodipodi:role="line" x="0" y="{}" style="font-size:10px">{}</tspan>"#,
            line * 12,
            "word ".repeat(16)
        ));
    }
    paragraph.push_str("</text>");
    for body in [label, words, paragraph] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:sodipodi="urn:sodipodi" width="400" height="400">{body}</svg>"#
        );
        let start = std::time::Instant::now();
        let image = midnight_image_decoder::decode(&mut Cursor::new(svg), Some((64, 64)))
            .expect("real text is drawn");
        assert!(image.pixels().any(|pixel| pixel[3] > 0));
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
    }
}

fn tref_limit(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::FileTooLarge
        && error.to_string()
            == "This SVG's tref elements need more than 268435456 lookup steps (copies \
                times document nodes and attributes), the limit for SVG images."
}

/// usvg finds the target of every `tref` by searching the whole document for its ID,
/// reading every attribute on the way, once for each copy of the `tref` it builds, also
/// copies made by `use` inside definitions that are never drawn. 50,000 `tref` elements
/// that copy an empty element at the end of an 850 KB document took 6.6 s, and 15,000 that
/// refer to a missing ID beside 1,000 elements of 400 attributes (3.4 MB) 31 s; empty
/// copies add no text, so the text layout bound did not see them. Such documents are now
/// refused before conversion.
#[test]
fn many_tref_lookups_are_refused_before_conversion() {
    let svg = |body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#)
    };
    let trefs = |count: usize| r##"<tref href="#e"/>"##.repeat(count);
    let padding = "<g/>".repeat(20_000);
    let attributes: String = (0..400).map(|index| format!(r#" a{index}="""#)).collect();
    for document in [
        svg(format!("<text>{}</text><g id=\"e\"/>", trefs(50_000))),
        // Few nodes, but each lookup reads 400,000 attributes.
        svg(format!(
            "<text>{}</text>{}",
            r##"<tref href="#none"/>"##.repeat(15_000),
            format!("<g{attributes}/>").repeat(1_000)
        )),
        // Copied by `use` inside definitions that are never drawn.
        svg(format!(
            r#"<defs><text id="t">{}</text><g>{}</g></defs>{padding}<g id="e"/>"#,
            trefs(300),
            r##"<use href="#t"/>"##.repeat(300)
        )),
        // Copied by drawn `use` elements, with `xlink:href`.
        svg(format!(
            r#"<defs><text id="t">{}</text></defs>{}{padding}<g id="e"/>"#,
            trefs(200).replace("href", "xlink:href"),
            r##"<use href="#t"/>"##.repeat(200)
        ))
        .replace(
            "<svg ",
            r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink" "#,
        ),
    ] {
        let start = std::time::Instant::now();
        let error = with_note(&document).expect_err("tref lookups over the bound");
        assert!(tref_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}

/// A `tref` copies the text of the element it refers to; ordinary use is drawn.
#[test]
fn a_small_tref_is_drawn() {
    let body = r##"<defs><text id="s">Hello</text></defs><text x="0" y="16" font-size="16"><tref href="#s"/></text>"##;
    let image = decode(body).expect("a small tref is drawn");
    assert!(image.pixels().any(|pixel| pixel[3] > 0));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text id="s">a</text><text>{}</text>{}</svg>"#,
        r##"<tref href="#s"/>"##.repeat(100),
        r#"<g id="g" class="c" fill="red" stroke="blue" opacity="0.5"/>"#.repeat(2_000)
    );
    assert!(with_note(&svg).is_ok());
}

fn use_scan_limit(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::FileTooLarge
        && error.to_string()
            == "This SVG's use elements need more than 16777216 scan steps (copies times the \
                nodes and attributes they copy), the limit for SVG images."
}

/// Every time usvg builds a `use`, it walks every node below the target and then builds
/// the target, reading the attributes of what it builds, also inside definitions that are
/// never drawn. Comments, unknown elements and empty attribute values there add nothing to
/// the converted tree, so the tree bound did not see them: 200,000 empty comments in a
/// group that 5,000 `use` elements copy took 13 s, and 50,000 copies (2.2 MB) would take
/// two minutes. Every `use` build is now charged its target's nodes and attributes.
#[test]
fn use_targets_full_of_nodes_without_data_are_refused_before_conversion() {
    let svg = |body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#)
    };
    let uses = r##"<use href="#g"/>"##.repeat(50_000);
    let empty: String = (0..1_000).map(|index| format!(r#" a{index}="""#)).collect();
    for content in [
        "<!---->".repeat(200_000),
        "<x/>".repeat(200_000),
        format!("<g{empty}/>").repeat(200),
    ] {
        let document = svg(format!(
            r#"<defs><g id="g">{content}</g><g>{uses}</g></defs>"#
        ));
        assert!(document.len() < 4 << 20);
        let start = std::time::Instant::now();
        let error = with_note(&document).expect_err("use scans over the bound");
        assert!(use_scan_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}

/// The reference walk itself read every child of an element each time it reached it,
/// also comments and unknown elements that it charged nothing for: 200,000 comments in a
/// clip path that 500 shapes refer to took it 1.8 s, while usvg, which converts the clip
/// path once, needed 7 ms. The walk now charges every attribute and child node it steps
/// over against the converted-tree bound, through `use` of a repeated ID too. And 100,000
/// `use` elements of an ID that 100,000 elements repeat are linked to the one element
/// usvg copies, not to all of them (1.6 s for 30,000 of each, growing with the square).
#[test]
fn walking_many_nodes_without_data_again_and_again_is_refused() {
    let svg = |body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{body}</svg>"#)
    };
    let comments = "<!---->".repeat(200_000);
    for document in [
        svg(format!(
            r#"<defs><clipPath id="c">{comments}</clipPath></defs>{}"#,
            r##"<rect clip-path="url(#c)"/>"##.repeat(60_000)
        )),
        svg(format!(
            r#"<defs><g id="g">{comments}</g></defs>{}"#,
            r##"<use href="#g"/>"##.repeat(60_000)
        )),
        svg(format!(
            r#"<defs><g id="g"/><g id="g">{comments}</g></defs>{}"#,
            r##"<use href="#g"/>"##.repeat(60_000)
        )),
        svg(format!(
            "{}<defs>{}</defs>",
            r#"<g id="g"/>"#.repeat(100_000),
            r##"<use href="#g"/>"##.repeat(100_000)
        )),
    ] {
        assert!(document.len() < 4 << 20);
        let start = std::time::Instant::now();
        let error = with_note(&document).expect_err("walks over the bound");
        assert!(expansion_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}

/// An icon library as editors write it, with whitespace, comments, titles and
/// descriptions, used 2,000 times, stays far inside the bounds.
#[test]
fn icons_used_many_times_are_drawn() {
    let paths: String = (0..20)
        .map(|index| {
            format!(
                "\n    <path d=\"M{index} 0h1v1h-1z\" fill=\"#336699\" stroke=\"none\" \
                 stroke-width=\"0.5\" class=\"part\"/>"
            )
        })
        .collect();
    let uses: String = (0..2_000)
        .map(|index| {
            format!(
                "\n  <use href=\"#icon\" x=\"{}\" y=\"{}\" width=\"20\" height=\"20\"/>",
                index % 50 * 20,
                index / 50 * 20
            )
        })
        .collect();
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1000\" height=\"800\">\n  \
         <defs>\n  <symbol id=\"icon\" viewBox=\"0 0 20 20\">\n    <title>Icon</title>\n    \
         <desc>A sample icon</desc>\n    <!-- exported -->{paths}\n  </symbol>\n  </defs>{uses}\n\
         </svg>"
    );
    let start = std::time::Instant::now();
    let decoded = with_note(&svg).expect("icons are drawn");
    assert!(decoded.pixels.pixels().any(|pixel| pixel[3] > 0));
    assert!(start.elapsed() < std::time::Duration::from_secs(10));
}

/// roxmltree compares every attribute with all earlier ones of its element, and every
/// namespace declaration with the earlier ones: one element of 80,000 attributes (790 KB)
/// took 4.6 s to parse, and one that fills 4 MiB would take minutes. It also searches the
/// namespaces in scope one by one for every prefixed name: 100,000 elements under 24,000
/// declared prefixes took 5.8 s. A scan of the source refuses both before parsing.
#[test]
fn elements_with_thousands_of_attributes_and_documents_with_many_prefixes_are_refused() {
    let attributes =
        |count: usize| -> String { (0..count).map(|index| format!(r#" a{index}="""#)).collect() };
    let svg = |attributes: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\">\n<rect \
             width=\"4\" height=\"2\"{attributes}/></svg>"
        )
    };
    let message = "This SVG has an element with more than 1024 attributes (line 2), the limit for \
                   SVG images.";
    let start = std::time::Instant::now();
    let huge = svg(&attributes(380_000));
    assert!(huge.len() < 4 << 20);
    let error = refusal(&huge);
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(error.to_string(), message);
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(refusal(&svg(&attributes(1_023))).to_string(), message);
    // With width and height, 1,024 attributes are drawn.
    let decoded = with_note(&svg(&attributes(1_022))).expect("1,024 attributes");
    assert_eq!(decoded.pixels.get_pixel(1, 1).0, [0, 0, 0, 255]);
    // Quoted values may hold '>', '=' and the other quote, and comments, CDATA sections,
    // processing instructions and text hold no attributes.
    let equals = " x=1".repeat(2_000);
    let tricky = format!(
        "<?xml version=\"1.0\"?><?editor{equals}?><svg xmlns=\"http://www.w3.org/2000/svg\" \
         width=\"4\" height=\"2\"><!-- <g{equals}> --><text>a=b &gt; c<![CDATA[<g{equals}>]]>\
         </text><rect width=\"4\" height=\"2\" a=\"x>y=z\" b='\"=\"'{}/></svg>",
        attributes(1_020)
    );
    assert!(with_note(&tricky).is_ok());
    // Namespace prefixes: the default namespace and 63 prefixes are accepted, one more is
    // refused, wherever they are declared.
    let prefixes = |count: usize| -> String {
        (0..count)
            .map(|index| format!(r#" xmlns:p{index}="urn:p""#))
            .collect()
    };
    let declared = |count: usize| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"{}><rect width="4" height="2"/><g{}/></svg>"#,
            prefixes(count / 2),
            prefixes(count)
        )
    };
    assert!(with_note(&declared(63)).is_ok());
    let start = std::time::Instant::now();
    for document in [
        declared(64),
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">{}{}</svg>",
            (0..24)
                .map(|level| format!(
                    "<g{}>",
                    prefixes(1_000).replace(" xmlns:p", &format!(" xmlns:l{level}p"))
                ))
                .collect::<String>(),
            "</g>".repeat(24)
        ),
    ] {
        assert_eq!(
            refusal(&document).to_string(),
            "This SVG declares more than 64 namespace prefixes, the limit for SVG images."
        );
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
    // An HTML label in every `switch` redeclares the same default namespace.
    let labels = r#"<switch><foreignObject width="4" height="2"><div xmlns="http://www.w3.org/1999/xhtml">label</div></foreignObject><rect width="4" height="2"/></switch>"#;
    let editor = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:cc="http://creativecommons.org/ns#" xmlns:dc="http://purl.org/dc/elements/1.1/" width="4" height="2"><sodipodi:namedview inkscape:zoom="1"/><metadata><rdf:RDF><cc:Work rdf:about=""><dc:format>image/svg+xml</dc:format></cc:Work></rdf:RDF></metadata>{}</svg>"#,
        labels.repeat(1_000)
    );
    assert!(with_note(&editor).is_ok());
}

fn repair_limit(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::FileTooLarge
        && error.to_string()
            == "This SVG's patterns, clip paths, masks and filters need more than 16777216 \
                scan steps for references back into them, the limit for SVG images."
}

/// An SVG of 10 by 10 pixels with `defs` and one drawn rectangle.
fn with_definitions(defs: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs>{defs}</defs><rect width="5" height="5" fill="green"/></svg>"#
    )
}

/// After building its tree, usvg repairs references back into pattern, clip-path, mask
/// and filter content: for every such container, also one never drawn, it walks the
/// content and all of every element that the content refers to, and starts again after
/// each repair. An unused clip path of 20,000 rectangles that each refer to a clip path of
/// 20,000 more (680 KB) took 2.4 s, the same with patterns 1.5 s, and an unused pattern of
/// 30,000 rectangles that each paint with it (660 KB) 5.3 s, growing with the square of
/// the count. That scan is now charged, and a reference that usvg would repair is refused
/// like a drawn cycle.
#[test]
fn references_back_into_unused_patterns_clip_paths_masks_and_filters_are_refused() {
    let rects = |count: usize, attribute: &str| format!("<rect{attribute}/>").repeat(count);
    for defs in [
        format!(
            r#"<clipPath id="c">{}</clipPath><clipPath id="l">{}</clipPath>"#,
            rects(20_000, r##" clip-path="url(#l)""##),
            rects(20_000, "")
        ),
        format!(
            r#"<pattern id="p">{}</pattern><pattern id="q">{}</pattern>"#,
            rects(20_000, r##" fill="url(#q)""##),
            rects(20_000, "")
        ),
        format!(
            r#"<pattern id="p">{}</pattern>"#,
            rects(30_000, r##" fill="url(#p)""##)
        ),
    ] {
        let document = with_definitions(&defs);
        let start = std::time::Instant::now();
        let error = with_note(&document).expect_err("scans over the bound");
        assert!(repair_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
    // usvg would replace each of these references with `none`; they are refused.
    for defs in [
        r##"<pattern id="p" width="4" height="4"><rect width="4" height="4" fill="url(#p)"/></pattern>"##,
        r##"<pattern id="p" width="4" height="4"><rect width="4" height="4" stroke="url(#p)"/></pattern>"##,
        r##"<pattern id="p" fill="url(#p)"/>"##,
        r##"<clipPath id="c"><rect clip-path="url(#c)"/></clipPath>"##,
        r##"<mask id="m"><g><rect mask="url(#m)"/></g></mask>"##,
        r##"<filter id="f"><feFlood filter="url(#f)"/></filter>"##,
        // Through a copy, and through another pattern or any other element.
        r##"<pattern id="p"><use href="#r"/></pattern><rect id="r" fill="url(#p)"/>"##,
        r##"<pattern id="p"><rect fill="url(#q)"/></pattern><pattern id="q"><rect fill="url(#p)"/></pattern>"##,
        r##"<pattern id="p"><rect fill="url(#g)"/></pattern><g id="g"><rect fill="url(#p)"/></g>"##,
        // An inherited value, and a style rule.
        r##"<g fill="url(#p)"><pattern id="p"><rect fill="inherit"/></pattern></g>"##,
        r##"<style>clipPath rect { clip-path: url(#c) }</style><clipPath id="c"><rect/></clipPath>"##,
        // Patterns are compared by ID, whichever has it.
        r##"<pattern id="p"><rect fill="url(#p)"/></pattern><pattern id="p"/>"##,
    ] {
        let error = refusal(&with_definitions(defs));
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{defs}");
        assert_eq!(
            error.to_string(),
            "This SVG is invalid: the reference on line 1 leads back to itself.",
            "{defs}"
        );
    }
    // Nothing usvg repairs: patterns in patterns, a value that an element between shadows,
    // content that usvg does not build, the clip path usvg finds for a repeated ID, and
    // content just inside the bound.
    for defs in [
        r##"<pattern id="r"><rect/></pattern><pattern id="q"><rect fill="url(#r)"/></pattern><pattern id="p"><rect fill="url(#q)"/></pattern>"##.to_owned(),
        r##"<g fill="url(#p)"><pattern id="p"><g fill="red"><rect fill="inherit"/></g></pattern></g>"##.to_owned(),
        r##"<g fill="url(#p)"><pattern id="p"><rect/></pattern></g>"##.to_owned(),
        r##"<pattern id="p"><x><rect fill="url(#p)"/></x><use href="#r"><rect fill="url(#p)"/></use></pattern><rect id="r"/>"##.to_owned(),
        r##"<clipPath id="c"><rect clip-path="url(#c)"/></clipPath><clipPath id="c"/>"##.to_owned(),
        format!(
            r#"<clipPath id="c">{}</clipPath><clipPath id="l">{}</clipPath>"#,
            rects(4_000, r##" clip-path="url(#l)""##),
            rects(4_000, "")
        ),
    ] {
        let decoded = with_note(&with_definitions(&defs)).unwrap_or_else(|error| {
            panic!("{defs}: {error}");
        });
        assert_eq!(decoded.pixels.get_pixel(2, 2).0, [0, 128, 0, 255]);
    }
    let drawn = r##"<pattern id="r" width="2" height="2" patternUnits="userSpaceOnUse"><rect width="1" height="1" fill="red"/></pattern><pattern id="p" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="4" height="4" fill="url(#r)"/></pattern><clipPath id="c"><rect width="8" height="8" clip-path="url(#d)"/></clipPath><clipPath id="d"><circle r="9"/></clipPath>"##;
    let decoded = with_note(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs>{drawn}</defs><rect width="10" height="10" fill="url(#p)" clip-path="url(#c)"/></svg>"##
    ))
    .expect("nested patterns and clip paths are drawn");
    assert_eq!(decoded.pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
}

/// usvg nests every `use` copy under its `use`, up to 1,024 levels, and resolves each
/// `inherit` value by walking up the ancestors of every copy. A chain of 330 `use`
/// elements that is never drawn (each level inside an unknown element, which usvg drops
/// where it stands) ending in 1,000 rectangles with 20 `inherit` values, copied 100 times
/// (469 KB), took 2.9 s. Every build is now limited to the walk's depth.
#[test]
fn hidden_use_chains_deeper_than_the_walk_allows_are_refused() {
    let document = |levels: usize, copies: usize| {
        let inherit: String = [
            "fill",
            "stroke",
            "fill-opacity",
            "stroke-width",
            "stroke-linecap",
            "stroke-linejoin",
            "stroke-miterlimit",
            "stroke-dasharray",
            "stroke-dashoffset",
            "stroke-opacity",
            "clip-rule",
            "fill-rule",
            "visibility",
            "color",
            "font-size",
            "font-family",
            "font-weight",
            "font-style",
            "text-anchor",
            "letter-spacing",
        ]
        .iter()
        .map(|name| format!(r#" {name}="inherit""#))
        .collect();
        let mut defs = format!(
            r#"<x><g id="g0">{}</g></x>"#,
            format!("<rect{inherit}/>").repeat(1_000)
        );
        for level in 1..=levels {
            defs.push_str(&format!(
                r##"<x><g id="g{level}"><use href="#g{}"/></g></x>"##,
                level - 1
            ));
        }
        let uses = format!(r##"<use href="#g{levels}"/>"##).repeat(copies);
        with_definitions(&format!("{defs}<g>{uses}</g>"))
    };
    let deep = document(330, 100);
    assert!(deep.len() > 460_000 && deep.len() < 480_000);
    let start = std::time::Instant::now();
    let error = refusal(&deep);
    assert!(
        error
            .to_string()
            .starts_with("This SVG nests elements and references more than 64 levels deep"),
        "{error}"
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
    assert!(with_note(&document(29, 10)).is_ok());
}

/// 60 attributes that usvg knows, here with empty values: none is a presentation value.
const EMPTY_ATTRIBUTES: [&str; 60] = [
    "x",
    "y",
    "width",
    "height",
    "rx",
    "ry",
    "cx",
    "cy",
    "r",
    "fx",
    "fy",
    "fr",
    "x1",
    "y1",
    "x2",
    "y2",
    "d",
    "points",
    "pathLength",
    "offset",
    "viewBox",
    "preserveAspectRatio",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "clipPathUnits",
    "maskUnits",
    "maskContentUnits",
    "filterUnits",
    "primitiveUnits",
    "markerUnits",
    "markerWidth",
    "markerHeight",
    "refX",
    "refY",
    "orient",
    "stdDeviation",
    "in",
    "in2",
    "result",
    "mode",
    "operator",
    "k1",
    "k2",
    "k3",
    "k4",
    "type",
    "values",
    "tableValues",
    "slope",
    "intercept",
    "amplitude",
    "exponent",
    "order",
    "divisor",
    "bias",
    "targetX",
];

/// usvg looks up an inherited value by comparing every attribute of each ancestor, values
/// or not: for every element it converts (about three times as often for a text run), and
/// for every `inherit` value of every element it builds, also in definitions that are never
/// drawn. 50,000 rectangles in 60 nested groups of 60 empty attributes (1.4 MB) took 0.75 s
/// instead of 0.18 s, 20,000 texts there 0.78 s, and a never-drawn chain of 29 `use` levels
/// with those attributes, copied 160 times, around 1,000 rectangles with 20 `inherit` values
/// (494 KB) 8.1 s. Those comparisons now count against the converted-tree bound.
#[test]
fn ancestor_attributes_compared_by_inherited_value_lookups_are_bounded() {
    let empty: String = EMPTY_ATTRIBUTES
        .iter()
        .map(|name| format!(r#" {name}="""#))
        .collect();
    let groups = |content: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}{content}{}</svg>"#,
            format!("<g{empty}>").repeat(60),
            "</g>".repeat(60)
        )
    };
    let inherit: String = [
        "fill",
        "stroke",
        "fill-opacity",
        "stroke-width",
        "stroke-linecap",
        "stroke-linejoin",
        "stroke-miterlimit",
        "stroke-dasharray",
        "stroke-dashoffset",
        "stroke-opacity",
        "clip-rule",
        "fill-rule",
        "visibility",
        "color",
        "font-size",
        "font-family",
        "font-weight",
        "font-style",
        "text-anchor",
        "letter-spacing",
    ]
    .iter()
    .map(|name| format!(r#" {name}="inherit""#))
    .collect();
    let mut chain = format!(
        r#"<x><g id="g0">{}</g></x>"#,
        format!("<rect{inherit}/>").repeat(1_000)
    );
    for level in 1..=29 {
        chain.push_str(&format!(
            r##"<x><g id="g{level}"{empty}><use href="#g{}"{empty}/></g></x>"##,
            level - 1
        ));
    }
    let copies = r##"<use href="#g29"/>"##.repeat(160);
    let hidden = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs>{chain}<g>{copies}</g></defs><rect width="5" height="5" fill="green"/></svg>"#
    );
    for document in [
        groups(&r#"<rect width="1" height="1"/>"#.repeat(50_000)),
        groups(&"<text>a</text>".repeat(20_000)),
        hidden,
    ] {
        let start = std::time::Instant::now();
        let error = refusal(&document);
        assert!(expansion_limit(&error), "{error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
    // The same groups around fewer shapes are drawn.
    let decoded = with_note(&groups(
        &r#"<rect width="10" height="10" fill="green"/>"#.repeat(1_000),
    ))
    .expect("within the bound");
    assert_eq!(decoded.pixels.get_pixel(2, 2).0, [0, 128, 0, 255]);
}

/// usvg reads presentation attributes in the XLink and XML namespaces like those without a
/// namespace (`xml:fill` paints like `fill`), which the reference walk skipped: markers
/// nested three levels deep through `xml:marker-mid`, each drawn at 60 vertices (938
/// bytes), took 2.7 s, and four levels at 40 vertices 41 s before the drawing bound
/// refused them.
#[test]
fn references_in_the_xlink_and_xml_namespaces_are_followed() {
    let markers = |levels: usize, prefix: &str| {
        let path = format!(r#"d="M0 0{}" stroke="black""#, "h1".repeat(60));
        let mut svg = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><defs>"#,
        );
        for level in 0..levels {
            let next = match level + 1 < levels {
                true => format!(r##" {prefix}marker-mid="url(#m{})""##, level + 1),
                false => String::new(),
            };
            svg.push_str(&format!(
                r#"<marker id="m{level}" markerWidth="2" markerHeight="2"><path {path}{next}/></marker>"#
            ));
        }
        svg.push_str(&format!(
            r##"</defs><path {path} {prefix}marker-mid="url(#m0)"/></svg>"##
        ));
        svg
    };
    for prefix in ["xml:", "xlink:"] {
        let start = std::time::Instant::now();
        let error = refusal(&markers(3, prefix));
        assert!(expansion_limit(&error), "{prefix}: {error}");
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
    // A reference back into the clip path that holds it is refused as a cycle, as without
    // a prefix, and an ordinary one is drawn.
    let error = refusal(&with_definitions(
        r##"<clipPath id="c"><rect xml:clip-path="url(#c)"/></clipPath>"##,
    ));
    assert_eq!(
        error.to_string(),
        "This SVG is invalid: the reference on line 1 leads back to itself."
    );
    let decoded = with_note(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="green"/></pattern></defs><rect width="10" height="10" xml:fill="url(#p)"/></svg>"##,
    )
    .expect("a pattern named in the XML namespace is drawn");
    assert_eq!(decoded.pixels.get_pixel(2, 2).0, [0, 128, 0, 255]);
}

#[test]
fn expansion_budget_follows_the_href_that_usvg_follows() {
    // usvg instantiates the unprefixed `href`; a leading `xlink:href` to a leaf must
    // not hide 10^6 expanded references from the budget.
    let mut body = String::from(
        r#"<defs><rect id="s" width="1" height="1"/><rect id="n0" width="40" height="20"/>"#,
    );
    for level in 1..=6 {
        body.push_str(&format!(r#"<g id="n{level}">"#));
        for _ in 0..10 {
            body.push_str(&format!(
                r##"<use xlink:href="#s" href="#n{}"/>"##,
                level - 1
            ));
        }
        body.push_str("</g>");
    }
    body.push_str(r##"</defs><use xlink:href="#s" href="#n6"/>"##);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="40" height="20">{body}</svg>"#
    );
    let error = midnight_image_decoder::decode(&mut Cursor::new(svg), Some((20, 20)))
        .expect_err("hidden reference expansion must be refused");
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    // The xlink form alone still works when no unprefixed `href` competes with it.
    let xlink = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="2"><defs><rect id="r" width="4" height="2" fill="red"/></defs><use xlink:href="#r"/></svg>"##;
    let image = midnight_image_decoder::decode(&mut Cursor::new(xlink), None).unwrap();
    assert_eq!(image.get_pixel(1, 1).0, [255, 0, 0, 255]);
}

#[test]
fn excessive_dimensions_and_nodes_are_refused_even_for_tiny_thumbnails() {
    for (dimensions, message) in [
        (
            r#"width="32769" height="1""#,
            "This SVG is 32769 x 1 pixels; the limit is 32768 pixels per side.",
        ),
        (
            r#"width="20000" height="20000""#,
            "This SVG is 20000 x 20000 pixels, more than the limit of 256 MiB of pixels.",
        ),
        (
            r#"width="0" height="20""#,
            "This SVG has no usable size: its width, height or viewBox is zero, negative or \
             missing.",
        ),
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" {dimensions}><rect width="100%" height="100%"/></svg>"#
        );
        let error = midnight_image_decoder::decode(&mut Cursor::new(svg), Some((1, 1)))
            .expect_err(dimensions);
        assert_eq!(error.to_string(), message);
    }
    assert_eq!(
        decode(&"<g/>".repeat(270_000)).unwrap_err().to_string(),
        "This SVG has more than 262144 XML nodes (elements, text runs and comments), the \
         limit for SVG images."
    );
}

#[test]
fn drawing_buffers_and_work_are_bounded_before_rendering() {
    let refused = |body: &str| {
        refusal(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">{body}</svg>"#
        ))
        .to_string()
    };
    let memory = "This SVG needs more than 448 MiB of memory to draw";
    let work = "This SVG needs more than 8.6 billion pixel operations";
    // A 20000 x 20000 pattern tile.
    assert!(refused(r##"<pattern id="p" width="20000" height="20000" patternUnits="userSpaceOnUse"><rect width="20000" height="20000"/></pattern><rect width="1000" height="1000" fill="url(#p)"/>"##).starts_with(memory));
    // Nested translucent layers of content far larger than the canvas, each clamped by
    // resvg to five times the canvas per side.
    // resvg shifts each layer to its own origin, so deeper layers are clamped smaller: here
    // 100, 100, 64 and then 36 MB each (measured), so twelve levels need about 590 MB.
    let layers = format!(
        r#"{}<rect x="-5000" y="-5000" width="20000" height="20000"/>{}"#,
        r#"<g opacity="0.5">"#.repeat(12),
        "</g>".repeat(12)
    );
    assert!(refused(&layers).starts_with(memory));
    // A morphology kernel as large as the region, and a billion turbulence octaves.
    assert!(refused(r##"<filter id="f"><feMorphology radius="1000"/></filter><rect width="1000" height="1000" filter="url(#f)"/>"##).starts_with(work));
    assert!(refused(r##"<filter id="f"><feTurbulence baseFrequency="0.1" numOctaves="1000000000"/></filter><rect width="1000" height="1000" filter="url(#f)"/>"##).starts_with(work));
    // The same file is cheap at thumbnail size.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><filter id="f"><feMorphology radius="1000"/></filter><rect width="1000" height="1000" filter="url(#f)"/></svg>"##;
    assert!(midnight_image_decoder::decode(&mut Cursor::new(svg), Some((64, 64))).is_ok());
}

#[test]
fn malformed_documents_say_why_and_where() {
    for (svg, message) in [
        (
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><rect x=\"",
            "The SVG is not well-formed XML: the document ends too early (line 1, column 75)",
        ),
        (
            "<svg xmlns=\"http://www.w3.org/2000/svg\">\n<g></rect></svg>",
            "The SVG is not well-formed XML: a closing tag does not match the open element \
             (line 2, column 4)",
        ),
        (
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>&nbsp;</text></svg>",
            "The SVG is not well-formed XML: it refers to an undefined entity (line 1, column 47)",
        ),
        (
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"/>",
            "This XML document is not an SVG image: its root element is not svg.",
        ),
        (
            "<svg width=\"4\" height=\"4\"/>",
            "This SVG does not declare the SVG namespace on its root element, so it is not a \
             standalone SVG image.",
        ),
    ] {
        assert_eq!(refusal(svg).to_string(), message, "{svg}");
    }
    let mut latin1 = b"<svg xmlns=\"http://www.w3.org/2000/svg\">\n<text>".to_vec();
    latin1.extend(b"caf\xe9</text></svg>");
    let error = midnight_image_decoder::decode(&mut Cursor::new(latin1), None).unwrap_err();
    assert_eq!(
        error.to_string(),
        "The SVG text is not valid UTF-8 (line 2)"
    );
    let large = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><!--{}--></svg>"#,
        " ".repeat(4 * 1024 * 1024)
    );
    assert_eq!(
        refusal(&large).to_string(),
        "This SVG is larger than 4 MiB, the limit for SVG images."
    );
}

#[test]
fn a_document_type_declaration_without_entities_is_accepted() {
    let svg = "<?xml version=\"1.0\"?>\n<!-- exported -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD \
               SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg \
               xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\"><rect width=\"4\" \
               height=\"2\" fill=\"red\"/></svg>";
    let decoded = with_note(svg).unwrap();
    assert_eq!(decoded.pixels.get_pixel(1, 1).0, [255, 0, 0, 255]);
    // Positions after a blanked declaration keep their line numbers.
    let broken = svg.replace("<rect", "<rect <");
    assert!(
        refusal(&broken)
            .to_string()
            .ends_with("(line 4, column 68)")
    );
}

#[test]
fn every_reason_fits_a_status_line() {
    let mut cases = vec![
        "This SVG declares XML entities (a DOCTYPE internal subset), which are not supported."
            .to_owned(),
    ];
    cases.push(refusal(&"<g/>".repeat(270_000)).to_string());
    cases.push(
        refusal(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><g font-family="{}">{}</g></svg>"#,
            "a,".repeat(3_000),
            "<text>a</text>".repeat(3_000)
        ))
        .to_string(),
    );
    let text = refusal(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text>{}</text></svg>"#,
        "a<!---->".repeat(6_000)
    ));
    assert!(text_limit(&text), "{text}");
    cases.push(text.to_string());
    let tref = refusal(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><text>{}</text><g id="e"/></svg>"##,
        r##"<tref href="#e"/>"##.repeat(50_000)
    ));
    assert!(tref_limit(&tref), "{tref}");
    cases.push(tref.to_string());
    let scan = refusal(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><g id="g">{}</g>{}</defs></svg>"##,
        "<!---->".repeat(200_000),
        r##"<use href="#g"/>"##.repeat(1_000)
    ));
    assert!(use_scan_limit(&scan), "{scan}");
    cases.push(scan.to_string());
    let repairs = refusal(&with_definitions(&format!(
        r#"<pattern id="p">{}</pattern>"#,
        r##"<rect fill="url(#p)"/>"##.repeat(10_000)
    )));
    assert!(repair_limit(&repairs), "{repairs}");
    cases.push(repairs.to_string());
    let attributes: String = (0..1_100).map(|index| format!(r#" a{index}="""#)).collect();
    cases.push(
        refusal(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><g{attributes}/></svg>"#
        ))
        .to_string(),
    );
    let prefixes: String = (0..100)
        .map(|index| format!(r#" xmlns:p{index}="urn:p""#))
        .collect();
    cases.push(
        refusal(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"{prefixes}/>"#
        ))
        .to_string(),
    );
    for reason in cases {
        assert!(reason.len() <= 160, "{reason}");
        assert!(
            reason
                .bytes()
                .all(|byte| (0x20..0x7f).contains(&byte) && byte != b'/' && byte != b'\\'),
            "{reason}"
        );
    }
}

#[test]
fn empty_and_non_markup_content_say_what_they_are() {
    let empty = midnight_image_decoder::decode(&mut Cursor::new(Vec::<u8>::new()), None)
        .expect_err("empty content");
    assert_eq!(empty.to_string(), "The file is empty");
    for content in [
        b"plain text named like an image\n".as_slice(),
        b"\xef\xbb\xbf  # heading",
        &[0; 300],
    ] {
        let error = midnight_image_decoder::decode(&mut Cursor::new(content), None)
            .expect_err("not an image");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "The content is not a recognized image format"
        );
    }
    // Markup after a byte order mark and whitespace still reaches the SVG parser.
    let svg = "\u{feff}\n <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\"/>";
    let image = midnight_image_decoder::decode(&mut Cursor::new(svg), None).unwrap();
    assert_eq!(image.dimensions(), (4, 2));
}

#[test]
fn unknown_input_is_bounded_without_reading_an_entire_large_source() {
    struct Large {
        position: u64,
        read: usize,
    }
    impl Read for Large {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            bytes.fill(b' ');
            self.position += bytes.len() as u64;
            self.read += bytes.len();
            Ok(bytes.len())
        }
    }
    impl Seek for Large {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            self.position = match from {
                SeekFrom::Start(n) => n,
                SeekFrom::Current(n) => self.position.checked_add_signed(n).unwrap(),
                SeekFrom::End(_) => panic!("must not measure the entire source"),
            };
            Ok(self.position)
        }
    }
    let mut source = Large {
        position: 0,
        read: 0,
    };
    assert!(midnight_image_decoder::decode(&mut source, None).is_err());
    assert!(
        source.read <= 4 * 1024 * 1024 + 2 * 256 * 1024,
        "{}",
        source.read
    );
}

#[test]
fn byte_order_mark_and_requested_bounds_are_handled_without_upscaling() {
    let svg = concat!(
        "\u{feff}",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="3" height="2"><rect width="3" height="2" fill="red"/></svg>"#
    );
    let image = midnight_image_decoder::decode(&mut Cursor::new(svg), Some((20, 20))).unwrap();
    assert_eq!(image.dimensions(), (3, 2));
    assert_eq!(image.get_pixel(1, 1).0, [255, 0, 0, 255]);
}

#[test]
fn fractional_svg_scale_stays_inside_requested_dimensions() {
    for (original, target, expected) in [
        ((13, 13), (7, 7), (7, 7)),
        ((13, 26), (7, 7), (4, 7)),
        ((13, 13), (20, 20), (13, 13)),
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}"><rect width="100%" height="100%" fill="red"/></svg>"#,
            original.0, original.1
        );
        let image = midnight_image_decoder::decode(&mut Cursor::new(svg), Some(target)).unwrap();
        assert_eq!(image.dimensions(), expected);
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }
}
