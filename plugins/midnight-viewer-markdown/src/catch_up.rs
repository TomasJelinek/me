//! Forward catch-up before a distant viewport.
//!
//! A viewport renders Markdown only from a proven top-level boundary within the
//! replay distance before it; without one it shows source text with literal
//! markers. A jump (Find, Ctrl+End, the scrollbar) past the read part of a
//! document has none. When the latest checkpoint before such a viewport is at
//! most [`CATCH_UP_BYTES`] before it, the viewport first reads forward from
//! that checkpoint one bounded read at a time, parsing each read once to prove
//! its top-level boundaries as sequential scrolling would, until a checkpoint
//! lies within the replay distance; then it renders as usual. Each read's
//! checkpoints are kept at once, so a superseded jump still leaves its progress
//! to the next one. A long top-level fence, table or HTML block is crossed by
//! plain reads that find its lexical end. A region whose next boundary cannot
//! be proven, such as a list longer than a read, ends the catch-up there, and
//! that checkpoint is not retried for the session; such viewports, and those
//! further away, keep the source-text fallback.
use crate::{
    decode,
    fence::{OpenBlock, Scan},
    markdown,
    paging::{self, REPLAY_BYTES},
    plugin::{self, Budget, Session, lock},
};
use midnight_plugin_sdk::{Context, api::messages::Viewport};
use std::{ops::RangeInclusive, sync::Arc};

/// The furthest a viewport catches up: 64 reads.
pub(crate) const CATCH_UP_BYTES: u64 = 64 * STEP_BYTES as u64;
/// Bytes read per step: the same bounded window a viewport parses.
const STEP_BYTES: u32 = 65536;

struct CatchUp {
    session: Arc<Session>,
    work: Arc<Budget>,
    viewport: Viewport,
    /// The checkpoint the latest read started from.
    last: u64,
    /// The viewport's source position, and the replay range before it in
    /// which a checkpoint ends the catch-up.
    target: u64,
    range: RangeInclusive<u64>,
}

/// The checkpoint a viewport without one within the replay distance catches
/// up from, the viewport's position and that replay range, as
/// [`paging::plan`] looks for a checkpoint.
fn origin(session: &Session, viewport: &Viewport) -> Option<(u64, u64, RangeInclusive<u64>)> {
    let bom = lock(&session.metadata).bom;
    let target = viewport.source_anchor.max(bom);
    let lower = target.saturating_sub(REPLAY_BYTES).max(bom);
    let upper = if viewport.backwards {
        target.saturating_sub(1).max(bom)
    } else {
        target
    };
    let hints = lock(&session.hints);
    if hints.plain || hints.checkpoints.earliest(lower..=upper).is_some() {
        return None;
    }
    let from = hints.checkpoints.latest(bom..=lower)?;
    (target - from <= CATCH_UP_BYTES && hints.dead_end != Some(from)).then_some((
        from,
        target,
        lower..=upper,
    ))
}

/// Read and show a viewport; a distant one first catches up its checkpoints.
pub(crate) fn viewport(
    context: Context,
    session: Arc<Session>,
    work: Arc<Budget>,
    viewport: Viewport,
) {
    match origin(&session, &viewport) {
        Some((origin, target, range)) => step(
            context,
            CatchUp {
                session,
                work,
                viewport,
                last: origin,
                target,
                range,
            },
            origin,
        ),
        None => show(context, session, work, viewport),
    }
}

/// The viewport itself, planned from the checkpoints known now.
fn show(context: Context, session: Arc<Session>, work: Arc<Budget>, viewport: Viewport) {
    let plan = paging::plan(&session, &viewport);
    let next = session.clone();
    plugin::read(
        context,
        session,
        plan.offset,
        plan.count,
        plugin::with_permit(work, move |context, data, eof| {
            paging::viewport(context, next, data, plan, viewport, eof);
        }),
    );
}

/// Whether a checkpoint lies within the replay distance before the target.
fn reached(catch_up: &CatchUp) -> bool {
    lock(&catch_up.session.hints)
        .checkpoints
        .earliest(catch_up.range.clone())
        .is_some()
}

/// Parse one read from the proven boundary `offset`.
fn step(context: Context, mut catch_up: CatchUp, offset: u64) {
    if context.is_cancelled() {
        return;
    }
    catch_up.last = offset;
    let work = catch_up.work.clone();
    let session = catch_up.session.clone();
    plugin::read(
        context,
        session,
        offset,
        STEP_BYTES,
        plugin::with_permit(work, move |context, data, eof| {
            let session = &catch_up.session;
            let encoding = lock(&session.metadata).encoding;
            let cancelled = || context.is_cancelled();
            let Some(decoded) =
                decode::fragment(&data, (offset, encoding, true), eof, 65536, cancelled)
            else {
                return;
            };
            let eof = eof && decoded.consumed == data.len();
            let Some(parsed) = markdown::render_context(&decoded, session.revision, eof, cancelled)
            else {
                return;
            };
            let next = parsed
                .checkpoints
                .last()
                .copied()
                .filter(|&next| next > offset);
            lock(&session.hints)
                .checkpoints
                .extend(parsed.checkpoints.iter().copied());
            if eof || reached(&catch_up) {
                finish(context, catch_up);
            } else if next.is_some_and(|next| next > catch_up.target) {
                // One unit spans the whole replay range: nothing nearer exists.
                finish(context, catch_up);
            } else if let Some(next) = next {
                step(context, catch_up, next);
            } else if let Some(open) = parsed.open_block {
                cross(context, catch_up, open);
            } else {
                stop(context, catch_up);
            }
        }),
    );
}

/// Read on through a long fence, table or HTML block to its lexical end.
fn cross(context: Context, catch_up: CatchUp, mut open: OpenBlock) {
    if context.is_cancelled() {
        return;
    }
    if open.resume > catch_up.target {
        finish(context, catch_up);
        return;
    }
    let work = catch_up.work.clone();
    let session = catch_up.session.clone();
    let at = open.resume;
    plugin::read(
        context,
        session,
        at,
        STEP_BYTES,
        plugin::with_permit(work, move |context, data, eof| {
            let encoding = lock(&catch_up.session.metadata).encoding;
            let cancelled = || context.is_cancelled();
            let Some(decoded) =
                decode::fragment(&data, (at, encoding, true), eof, 65536, cancelled)
            else {
                return;
            };
            let before = open.resume;
            match open.advance(&decoded) {
                Scan::Closed(boundary) => {
                    lock(&catch_up.session.hints).checkpoints.extend([boundary]);
                    if reached(&catch_up) {
                        finish(context, catch_up);
                    } else {
                        step(context, catch_up, boundary);
                    }
                }
                Scan::Open if !eof && open.resume > before => cross(context, catch_up, open),
                Scan::Open if eof => finish(context, catch_up),
                _ => stop(context, catch_up),
            }
        }),
    );
}

/// No further boundary can be proven after the latest checkpoint read from:
/// remember it, so later viewports do not read the same region again, and
/// show the fallback.
fn stop(context: Context, catch_up: CatchUp) {
    lock(&catch_up.session.hints).dead_end = Some(catch_up.last);
    finish(context, catch_up);
}

fn finish(context: Context, catch_up: CatchUp) {
    if context.is_cancelled() {
        return;
    }
    show(context, catch_up.session, catch_up.work, catch_up.viewport);
}
