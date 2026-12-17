use super::*;
use std::time::{Duration, Instant};

/// Linear work takes milliseconds here, the quadratic work it replaced a minute
/// or more: a bound far from both cannot fail on a loaded machine.
const LINEAR: Duration = Duration::from_secs(5);

fn links(text: &str) -> Vec<(&str, String)> {
    autolinks(text)
        .into_iter()
        .map(|(range, target)| (&text[range], target))
        .collect()
}

/// GFM spec section 6.9, extended www and URL autolinks.
#[test]
fn extended_www_and_url_autolinks_follow_the_gfm_examples() {
    assert_eq!(
        links("www.commonmark.org"),
        [("www.commonmark.org", "http://www.commonmark.org".into())]
    );
    assert_eq!(
        links("Visit www.commonmark.org/help for more information."),
        [(
            "www.commonmark.org/help",
            "http://www.commonmark.org/help".into()
        )]
    );
    assert_eq!(
        links("Visit www.commonmark.org."),
        [("www.commonmark.org", "http://www.commonmark.org".into())]
    );
    assert_eq!(
        links("Visit www.commonmark.org/a.b."),
        [(
            "www.commonmark.org/a.b",
            "http://www.commonmark.org/a.b".into()
        )]
    );
    assert_eq!(
        links("www.google.com/search?q=Markup+(business)"),
        [(
            "www.google.com/search?q=Markup+(business)",
            "http://www.google.com/search?q=Markup+(business)".into()
        )]
    );
    assert_eq!(
        links("www.google.com/search?q=Markup+(business)))"),
        [(
            "www.google.com/search?q=Markup+(business)",
            "http://www.google.com/search?q=Markup+(business)".into()
        )]
    );
    assert_eq!(
        links("(www.google.com/search?q=Markup+(business))"),
        [(
            "www.google.com/search?q=Markup+(business)",
            "http://www.google.com/search?q=Markup+(business)".into()
        )]
    );
    assert_eq!(
        links("www.google.com/search?q=commonmark&hl;"),
        [(
            "www.google.com/search?q=commonmark",
            "http://www.google.com/search?q=commonmark".into()
        )]
    );
    assert_eq!(
        links("www.commonmark.org/he<lp"),
        [(
            "www.commonmark.org/he",
            "http://www.commonmark.org/he".into()
        )]
    );
    assert_eq!(
        links(
            "http://commonmark.org\n\n(Visit https://encrypted.google.com/search?q=Markup+(business))"
        ),
        [
            ("http://commonmark.org", "http://commonmark.org".into()),
            (
                "https://encrypted.google.com/search?q=Markup+(business)",
                "https://encrypted.google.com/search?q=Markup+(business)".into()
            )
        ]
    );
    // Underscores in the last two domain segments make the domain invalid.
    assert!(links("www.example_site.com").is_empty());
    assert!(links("www.a.b_c").is_empty());
    assert_eq!(links("www.a_b.example.com").len(), 1);
    // A link may start after `_` inside an invalid domain; only the domain from
    // its own start counts.
    assert_eq!(links("www.a_www.b"), [("www.b", "http://www.b".into())]);
    assert_eq!(
        links("www.a.._www.b.com"),
        [("www.b.com", "http://www.b.com".into())]
    );
    assert!(links("www.a_www.b_c").is_empty());
    assert!(links("http://.a.b http://a..b").is_empty());
    // Inside a word, or without a period, there is no link.
    assert!(links("awww.example.com http://localhost").is_empty());
    assert_eq!(
        links("https://example.org/path_with_underscores?q=1&b=2."),
        [(
            "https://example.org/path_with_underscores?q=1&b=2",
            "https://example.org/path_with_underscores?q=1&b=2".into()
        )]
    );
}

/// GFM spec section 6.9, extended email autolinks.
#[test]
fn extended_email_autolinks_follow_the_gfm_examples() {
    assert_eq!(
        links("foo@bar.baz"),
        [("foo@bar.baz", "mailto:foo@bar.baz".into())]
    );
    assert_eq!(
        links("hello@mail+xyz.example isn't valid, but hello+xyz@mail.example is."),
        [(
            "hello+xyz@mail.example",
            "mailto:hello+xyz@mail.example".into()
        )]
    );
    assert_eq!(
        links("a.b-c_d@a.b"),
        [("a.b-c_d@a.b", "mailto:a.b-c_d@a.b".into())]
    );
    assert_eq!(
        links("a.b-c_d@a.b."),
        [("a.b-c_d@a.b", "mailto:a.b-c_d@a.b".into())]
    );
    assert!(links("a.b-c_d@a.b-").is_empty());
    assert!(links("a.b-c_d@a.b_").is_empty());
    assert_eq!(
        links("mailto:foo@bar.baz"),
        [("mailto:foo@bar.baz", "mailto:foo@bar.baz".into())]
    );
    // The local part of a `mailto:` address runs up to its `@`.
    assert_eq!(
        links("mailto:foo bar@baz.example"),
        [("bar@baz.example", "mailto:bar@baz.example".into())]
    );
}

#[test]
fn autolinks_take_linear_time() {
    // Each `)` used to count every parenthesis of the link again.
    let text = format!("www.a.b{}", ")".repeat(100_000));
    let started = Instant::now();
    assert_eq!(links(&text), [("www.a.b", "http://www.a.b".into())]);
    assert!(started.elapsed() < LINEAR, "{:?}", started.elapsed());
    // Each `www.` after `_` used to scan the rest of the run for its domain.
    let text = "www.a_".repeat(40_000);
    let started = Instant::now();
    assert!(links(&text).is_empty());
    assert!(started.elapsed() < LINEAR, "{:?}", started.elapsed());
    // Each address used to check and repaint every earlier link and span.
    let mut block = paragraph(&"a@b.c ".repeat(100_000));
    let started = Instant::now();
    link_block(&mut block);
    assert!(started.elapsed() < LINEAR, "{:?}", started.elapsed());
    assert_eq!(block.links.len(), 100_000);
    assert_eq!(block.text.spans.len(), 100_000);
    assert!(
        block
            .links
            .iter()
            .zip(&block.text.spans)
            .all(|(link, span)| (link.start, link.end, span.role)
                == (span.start, span.end, STYLE_LINK))
    );
}

/// A plain paragraph block of `text`.
fn paragraph(text: &str) -> Block {
    Block {
        kind: BLOCK_PARAGRAPH,
        depth: 0,
        heading_level: 0,
        links: Vec::new(),
        table: None,
        strikethrough: None,
        text: TextPage {
            revision: 1,
            source: SourceRange {
                offset: 0,
                length: text.len() as u64,
            },
            text: text.to_owned(),
            spans: Vec::new(),
            anchors: Vec::new(),
            has_before: false,
            has_after: false,
            partial_line: false,
        },
    }
}

#[test]
fn autolinks_skip_existing_links_and_code() {
    let span = |start, end, role| Span {
        start,
        end,
        role,
        flags: 0,
    };
    // `x@y.z` is code and `www.c.d` already a link.
    let text = "a@b.c x@y.z www.c.d e@f.g";
    let mut block = paragraph(text);
    block.text.spans = vec![span(6, 11, STYLE_CODE), span(12, 19, STYLE_LINK)];
    block.links = vec![Link {
        start: 12,
        end: 19,
        target: "https://example.org".into(),
    }];
    link_block(&mut block);
    let linked: Vec<_> = block
        .links
        .iter()
        .map(|link| &text[link.start as usize..link.end as usize])
        .collect();
    assert_eq!(linked, ["a@b.c", "www.c.d", "e@f.g"]);
    assert_eq!(block.links[1].target, "https://example.org");
    assert_eq!(
        block.text.spans,
        [
            span(0, 5, STYLE_LINK),
            span(6, 11, STYLE_CODE),
            span(12, 19, STYLE_LINK),
            span(20, 25, STYLE_LINK),
        ]
    );
}

#[test]
fn inline_html_is_an_allowlist_of_styles_links_and_hidden_markup() {
    assert_eq!(html("<br>"), Html::Break);
    assert_eq!(html("<br/>"), Html::Break);
    assert_eq!(html("<b>"), Html::Style(Style::Strong, true));
    assert_eq!(html("</STRONG>"), Html::Style(Style::Strong, false));
    assert_eq!(html("<em>"), Html::Style(Style::Emphasis, true));
    assert_eq!(html("<del>"), Html::Style(Style::Strike, true));
    assert_eq!(html("<ins>"), Html::Style(Style::Underline, true));
    assert_eq!(html("<kbd>"), Html::Style(Style::Code, true));
    assert_eq!(html("<!-- a comment -->"), Html::Hidden);
    assert_eq!(html("<span style=\"color:red\">"), Html::Hidden);
    assert_eq!(html("</details>"), Html::Hidden);
    assert_eq!(
        html("<a href=\"https://example.org/?a=1&amp;b=2\" title='x'>"),
        Html::LinkOpen(Some("https://example.org/?a=1&b=2".into()))
    );
    assert_eq!(html("<a name=top>"), Html::LinkOpen(None));
    assert_eq!(html("</a>"), Html::LinkClose);
    assert_eq!(
        html("<img src=logo.png alt=\"The &quot;logo&quot;\" width=20>"),
        Html::Image {
            alt: "The \"logo\"".into(),
            target: Some("logo.png".into())
        }
    );
    // An unquoted value ends at the tag's end, not after its `>`.
    assert_eq!(
        html("<img src=logo.png>"),
        Html::Image {
            alt: String::new(),
            target: Some("logo.png".into())
        }
    );
    // Every HTML5 entity name decodes, as in an HTML block's text; what is not
    // a reference, multi-byte text after `&` included, stays as written.
    for (raw, alt) in [
        (
            "<img alt=\"&eacute;t&eacute; &#x41;&#0;\">",
            "été A\u{FFFD}",
        ),
        ("<img alt=\"&ééééééé\">", "&ééééééé"),
        ("<img alt='&日本語のロゴ'>", "&日本語のロゴ"),
        ("<img alt=\"&bogus; & &amp\">", "&bogus; & &amp"),
    ] {
        assert_eq!(
            html(raw),
            Html::Image {
                alt: alt.into(),
                target: None
            },
            "{raw}"
        );
    }
    assert_eq!(
        html("<a href=\"&ééééééé\">"),
        Html::LinkOpen(Some("&ééééééé".into()))
    );
    // Scripts, frames, unknown tags and declarations stay literal, inert text.
    for raw in [
        "<script>",
        "</script>",
        "<iframe src=x>",
        "<x-y>",
        "<?php ?>",
        "<![CDATA[x]]>",
    ] {
        assert_eq!(html(raw), Html::Literal, "{raw}");
    }
}

#[test]
fn painting_a_link_keeps_the_covered_style_flags() {
    let span = |start, end, role, flags| Span {
        start,
        end,
        role,
        flags,
    };
    let mut spans = vec![span(0, 4, STYLE_PLAIN, 1), span(10, 12, STYLE_CODE, 0)];
    paint(&mut spans, std::iter::once(2..8), STYLE_LINK);
    assert_eq!(
        spans,
        [
            span(0, 2, STYLE_PLAIN, 1),
            span(2, 4, STYLE_LINK, 1),
            span(4, 8, STYLE_LINK, 0),
            span(10, 12, STYLE_CODE, 0),
        ]
    );
    let mut spans = Vec::new();
    paint(&mut spans, std::iter::once(1..3), STYLE_LINK);
    assert_eq!(spans, [span(1, 3, STYLE_LINK, 0)]);
    // Several ranges in one pass: across spans, between them and after them.
    let mut spans = vec![
        span(2, 4, STYLE_PLAIN, 1),
        span(6, 8, STYLE_CODE, 0),
        span(10, 12, STYLE_PLAIN, 2),
    ];
    paint(&mut spans, [0..7, 9..11, 13..14].into_iter(), STYLE_LINK);
    assert_eq!(
        spans,
        [
            span(0, 2, STYLE_LINK, 0),
            span(2, 4, STYLE_LINK, 1),
            span(4, 6, STYLE_LINK, 0),
            span(6, 7, STYLE_LINK, 0),
            span(7, 8, STYLE_CODE, 0),
            span(9, 10, STYLE_LINK, 0),
            span(10, 11, STYLE_LINK, 2),
            span(11, 12, STYLE_PLAIN, 2),
            span(13, 14, STYLE_LINK, 0),
        ]
    );
}
