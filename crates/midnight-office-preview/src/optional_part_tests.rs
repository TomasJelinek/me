//! Optional parts that are damaged or unusual: a document's style sheet and list
//! definitions, a workbook's number formats, a slide's notes page, and the
//! relationships that name them. The main part shows without them; cancellation and a
//! failing source still end the open or the page.
use super::fidelity_tests::{
    PACKAGE, RELATION, SHEET, WORD, cells, deck_parts, document_page, open, package, page,
    paragraph, relationships, run, shape, slide_page, slide_paragraph, slide_part, word_numbering,
    word_parts, word_relations, word_styles, workbook_parts,
};
use crate::{
    Cancellation, OfficeError, OfficeFormat, OfficeSession, OfficeSource, OfficeTarget, SheetId,
    SlideId,
};
use std::{io, ops::Range, sync::Arc};

/// Relationships part with `hyperlinks` external hyperlinks (one of them with a
/// duplicate ID), a picture with an unsafe target, then `entries`.
fn crowded_relationships(hyperlinks: usize, entries: &[(&str, &str, &str)]) -> String {
    let mut links: String = (0..hyperlinks)
        .map(|index| {
            format!(
                r#"<Relationship Id="h{index}" Type="{RELATION}/hyperlink" Target="https://example.com/{index}" TargetMode="External"/>"#
            )
        })
        .collect();
    links.push_str(&format!(
        r#"<Relationship Id="h0" Type="{RELATION}/image" Target="../../../outside.png"/>"#
    ));
    for (id, kind, target) in entries {
        links.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{RELATION}/{kind}" Target="{target}"/>"#
        ));
    }
    format!(r#"<Relationships xmlns="{PACKAGE}">{links}</Relationships>"#)
}

fn heading_and_list() -> String {
    [
        paragraph("Nadpis1", None, &run("Intro")),
        paragraph("", Some((1, 0)), &run("First")),
    ]
    .concat()
}

#[test]
fn docx_with_thousands_of_hyperlinks_keeps_its_headings_and_lists() {
    let relations = crowded_relationships(
        2049,
        &[
            ("s", "styles", "styles.xml"),
            ("n", "numbering", "numbering.xml"),
        ],
    );
    let parts = word_parts(
        &relations,
        &word_styles(),
        &word_numbering(),
        &heading_and_list(),
    );
    let html = document_page(&mut open(&parts, OfficeFormat::Docx));
    assert!(
        html.contains(r#"<h1 style="white-space:pre-wrap">1 Intro</h1>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"<p style="white-space:pre-wrap">1. First</p>"#),
        "{html}"
    );
}

#[test]
fn docx_with_a_damaged_style_sheet_shows_plain_paragraphs() {
    let broken = [
        "this is not XML <".to_owned(),
        format!(r#"<w:numbering xmlns:w="{WORD}"/>"#),
        word_styles()[..300].to_owned(),
    ];
    for styles in broken {
        let parts = word_parts(
            &word_relations(),
            &styles,
            &word_numbering(),
            &heading_and_list(),
        );
        let html = document_page(&mut open(&parts, OfficeFormat::Docx));
        assert!(
            html.contains(r#"<p style="white-space:pre-wrap">Intro</p>"#),
            "{styles}: {html}"
        );
        assert!(
            html.contains(r#"<p style="white-space:pre-wrap">1. First</p>"#),
            "{styles}: {html}"
        );
    }
    // A damaged numbering part leaves the headings; lists show a plain bullet.
    let parts = word_parts(
        &word_relations(),
        &word_styles(),
        "<w:numbering",
        &heading_and_list(),
    );
    let html = document_page(&mut open(&parts, OfficeFormat::Docx));
    assert!(html.contains("Intro</h1>"), "{html}");
    assert!(html.contains("\u{2022} First</p>"), "{html}");
}

#[test]
fn xlsx_number_formats_without_a_usable_id_or_code_show_general() {
    let formats = ["164", "abc", "10", "165"]
        .map(|id| format!(r#"<xf numFmtId="{id}"/>"#))
        .concat();
    let styles = format!(
        r##"<styleSheet xmlns="{SHEET}"><numFmts count="3"><numFmt numFmtId="164"/><numFmt numFmtId="x" formatCode="0.0"/><numFmt numFmtId="165" formatCode="#,##0.0"/></numFmts><cellXfs count="4">{formats}</cellXfs></styleSheet>"##
    );
    let mut data = cells(&[
        ("A1", 0, "1234.5678"),
        ("B1", 1, "0.5"),
        ("C1", 2, "0.125"),
        ("D1", 3, "1234.56"),
    ]);
    // Cell formats that are not numbers are format 0.
    data = data.replace(
        "</row>",
        r#"<c r="E1" s="x"><v>2.5</v></c><c r="F1" s="-1"><v>7</v></c></row>"#,
    );
    let parts = workbook_parts(&data, Some(&styles), "");
    let mut session = open(&parts, OfficeFormat::Xlsx);
    let html = page(&mut session, OfficeTarget::SheetFirst { sheet: SheetId(0) });
    for shown in ["1234.5678", "0.5", "12.50%", "1,234.6", "2.5", "7"] {
        assert!(
            html.contains(&format!(r#"<td class="n">{shown}</td>"#)),
            "{shown} in {html}"
        );
    }
    // A style sheet that is not XML: every cell is General.
    let parts = workbook_parts(&data, Some("not XML"), "");
    let mut session = open(&parts, OfficeFormat::Xlsx);
    let html = page(&mut session, OfficeTarget::SheetFirst { sheet: SheetId(0) });
    assert!(html.contains(r#"<td class="n">0.125</td>"#), "{html}");
}

fn slide_with_notes(relations: String, notes: String) -> OfficeSession {
    let shapes = [
        shape(r#"<p:ph type="title"/>"#, &slide_paragraph(0, "", "Agenda")),
        shape("", &slide_paragraph(0, "", "Body text")),
    ]
    .concat();
    let mut parts = deck_parts(&shapes);
    parts.extend([
        ("ppt/slides/_rels/slide1.xml.rels", relations),
        ("ppt/notesSlides/notesSlide1.xml", notes),
    ]);
    open(&parts, OfficeFormat::Pptx)
}

fn notes_page() -> String {
    let notes = [
        slide_paragraph(0, "", "Say hello"),
        slide_paragraph(0, "", "Then the numbers"),
    ]
    .concat();
    slide_part("notes", &shape(r#"<p:ph type="body" idx="1"/>"#, &notes))
}

#[test]
fn pptx_slide_shows_when_its_notes_cannot_be_read() {
    let notes_link = ("n1", "notesSlide", "../notesSlides/notesSlide1.xml");
    let notes = notes_page();
    let cases = [
        // Thousands of hyperlinks, a duplicate ID and an unsafe target before the notes.
        (
            crowded_relationships(2049, &[notes_link]),
            notes.clone(),
            true,
        ),
        // The notes relationship names the slide itself, not a notes page.
        (
            relationships(&[("n1", "notesSlide", "slide1.xml")]),
            notes.clone(),
            false,
        ),
        // Relationships that are not XML.
        ("not XML".to_owned(), notes.clone(), false),
        // A notes page that is not XML, or breaks off after its first paragraph.
        (relationships(&[notes_link]), "not XML".to_owned(), false),
        (
            relationships(&[notes_link]),
            notes[..notes.find("Then the numbers").unwrap()].to_owned(),
            false,
        ),
    ];
    for (relations, notes, shown) in cases {
        let html = slide_page(&mut slide_with_notes(relations.clone(), notes), 0);
        assert!(
            html.contains(r#"<h2 style="white-space:pre-wrap">Agenda</h2>"#)
                && html.contains(r#"<p style="white-space:pre-wrap">Body text</p>"#),
            "{relations}: {html}"
        );
        assert_eq!(html.contains("Speaker notes"), shown, "{relations}: {html}");
        assert_eq!(
            html.contains(">Say hello</p>"),
            shown,
            "{relations}: {html}"
        );
    }
}

/// Captured bytes that fail when a read starts in one member's data: the operation is
/// cancelled there, or the source fails.
struct Failing {
    bytes: Vec<u8>,
    data: Range<u64>,
    cancel: bool,
}
impl OfficeSource for Failing {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_at(&self, offset: u64, output: &mut [u8], cancel: &Cancellation) -> io::Result<usize> {
        if self.data.contains(&offset) {
            if self.cancel {
                cancel.cancel();
                return Err(io::Error::other(OfficeError::Cancelled));
            }
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "disk removed"));
        }
        let bytes = self.bytes.get(offset as usize..).unwrap_or(&[]);
        let length = bytes.len().min(output.len());
        output[..length].copy_from_slice(&bytes[..length]);
        Ok(length)
    }
}

/// The package of `parts`, failing in the data of `member`.
fn failing(parts: &[(&str, String)], member: &str, cancel: bool) -> Arc<Failing> {
    let bytes = package(parts);
    let field = |at: usize, size: usize| {
        bytes[at..at + size]
            .iter()
            .rev()
            .fold(0usize, |value, byte| (value << 8) | usize::from(*byte))
    };
    let header = (0..bytes.len() - 30)
        .find(|at| {
            bytes[*at..].starts_with(b"PK\x03\x04")
                && bytes[at + 30..].starts_with(member.as_bytes())
                && field(at + 26, 2) == member.len()
        })
        .unwrap();
    let start = (header + 30 + field(header + 26, 2) + field(header + 28, 2)) as u64;
    let size = field(header + 18, 4) as u64;
    Arc::new(Failing {
        bytes,
        data: start..start + size,
        cancel,
    })
}

#[test]
fn cancellation_and_source_failures_in_optional_parts_still_end_the_open_or_page() {
    let docx = word_parts(
        &word_relations(),
        &word_styles(),
        &word_numbering(),
        &heading_and_list(),
    );
    let data = cells(&[("A1", 0, "1")]);
    let xlsx = workbook_parts(&data, Some("<styleSheet/>"), "");
    for cancel in [true, false] {
        for (parts, member, format) in [
            (&docx, "word/styles.xml", OfficeFormat::Docx),
            (&docx, "word/numbering.xml", OfficeFormat::Docx),
            (&docx, "word/_rels/document.xml.rels", OfficeFormat::Docx),
            (&xlsx, "xl/styles.xml", OfficeFormat::Xlsx),
        ] {
            let source = failing(parts, member, cancel);
            let result = OfficeSession::open(source, format, &Cancellation::default());
            match result {
                Err(OfficeError::Cancelled) if cancel => (),
                Err(OfficeError::Source(_)) if !cancel => (),
                Err(error) => panic!("{member}: {}", error.details()),
                Ok(_) => panic!("{member}: opened"),
            }
        }
        let notes = relationships(&[("n1", "notesSlide", "../notesSlides/notesSlide1.xml")]);
        let mut parts = deck_parts(&shape("", &slide_paragraph(0, "", "Body text")));
        parts.extend([
            ("ppt/slides/_rels/slide1.xml.rels", notes),
            ("ppt/notesSlides/notesSlide1.xml", notes_page()),
        ]);
        for member in [
            "ppt/slides/_rels/slide1.xml.rels",
            "ppt/notesSlides/notesSlide1.xml",
        ] {
            let source = failing(&parts, member, cancel);
            let mut session =
                OfficeSession::open(source, OfficeFormat::Pptx, &Cancellation::default()).unwrap();
            let target = OfficeTarget::SlideWindow {
                slide: SlideId(0),
                block: 0,
            };
            match session.render(target, &Cancellation::default()) {
                Err(OfficeError::Cancelled) if cancel => (),
                Err(OfficeError::Source(_)) if !cancel => (),
                Err(error) => panic!("{member}: {}", error.details()),
                Ok(_) => panic!("{member}: rendered"),
            }
        }
    }
}
