//! Pages compared with what Excel, Word and PowerPoint show for the same parts.
use crate::{
    Cancellation, DocumentId, OfficeFormat, OfficeSession, OfficeSource, OfficeTarget, SheetId,
    SlideId,
};
use std::{
    io::{self, Cursor, Write},
    sync::Arc,
};
use zip::{ZipWriter, write::SimpleFileOptions};

struct Source(Vec<u8>);
impl OfficeSource for Source {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, output: &mut [u8], _: &Cancellation) -> io::Result<usize> {
        let bytes = self.0.get(offset as usize..).unwrap_or(&[]);
        let length = bytes.len().min(output.len());
        output[..length].copy_from_slice(&bytes[..length]);
        Ok(length)
    }
}

const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
pub(super) const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(super) const RELATION: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

pub(super) fn package(parts: &[(&str, String)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in parts {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn zip(parts: &[(&str, String)]) -> Arc<dyn OfficeSource> {
    Arc::new(Source(package(parts)))
}

pub(super) fn relationships(entries: &[(&str, &str, &str)]) -> String {
    let entries: String = entries
        .iter()
        .map(|(id, kind, target)| {
            format!(r#"<Relationship Id="{id}" Type="{RELATION}/{kind}" Target="{target}"/>"#)
        })
        .collect();
    format!(r#"<Relationships xmlns="{PACKAGE}">{entries}</Relationships>"#)
}

pub(super) fn main_part(part: &str, content_type: &str) -> [(&'static str, String); 2] {
    [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{TYPES}"><Override PartName="/{part}" ContentType="application/vnd.openxmlformats-officedocument.{content_type}.main+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            relationships(&[("r1", "officeDocument", part)]),
        ),
    ]
}

pub(super) fn page(session: &mut OfficeSession, target: OfficeTarget) -> String {
    let page = session.render(target, &Cancellation::default()).unwrap();
    String::from_utf8(page.bytes.to_vec()).unwrap()
}

pub(super) fn open(parts: &[(&str, String)], format: OfficeFormat) -> OfficeSession {
    OfficeSession::open(zip(parts), format, &Cancellation::default()).unwrap()
}

fn workbook(sheet_data: &str, styles: Option<&str>, workbook_properties: &str) -> OfficeSession {
    open(
        &workbook_parts(sheet_data, styles, workbook_properties),
        OfficeFormat::Xlsx,
    )
}

/// A one-sheet workbook, with `styles` as its style sheet.
pub(super) fn workbook_parts(
    sheet_data: &str,
    styles: Option<&str>,
    workbook_properties: &str,
) -> Vec<(&'static str, String)> {
    let mut parts = main_part("xl/workbook.xml", "spreadsheetml.sheet").to_vec();
    let mut links = vec![("w1", "worksheet", "worksheets/sheet1.xml")];
    if styles.is_some() {
        links.push(("s1", "styles", "styles.xml"));
    }
    parts.extend([
        ("xl/_rels/workbook.xml.rels", relationships(&links)),
        (
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{SHEET}" xmlns:r="{RELATION}">{workbook_properties}<sheets><sheet name="Sales" sheetId="1" r:id="w1"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(r#"<worksheet xmlns="{SHEET}"><sheetData>{sheet_data}</sheetData></worksheet>"#),
        ),
    ]);
    if let Some(styles) = styles {
        parts.push(("xl/styles.xml", styles.to_owned()));
    }
    parts
}

/// Cell formats 0-7: General, the system date, 0.00%, #,##0, a Czech currency, a
/// time, scaled thousands and an ISO date-time.
fn styles() -> String {
    let formats = [0, 14, 10, 3, 164, 20, 165, 22]
        .map(|id| format!(r#"<xf numFmtId="{id}" fontId="0" fillId="0" borderId="0" xfId="0"/>"#))
        .concat();
    format!(
        r##"<styleSheet xmlns="{SHEET}"><numFmts count="2"><numFmt numFmtId="164" formatCode="#,##0.00\ &quot;Kč&quot;"/><numFmt numFmtId="165" formatCode="#,##0,&quot;k&quot;"/></numFmts><fonts count="1"><font><sz val="11"/></font></fonts><cellXfs count="8">{formats}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"##
    )
}

pub(super) fn cells(values: &[(&str, u32, &str)]) -> String {
    let cells: String = values
        .iter()
        .map(|(reference, style, value)| {
            format!(r#"<c r="{reference}" s="{style}"><v>{value}</v></c>"#)
        })
        .collect();
    format!(r#"<row r="1">{cells}</row>"#)
}

#[test]
fn xlsx_numbers_show_their_cell_formats_as_excel_does() {
    let data = cells(&[
        ("A1", 1, "45292"),
        ("B1", 2, "0.23417777126958556"),
        ("C1", 3, "1200"),
        ("D1", 4, "19.99"),
        ("E1", 5, "0.5625"),
        ("F1", 6, "123456789"),
        ("G1", 0, "0.30000000000000004"),
        ("H1", 7, "45630.75"),
    ]);
    let mut session = workbook(&data, Some(&styles()), "");
    let html = page(&mut session, OfficeTarget::SheetFirst { sheet: SheetId(0) });
    for shown in [
        r#"<td class="n">2024-01-01</td>"#,
        r#"<td class="n">23.42%</td>"#,
        r#"<td class="n">1,200</td>"#,
        r#"<td class="n">19.99 Kč</td>"#,
        r#"<td class="n">13:30</td>"#,
        r#"<td class="n">123,457k</td>"#,
        r#"<td class="n">0.3</td>"#,
        r#"<td class="n">2024-12-04 18:00</td>"#,
    ] {
        assert!(html.contains(shown), "{shown} in {html}");
    }
    assert!(!html.contains("45292"), "{html}");
}

#[test]
fn xlsx_1904_dates_formulas_and_text_cells_keep_their_meaning() {
    let data = r#"<row r="1"><c r="A1" s="1"><v>43830</v></c><c r="B1" s="2"><f>A1/2</f><v>0.5</v></c><c r="C1" s="1" t="str"><f>"x"</f><v>45292</v></c><c r="D1" s="1" t="e"><v>#DIV/0!</v></c><c r="E1" s="1"><v>-5</v></c></row>"#;
    let mut session = workbook(data, Some(&styles()), r#"<workbookPr date1904="1"/>"#);
    let html = page(&mut session, OfficeTarget::SheetFirst { sheet: SheetId(0) });
    for shown in [
        r#"<td class="n">2024-01-01</td>"#,
        r#"<td class="n">50.00%</td>"#,
        "<td>45292</td>",
        "<td>#DIV/0!</td>",
        r#"<td class="n">-5</td>"#,
    ] {
        assert!(html.contains(shown), "{shown} in {html}");
    }
}

#[test]
fn xlsx_without_a_style_sheet_shows_general_numbers() {
    let data = cells(&[("A1", 3, "23987.999999999996"), ("B1", 0, "1E-3")]);
    let mut session = workbook(&data, None, "");
    let html = page(&mut session, OfficeTarget::SheetFirst { sheet: SheetId(0) });
    assert!(html.contains(r#"<td class="n">23988</td>"#), "{html}");
    assert!(html.contains(r#"<td class="n">0.001</td>"#), "{html}");
}

pub(super) fn document_page(session: &mut OfficeSession) -> String {
    page(
        session,
        OfficeTarget::DocumentWindow {
            document: DocumentId(0),
            block: 0,
        },
    )
}

pub(super) const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const WORD_2010: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// A document as Czech Word saves it: localized style IDs, English style names.
fn word_document(body: &str) -> OfficeSession {
    let parts = word_parts(&word_relations(), &word_styles(), &word_numbering(), body);
    open(&parts, OfficeFormat::Docx)
}

/// A Word package: the main part's relationships, style sheet and numbering part.
pub(super) fn word_parts(
    relations: &str,
    styles: &str,
    numbering: &str,
    body: &str,
) -> Vec<(&'static str, String)> {
    let mut parts = main_part("word/document.xml", "wordprocessingml.document").to_vec();
    parts.extend([
        ("word/_rels/document.xml.rels", relations.to_owned()),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{WORD}" xmlns:w14="{WORD_2010}"><w:body>{body}</w:body></w:document>"#
            ),
        ),
        ("word/styles.xml", styles.to_owned()),
        ("word/numbering.xml", numbering.to_owned()),
    ]);
    parts
}

pub(super) fn word_relations() -> String {
    relationships(&[
        ("s", "styles", "styles.xml"),
        ("n", "numbering", "numbering.xml"),
    ])
}

/// Normal; `Nadpis1` and `Nadpis2` ("heading 1" and "heading 2") in list 3; `Nzev`
/// ("Title").
pub(super) fn word_styles() -> String {
    format!(
        r#"<w:styles xmlns:w="{WORD}"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Nadpis1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:numId w:val="3"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Nadpis2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Nzev"><w:name w:val="Title"/></w:style><w:style w:type="character" w:styleId="Nadpis1Char"><w:name w:val="Nadpis 1 Char"/></w:style></w:styles>"#
    )
}

/// One list level as Word writes it.
pub(super) fn word_level(index: u32, format: &str, text: &str) -> String {
    format!(
        r#"<w:lvl w:ilvl="{index}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>"#
    )
}

/// List 1: "1." and "a)"; list 2: a Symbol bullet; list 3: outline numbers "1", "1.1".
pub(super) fn word_numbering() -> String {
    format!(
        r#"<w:numbering xmlns:w="{WORD}"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/>{}{}</w:abstractNum><w:abstractNum w:abstractNumId="1">{}</w:abstractNum><w:abstractNum w:abstractNumId="2">{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num><w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num></w:numbering>"#,
        word_level(0, "decimal", "%1."),
        word_level(1, "lowerLetter", "%2)"),
        word_level(0, "bullet", "\u{f0b7}"),
        word_level(0, "decimal", "%1"),
        word_level(1, "decimal", "%1.%2"),
    )
}

pub(super) fn paragraph(style: &str, numbering: Option<(u32, u32)>, runs: &str) -> String {
    let style = if style.is_empty() {
        String::new()
    } else {
        format!(r#"<w:pStyle w:val="{style}"/>"#)
    };
    let numbering = numbering.map_or(String::new(), |(list, level)| {
        format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#)
    });
    format!(r#"<w:p><w:pPr>{style}{numbering}</w:pPr>{runs}</w:p>"#)
}

pub(super) fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

#[test]
fn docx_localized_heading_styles_and_list_numbers_show_as_in_word() {
    let body = [
        paragraph("Nzev", None, &run("Zpráva")),
        paragraph("Nadpis1", None, &run("Úvod")),
        paragraph("", Some((1, 0)), &run("Grow")),
        paragraph("", Some((1, 1)), &run("Cloud")),
        paragraph("", Some((1, 1)), &run("Rent")),
        paragraph("", Some((1, 0)), &run("Hire")),
        paragraph("", Some((2, 0)), &run("Risk")),
        paragraph("Nadpis1", None, &run("Výsledky")),
        paragraph("Nadpis2", None, &run("Regiony")),
        paragraph("", Some((0, 0)), &run("Not a list")),
    ]
    .concat();
    let mut session = word_document(&body);
    let html = document_page(&mut session);
    for shown in [
        r#"<h1 style="white-space:pre-wrap">Zpráva</h1>"#,
        r#"<h1 style="white-space:pre-wrap">1 Úvod</h1>"#,
        r#"<p style="white-space:pre-wrap">1. Grow</p>"#,
        r#"<p style="white-space:pre-wrap;margin-left:2em">a) Cloud</p>"#,
        r#"<p style="white-space:pre-wrap;margin-left:2em">b) Rent</p>"#,
        r#"<p style="white-space:pre-wrap">2. Hire</p>"#,
        "<p style=\"white-space:pre-wrap\">\u{2022} Risk</p>",
        r#"<h1 style="white-space:pre-wrap">2 Výsledky</h1>"#,
        r#"<h2 style="white-space:pre-wrap">2.1 Regiony</h2>"#,
        r#"<p style="white-space:pre-wrap">Not a list</p>"#,
    ] {
        assert!(html.contains(shown), "{shown} in {html}");
    }
}

#[test]
fn docx_tracked_changes_and_newer_formatting_are_not_omitted_objects() {
    let ligatures = r#"<w:r><w:rPr><w14:ligatures w14:val="standardContextual"/></w:rPr><w:t>Ligatures</w:t></w:r>"#;
    let tracked = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Nadpis1"/><w:rPr><w:del w:id="1" w:author="A" w:date="2026-12-01T00:00:00Z"/></w:rPr><w:pPrChange w:id="2" w:author="A" w:date="2026-12-01T00:00:00Z"><w:pPr><w:pStyle w:val="Normal"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr></w:pPrChange></w:pPr>{}<w:ins w:id="3" w:author="A" w:date="2026-12-01T00:00:00Z">{}</w:ins><w:del w:id="4" w:author="A" w:date="2026-12-01T00:00:00Z"><w:r><w:delText>deleted </w:delText></w:r></w:del>{}</w:p>"#,
        run("Kept "),
        run("inserted "),
        run("end")
    );
    let hidden = format!(
        r#"<w:p>{}<w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden </w:t></w:r><w:r><w:rPr><w:vanish w:val="0"/></w:rPr><w:t>shown </w:t></w:r><w:r><w:t>e</w:t></w:r><w:r><w:noBreakHyphen/><w:t>mail</w:t></w:r></w:p>"#,
        run("Visible ")
    );
    let body = format!("<w:p>{ligatures}</w:p>{tracked}{hidden}");
    let mut session = word_document(&body);
    let html = document_page(&mut session);
    assert!(!html.contains("omitted"), "{html}");
    assert!(html.contains(">Ligatures</p>"), "{html}");
    assert!(
        html.contains(r#"<h1 style="white-space:pre-wrap">1 Kept inserted end</h1>"#),
        "{html}"
    );
    assert!(html.contains("Visible shown e\u{2011}mail</p>"), "{html}");
    assert!(
        !html.contains("deleted") && !html.contains("hidden"),
        "{html}"
    );
}

#[test]
fn docx_merged_and_skipped_grid_columns_keep_cells_under_their_columns() {
    let cell = |text: &str, properties: &str| {
        format!(
            r#"<w:tc><w:tcPr>{properties}</w:tcPr><w:p>{}</w:p></w:tc>"#,
            run(text)
        )
    };
    let two_paragraphs = format!(
        "<w:tc><w:p>{}</w:p><w:p>{}</w:p></w:tc>",
        run("first"),
        run("second")
    );
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid><w:tr>{}{}{}</w:tr><w:tr>{}{}</w:tr><w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr>{}{}</w:tr><w:tr><w:trPr><w:gridAfter w:val="1"/></w:trPr>{two_paragraphs}{}</w:tr></w:tbl>"#,
        cell("Region", ""),
        cell("Q2", ""),
        cell("Q3", ""),
        cell("Both", r#"<w:gridSpan w:val="2"/>"#),
        cell("250", ""),
        cell("only Q2", ""),
        cell("only Q3", ""),
        cell("x", ""),
    );
    let mut session = word_document(&body);
    let html = document_page(&mut session);
    for shown in [
        "<tr><td>Region</td><td>Q2</td><td>Q3</td></tr>",
        "<tr><td>Both</td><td></td><td>250</td></tr>",
        "<tr><td></td><td>only Q2</td><td>only Q3</td></tr>",
        "<tr><td>first\nsecond</td><td>x</td><td></td></tr>",
    ] {
        assert!(html.contains(shown), "{shown} in {html}");
    }
}

#[test]
fn odt_fields_show_their_values_and_nested_lists_their_level() {
    let content = r#"<o:document-content xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:t="urn:oasis:names:tc:opendocument:xmlns:text:1.0" o:version="1.3"><o:body><o:text><t:p>Page <t:page-number t:select-page="current">3</t:page-number> of <t:page-count>9</t:page-count>, <t:date t:date-value="2026-12-04">4. 12. 2026</t:date><t:change-start t:change-id="c1"/>.<t:change-end t:change-id="c1"/></t:p><t:list><t:list-item><t:p>Outer</t:p><t:list><t:list-item><t:p>Inner</t:p></t:list-item></t:list></t:list-item></t:list></o:text></o:body></o:document-content>"#;
    let kind = "application/vnd.oasis.opendocument.text";
    let parts = [
        ("mimetype", kind.to_owned()),
        (
            "META-INF/manifest.xml",
            format!(
                r#"<m:manifest xmlns:m="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" m:version="1.3"><m:file-entry m:full-path="/" m:media-type="{kind}"/><m:file-entry m:full-path="content.xml" m:media-type="text/xml"/></m:manifest>"#
            ),
        ),
        ("content.xml", content.to_owned()),
    ];
    let mut session = open(&parts, OfficeFormat::Odt);
    let html = document_page(&mut session);
    assert!(html.contains(">Page 3 of 9, 4. 12. 2026.</p>"), "{html}");
    assert!(!html.contains("omitted"), "{html}");
    assert!(
        html.contains("<p style=\"white-space:pre-wrap;margin-left:2em\">\u{2022} Inner</p>"),
        "{html}"
    );
}

const PRESENTATION: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

pub(super) fn slide_part(root: &str, shapes: &str) -> String {
    format!(
        r#"<p:{root} xmlns:a="{DRAWING}" xmlns:r="{RELATION}" xmlns:p="{PRESENTATION}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:{root}>"#
    )
}

/// A text shape; `placeholder` is its `p:ph` element, empty for a text box.
pub(super) fn shape(placeholder: &str, paragraphs: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Shape"/><p:cNvSpPr/><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#
    )
}

pub(super) fn slide_paragraph(level: u8, properties: &str, text: &str) -> String {
    let level = if level > 0 {
        format!(r#" lvl="{level}""#)
    } else {
        String::new()
    };
    let run = if text.is_empty() {
        String::new()
    } else {
        format!(r#"<a:r><a:rPr lang="en-US" dirty="0"/><a:t>{text}</a:t></a:r>"#)
    };
    format!(r#"<a:p><a:pPr{level}>{properties}</a:pPr>{run}<a:endParaRPr lang="en-US"/></a:p>"#)
}

/// A one-slide deck; `notes` is the shape tree of its notes page.
fn deck(shapes: &str, notes: Option<&str>) -> OfficeSession {
    let mut parts = deck_parts(shapes);
    if let Some(notes) = notes {
        parts.extend([
            (
                "ppt/slides/_rels/slide1.xml.rels",
                relationships(&[("n1", "notesSlide", "../notesSlides/notesSlide1.xml")]),
            ),
            (
                "ppt/notesSlides/notesSlide1.xml",
                slide_part("notes", notes),
            ),
        ]);
    }
    open(&parts, OfficeFormat::Pptx)
}

/// A one-slide deck without the slide's relationships.
pub(super) fn deck_parts(shapes: &str) -> Vec<(&'static str, String)> {
    let mut parts = main_part("ppt/presentation.xml", "presentationml.presentation").to_vec();
    parts.extend([
        (
            "ppt/presentation.xml",
            format!(
                r#"<p:presentation xmlns:p="{PRESENTATION}" xmlns:r="{RELATION}"><p:sldIdLst><p:sldId id="256" r:id="s1"/></p:sldIdLst></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            relationships(&[("s1", "slide", "slides/slide1.xml")]),
        ),
        ("ppt/slides/slide1.xml", slide_part("sld", shapes)),
    ]);
    parts
}

pub(super) fn slide_page(session: &mut OfficeSession, block: u32) -> String {
    page(
        session,
        OfficeTarget::SlideWindow {
            slide: SlideId(0),
            block,
        },
    )
}

const SLIDE_NUMBER: &str = r#"<p:ph type="sldNum" sz="quarter" idx="12"/>"#;

#[test]
fn pptx_titles_come_first_and_bullets_numbers_and_levels_show_as_in_powerpoint() {
    let number =
        |kind: &str| format!(r#"<a:buFont typeface="+mj-lt"/><a:buAutoNum type="{kind}"/>"#);
    let content = [
        slide_paragraph(0, "", "Results"),
        slide_paragraph(1, "", "Revenue up"),
        slide_paragraph(1, "", ""),
        slide_paragraph(0, "<a:buNone/>", "No bullet here"),
        slide_paragraph(0, &number("arabicPeriod"), "Step one"),
        slide_paragraph(0, &number("arabicPeriod"), "Step two"),
        slide_paragraph(1, &number("alphaLcParenR"), "Sub-step"),
        slide_paragraph(0, &number("arabicPeriod"), "Step three"),
        slide_paragraph(
            0,
            r#"<a:buFont typeface="Wingdings"/><a:buChar char="&#xF0A7;"/>"#,
            "Square",
        ),
        slide_paragraph(
            0,
            r#"<a:buAutoNum type="romanUcParenBoth" startAt="4"/>"#,
            "Fourth",
        ),
    ]
    .concat();
    // The title is last in the shape tree, as after "Bring to Front" on it.
    let shapes = [
        shape(r#"<p:ph idx="1"/>"#, &content),
        shape("", &slide_paragraph(0, "", "Draft only")),
        shape(SLIDE_NUMBER, &slide_paragraph(0, "", "7")),
        shape(
            r#"<p:ph type="title"/>"#,
            &[
                slide_paragraph(0, "", "Process"),
                slide_paragraph(0, "", ""),
            ]
            .concat(),
        ),
    ]
    .concat();
    let html = slide_page(&mut deck(&shapes, None), 0);
    let order = [
        "<h2 style=\"white-space:pre-wrap\">Process</h2>",
        "<p style=\"white-space:pre-wrap\">\u{2022} Results</p>",
        "<p style=\"white-space:pre-wrap;margin-left:2em\">\u{2022} Revenue up</p>",
        "<p style=\"white-space:pre-wrap;margin-left:2em\"></p>",
        "<p style=\"white-space:pre-wrap\">No bullet here</p>",
        "<p style=\"white-space:pre-wrap\">1. Step one</p>",
        "<p style=\"white-space:pre-wrap\">2. Step two</p>",
        "<p style=\"white-space:pre-wrap;margin-left:2em\">a) Sub-step</p>",
        "<p style=\"white-space:pre-wrap\">3. Step three</p>",
        "<p style=\"white-space:pre-wrap\">\u{25aa} Square</p>",
        "<p style=\"white-space:pre-wrap\">(IV) Fourth</p>",
        "<p style=\"white-space:pre-wrap\">Draft only</p>",
    ];
    let mut rest = html.as_str();
    for shown in order {
        let at = rest
            .find(shown)
            .unwrap_or_else(|| panic!("{shown} in order in {html}"));
        rest = &rest[at + shown.len()..];
    }
    assert!(!html.contains(">7</p>"), "slide number: {html}");
    assert!(!html.contains("Speaker notes"), "{html}");
}

#[test]
fn pptx_speaker_notes_follow_the_slide_in_every_window() {
    let lines: String = (1..=70)
        .map(|line| slide_paragraph(0, "", &format!("Line {line}")))
        .collect();
    let shapes = [
        shape(r#"<p:ph type="title"/>"#, &slide_paragraph(0, "", "Agenda")),
        shape("", &lines),
    ]
    .concat();
    let notes = [
        shape(r#"<p:ph type="sldImg"/>"#, ""),
        shape(
            r#"<p:ph type="body" idx="1"/>"#,
            &[
                slide_paragraph(0, "", ""),
                slide_paragraph(0, "", "Say hello"),
                slide_paragraph(0, "", ""),
                slide_paragraph(0, "", "Then the numbers"),
            ]
            .concat(),
        ),
        shape(SLIDE_NUMBER, &slide_paragraph(0, "", "1")),
    ]
    .concat();
    let mut session = deck(&shapes, Some(&notes));
    let first = slide_page(&mut session, 0);
    assert!(
        first.contains("<h2 style=\"white-space:pre-wrap\">Agenda</h2>"),
        "{first}"
    );
    assert!(
        first.contains(">Line 63</p>") && !first.contains(">Line 64</p>"),
        "{first}"
    );
    assert!(
        first.contains("/office/v1/slide/0/block/64.html"),
        "{first}"
    );
    let second = slide_page(&mut session, 64);
    assert!(
        !second.contains("Agenda") && !second.contains(">Line 63</p>"),
        "{second}"
    );
    let notes = "<p style=\"white-space:pre-wrap\">Line 70</p><h2 style=\"white-space:pre-wrap\">Speaker notes</h2><p style=\"white-space:pre-wrap\">Say hello</p><p style=\"white-space:pre-wrap\"></p><p style=\"white-space:pre-wrap\">Then the numbers</p>";
    assert!(second.contains(notes), "{second}");
    assert!(
        !second.contains(">1</p>") && !second.contains("omitted"),
        "{second}"
    );
}

#[test]
fn pptx_a_second_title_placeholder_shows_in_the_body() {
    let shapes = [
        shape(
            r#"<p:ph type="title"/>"#,
            &slide_paragraph(0, "", "First title"),
        ),
        shape("", &slide_paragraph(0, "", "Box")),
        shape(
            r#"<p:ph type="title"/>"#,
            &slide_paragraph(0, "", "Second title"),
        ),
    ]
    .concat();
    let html = slide_page(&mut deck(&shapes, None), 0);
    let order = [
        "<h2 style=\"white-space:pre-wrap\">First title</h2>",
        "<p style=\"white-space:pre-wrap\">Box</p>",
        "<p style=\"white-space:pre-wrap\">Second title</p>",
    ];
    let mut rest = html.as_str();
    for shown in order {
        let at = rest
            .find(shown)
            .unwrap_or_else(|| panic!("{shown} in order in {html}"));
        rest = &rest[at + shown.len()..];
    }
    assert_eq!(html.matches("First title").count(), 1, "{html}");
}

/// A list style: list 7 holds the levels, and lists 8 and 9 link to numbering styles
/// (`numStyleLink`). Style `Outline` names list 7; style `Loop` names list 9, whose
/// definition only links back to `Loop`.
#[test]
fn docx_lists_through_a_numbering_style_count_as_in_word() {
    let styles = format!(
        r#"<w:styles xmlns:w="{WORD}"><w:style w:type="numbering" w:styleId="Outline"><w:name w:val="Outline List"/><w:pPr><w:numPr><w:numId w:val="7"/></w:numPr></w:pPr></w:style><w:style w:type="numbering" w:styleId="Loop"><w:pPr><w:numPr><w:numId w:val="9"/></w:numPr></w:pPr></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<w:numbering xmlns:w="{WORD}"><w:abstractNum w:abstractNumId="4"><w:styleLink w:val="Outline"/>{}{}</w:abstractNum><w:abstractNum w:abstractNumId="5"><w:numStyleLink w:val="Outline"/></w:abstractNum><w:abstractNum w:abstractNumId="6"><w:numStyleLink w:val="Loop"/></w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="4"/></w:num><w:num w:numId="8"><w:abstractNumId w:val="5"/></w:num><w:num w:numId="9"><w:abstractNumId w:val="6"/></w:num></w:numbering>"#,
        word_level(0, "decimal", "%1."),
        word_level(1, "lowerLetter", "%2)"),
    );
    let body = [
        paragraph("", Some((8, 0)), &run("One")),
        paragraph("", Some((8, 1)), &run("Detail")),
        paragraph("", Some((8, 0)), &run("Two")),
        paragraph("", Some((9, 0)), &run("Looped")),
    ]
    .concat();
    let parts = word_parts(&word_relations(), &styles, &numbering, &body);
    let html = document_page(&mut open(&parts, OfficeFormat::Docx));
    for shown in [
        r#"<p style="white-space:pre-wrap">1. One</p>"#,
        r#"<p style="white-space:pre-wrap;margin-left:2em">a) Detail</p>"#,
        r#"<p style="white-space:pre-wrap">2. Two</p>"#,
        "<p style=\"white-space:pre-wrap\">\u{2022} Looped</p>",
    ] {
        assert!(html.contains(shown), "{shown} in {html}");
    }
}

#[test]
fn docx_list_numbers_continue_in_later_windows() {
    let body: String = (1..=70)
        .map(|item| paragraph("", Some((1, 0)), &run(&format!("Item {item}"))))
        .collect();
    let mut session = word_document(&body);
    let html = page(
        &mut session,
        OfficeTarget::DocumentWindow {
            document: DocumentId(0),
            block: 64,
        },
    );
    assert!(
        html.contains(r#"<p style="white-space:pre-wrap">65. Item 65</p>"#),
        "{html}"
    );
    assert!(!html.contains("Item 64<"), "{html}");
}

#[test]
fn xlsx_numeric_cells_without_a_number_keep_their_text_left_aligned() {
    let data = cells(&[("A1", 3, "1200"), ("B1", 3, "n/a"), ("C1", 3, "1e400")]);
    let mut session = workbook(&data, Some(&styles()), "");
    let html = page(&mut session, OfficeTarget::SheetFirst { sheet: SheetId(0) });
    for shown in [
        r#"<td class="n">1,200</td>"#,
        "<td>n/a</td>",
        "<td>1e400</td>",
    ] {
        assert!(html.contains(shown), "{shown} in {html}");
    }
}
