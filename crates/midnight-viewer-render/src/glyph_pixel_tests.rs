//! Independent scalar framebuffer oracle for mask coverage, clipping and fallback content.
use super::*;

fn reference(raster: &mut RasterMut<'_>, image: &Image, x: f64, y: f64, brush: [u8; 4]) {
    let left = (x + f64::from(image.placement.left)).floor() as i64;
    let top = (y - f64::from(image.placement.top)).floor() as i64;
    for row in 0..i64::from(raster.height) {
        for column in 0..i64::from(raster.width) {
            let source_x = column - left;
            let source_y = row - top;
            if source_x < 0
                || source_y < 0
                || source_x >= i64::from(image.placement.width)
                || source_y >= i64::from(image.placement.height)
            {
                continue;
            }
            let index = (source_y as usize * image.placement.width as usize) + source_x as usize;
            let color = match image.content {
                Content::Mask => {
                    let alpha =
                        ((u16::from(image.data[index]) * u16::from(brush[3]) + 127) / 255) as u8;
                    [
                        ((u16::from(brush[0]) * u16::from(alpha) + 127) / 255) as u8,
                        ((u16::from(brush[1]) * u16::from(alpha) + 127) / 255) as u8,
                        ((u16::from(brush[2]) * u16::from(alpha) + 127) / 255) as u8,
                        alpha,
                    ]
                }
                Content::Color => {
                    let mut pixel: [u8; 4] =
                        image.data[index * 4..index * 4 + 4].try_into().unwrap();
                    if !matches!(image.source, Source::ColorOutline(_)) {
                        for channel in &mut pixel[..3] {
                            *channel =
                                ((u16::from(*channel) * u16::from(image.data[index * 4 + 3]) + 127)
                                    / 255) as u8;
                        }
                    }
                    pixel
                }
                Content::SubpixelMask => continue,
            };
            let at = (row as usize * raster.width as usize + column as usize) * 4;
            for channel in 0..4 {
                raster.rgba[at + channel] = (u16::from(color[channel])
                    + (u16::from(raster.rgba[at + channel]) * (255 - u16::from(color[3])) + 127)
                        / 255)
                    .min(255) as u8;
            }
        }
    }
}

fn compare(image: &Image, brush: [u8; 4]) {
    for background in [[0; 4], [11, 23, 47, 101], [25, 29, 37, 255]] {
        for (x, y) in [
            (0.0, 0.0),
            (3.0, 4.0),
            (-7.0, -5.0),
            (18.0, 17.0),
            (-0.25, 0.75),
            (5.999, 7.001),
            (1000.0, 0.0),
            (-1000.0, 0.0),
            (0.0, 1000.0),
            (0.0, -1000.0),
        ] {
            let mut actual = background.repeat(23 * 21);
            let mut expected = actual.clone();
            paint_image(
                &mut RasterMut::new(23, 21, &mut actual).unwrap(),
                image,
                x,
                y,
                brush,
            );
            reference(
                &mut RasterMut::new(23, 21, &mut expected).unwrap(),
                image,
                x,
                y,
                brush,
            );
            assert_eq!(
                actual, expected,
                "content={:?} brush={brush:?} background={background:?} x={x} y={y}",
                image.content
            );
        }
    }
}

#[test]
fn all_mask_coverages_match_scalar_rounding_and_clipping() {
    let mut image = Image {
        source: Source::Outline,
        content: Content::Mask,
        placement: swash::zeno::Placement {
            left: -2,
            top: 3,
            width: 16,
            height: 16,
        },
        data: (0..=255).collect(),
    };
    for alpha in [0, 1, 77, 127, 128, 254, 255] {
        for rgb in [[0, 0, 0], [255, 255, 255], [32, 89, 170], [255, 1, 127]] {
            compare(&image, [rgb[0], rgb[1], rgb[2], alpha]);
        }
    }
    // Empty masks and bearings can never write outside the destination.
    image.placement.width = 0;
    image.data.clear();
    compare(&image, [255; 4]);
    image.placement.width = 16;
    image.placement.height = 0;
    compare(&image, [255; 4]);
}

#[test]
fn color_bitmap_and_subpixel_fallback_keep_the_existing_pixel_contract() {
    for (content, source) in [
        (Content::Color, Source::ColorOutline(0)),
        (Content::Color, Source::ColorBitmap(StrikeWith::BestFit)),
        (Content::SubpixelMask, Source::Outline),
    ] {
        let mut data = Vec::new();
        for alpha in 0..=255 {
            let straight = [32, 89, 170, alpha];
            let pixel = if matches!(source, Source::ColorOutline(_)) {
                premultiply(straight)
            } else {
                straight
            };
            data.extend(pixel);
        }
        compare(
            &Image {
                source,
                content,
                placement: swash::zeno::Placement {
                    left: 2,
                    top: -1,
                    width: 16,
                    height: 16,
                },
                data,
            },
            [17, 197, 253, 77],
        );
    }
}

fn underlined_spaces(renderer: &mut crate::TextRenderer, size: f32, scale: f32) -> TextPage {
    let options = crate::TextOptions {
        size,
        scale,
        foreground: [255; 4],
        ..crate::TextOptions::default()
    };
    let style = crate::StyleSpan {
        range: 0..8,
        weight: 400,
        italic: false,
        underline: true,
        strikethrough: false,
        monospace: false,
        size,
    };
    renderer
        .layout_with_styles("        ", &options, &[], &[style])
        .unwrap()
}

/// An underline covers as many whole raster rows as its thickness rounds to, at least one,
/// at every fractional place: a one-pixel underline never spreads over two rows.
#[test]
fn decorations_keep_their_thickness_at_every_fractional_place() {
    let mut renderer = crate::TextRenderer::default();
    for (size, scale) in [(13.0, 1.0), (16.0, 1.0), (16.0, 1.5), (27.0, 1.25)] {
        let page = underlined_spaces(&mut renderer, size, scale);
        let line = page.layout.lines().next().unwrap();
        let height = line
            .items()
            .find_map(|item| match item {
                PositionedLayoutItem::GlyphRun(run) => decorations(&run).next(),
                PositionedLayoutItem::InlineBox(_) => None,
            })
            .map(|(_, height, _)| height)
            .expect("an underlined run");
        let thickness = height.round().max(1.0) as usize;
        for eighth in 0..8 {
            let view = crate::Viewport {
                width: 32,
                height: 64,
                origin: [0.0, eighth as f32 / 8.0],
                background: [0, 0, 0, 255],
                selection_color: [0; 4],
                selection_text: [0; 4],
            };
            let raster = renderer.rasterize(&page, view, None).unwrap();
            let rows = raster
                .rgba
                .chunks(32 * 4)
                .filter(|row| row.chunks(4).any(|pixel| pixel != [0, 0, 0, 255]))
                .count();
            assert_eq!(
                rows, thickness,
                "size={size} scale={scale} height={height} origin={}",
                view.origin[1]
            );
        }
    }
}

/// Parley splits a run into glyph runs by style (here one per colour span); a partly
/// selected run's clusters are walked once for all of them, not again for each.
#[test]
fn a_partly_selected_run_walks_its_clusters_once_for_all_its_glyph_runs() {
    let mut renderer = crate::TextRenderer::default();
    let text = "ab ".repeat(300);
    let spans: Vec<_> = (0..300)
        .map(|token| crate::ColorSpan {
            range: token * 3..token * 3 + 2,
            color: [(token % 7 * 30) as u8, 200, 90, 255],
        })
        .collect();
    let options = crate::TextOptions {
        size: 12.0,
        ..crate::TextOptions::default()
    };
    let page = renderer
        .layout_with_options(&text, &options, &spans)
        .unwrap();
    let line = page.layout.lines().next().unwrap();
    let mut runs = Vec::new();
    let mut glyph_runs = 0;
    for item in line.items() {
        if let PositionedLayoutItem::GlyphRun(glyph_run) = item {
            glyph_runs += 1;
            let run = glyph_run.run();
            if Coverage::of(Some(&(10..800)), run.text_range()) == Coverage::Partial
                && !runs.contains(&run.index())
            {
                runs.push(run.index());
            }
        }
    }
    assert!(
        glyph_runs >= 300 && !runs.is_empty(),
        "{glyph_runs} {runs:?}"
    );
    let view = crate::Viewport {
        width: page.width().ceil() as u32 + 8,
        height: 32,
        origin: [0.0, 0.0],
        background: [23, 27, 31, 255],
        selection_color: [41, 72, 98, 255],
        selection_text: [0; 4],
    };
    renderer.rasterize(&page, view, Some(10..800)).unwrap();
    assert_eq!(renderer.glyphs.cluster_walks, runs.len());
}
