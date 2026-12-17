//! Bounded retained pixels and a camera that survives source-fragment rebasing.
use super::*;
use crate::viewport::GUARD;

#[path = "worker_bands.rs"]
mod bands;
/// Rows of one prepared strip (`worker_bands.rs`).
#[cfg(test)]
pub(super) const BAND_ROWS: u32 = bands::BAND;
#[path = "worker_raster_rebase.rs"]
mod rebase;

#[cfg(test)]
#[path = "worker_raster_syntax_tests.rs"]
mod syntax_tests;

const MAX_PIXELS: u64 = VIEWER_RETAINED_RASTER_PIXELS as u64;

/// A zeroed frame buffer in a single allocation. It is painted while still
/// unique ([`unique`]) and then moved into the frame, so delivering the pixels
/// costs no second allocation or full-surface copy.
pub(super) fn shared_pixels(width: u32, height: u32) -> Result<Arc<[u8]>, String> {
    let bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or("Raster exceeds pixel budget.")?;
    // `RepeatN` has an exact length, so the Arc is allocated once at its final size.
    Ok(std::iter::repeat_n(0, bytes).collect())
}

/// The paintable bytes of a buffer from [`shared_pixels`] that is not shared yet.
pub(super) fn unique(pixels: &mut Arc<[u8]>) -> Result<&mut [u8], String> {
    Arc::get_mut(pixels).ok_or_else(|| "Raster pixels are already shared.".into())
}

#[derive(Default)]
pub(super) struct Retained {
    pub enabled: bool,
    transition: u64,
    handoff: Option<rebase::Handoff>,
    rebase_ack: Option<u64>,
    pub fallback_scroll: f32,
    surface: u64,
    pixel: u64,
    layout: u64,
    first_pixel: u64,
    base: [f64; 2],
    target: [f64; 2],
    sequence: u64,
    exact: bool,
    pub continuing: Option<[f64; 2]>,
    refill_attempt: Option<(u64, u64, u64, bool)>,
    cache: Option<Snapshot>,
    /// Prepared strips of the shown surface (`worker_bands.rs`).
    bands: bands::Bands,
    /// Tests of the page mechanics (joins, overlaps, cuts) keep the former pages: the
    /// window and its 256-pixel guards.
    #[cfg(test)]
    pub legacy_pages: bool,
    invalid: bool,
    selected_source: Option<[u64; 2]>,
    selected_text: Option<String>,
    selection_valid: bool,
}

#[derive(Clone)]
pub(super) struct Snapshot {
    layout: u64,
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
    pub info: ViewerRasterInfo,
    /// The published strips' IDs. The kept snapshot holds no strip pixels: evicted strips
    /// must give their budget back.
    strip_ids: Vec<u64>,
}

impl Retained {
    /// Forget the captured selection: Copy has nothing of it to return.
    pub fn forget_selection(&mut self) {
        self.selected_source = None;
        self.selected_text = None;
        self.selection_valid = false;
    }

    pub fn reset(&mut self, origin: [f32; 2]) {
        self.surface = self
            .surface
            .checked_add(1)
            .expect("raster context exhausted");
        self.first_pixel = self
            .pixel
            .checked_add(1)
            .expect("raster pixel identity exhausted");
        self.handoff = None;
        self.rebase_ack = None;
        self.fallback_scroll = 0.0;
        self.base = [0.0; 2];
        self.target = origin.map(f64::from);
        self.sequence = 0;
        self.exact = true;
        self.continuing = None;
        self.refill_attempt = None;
        self.cache = None;
        // The strips stay: the next publication keeps those the shown page still paints
        // the same way (their content hash), so a seek that keeps its page and camera
        // paints nothing again.
        self.bands.reset_travel();
        self.invalid = true;
        self.selected_source = None;
        self.selected_text = None;
        self.selection_valid = false;
    }
    pub fn invalidate(&mut self) {
        self.invalid = true;
    }

    /// Pixels a page holds beyond the window: the prepared screens (`worker_bands.rs`).
    pub(super) fn page_extension(&self, geometry: ViewerGeometry) -> u32 {
        #[cfg(test)]
        if self.legacy_pages {
            return guard(geometry, false)[1] * 2;
        }
        (geometry.height as f32 * self.bands.page_screens()).ceil() as u32
    }

    /// Strips beyond the window remain to be prepared.
    pub(super) fn strips_pending(&self) -> bool {
        self.enabled && self.bands.pending
    }

    /// Drop the prepared strips: the view no longer shows retained text.
    pub(super) fn clear_strips(&mut self) {
        self.bands.clear();
    }

    /// Prepared strips this worker holds.
    #[cfg(test)]
    pub(super) fn strip_count(&self) -> usize {
        self.bands.count()
    }

    /// The newest prepared strip's ID: strips with larger IDs were painted later.
    #[cfg(test)]
    pub(super) fn last_strip_id(&self) -> u64 {
        self.bands.last_id()
    }

    /// Whether the worker's camera, at page-local `origin`, is the one the window asked for.
    #[cfg(test)]
    pub(super) fn follows(&self, origin: [f32; 2]) -> bool {
        (self.camera(origin)[1] - self.target[1]).abs() < 1e-3
    }

    /// Colors invalidate pixels only: camera, gesture, selection and surface stay exact.
    pub(super) fn palette_changed(&mut self) {
        self.cache = None;
        self.bands.palette_changed();
        self.invalid = true;
    }

    /// Restyling keeps the exact world camera and pending gesture. The new
    /// fragment can have a different source-relative layout origin.
    pub(super) fn source_refreshed(&mut self, previous: [f32; 2], restored: [f32; 2]) {
        self.layout = self.layout.checked_add(1).expect("raster layout exhausted");
        self.first_pixel = self
            .pixel
            .checked_add(1)
            .expect("raster pixel identity exhausted");
        for axis in 0..2 {
            self.base[axis] += f64::from(previous[axis]) - f64::from(restored[axis]);
        }
        self.cache = None;
        self.invalid = true;
    }
    fn camera(&self, origin: [f32; 2]) -> [f64; 2] {
        std::array::from_fn(|axis| self.base[axis] + f64::from(origin[axis]))
    }
}

/// Modes shown as retained text, whose pixels are prepared strips (`worker_bands.rs`).
pub(super) fn prepared_text_mode(mode: u16) -> bool {
    matches!(
        mode,
        viewer::MODE_TEXT | viewer::MODE_SOURCE | viewer::MODE_DOCUMENT | viewer::MODE_BINARY
    )
}

fn inside(origin: [f64; 2], minimum: [f64; 2], maximum: [f64; 2]) -> bool {
    (0..2).all(|axis| {
        origin[axis].is_finite()
            && origin[axis] >= minimum[axis] - 1e-5
            && origin[axis] <= maximum[axis] + 1e-5
    })
}

fn same_phase(a: [f64; 2], b: [f64; 2]) -> bool {
    (0..2).all(|axis| ((a[axis] - b[axis]) - (a[axis] - b[axis]).round()).abs() < 1e-7)
}

pub(super) fn guard(geometry: ViewerGeometry, horizontal: bool) -> [u32; 2] {
    let mut low = 0;
    // Guard distance is logical: high-DPI monitors need the same time to refill
    // while scrolling. Physical allocation still obeys the shared pixel ceiling.
    let mut high = (GUARD as f32 * geometry.scale).ceil() as u32;
    while low < high {
        let middle = (low + high).div_ceil(2);
        let width = u64::from(geometry.width) + if horizontal { u64::from(middle) * 2 } else { 0 };
        let height = u64::from(geometry.height) + u64::from(middle) * 2;
        if width
            .checked_mul(height)
            .is_some_and(|pixels| pixels <= MAX_PIXELS)
        {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    [if horizontal { low } else { 0 }, low]
}

impl Worker {
    /// The retained camera's vertical range over `page` (`viewport::camera_span`).
    pub(super) fn camera_span(&self, page: &Page, shaped: &TextPage) -> crate::viewport::Span {
        crate::viewport::camera_span(
            page,
            shaped,
            self.geometry,
            matches!(self.mode, viewer::MODE_TEXT | viewer::MODE_SOURCE),
        )
    }

    pub(super) fn retained_active(&self) -> bool {
        self.raster.enabled
            && prepared_text_mode(self.mode)
            && !self
                .page
                .as_ref()
                .zip(self.shaped.as_ref())
                .is_some_and(|(page, shaped)| {
                    let maximum = self.camera_span(page, shaped).span;
                    // A retained refill must preserve the displayed frontier and
                    // advance a complete source row. Tiny bounded fragments use
                    // the viewport path until sufficient context is available.
                    (page.after
                        && !crate::viewport::Continuation::retained_refill(
                            page,
                            shaped,
                            self.geometry,
                            [0.0, maximum],
                            0.0,
                            false,
                            matches!(self.mode, viewer::MODE_TEXT | viewer::MODE_SOURCE),
                        )
                        .is_some_and(|next| next.anchor > page.start && maximum > 0.0))
                        || (page.before
                            && !crate::viewport::Continuation::retained_refill(
                                page,
                                shaped,
                                self.geometry,
                                [0.0, 0.0],
                                0.0,
                                true,
                                matches!(self.mode, viewer::MODE_TEXT | viewer::MODE_SOURCE),
                            )
                            .is_some_and(|next| next.anchor < page.end && maximum > 0.0))
                })
    }

    pub(super) fn reset_raster_context(&mut self) {
        self.cancel_raster_rebase();
        self.raster.reset(self.origin);
        // No-match searches, font changes and direct scrollbar movement keep the
        // existing accepted selection. A rejected same-context selection never
        // takes this path and cannot silently restore old Copy contents. Frames
        // without retained raster (a short fragment) copy this capture as well.
        if self.raster.enabled && self.selection.is_some() {
            self.capture_raster_selection();
        }
    }

    pub(super) fn raster_input(
        &mut self,
        surface: ViewerSurfaceId,
        input: ViewerRasterInput,
        output: &Mailbox,
    ) {
        // Links answer the pointer from the displayed camera without moving the view
        // (`worker_links.rs`); every hover gets a reply, even during a handoff.
        if let ViewerRasterInput::Hover { .. } | ViewerRasterInput::Release { .. } = input {
            let point = match input {
                ViewerRasterInput::Hover {
                    pixel_id,
                    origin,
                    x,
                    y,
                }
                | ViewerRasterInput::Release {
                    pixel_id,
                    origin,
                    x,
                    y,
                } => (self.raster.handoff.is_none()
                    && self.retained_active()
                    && surface.0 == self.raster.surface)
                    .then(|| self.displayed_point(pixel_id, origin, x, y))
                    .flatten(),
                _ => None,
            };
            let release = matches!(input, ViewerRasterInput::Release { .. });
            self.link_pointer(point, release, output);
            return;
        }
        if self.raster_rebase_blocks(surface, &input) {
            return;
        }
        if !self.retained_active() || surface.0 != self.raster.surface {
            // Copy has no coordinates: a surface that already showed the current
            // selection still copies it after a later context replaced that surface,
            // or the page left the retained path before the UI saw a frame without
            // raster. Every other input needs the current retained surface.
            let copy = matches!(input, ViewerRasterInput::Copy)
                && self.frames.accepts_surface_copy(surface.0);
            if copy && self.whole.selected() {
                self.copy_whole_file(output);
            } else if copy && !self.copy_raster_selection(output) {
                self.copy_page_selection(output);
            }
            return;
        }
        match input {
            ViewerRasterInput::PanTo {
                sequence,
                origin,
                settled,
            } => {
                if sequence == 0
                    || sequence <= self.raster.sequence
                    || origin
                        .iter()
                        .any(|value| !value.is_finite() || value.abs() > 1e12)
                {
                    return;
                }
                self.interrupt_find();
                self.raster.rebase_ack = None;
                self.raster.sequence = sequence;
                self.raster
                    .bands
                    .travel(origin[1], f64::from(self.geometry.height));
                self.raster.target = origin;
                self.raster.exact = settled;
                self.apply_raster_target(output);
            }
            ViewerRasterInput::Select {
                pixel_id,
                origin,
                x,
                y,
                extend,
            } => {
                if !x.is_finite() || !y.is_finite() {
                    self.raster.selection_valid = false;
                    return;
                }
                if !self.raster_selection_camera(pixel_id, origin, output) {
                    return;
                }
                self.raster.rebase_ack = None;
                if let Some(page) = &self.shaped
                    && let Ok(index) = page.hit_test(
                        (x - self.text_margin()).max(0.0) + self.origin[0],
                        y + self.origin[1],
                    )
                {
                    let start = if extend {
                        self.shown_selection()
                            .map_or(index, |selection| selection.0)
                    } else {
                        index
                    };
                    self.set_selection(Some((start, index)));
                    self.capture_raster_selection();
                    self.raster.invalidate();
                    self.dirty = true;
                }
            }
            ViewerRasterInput::SelectPage { pixel_id, origin } => {
                if !self.raster_selection_camera(pixel_id, origin, output) {
                    return;
                }
                self.raster.rebase_ack = None;
                if self.select_whole_file() {
                    self.raster.invalidate();
                } else if let Some(page) = &self.shaped {
                    // Added guard rows are not part of the page the user can see.
                    let rows = visible_rows(page, self.origin[1], self.geometry);
                    self.set_selection(Some(rows));
                    self.capture_raster_selection();
                    self.raster.invalidate();
                    self.dirty = true;
                }
            }
            ViewerRasterInput::Copy => {
                self.raster.rebase_ack = None;
                if self.whole.selected() {
                    self.copy_whole_file(output);
                } else if self.raster.selection_valid
                    && let Some(text) = &self.raster.selected_text
                {
                    output.put(ViewerOutput::CopyText(text.clone()));
                }
            }
            // Answered above, before a handoff could hold them back.
            ViewerRasterInput::Hover { .. } | ViewerRasterInput::Release { .. } => {}
        }
    }

    /// Whether `origin` is a camera over the displayed pixels `pixel_id` of this layout.
    fn displayed_camera(&self, pixel_id: u64, origin: [f64; 2]) -> bool {
        self.raster.cache.as_ref().is_some_and(|cache| {
            cache.layout == self.raster.layout
                && pixel_id >= self.raster.first_pixel
                && pixel_id <= self.raster.pixel
        }) && self
            .page
            .as_ref()
            .zip(self.shaped.as_ref())
            .is_some_and(|(page, shaped)| {
                let maximum = [
                    self.raster.base[0] + f64::from((shaped.width() - self.text_width()).max(0.0)),
                    self.raster.base[1] + f64::from(self.camera_span(page, shaped).span),
                ];
                inside(origin, self.raster.base, maximum)
            })
    }

    /// A point of the displayed camera in page layout coordinates, without adopting that
    /// camera: what the pointer is over, for links.
    pub(super) fn displayed_point(
        &self,
        pixel_id: u64,
        origin: [f64; 2],
        x: f32,
        y: f32,
    ) -> Option<[f32; 2]> {
        (x.is_finite() && y.is_finite() && self.displayed_camera(pixel_id, origin)).then(|| {
            [
                (x - self.text_margin()).max(0.0) + (origin[0] - self.raster.base[0]) as f32,
                y + (origin[1] - self.raster.base[1]) as f32,
            ]
        })
    }

    fn raster_selection_camera(
        &mut self,
        pixel_id: u64,
        origin: [f64; 2],
        output: &Mailbox,
    ) -> bool {
        let valid = self.displayed_camera(pixel_id, origin);
        if !valid {
            // A rejected new selection must not make a subsequent Copy return the old one.
            self.raster.selection_valid = false;
            self.status(
                "The displayed text changed. Try the selection again.".into(),
                output,
            );
            return false;
        }
        self.raster.target = origin;
        self.origin = std::array::from_fn(|axis| (origin[axis] - self.raster.base[axis]) as f32);
        self.raster.exact = true;
        true
    }

    pub(super) fn capture_raster_selection(&mut self) {
        let Some((first, last)) = self.selection else {
            return;
        };
        let (Some(page), Some(shaped)) = (&self.page, &self.shaped) else {
            return;
        };
        self.raster.selected_source = page
            .anchors
            .iter()
            .find(|anchor| anchor.text_offset as usize == first)
            .zip(
                page.anchors
                    .iter()
                    .find(|anchor| anchor.text_offset as usize == last),
            )
            .map(|(first, last)| [first.source_offset, last.source_offset]);
        self.raster.selected_text = shaped
            .selected_text(first.min(last)..first.max(last))
            .ok()
            .map(str::to_owned);
        self.raster.selection_valid = self.raster.selected_text.is_some();
    }

    /// Drop the prepared strips and free the allocations of those nobody else holds.
    pub(super) fn drop_strips(&mut self) {
        self.raster.clear_strips();
        self.raster_budget.reap();
    }

    pub(super) fn raster_page_loaded(&mut self, continuing: Option<[f64; 2]>, restored: [f32; 2]) {
        if !self.retained_active() {
            self.drop_strips();
            if self.raster.enabled {
                self.raster.reset(self.origin);
                // Its frames carry no raster but still copy the shown selection.
                if self.selection.is_some() {
                    self.capture_raster_selection();
                }
            }
            return;
        }
        self.raster.layout = self
            .raster
            .layout
            .checked_add(1)
            .expect("raster layout exhausted");
        self.raster.first_pixel = self
            .raster
            .pixel
            .checked_add(1)
            .expect("raster pixel identity exhausted");
        if let Some(camera) = continuing {
            // Only Y rebases between source fragments. Derive it before EOF
            // clamping; a clamped camera must not shift the world's real end.
            self.raster.base = [0.0, camera[1] - f64::from(restored[1])];
            self.restore_rebase_selection();
            self.raster.invalidate();
        } else {
            self.raster.reset(self.origin);
            if self.selection.is_some() {
                self.capture_raster_selection();
            }
        }
    }

    pub(super) fn abort_raster_refill(&mut self, message: &str, output: &Mailbox) -> bool {
        if self.raster.continuing.take().is_none() {
            return false;
        }
        self.continuation = None;
        self.raster.refill_attempt = None;
        output.put(ViewerOutput::RasterUnavailable {
            surface: ViewerSurfaceId(self.raster.surface),
            message: message.into(),
        });
        // Keep target/sequence unchanged. An unavailable target must not receive a
        // false acknowledgement; the next displayed-camera retry can replace it.
        true
    }

    pub(super) fn apply_raster_target(&mut self, output: &Mailbox) {
        self.apply_raster_target_with(output, true);
    }

    pub(super) fn resume_raster_target(&mut self, output: &Mailbox) {
        // Raw scroll and a corrected rebase make the viewport origin authoritative. A page of
        // row groups reads on from there until it holds its screens, since each of its
        // refills adds at most a request's bytes (`worker_chain::Budget`).
        if self.raster.sequence != 0 {
            let reads_on = self.long_rows();
            self.apply_raster_target_with(output, reads_on);
        } else if self.raster.continuing.is_none()
            && !self.positions.has_pending()
            && self.search_cursor.waiting.is_none()
            && self.rows_end_in_window(self.origin[1])
        {
            // No camera request yet (an opening, a scrollbar position once acknowledged):
            // the shown camera is the target, as `retained_pixels` takes it, and the page
            // grows below it.
            self.raster.target = self.raster.camera(self.origin);
            self.apply_raster_target_with(output, true);
        }
    }

    /// Whether the window at page-local `y` shows blank space below the rows of a page of
    /// rows too long for one request to read the window (`long_rows`) while the file goes
    /// on. Its refills grow it at rest too, one request's bytes each, until it fills the
    /// window: no camera request asks for the rows the window lacks.
    fn rows_end_in_window(&self, y: f32) -> bool {
        let view = self.geometry.height as f32;
        self.page
            .as_ref()
            .zip(self.shaped.as_ref())
            .is_some_and(|(page, shaped)| {
                page.after && crate::viewport::available_height(page, shaped, view) < y + view
            })
            && self.long_rows()
    }

    /// Whether the shown page is a page of row groups whose rows are so long that a request
    /// cannot read all the screens it asks for (`worker_chain::Budget`): the screens the page
    /// holds beyond the window (`Bands::page_screens`) and the window take more than a
    /// request's bytes at the shown page's bytes per screen.
    pub(super) fn long_rows(&self) -> bool {
        let (Some(page), Some(shaped)) = (&self.page, &self.shaped) else {
            return false;
        };
        let screens = f64::from(shaped.height()) / f64::from(self.geometry.height.max(1));
        self.row_pages()
            && screens > 0.0
            && page.text.len() as f64 / screens * f64::from(self.raster.bands.page_screens() + 1.0)
                > crate::viewport::PAGE_BYTES as f64
    }

    fn apply_raster_target_with(&mut self, output: &Mailbox, prefetch: bool) {
        // A refill of a page of row groups reads many ranges, one plugin reply each
        // (`worker_chain.rs`): meanwhile its camera moves on over the rows the page holds,
        // and the refill's page takes the camera where it is (`resume_raster_target`). Any
        // other camera waits for its refill's page.
        let refilling = self.raster.continuing.is_some();
        if (refilling && !self.row_pages()) || self.raster_rebase_waiting() {
            return;
        }
        let (Some(page), Some(shaped)) = (&self.page, &self.shaped) else {
            return;
        };
        let maximum = [
            (shaped.width() - self.text_width()).max(0.0),
            self.camera_span(page, shaped).span,
        ];
        let mut local: [f32; 2] =
            std::array::from_fn(|axis| (self.raster.target[axis] - self.raster.base[axis]) as f32);
        local[0] = local[0].clamp(0.0, maximum[0]);
        if !page.before {
            local[1] = local[1].max(0.0);
        }
        if !page.after {
            local[1] = local[1].min(maximum[1]);
        }
        self.raster.target = self.raster.camera(local);
        if refilling {
            if local[1] >= 0.0 && local[1] <= maximum[1] {
                self.origin = local;
                self.dirty = true;
            }
            return;
        }
        // A refill starts while less than a screen is prepared in the direction of travel
        // (`worker_bands.rs`), and keeps a screen against it: refills are rare and the
        // window moves over prepared rows meanwhile. A page that is one layout starts one no
        // further than half its span from its edge, since a refill lays it out whole. A page
        // of row groups grows with each refill (`worker_chain::Budget`), so it refills at the
        // strips' own thresholds; one of rows so long that a request cannot read all the
        // screens it asks for refills until it holds those screens too.
        let view = self.geometry.height as f32;
        let grows = self.row_pages();
        let long_rows = self.long_rows();
        let (above, below) = if long_rows {
            self.raster.bands.growth_thresholds()
        } else {
            self.raster.bands.refill_thresholds()
        };
        let threshold = |screens: f32| {
            let pixels = screens * view;
            if grows {
                pixels
            } else {
                pixels.min(maximum[1] / 2.0)
            }
        };
        let backwards = local[1] < threshold(above) && page.before;
        let forwards = local[1] + threshold(below) > maximum[1] && page.after;
        let guard_y = (self.raster.bands.refill_keeps() * view).min(maximum[1] / 2.0);
        let covered = local[1] >= 0.0 && local[1] <= maximum[1];
        let backwards = backwards && (!forwards || local[1] < self.origin[1]);
        let refill = |guard: f32| {
            crate::viewport::Continuation::retained_refill(
                page,
                shaped,
                self.geometry,
                local,
                guard,
                backwards,
                matches!(self.mode, viewer::MODE_TEXT | viewer::MODE_SOURCE),
            )
            // A refill moves the page along, or a page of long rows grows at its edge from
            // where it starts (ends, backwards): it keeps every row and reads on, while a
            // request can still add to it (`worker_chain::Budget` and the line budget).
            .filter(|next| {
                let extends = long_rows
                    && page.text.len() + crate::viewport::PAGE_BYTES
                        <= midnight_viewer_render::MAX_ROWS_BYTES
                    && shaped.height() <= self.raster.bands.page_screens() * view;
                if backwards {
                    next.anchor < page.end || extends && next.anchor == page.end
                } else {
                    next.anchor > page.start || extends && next.anchor == page.start
                }
            })
        };
        // A camera at rest (a key, the end of a glide) starts the next page along its travel
        // too: the strips stay as long as the new page paints them the same way. A document
        // page ends at whole blocks, which a reply may not pass (`Continuation::seam`): it
        // reads on only while the camera glides or once the camera leaves it. A page whose
        // rows end inside the window grows whatever the travel (`rows_end_in_window`).
        let along = (self.mode != viewer::MODE_DOCUMENT && self.raster.bands.along(backwards))
            || (long_rows && self.rows_end_in_window(local[1]));
        let refill = ((backwards || forwards)
            && (!covered || (prefetch && (!self.raster.exact || along))))
            .then(|| {
                // A camera past the page reaches a page holding it even when its guard
                // would keep the rows the page starts (or ends) with: these read nothing new.
                refill(guard_y).or_else(|| (!covered).then(|| refill(0.0)).flatten())
            })
            .flatten()
            // A camera outside this page must reach the next one even when a reply cannot
            // pass its edge (`Continuation::seam`); a prefetch inside it may fall short.
            .map(|continuation| {
                if covered {
                    continuation
                } else {
                    continuation.bounded_by(page)
                }
            });
        if covered {
            self.origin = local;
            self.dirty = true;
        }
        if self.viewport_request.is_none()
            && let Some(continuation) = refill
        {
            let attempt = (
                page.start,
                page.end,
                continuation.anchor,
                continuation.backwards,
            );
            // A byte-limited response may have less than the desired guard. Do not
            // spin on an identical prefetch; later camera progress chooses a new anchor.
            if self.raster.refill_attempt == Some(attempt) {
                return;
            }
            self.raster.refill_attempt = Some(attempt);
            let camera = self.raster.target;
            let has_session = self.session.is_some();
            self.request_page(continuation.anchor, continuation.backwards, output);
            self.continuation = Some(continuation);
            self.raster.continuing = Some(camera);
            if has_session && self.viewport_request.is_none() {
                self.abort_raster_refill("Cannot request the next text page.", output);
            }
        }
    }

    /// The viewport a retained raster of `width` × `height` paints at page-local `origin`.
    pub(super) fn retained_viewport(&self, width: u32, height: u32, origin: [f32; 2]) -> Viewport {
        Viewport {
            width,
            height,
            origin,
            background: self.appearance.background,
            selection_color: self.appearance.selection,
            selection_text: self.appearance.selection_text,
        }
    }

    /// The published retained pixels: the prepared strips around the camera
    /// (`worker_bands.rs`). The strips under the window are painted now when missing; the
    /// rest are prepared between inputs (`prepare_strips`).
    pub(super) fn retained_pixels(&mut self) -> Result<Option<Snapshot>, String> {
        let (maximum, before, after, range, shaped_height) = {
            let (Some(page), Some(shaped)) = (&self.page, &self.shaped) else {
                return Ok(None);
            };
            (
                [
                    (shaped.width() - self.text_width()).max(0.0),
                    self.camera_span(page, shaped).span,
                ],
                page.before,
                page.after,
                (page.start, page.end),
                shaped.height(),
            )
        };
        // The backend's camera keeps its exact position (a scrollbar target, a restored
        // row); the window rests on whole pixels, where strips are exact, and asks for them.
        let origin = self.raster.camera(self.origin);
        let local_min = self.raster.base;
        let local_max: [f64; 2] =
            std::array::from_fn(|axis| self.raster.base[axis] + f64::from(maximum[axis]));
        // Reset contexts also include legacy keyboard/scrollbar and final reflow clamps.
        if self.raster.sequence == 0 && self.raster.continuing.is_none() {
            self.raster.target = origin;
        }
        if (0..2).any(|axis| (origin[axis] - self.raster.target[axis]).abs() > 1e-4) {
            return Ok(None);
        }
        let limits_min = [Some(local_min[0]), (!before).then_some(local_min[1])];
        let limits_max = [Some(local_max[0]), (!after).then_some(local_max[1])];
        let column = self.strip_column(origin, maximum);
        if !self.prepare_window_strips(origin, column)? {
            // The strip budget is full of pixels that frames still hold: try again.
            self.dirty = true;
            return Ok(None);
        }
        let Some((first, last, list)) = self.strip_run(origin[1]) else {
            return Ok(None);
        };
        let band = f64::from(bands::BAND);
        let top = first as f64 * band;
        let bottom = (last + 1) as f64 * band;
        let view = [
            f64::from(self.geometry.width.saturating_sub(column.gutter)),
            f64::from(self.geometry.height),
        ];
        let ids: Vec<u64> = list.iter().map(|strip| strip.id).collect();
        let published = self.raster.cache.as_ref().and_then(|cache| {
            (cache.info.surface.0 == self.raster.surface
                && cache.layout == self.raster.layout
                && cache.strip_ids == ids)
                .then_some(cache.info.pixel_id)
        });
        let pixel_id = match published {
            Some(id) => id,
            None => {
                self.raster.pixel = self
                    .raster
                    .pixel
                    .checked_add(1)
                    .ok_or("Raster pixel identity exhausted.")?;
                self.raster.pixel
            }
        };
        let height = ((last - first + 1) as u32)
            .checked_mul(bands::BAND)
            .ok_or("Prepared text strips exceed their bounds.")?;
        self.raster.cache = Some(Snapshot {
            layout: self.raster.layout,
            width: column.width,
            height,
            pixels: Arc::from([]),
            strip_ids: ids,
            info: ViewerRasterInfo {
                surface: ViewerSurfaceId(self.raster.surface),
                pixel_id,
                origin,
                raster_origin: [column.left, top],
                viewport: [self.geometry.width, self.geometry.height],
                coverage_min: [column.left.max(local_min[0]), top.max(local_min[1])],
                coverage_max: [
                    (column.left + f64::from(column.width) - view[0])
                        .min(local_max[0])
                        .max(column.left.max(local_min[0])),
                    (bottom - view[1])
                        .min(local_max[1])
                        .max(top.max(local_min[1])),
                ],
                limit_min: limits_min,
                limit_max: limits_max,
                pan_sequence: self.raster.sequence,
                scroll_per_pixel: [0.0; 2],
                scroll_map: self
                    .scroll_map
                    .as_ref()
                    .map(|map| map.translated(self.raster.base[1])),
                settled: true,
                gutter: None,
                bands: Some(ViewerRasterBands {
                    width: column.width,
                    left: column.left,
                    gutter_width: column.gutter,
                    list: Arc::from([]),
                }),
            },
        });
        let cache = self
            .raster
            .cache
            .as_mut()
            .expect("prepared retained pixels");
        cache.info.origin = origin;
        cache.info.pan_sequence = self.raster.sequence;
        cache.info.limit_min = limits_min;
        cache.info.limit_max = limits_max;
        cache.info.settled = same_phase(origin, cache.info.raster_origin);
        let (start, end) = if !before && !after {
            (0, self.length)
        } else {
            range
        };
        let bytes = end.saturating_sub(start) as f64;
        let shaped_height = f64::from(shaped_height.max(1.0));
        let visible_bytes = bytes * (f64::from(self.geometry.height) / shaped_height).min(1.0);
        cache.info.scroll_per_pixel = [
            if maximum[0] > 0.0 {
                1.0 / f64::from(maximum[0])
            } else {
                0.0
            },
            if self.length as f64 > visible_bytes {
                bytes / shaped_height / (self.length as f64 - visible_bytes)
            } else {
                0.0
            },
        ];
        // The frame carries the strips; the kept snapshot only their IDs.
        let mut snapshot = cache.clone();
        if let Some(bands) = &mut snapshot.info.bands {
            bands.list = list;
        }
        Ok(Some(snapshot))
    }
}
