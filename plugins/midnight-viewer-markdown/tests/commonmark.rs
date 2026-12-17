//! Rendering of every CommonMark and GitHub Flavored Markdown construct, mostly with
//! examples from the two specifications. Each block is checked as the host receives it:
//! kind, depth, displayed text, styles and links.
use midnight_plugin_sdk::api::{codec::Model, document::*, viewer::*};
use midnight_viewer_markdown::{
    decode::{Encoding, decode},
    markdown::render,
};

fn page(input: &str) -> DocumentPage {
    let decoded = decode(
        input.as_bytes(),
        0,
        Encoding::Utf8,
        true,
        65536,
        usize::MAX,
        || false,
    )
    .unwrap();
    let page = render(&decoded, 1, true, || false).unwrap();
    page.validate().unwrap();
    page
}

/// Kind, depth and displayed text of each block.
fn blocks(input: &str) -> Vec<(u16, u8, String)> {
    page(input)
        .blocks
        .into_iter()
        .map(|block| (block.kind, block.depth, block.text.text))
        .collect()
}

fn texts(input: &str) -> Vec<String> {
    page(input)
        .blocks
        .into_iter()
        .map(|block| block.text.text)
        .collect()
}

/// The role and flags of every styled run of the first block, as text.
fn styled(input: &str) -> Vec<(String, u16, u8)> {
    let page = page(input);
    let block = &page.blocks[0];
    block
        .text
        .spans
        .iter()
        .map(|span| {
            (
                block.text.text[span.start as usize..span.end as usize].to_owned(),
                span.role,
                span.flags,
            )
        })
        .collect()
}

fn links(input: &str) -> Vec<(String, String)> {
    let page = page(input);
    page.blocks
        .iter()
        .flat_map(|block| {
            block.links.iter().map(|link| {
                (
                    block.text.text[link.start as usize..link.end as usize].to_owned(),
                    link.target.clone(),
                )
            })
        })
        .collect()
}

fn struck(input: &str) -> Vec<String> {
    let page = page(input);
    let block = &page.blocks[0];
    block
        .strikethrough
        .iter()
        .flatten()
        .map(|range| block.text.text[range.start as usize..range.end as usize].to_owned())
        .collect()
}

const BOLD: u8 = 1;
const ITALIC: u8 = 2;

fn s(text: &str, role: u16, flags: u8) -> (String, u16, u8) {
    (text.to_owned(), role, flags)
}

#[test]
fn a_code_span_and_intraword_underscores_show_no_markers() {
    assert_eq!(
        styled("Emits `run_started` once."),
        [s("run_started", STYLE_CODE, 0)]
    );
    assert_eq!(
        texts("Emits `run_started` once."),
        ["Emits run_started once."]
    );
    // An underscore inside a word never opens or closes emphasis.
    assert_eq!(
        texts("run_started and snake_case_name"),
        ["run_started and snake_case_name"]
    );
    assert!(styled("run_started and snake_case_name").is_empty());
    assert_eq!(texts("foo_bar_"), ["foo_bar_"]);
    assert_eq!(
        styled("_foo_bar_baz_"),
        [s("foo_bar_baz", STYLE_PLAIN, ITALIC)]
    );
    assert_eq!(styled("__init__ method"), [s("init", STYLE_PLAIN, BOLD)]);
    // Code spans: backtick strings, one stripped space, line endings as spaces.
    assert_eq!(texts("`` foo ` bar ``"), ["foo ` bar"]);
    assert_eq!(texts("` `` `"), ["``"]);
    assert_eq!(texts("`foo\nbar  \nbaz`"), ["foo bar   baz"]);
    assert_eq!(texts("`foo\\`bar`"), ["foo\\bar`"]);
    assert_eq!(texts("`foo"), ["`foo"]);
    // Code wins over emphasis that starts outside it.
    assert_eq!(texts("*foo`*`"), ["*foo*"]);
    assert_eq!(
        styled("**`run_started`**"),
        [s("run_started", STYLE_CODE, BOLD)]
    );
}

#[test]
fn emphasis_follows_the_commonmark_delimiter_rules() {
    assert_eq!(styled("*foo bar*"), [s("foo bar", STYLE_PLAIN, ITALIC)]);
    assert!(styled("a * foo bar*").is_empty());
    assert!(styled("* a *").is_empty());
    assert_eq!(styled("foo*bar*"), [s("bar", STYLE_PLAIN, ITALIC)]);
    assert_eq!(styled("5*6*78"), [s("6", STYLE_PLAIN, ITALIC)]);
    assert_eq!(styled("_foo bar_"), [s("foo bar", STYLE_PLAIN, ITALIC)]);
    assert!(styled("foo_bar_").is_empty());
    assert!(styled("5_6_78").is_empty());
    assert_eq!(styled("**foo bar**"), [s("foo bar", STYLE_PLAIN, BOLD)]);
    assert_eq!(styled("foo**bar**"), [s("bar", STYLE_PLAIN, BOLD)]);
    assert!(styled("foo__bar__").is_empty());
    assert_eq!(styled("***foo***"), [s("foo", STYLE_PLAIN, BOLD | ITALIC)]);
    assert_eq!(
        styled("*foo **bar** baz*"),
        [
            s("foo ", STYLE_PLAIN, ITALIC),
            s("bar", STYLE_PLAIN, BOLD | ITALIC),
            s(" baz", STYLE_PLAIN, ITALIC)
        ]
    );
    // The rule of three: `**` inside `*…*` is literal.
    assert_eq!(texts("*foo**bar*"), ["foo**bar"]);
    assert_eq!(styled("*foo**bar*"), [s("foo**bar", STYLE_PLAIN, ITALIC)]);
    assert_eq!(texts("**foo*"), ["*foo"]);
    assert_eq!(styled("**foo*"), [s("foo", STYLE_PLAIN, ITALIC)]);
    assert_eq!(texts("*foo**"), ["foo*"]);
    assert_eq!(texts("**foo \"*bar*\" foo**"), ["foo \"bar\" foo"]);
    // Emphasis does not cross a link or a code span boundary.
    assert_eq!(texts("*[foo*](/url)"), ["*foo*"]);
    assert_eq!(texts("_foo `_` bar_"), ["foo _ bar"]);
}

#[test]
fn atx_and_setext_headings_have_their_levels() {
    let heading = |level, text: &str| (BLOCK_HEADING, level, text.to_owned());
    let headings = page("# foo\n## foo\n### foo\n#### foo\n##### foo\n###### foo\n");
    let levels: Vec<_> = headings
        .blocks
        .iter()
        .map(|block| (block.kind, block.heading_level, block.text.text.clone()))
        .collect();
    assert_eq!(
        levels,
        (1..=6)
            .map(|level| heading(level, "foo"))
            .collect::<Vec<_>>()
    );
    assert_eq!(texts("####### foo"), ["####### foo"]);
    assert_eq!(texts("#5 bolt\n\n#hashtag"), ["#5 bolt", "#hashtag"]);
    assert_eq!(texts("\\## foo"), ["## foo"]);
    assert_eq!(texts("# foo *bar* \\*baz\\*"), ["foo bar *baz*"]);
    assert_eq!(texts("## foo ##\n###   bar    ###"), ["foo", "bar"]);
    assert_eq!(texts("### foo ### b"), ["foo ### b"]);
    let setext = page("Foo *bar*\n=========\n\nFoo *bar*\n---------\n");
    let levels: Vec<_> = setext
        .blocks
        .iter()
        .map(|block| (block.kind, block.heading_level, block.text.text.as_str()))
        .collect();
    assert_eq!(
        levels,
        [(BLOCK_HEADING, 1, "Foo bar"), (BLOCK_HEADING, 2, "Foo bar")]
    );
    // A setext underline after a multi-line paragraph takes every line.
    assert_eq!(texts("Foo\nBar\n---"), ["Foo Bar"]);
    // A `---` after a blank line is a rule.
    assert_eq!(
        blocks("Foo\n\n---\n")
            .iter()
            .map(|b| b.0)
            .collect::<Vec<_>>(),
        [BLOCK_PARAGRAPH, BLOCK_RULE]
    );
}

#[test]
fn hard_and_soft_line_breaks() {
    assert_eq!(texts("foo  \nbaz"), ["foo\nbaz"]);
    assert_eq!(texts("foo\\\nbaz"), ["foo\nbaz"]);
    assert_eq!(texts("foo       \nbaz"), ["foo\nbaz"]);
    assert_eq!(texts("foo\nbaz"), ["foo baz"]);
    assert_eq!(texts("foo \n baz"), ["foo baz"]);
    // No hard break at the end of a block or inside a code span.
    assert_eq!(texts("foo\\"), ["foo\\"]);
    assert_eq!(texts("### foo  "), ["foo"]);
    assert_eq!(texts("`code  \nspan`"), ["code   span"]);
}

#[test]
fn backslash_escapes_and_character_references() {
    assert_eq!(
        texts(
            "\\!\\\"\\#\\$\\%\\&\\'\\(\\)\\*\\+\\,\\-\\.\\/\\:\\;\\<\\=\\>\\?\\@\\[\\\\\\]\\^\\_\\`\\{\\|\\}\\~"
        ),
        ["!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"]
    );
    assert_eq!(texts("\\\t\\A\\a\\ \\3\\φ\\«"), ["\\\t\\A\\a\\ \\3\\φ\\«"]);
    assert_eq!(texts("\\*not emphasized*"), ["*not emphasized*"]);
    assert!(styled("\\*not emphasized*").is_empty());
    assert_eq!(
        texts("&nbsp; &amp; &copy; &AElig; &Dcaron;\n&frac34; &HilbertSpace;"),
        ["\u{a0} & © Æ Ď ¾ ℋ"]
    );
    assert_eq!(texts("&#35; &#1234; &#992; &#0;"), ["# Ӓ Ϡ \u{fffd}"]);
    assert_eq!(texts("&#X22; &#XD06; &#xcab;"), ["\" ആ ಫ"]);
    assert_eq!(texts("&nbsp &x; &#; &#x;"), ["&nbsp &x; &#; &#x;"]);
    // References are literal in code.
    assert_eq!(texts("`f&ouml;&ouml;`"), ["f&ouml;&ouml;"]);
}

#[test]
fn fenced_and_indented_code_keep_their_text_without_info_strings() {
    let code = |text: &str| (BLOCK_CODE, 0, text.to_owned());
    assert_eq!(
        blocks("```rust title=\"x\"\nfn main() {}\n```"),
        [code("fn main() {}\n")]
    );
    assert_eq!(
        blocks("~~~ruby startline=3 $%@#$\ndef foo(x)\nend\n~~~~~~~"),
        [code("def foo(x)\nend\n")]
    );
    assert_eq!(blocks("````\naaa\n```\n``````"), [code("aaa\n```\n")]);
    assert_eq!(
        blocks("``` ```\naaa"),
        [(BLOCK_PARAGRAPH, 0, "  aaa".to_owned())]
    );
    // An unclosed fence runs to the end of the document.
    assert_eq!(blocks("```\n\nunclosed\n"), [code("\nunclosed\n")]);
    assert_eq!(
        blocks("    a simple\n      indented code block"),
        [code("a simple\n  indented code block")]
    );
    // Code is shown in a code style, with Markdown inside it literal.
    let page = page("```\n*not* `emphasis`\n```\n");
    assert_eq!(page.blocks[0].text.text, "*not* `emphasis`\n");
    assert!(
        page.blocks[0]
            .text
            .spans
            .iter()
            .all(|span| span.role == STYLE_CODE)
    );
}

#[test]
fn block_quotes_nest_and_take_lazy_continuation_lines() {
    assert_eq!(
        blocks("> # Foo\n> bar\n> baz"),
        [
            (BLOCK_HEADING, 1, "Foo".into()),
            (BLOCK_QUOTE, 1, "bar baz".into())
        ]
    );
    assert_eq!(blocks("> bar\nbaz"), [(BLOCK_QUOTE, 1, "bar baz".into())]);
    assert_eq!(
        blocks("> outer\n>\n> > inner\n> > > deepest\nlazy"),
        [
            (BLOCK_QUOTE, 1, "outer".into()),
            (BLOCK_QUOTE, 2, "inner".into()),
            (BLOCK_QUOTE, 3, "deepest lazy".into())
        ]
    );
    assert_eq!(
        blocks("> - item\n>   > quoted in the item"),
        [
            (BLOCK_LIST_ITEM, 2, "item".into()),
            (BLOCK_QUOTE, 3, "quoted in the item".into())
        ]
    );
}

#[test]
fn github_alerts_open_with_their_kind() {
    let page = page("> [!WARNING]\n> Stop `run_started` first.\n");
    assert_eq!(page.blocks.len(), 2);
    assert_eq!(page.blocks[0].kind, BLOCK_QUOTE);
    assert_eq!(page.blocks[0].text.text, "Warning");
    assert_eq!(page.blocks[0].text.spans[0].flags, BOLD);
    assert_eq!(page.blocks[1].text.text, "Stop run_started first.");
    // The label maps to its source marker.
    assert_eq!(page.blocks[0].text.source.offset, 2);
    assert_eq!(page.blocks[0].text.source.length, "[!WARNING]".len() as u64);
    for (kind, label) in [
        ("NOTE", "Note"),
        ("TIP", "Tip"),
        ("IMPORTANT", "Important"),
        ("CAUTION", "Caution"),
    ] {
        assert_eq!(texts(&format!("> [!{kind}]\n> text\n"))[0], label);
    }
}

#[test]
fn nested_lists_keep_their_depth_markers_and_numbers() {
    assert_eq!(
        blocks("1. one\n   - two\n     1. three\n2. four\n- [ ] open\n- [x] done\n"),
        [
            (BLOCK_PARAGRAPH, 1, "1. one".into()),
            (BLOCK_LIST_ITEM, 2, "two".into()),
            (BLOCK_PARAGRAPH, 3, "1. three".into()),
            (BLOCK_PARAGRAPH, 1, "2. four".into()),
            (BLOCK_PARAGRAPH, 1, "[ ] open".into()),
            (BLOCK_PARAGRAPH, 1, "[x] done".into()),
        ]
    );
    // A list nested deeper than the shown depth keeps its content and formatting.
    let mut input = String::new();
    for level in 0..20 {
        input.push_str(&format!("{}- level {level}\n", "  ".repeat(level)));
    }
    input.push_str(&format!("{}- `run_started`\n", "  ".repeat(20)));
    let page = page(&input);
    assert_eq!(page.blocks.len(), 21);
    assert!(
        page.blocks
            .iter()
            .all(|block| block.kind == BLOCK_LIST_ITEM)
    );
    assert_eq!(page.blocks[0].depth, 1);
    assert_eq!(page.blocks[20].depth, 16);
    assert_eq!(page.blocks[20].text.text, "run_started");
    assert_eq!(page.blocks[20].text.spans[0].role, STYLE_CODE);
}

#[test]
fn gfm_tables_align_cells_and_fill_or_drop_cells_like_github() {
    let page = page(
        "| foo | bar | baz |\n|:-- | :-: | --:|\n| `a\\|b` | **x** |\n| 1 | 2 | 3 | extra |\n",
    );
    let rows: Vec<_> = page
        .blocks
        .iter()
        .map(|block| block.text.text.as_str())
        .collect();
    assert_eq!(rows, ["foo\tbar\tbaz", "a|b\tx\t", "1\t2\t3"]);
    let header = page.blocks[0].table.as_ref().unwrap();
    assert!(header.header);
    let alignments: Vec<_> = header.cells.iter().map(|cell| cell.alignment).collect();
    assert_eq!(
        alignments,
        [TABLE_ALIGN_LEFT, TABLE_ALIGN_CENTER, TABLE_ALIGN_RIGHT]
    );
    // A short row gets an empty cell; an excess cell is ignored.
    assert_eq!(page.blocks[1].table.as_ref().unwrap().cells.len(), 3);
    assert_eq!(page.blocks[2].table.as_ref().unwrap().cells.len(), 3);
    assert_eq!(page.blocks[1].text.spans[0].role, STYLE_CODE);
    // Without a delimiter row there is no table.
    assert_eq!(texts("| a | b |\n| c | d |"), ["| a | b | | c | d |"]);
}

#[test]
fn task_lists_and_strikethrough() {
    assert_eq!(texts("- [ ] foo\n- [x] bar"), ["[ ] foo", "[x] bar"]);
    assert_eq!(texts("- [x] foo\n  - [ ] bar"), ["[x] foo", "[ ] bar"]);
    assert_eq!(
        texts("~~Hi~~ Hello, ~there~ world!"),
        ["Hi Hello, there world!"]
    );
    assert_eq!(struck("~~Hi~~ Hello, ~there~ world!"), ["Hi", "there"]);
    assert_eq!(
        texts("This ~~has a\n\nnew paragraph~~."),
        ["This ~~has a", "new paragraph~~."]
    );
    assert!(struck("This will ~~~not~~~ strike.").is_empty());
}

#[test]
fn autolinks_both_angle_bracketed_and_extended() {
    assert_eq!(
        links("<http://foo.bar.baz/test?q=hello&id=22&boolean>"),
        [(
            "http://foo.bar.baz/test?q=hello&id=22&boolean".into(),
            "http://foo.bar.baz/test?q=hello&id=22&boolean".into()
        )]
    );
    assert_eq!(
        links("<foo@bar.example.com>"),
        [(
            "foo@bar.example.com".into(),
            "mailto:foo@bar.example.com".into()
        )]
    );
    assert_eq!(
        texts("<http://foo.bar/baz bim>"),
        ["<http://foo.bar/baz bim>"]
    );
    assert_eq!(
        links(
            "Visit www.commonmark.org/help or https://example.org/a_b, or write to me@example.com."
        ),
        [
            (
                "www.commonmark.org/help".into(),
                "http://www.commonmark.org/help".into()
            ),
            (
                "https://example.org/a_b".into(),
                "https://example.org/a_b".into()
            ),
            ("me@example.com".into(), "mailto:me@example.com".into()),
        ]
    );
    // An extended autolink keeps the emphasis around it and gets the link colour.
    assert_eq!(
        styled("**www.example.com**"),
        [s("www.example.com", STYLE_LINK, BOLD)]
    );
    // Code spans, code blocks and existing links are not linked again.
    assert!(links("`www.example.com`\n\n    https://example.org\n").is_empty());
    assert_eq!(
        links("[www.example.com](https://other.example)"),
        [("www.example.com".into(), "https://other.example".into())]
    );
}

#[test]
fn links_and_reference_definitions() {
    assert_eq!(
        links("[link](/uri \"title\") [empty]() [angle](</my uri>)"),
        [
            ("link".into(), "/uri".into()),
            ("angle".into(), "/my uri".into())
        ]
    );
    let input =
        "[foo]: /url \"title\"\n[Bar]:\n  /bar\n\n[foo], [FOO][], [text][bar] and ![logo][foo]\n";
    assert_eq!(
        links(input),
        [
            ("foo".into(), "/url".into()),
            ("FOO".into(), "/url".into()),
            ("text".into(), "/bar".into()),
            ("logo".into(), "/url".into()),
        ]
    );
    // Definitions themselves display nothing.
    assert_eq!(texts(input), ["foo, FOO, text and logo"]);
    // An undefined reference stays literal text.
    assert_eq!(texts("[undefined][nowhere]"), ["[undefined][nowhere]"]);
    assert!(links("[undefined][nowhere]").is_empty());
}

#[test]
fn images_show_their_text_as_a_link_to_the_source() {
    assert_eq!(
        links("![foo *bar*](train.jpg \"train & tracks\")"),
        [("foo bar".into(), "train.jpg".into())]
    );
    assert_eq!(texts("![](images/logo.png)"), ["logo.png"]);
    assert_eq!(
        links("![](images/logo.png)"),
        [("logo.png".into(), "images/logo.png".into())]
    );
    // An image inside a link is the link's text; the link's target wins.
    assert_eq!(
        links("[![Build](https://ci.example/badge.svg)](https://ci.example)"),
        [("Build".into(), "https://ci.example".into())]
    );
}

#[test]
fn footnotes_show_their_labels_where_referenced_and_defined() {
    let input = "Here is a footnote reference,[^1] and another.[^longnote]\n\n[^1]: Here is the footnote.\n\n[^longnote]: Here's one with multiple blocks.\n\n    Subsequent paragraphs are indented.\n";
    assert_eq!(
        blocks(input),
        [
            (
                BLOCK_PARAGRAPH,
                0,
                "Here is a footnote reference,[1] and another.[longnote]".into()
            ),
            (BLOCK_PARAGRAPH, 1, "[1] Here is the footnote.".into()),
            (
                BLOCK_PARAGRAPH,
                1,
                "[longnote] Here's one with multiple blocks.".into()
            ),
            (
                BLOCK_PARAGRAPH,
                1,
                "Subsequent paragraphs are indented.".into()
            ),
        ]
    );
    // A reference without a definition stays literal, as on GitHub.
    assert_eq!(texts("Missing[^none]."), ["Missing[^none]."]);
}

#[test]
fn inline_html_is_an_inert_subset() {
    // HTML blocks are rendered too: tests/html_blocks.rs.
    // Inline formatting tags become styles, <br> a line break; layout markup and
    // comments are hidden; anything else stays literal text.
    let input = "Press <kbd>Ctrl</kbd>+<b>C</b><br><span class=\"x\">then</span> <!-- note --><i>wait</i> <u>u</u> <del>d</del> <script>x()</script>";
    assert_eq!(
        texts(input),
        ["Press Ctrl+C\nthen wait u d <script>x()</script>"]
    );
    assert_eq!(
        styled(input),
        [
            s("Ctrl", STYLE_CODE, 0),
            s("C", STYLE_PLAIN, BOLD),
            s("wait", STYLE_PLAIN, ITALIC),
            s("u", STYLE_PLAIN, 4),
        ]
    );
    assert_eq!(struck(input), ["d"]);
    assert_eq!(
        links(
            "<a href=\"https://example.org/?a=1&amp;b=2\">site</a> <img src=\"pic.png\" alt=\"Pic\"> <a name=\"x\">anchor</a>"
        ),
        [
            ("site".into(), "https://example.org/?a=1&b=2".into()),
            ("Pic".into(), "pic.png".into())
        ]
    );
    // An unclosed inline style or link ends with its paragraph.
    let style = page("<b>open\n\nnext");
    assert!(style.blocks[1].text.spans.is_empty());
    let link = page("<a href=\"https://example.org\">open\n\nnext</a> end");
    assert_eq!(link.blocks[0].links.len(), 1);
    assert!(link.blocks[1].links.is_empty());
    assert!(link.blocks[1].text.spans.is_empty());
}

#[test]
fn thematic_breaks_and_paragraphs() {
    let kinds = |input| blocks(input).into_iter().map(|b| b.0).collect::<Vec<_>>();
    assert_eq!(kinds("***\n---\n___"), [BLOCK_RULE; 3]);
    assert_eq!(kinds(" - - -\n\n**  * ** * ** * **"), [BLOCK_RULE; 2]);
    assert_eq!(texts("+++\n\n--\n**\n__"), ["+++", "-- ** __"]);
    assert_eq!(
        texts("aaa\n             bbb\n                                       ccc"),
        ["aaa bbb ccc"]
    );
}
