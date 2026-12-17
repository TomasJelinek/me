use midnight_plugin_sdk::api::{
    messages::Viewport,
    viewer::{SourceRange, TextPage},
};

// Only decoder-supplied boundaries are eligible: never interpolate UTF-16 or escapes.
// A backward page starts no earlier than `limit`: the read's alignment margin before
// it only resynchronizes the decoder and may hold escapes of a split scalar.
pub fn select(
    mut page: TextPage,
    bom: u64,
    anchor: u64,
    limit: u64,
    viewport: &Viewport,
) -> TextPage {
    let last = page.anchors.len() - 1;
    let floor = |offset: u64| {
        page.anchors
            .partition_point(|a| a.source_offset <= offset)
            .saturating_sub(1)
    };
    let (mut start, mut end) = if viewport.backwards {
        (floor(limit), floor(anchor))
    } else {
        (floor(anchor), last)
    };
    // Scan for normalized line feeds in the bounded text, then round the
    // cut to a whole unit. An escape may span several ASCII characters.
    let first_text = page.anchors[start].text_offset as usize;
    let end_text = page.anchors[end].text_offset as usize;
    let line = viewport.max_lines.saturating_sub(1) as usize;
    if viewport.backwards {
        let lower = end_text
            .saturating_sub(viewport.max_bytes as usize)
            .max(first_text);
        let lower = page.text.ceil_char_boundary(lower);
        let tail = &page.text[lower..end_text];
        let cut = tail
            .strip_suffix('\n')
            .unwrap_or(tail)
            .rmatch_indices('\n')
            .nth(line)
            .map_or(lower, |(at, _)| lower + at + 1);
        start = page
            .anchors
            .partition_point(|a| (a.text_offset as usize) < cut);
    } else {
        let upper = page
            .text
            .floor_char_boundary(first_text.saturating_add(viewport.max_bytes as usize));
        let cut = page.text[first_text..upper]
            .match_indices('\n')
            .nth(line)
            .map_or(upper, |(at, _)| first_text + at + 1);
        end = page
            .anchors
            .partition_point(|a| a.text_offset as usize <= cut)
            - 1;
    }
    let first = page.anchors[start].clone();
    let final_anchor = page.anchors[end].clone();
    let starts_line = first.source_offset == bom
        || (first.text_offset > 0 && page.text[..first.text_offset as usize].ends_with('\n'));
    let (from, to) = (first.text_offset, final_anchor.text_offset);
    page.has_after |= end < last;
    page.has_before = first.source_offset > bom;
    // The page is consumed here. Trim the suffix first so that the usual
    // forward page starting at the first anchor moves no text or anchors.
    page.text.truncate(to as usize);
    page.anchors.truncate(end + 1);
    if start != 0 {
        page.text.drain(..from as usize);
        page.anchors.drain(..start);
        for anchor in &mut page.anchors {
            anchor.text_offset -= from;
        }
    }
    // Spans cover whole units, so clipping them at unit boundaries keeps them exact.
    page.spans.retain_mut(|span| {
        let (start, end) = (span.start.max(from), span.end.min(to));
        if start >= end {
            return false;
        }
        span.start = start - from;
        span.end = end - from;
        true
    });
    page.source = SourceRange {
        offset: first.source_offset,
        length: final_anchor.source_offset - first.source_offset,
    };
    page.partial_line = !starts_line || (page.has_after && !page.text.ends_with('\n'));
    page
}
