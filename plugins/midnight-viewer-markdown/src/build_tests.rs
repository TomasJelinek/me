use super::*;
use crate::decode::{Encoding, decode};

fn parse(text: &str, offset: u64) -> Parsed {
    let decoded = decode(
        text.as_bytes(),
        offset,
        Encoding::Utf8,
        true,
        65536,
        usize::MAX,
        || false,
    )
    .unwrap();
    render_raw(&decoded, 1, true, || false).unwrap()
}

#[test]
fn units_after_the_event_cap_are_literal_until_a_read_from_their_boundary() {
    // GFM pads each one-cell row under a 64-column header with 63 empty cells:
    // 131 parser events for two bytes, past the cap after about 2,000 rows.
    let header = format!("|{}\n|{}\n", "a|".repeat(64), "-|".repeat(64));
    let mut input = format!("{header}{}", "x\n".repeat(2100));
    let table_end = input.len();
    input.push_str("\n# After\n\nText **bold**.\n");
    let parsed = parse(&input, 0);
    // The table is built whole: a unit started before the cap is never cut.
    let rows: Vec<_> = parsed
        .page
        .blocks
        .iter()
        .filter_map(|block| block.table.as_ref())
        .collect();
    assert_eq!(rows.len(), 2101);
    assert!(rows.iter().all(|row| row.cells.len() == 64));
    // The units after it are one literal block.
    assert_eq!(parsed.page.blocks.len(), 2102);
    assert_eq!(
        parsed.page.blocks[2101].text.text,
        "# After\n\nText **bold**."
    );
    // Their boundaries are still recorded, and a read from one builds them.
    assert!(
        parsed.checkpoints.contains(&(table_end as u64)),
        "{:?}",
        parsed.checkpoints
    );
    let later = parse(&input[table_end..], table_end as u64);
    let blocks: Vec<_> = later
        .page
        .blocks
        .iter()
        .map(|block| (block.kind, block.text.text.as_str()))
        .collect();
    assert_eq!(
        blocks,
        [(BLOCK_HEADING, "After"), (BLOCK_PARAGRAPH, "Text bold.")]
    );
    assert!(
        later.page.blocks[1]
            .text
            .spans
            .iter()
            .any(|span| span.flags & 1 != 0)
    );
}
