//! Thumbnails previews fitted to the device pixels of their box.
//!
//! The host requests a preview at the thumbnail cache's next size at or above the box
//! (`midnight_thumbnail_host::cache::resolution_edge`), so a 230-pixel box at 225 %
//! receives a 256-pixel frame. The tile (`file-entry.slint`) asks [`fitted`] for the frame
//! at the box's exact size and draws that one to one: neither renderer filters a
//! reduction ([`crate::image_fit`]).
//!
//! A fit takes about 0.5 to 3 ms (a 384-pixel frame into a 345-pixel box at 225 %, in a
//! release build), and a window resize changes the box of every tile it shows, so the
//! tiles' requests share [`BUDGET`] of each [`SPAN`]: a request beyond it is drawn from
//! its frame (reduced by the renderer) and asked again [`RETRY`] later, when the fits
//! still missing are made, a budget's worth at a time.
use crate::{MainWindow, PreviewFit};
use slint::{ComponentHandle, Image};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

/// The fitted copies kept, least recently used first, up to this many bytes: both panes'
/// visible tiles at 225 % on a 4K display and those of a scroll back.
const KEPT_BYTES: usize = 96 * 1024 * 1024;
/// And at most this many, which bounds the identity search of each request.
const KEPT: usize = 1024;

struct Fitted {
    source: Image,
    width: u32,
    height: u32,
    image: Image,
}

#[derive(Default)]
struct Kept {
    fitted: Vec<Fitted>,
    bytes: usize,
}

/// The fitting time each span allows the tiles' requests, and the span.
const BUDGET: Duration = Duration::from_millis(6);
const SPAN: Duration = Duration::from_millis(16);
/// When requests put off for time are asked again.
const RETRY: Duration = Duration::from_millis(50);

/// The fitting time spent in the current span.
#[derive(Default)]
struct Spent {
    since: Option<Instant>,
    spent: Duration,
}

impl Spent {
    /// Whether a fit may start `now`.
    fn admits(&mut self, now: Instant) -> bool {
        if self
            .since
            .is_none_or(|since| now.saturating_duration_since(since) >= SPAN)
        {
            self.since = Some(now);
            self.spent = Duration::ZERO;
        }
        self.spent < BUDGET
    }
}

thread_local! {
    static KEPT_FITS: RefCell<Kept> = RefCell::new(Kept::default());
    static SPENT: RefCell<Spent> = RefCell::new(Spent::default());
    static RETRY_TIMER: slint::Timer = slint::Timer::default();
}

/// Makes the host icons' copies for `window`: action and location artwork drawn in a box
/// smaller than the bitmap the host keeps for it (`NativeActionImage`). An icon is at
/// most a few dozen pixels, so it is fitted at once. Each window that draws such artwork
/// installs it; elsewhere the renderer reduces the bitmap.
pub fn install_icons<C>(window: &C)
where
    C: ComponentHandle,
    for<'a> PreviewFit<'a>: slint::Global<'a, C>,
{
    window
        .global::<PreviewFit>()
        .on_fitted_icon(|source, width, height| fitted(&source, width, height));
}

/// Makes the tiles' copies for `window` (the application installs it with its window),
/// and its host icons' ([`install_icons`]).
pub fn install(window: &MainWindow) {
    install_icons(window);
    let weak = window.as_weak();
    window
        .global::<PreviewFit>()
        .on_fitted(move |source, width, height, _round| {
            if let Some(image) = kept(&source, width, height) {
                return image;
            }
            if !SPENT.with(|spent| spent.borrow_mut().admits(Instant::now())) {
                let weak = weak.clone();
                RETRY_TIMER.with(|timer| {
                    if !timer.running() {
                        timer.start(slint::TimerMode::SingleShot, RETRY, move || {
                            if let Some(window) = weak.upgrade() {
                                let fit = window.global::<PreviewFit>();
                                fit.set_round(fit.get_round().wrapping_add(1));
                            }
                        });
                    }
                });
                return Image::default();
            }
            let started = Instant::now();
            let image = fitted(&source, width, height);
            SPENT.with(|spent| spent.borrow_mut().spent += started.elapsed());
            image
        });
}

/// The kept copy of `source` at `width` × `height`, marked as just used.
fn kept(source: &Image, width: i32, height: i32) -> Option<Image> {
    let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
        return None;
    };
    KEPT_FITS.with(|kept| {
        let mut kept = kept.borrow_mut();
        let at = kept
            .fitted
            .iter()
            .position(|fit| fit.width == width && fit.height == height && fit.source == *source)?;
        let fit = kept.fitted.remove(at);
        let image = fit.image.clone();
        kept.fitted.push(fit);
        Some(image)
    })
}

fn bytes(width: u32, height: u32) -> usize {
    width as usize * height as usize * 4
}

/// `source` scaled to exactly `width` × `height` device pixels. The same request returns
/// the same image, which Slint compares by identity and uploads once. An empty image for
/// an empty size or a source whose pixels cannot be read.
pub fn fitted(source: &Image, width: i32, height: i32) -> Image {
    if let Some(image) = kept(source, width, height) {
        return image;
    }
    let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
        return Image::default();
    };
    KEPT_FITS.with(|kept| {
        let mut kept = kept.borrow_mut();
        let image = source
            .to_rgba8_premultiplied()
            .and_then(|pixels| crate::image_fit::resized(&pixels, width, height))
            .map(Image::from_rgba8_premultiplied)
            .unwrap_or_default();
        let size = bytes(width, height);
        while !kept.fitted.is_empty()
            && (kept.fitted.len() >= KEPT || kept.bytes + size > KEPT_BYTES)
        {
            let old = kept.fitted.remove(0);
            kept.bytes -= bytes(old.width, old.height);
        }
        if size <= KEPT_BYTES {
            kept.bytes += size;
            kept.fitted.push(Fitted {
                source: source.clone(),
                width,
                height,
                image: image.clone(),
            });
        }
        image
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::{Rgba8Pixel, SharedPixelBuffer};

    fn photo(width: u32, height: u32) -> Image {
        let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
        for (index, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
            let (x, y) = (index as u32 % width, index as u32 / width);
            *pixel = Rgba8Pixel::new((x % 256) as u8, (y % 256) as u8, ((x ^ y) % 256) as u8, 255);
        }
        Image::from_rgba8(buffer)
    }

    #[test]
    fn a_preview_is_fitted_to_its_box_and_kept_for_reuse() {
        let source = photo(256, 171);
        let fit = fitted(&source, 230, 154);
        assert_eq!((fit.size().width, fit.size().height), (230, 154));
        // The same request returns the very same image; another size another one.
        assert!(fitted(&source, 230, 154) == fit);
        let other = fitted(&source, 200, 134);
        assert_eq!((other.size().width, other.size().height), (200, 134));
        assert!(other != fit);
        // Another source of the same size is fitted on its own.
        assert!(fitted(&photo(256, 171), 230, 154) != fit);
    }

    #[test]
    fn host_icons_are_fitted_inside_their_box_and_never_enlarged() {
        let h = crate::test_harness::Harness::new(Default::default());
        install_icons(&h.window);
        let fit = h.window.global::<PreviewFit>();
        let size = |image: &Image| (image.size().width, image.size().height);
        // An action bitmap of 32 px at 225 % in a 24 px box (54 device pixels).
        let icon = photo(72, 72);
        let small = fit.invoke_icon(icon.clone(), 54, 54);
        assert_eq!(size(&small), (54, 54));
        assert!(
            fit.invoke_icon(icon.clone(), 54, 54) == small,
            "kept for reuse"
        );
        assert!(fit.invoke_icon(icon.clone(), 72, 72) == icon, "its own box");
        assert!(
            fit.invoke_icon(icon.clone(), 80, 80) == icon,
            "never enlarged"
        );
        // Aspect kept: contained in the box, as the image is drawn.
        assert_eq!(size(&fit.invoke_icon(photo(72, 36), 32, 32)), (32, 16));
        assert_eq!(size(&fit.invoke_icon(photo(36, 72), 32, 20)), (10, 20));
    }

    #[test]
    fn nothing_is_fitted_into_an_empty_or_negative_box() {
        let source = photo(16, 16);
        assert_eq!(fitted(&source, 0, 8).size().width, 0);
        assert_eq!(fitted(&source, -1, 8).size().width, 0);
    }

    #[test]
    fn fits_share_a_budget_of_each_span() {
        let start = Instant::now();
        let mut spent = Spent::default();
        assert!(spent.admits(start));
        spent.spent += BUDGET;
        // The span's budget is spent: no fit until the next span.
        assert!(!spent.admits(start + SPAN / 2));
        assert!(spent.admits(start + SPAN));
        assert_eq!(spent.spent, Duration::ZERO);
    }

    #[test]
    fn the_kept_copies_stay_within_their_budget() {
        let source = photo(64, 64);
        for edge in 1..=40 {
            fitted(&source, edge, edge);
        }
        KEPT_FITS.with(|kept| {
            let kept = kept.borrow();
            let counted: usize = kept
                .fitted
                .iter()
                .map(|fit| bytes(fit.width, fit.height))
                .sum();
            assert_eq!(kept.bytes, counted);
            assert!(kept.bytes <= KEPT_BYTES && kept.fitted.len() <= KEPT);
        });
    }
}
