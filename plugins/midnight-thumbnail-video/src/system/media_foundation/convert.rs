//! Decoder output to oriented sRGB RGBA8 within the output bounds. Each output pixel averages
//! its whole box of source samples (a box filter), so a large frame shrinks without aliasing;
//! the frame is never enlarged. The YCbCr matrix, range and the BT.709-to-sRGB transfer follow
//! the bundled profile, so both decoders show a file alike.
#[cfg(test)]
use crate::colour::Pixels;
use crate::colour::{IDENTITY, transfer_709};
use crate::media::{OutputBounds, output_length};
use std::{io, ops::Range};

/// Frames of at least this many output pixels convert in bands of rows on several threads.
const BAND_PIXELS: usize = 512 * 1024;
/// The most threads one frame uses: a 4K frame converts in about a quarter of the time.
const MAX_BANDS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    /// 8-bit luma plane, then interleaved 8-bit Cb/Cr at half resolution.
    Nv12,
    /// 16-bit little-endian samples (10 significant high bits), laid out like NV12.
    P010,
    /// 8-bit luma plane, then Cb and Cr planes at half resolution and half stride.
    I420,
    /// Like I420 with the Cr plane first.
    Yv12,
    /// Packed 4:2:2: Y0 Cb Y1 Cr.
    Yuy2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Matrix {
    Bt601,
    Bt709,
}

/// The geometry and color of one decoded frame buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Format {
    pub layout: Layout,
    /// Luma rows and row bytes allocated in the buffer.
    pub rows: u32,
    pub stride: u32,
    /// The visible picture inside the buffer.
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
    pub matrix: Matrix,
    pub full_range: bool,
    /// Decode BT.709/BT.601 camera transfer to sRGB, as the bundled profile does.
    pub transfer_709: bool,
    /// Clockwise quarter turns that show the picture upright: 0, 90, 180 or 270.
    pub rotation: u32,
}

impl Format {
    /// Bytes the buffer must hold for this layout.
    fn required(&self) -> Option<usize> {
        let stride = self.stride as usize;
        let rows = self.rows as usize;
        let chroma_rows = rows.div_ceil(2);
        let luma = stride.checked_mul(rows)?;
        match self.layout {
            Layout::Nv12 | Layout::P010 => luma.checked_add(stride.checked_mul(chroma_rows)?),
            Layout::I420 | Layout::Yv12 => {
                luma.checked_add((stride / 2).checked_mul(chroma_rows)?.checked_mul(2)?)
            }
            Layout::Yuy2 => Some(luma),
        }
    }

    /// Bytes of a luma row that the picture reads. Every layout shares chroma between a pair
    /// of columns, so an odd last column reads its pair's chroma one column further: the
    /// columns count to the next even one.
    fn row_bytes(&self) -> Option<u32> {
        let columns = self
            .left
            .checked_add(self.width)?
            .checked_next_multiple_of(2)?;
        match self.layout {
            Layout::Nv12 | Layout::I420 | Layout::Yv12 => Some(columns),
            Layout::P010 | Layout::Yuy2 => columns.checked_mul(2),
        }
    }

    /// The geometry is valid and fits a buffer of `length` bytes.
    pub(super) fn fits(&self, length: usize) -> bool {
        self.width > 0
            && self.height > 0
            && u64::from(self.width) * u64::from(self.height) <= 32 * 1024 * 1024
            && matches!(self.rotation, 0 | 90 | 180 | 270)
            && self
                .top
                .checked_add(self.height)
                .is_some_and(|bottom| bottom <= self.rows)
            && self.row_bytes().is_some_and(|row| row <= self.stride)
            && self.required().is_some_and(|required| required <= length)
    }

    /// Reject geometry that does not fit the buffer before any sample is read.
    fn check(&self, length: usize) -> io::Result<()> {
        if !self.fits(length) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Decoded video frame does not match its format",
            ));
        }
        Ok(())
    }
}

/// The output size for a picture of `width`x`height` turned by `rotation`, within `bound`.
pub(super) fn fitted(
    width: u32,
    height: u32,
    rotation: u32,
    bound: (u32, u32),
) -> io::Result<(u32, u32)> {
    let bounds = OutputBounds {
        width: bound.0,
        height: bound.1,
    };
    crate::media::fit(width, height, bounds, rotation == 90 || rotation == 270)
}

/// [`Converter::convert_into`] a new allocation, with a new converter.
#[cfg(test)]
fn convert(buffer: &[u8], format: &Format, bound: (u32, u32)) -> io::Result<Pixels> {
    let mut rgba = Vec::new();
    let (width, height) = Converter::default().convert_into(buffer, format, bound, &mut rgba)?;
    Ok(Pixels {
        width,
        height,
        rgba,
    })
}

/// The conversion state a decoder keeps from frame to frame: the colour tables of the latest
/// frame's matrix, range and transfer, and the shrink's scratch rows. Once the format settles,
/// a frame allocates nothing and builds no table.
#[derive(Default)]
pub(super) struct Converter {
    colour: Option<Colour>,
    scratch: Scratch,
    /// The threads a large frame may use, found once (0 until then).
    threads: usize,
}

/// The colour conversion of one matrix, range and transfer.
struct Colour {
    key: (Matrix, bool, bool),
    fixed: Fixed,
    transfer: Transfer,
    /// The lookups of frames shown at their own size, made for the first such frame.
    native: Option<Native>,
}

impl Colour {
    fn new(key @ (matrix, full_range, bt709): (Matrix, bool, bool)) -> Self {
        Self {
            key,
            fixed: Fixed::new(matrix, full_range),
            transfer: Transfer::new(if bt709 { transfer_709() } else { &IDENTITY }),
            native: None,
        }
    }
}

/// Rows a frame overwrites before it reads them; their lengths follow the frame.
#[derive(Default)]
struct Scratch {
    /// The shrink rows of each band of a frame.
    shrinks: Vec<Shrink>,
    /// One output row of a turned frame.
    row: Vec<[u8; 4]>,
}

/// The rows of a shrink (`Geometry::shrink`).
#[derive(Default)]
struct Shrink {
    /// The visible columns `x0..x1` of each output column, for `columns_for`.
    columns: Vec<(usize, usize)>,
    /// (visible width, scaled width) of `columns`.
    columns_for: (usize, usize),
    /// The widest box of `columns`.
    widest: usize,
    luma: Vec<u32>,
    blue: Vec<u32>,
    red: Vec<u32>,
    /// Prefix sums; the first entry is never written and stays zero.
    prefix: Vec<[u64; 3]>,
    reciprocals: Vec<u64>,
}

impl Converter {
    /// Convert, shrink and orient one frame into `rgba` and return its size. `buffer` is the
    /// locked decoder output. An `rgba` that already has the frame's length is overwritten
    /// without being cleared or allocated again, so playback reuses one allocation from frame
    /// to frame, as it reuses the converter's tables and scratch rows.
    ///
    /// A frame shown at its own size converts each sample pair with table lookups. A frame that
    /// shrinks sums each output row's box of source rows into per-column totals (luma, and
    /// Cb/Cr per sample pair), then each output pixel sums its columns and converts the mean in
    /// fixed point; the means use reciprocals instead of divisions. Either way the layout is
    /// matched once per frame, not per sample, and upright rows are written straight into
    /// `rgba`.
    pub(super) fn convert_into(
        &mut self,
        buffer: &[u8],
        format: &Format,
        bound: (u32, u32),
        rgba: &mut Vec<u8>,
    ) -> io::Result<(u32, u32)> {
        format.check(buffer.len())?;
        let (scaled_w, scaled_h) = fitted(format.width, format.height, format.rotation, bound)?;
        let (output_w, output_h) = if format.rotation == 90 || format.rotation == 270 {
            (scaled_h, scaled_w)
        } else {
            (scaled_w, scaled_h)
        };
        let length = output_length(output_w, output_h)?;
        if rgba.len() != length {
            rgba.clear();
            rgba.resize(length, 0);
        }
        let key = (format.matrix, format.full_range, format.transfer_709);
        if self.colour.as_ref().is_some_and(|colour| colour.key != key) {
            self.colour = None;
        }
        let colour = self.colour.get_or_insert_with(|| Colour::new(key));
        let shrinks = scaled_w != format.width || scaled_h != format.height;
        if !shrinks {
            colour
                .native
                .get_or_insert_with(|| Native::new(&colour.fixed));
        }
        let colour = &*colour;
        let (width, height) = (scaled_w as usize, scaled_h as usize);
        // Upright frames split into bands of whole output rows, each written by its own thread
        // into its own rows; a turned frame writes across the whole output, so it stays whole.
        let bands = if format.rotation == 0 && width * height >= BAND_PIXELS {
            if self.threads == 0 {
                self.threads = std::thread::available_parallelism()
                    .map_or(1, |threads| threads.get().min(MAX_BANDS));
            }
            self.threads.min(height).max(1)
        } else {
            1
        };
        let Scratch {
            shrinks: scratch,
            row,
        } = &mut self.scratch;
        if scratch.len() < bands {
            scratch.resize_with(bands, Shrink::default);
        }
        let (planes, geometry) = (Planes::new(buffer, format), Geometry::new(format));
        // Every 2x2 box starts on a chroma pair. Other crop offsets need the
        // general filter because a box can then cover two different pairs.
        let half = geometry.left.is_multiple_of(2)
            && geometry.width == 2 * width
            && geometry.height == 2 * height;
        let band = |shrink: &mut Shrink, canvas: &mut Canvas<'_>, rows: Range<usize>| {
            let mut converter = match &colour.native {
                Some(native) if !shrinks => Rows::Native(native),
                _ if half => Rows::Half(&colour.fixed),
                _ => Rows::Shrink(&colour.fixed, shrink),
            };
            geometry.convert(&planes, &mut converter, &colour.transfer, canvas, rows);
        };
        if bands == 1 {
            let mut canvas = Canvas {
                rgba: rgba.as_mut_slice(),
                rotation: format.rotation,
                width,
                height,
                first_row: 0,
                row,
            };
            band(&mut scratch[0], &mut canvas, 0..height);
        } else {
            let rows = height.div_ceil(bands);
            let band = &band;
            std::thread::scope(|scope| {
                let mut work = rgba
                    .chunks_mut(rows * width * 4)
                    .zip(scratch.iter_mut())
                    .enumerate()
                    .map(|(index, (pixels, shrink))| {
                        let first = index * rows;
                        move || {
                            let mut unused = Vec::new();
                            let mut canvas = Canvas {
                                rgba: pixels,
                                rotation: 0,
                                width,
                                height,
                                first_row: first,
                                row: &mut unused,
                            };
                            band(shrink, &mut canvas, first..(first + rows).min(height));
                        }
                    })
                    .collect::<Vec<_>>();
                // This thread converts the last band while the others convert theirs.
                let last = work.pop();
                for job in work {
                    scope.spawn(job);
                }
                if let Some(mut job) = last {
                    job();
                }
            });
        }
        Ok((output_w, output_h))
    }
}

impl Geometry {
    /// Convert output rows `rows` of a checked buffer's picture into `canvas`.
    fn convert(
        &self,
        planes: &Planes<'_>,
        converter: &mut Rows<'_>,
        transfer: &Transfer,
        canvas: &mut Canvas<'_>,
        rows: Range<usize>,
    ) {
        let (b, stride, chroma, second) =
            (planes.buffer, planes.stride, planes.chroma, planes.second);
        let half = stride / 2;
        match planes.layout {
            Layout::Nv12 => self.run(converter, transfer, canvas, rows, |y| Nv12 {
                luma: &b[y * stride..][..stride],
                chroma: &b[chroma + (y / 2) * stride..][..stride],
            }),
            Layout::P010 => self.run(converter, transfer, canvas, rows, |y| P010 {
                luma: &b[y * stride..][..stride],
                chroma: &b[chroma + (y / 2) * stride..][..stride],
            }),
            Layout::I420 | Layout::Yv12 => {
                let (blue, red) = if planes.layout == Layout::I420 {
                    (chroma, second)
                } else {
                    (second, chroma)
                };
                self.run(converter, transfer, canvas, rows, |y| Planar {
                    luma: &b[y * stride..][..stride],
                    blue: &b[blue + (y / 2) * half..][..half],
                    red: &b[red + (y / 2) * half..][..half],
                })
            }
            Layout::Yuy2 => self.run(converter, transfer, canvas, rows, |y| Yuy2 {
                packed: &b[y * stride..][..stride],
            }),
        }
    }
}

/// How a frame's rows become pixels: at its own size through lookups, or shrunk by box sums.
enum Rows<'a> {
    Native(&'a Native),
    Half(&'a Fixed),
    Shrink(&'a Fixed, &'a mut Shrink),
}

/// The samples of one buffer row: luma by buffer column, Cb and Cr by sample pair (column / 2).
/// Every index the converter uses lies inside the row: `Format::check` proved the visible
/// columns, rounded up to a whole pair, within the stride.
trait Samples {
    fn luma(&self, x: usize) -> u8;
    fn chroma(&self, pair: usize) -> (u8, u8);

    /// Add luma of columns `left..left + totals.len()` to `totals`.
    fn add_luma(&self, left: usize, totals: &mut [u32]) {
        for (index, total) in totals.iter_mut().enumerate() {
            *total += u32::from(self.luma(left + index));
        }
    }

    /// Add Cb and Cr of pairs `first..first + blue.len()` to the totals.
    fn add_chroma(&self, first: usize, blue: &mut [u32], red: &mut [u32]) {
        for (index, (blue, red)) in blue.iter_mut().zip(red.iter_mut()).enumerate() {
            let (cb, cr) = self.chroma(first + index);
            *blue += u32::from(cb);
            *red += u32::from(cr);
        }
    }
}

/// 8-bit luma, then interleaved Cb/Cr.
struct Nv12<'a> {
    luma: &'a [u8],
    chroma: &'a [u8],
}

impl Samples for Nv12<'_> {
    #[inline]
    fn luma(&self, x: usize) -> u8 {
        self.luma[x]
    }

    #[inline]
    fn chroma(&self, pair: usize) -> (u8, u8) {
        (self.chroma[pair * 2], self.chroma[pair * 2 + 1])
    }

    fn add_luma(&self, left: usize, totals: &mut [u32]) {
        let row = &self.luma[left..left + totals.len()];
        for (total, &sample) in totals.iter_mut().zip(row) {
            *total += u32::from(sample);
        }
    }

    fn add_chroma(&self, first: usize, blue: &mut [u32], red: &mut [u32]) {
        let pairs = &self.chroma[first * 2..(first + blue.len()) * 2];
        for ((blue, red), pair) in blue
            .iter_mut()
            .zip(red.iter_mut())
            .zip(pairs.as_chunks::<2>().0)
        {
            let [cb, cr]: [u8; 2] = *pair;
            *blue += u32::from(cb);
            *red += u32::from(cr);
        }
    }
}

/// 16-bit little-endian samples laid out like NV12; the high byte keeps the top eight bits.
struct P010<'a> {
    luma: &'a [u8],
    chroma: &'a [u8],
}

impl Samples for P010<'_> {
    #[inline]
    fn luma(&self, x: usize) -> u8 {
        self.luma[x * 2 + 1]
    }

    #[inline]
    fn chroma(&self, pair: usize) -> (u8, u8) {
        (self.chroma[pair * 4 + 1], self.chroma[pair * 4 + 3])
    }
}

/// 8-bit luma with separate half-width Cb and Cr planes (I420, or YV12 with Cr first).
struct Planar<'a> {
    luma: &'a [u8],
    blue: &'a [u8],
    red: &'a [u8],
}

impl Samples for Planar<'_> {
    #[inline]
    fn luma(&self, x: usize) -> u8 {
        self.luma[x]
    }

    #[inline]
    fn chroma(&self, pair: usize) -> (u8, u8) {
        (self.blue[pair], self.red[pair])
    }

    fn add_luma(&self, left: usize, totals: &mut [u32]) {
        let row = &self.luma[left..left + totals.len()];
        for (total, &sample) in totals.iter_mut().zip(row) {
            *total += u32::from(sample);
        }
    }

    fn add_chroma(&self, first: usize, blue: &mut [u32], red: &mut [u32]) {
        let count = blue.len();
        let samples = self.blue[first..first + count]
            .iter()
            .zip(&self.red[first..first + count]);
        for ((blue, red), (&cb, &cr)) in blue.iter_mut().zip(red.iter_mut()).zip(samples) {
            *blue += u32::from(cb);
            *red += u32::from(cr);
        }
    }
}

/// Packed 4:2:2: Y0 Cb Y1 Cr.
struct Yuy2<'a> {
    packed: &'a [u8],
}

impl Samples for Yuy2<'_> {
    #[inline]
    fn luma(&self, x: usize) -> u8 {
        self.packed[x * 2]
    }

    #[inline]
    fn chroma(&self, pair: usize) -> (u8, u8) {
        (self.packed[pair * 4 + 1], self.packed[pair * 4 + 3])
    }
}

/// The visible picture: its first column and row in the buffer and its size.
struct Geometry {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
}

impl Geometry {
    fn new(format: &Format) -> Self {
        Self {
            left: format.left as usize,
            top: format.top as usize,
            width: format.width as usize,
            height: format.height as usize,
        }
    }

    fn run<S: Samples>(
        &self,
        converter: &mut Rows<'_>,
        transfer: &Transfer,
        canvas: &mut Canvas<'_>,
        rows: Range<usize>,
        row: impl Fn(usize) -> S,
    ) {
        match converter {
            Rows::Native(tables) => self.native(tables, transfer, canvas, rows, row),
            Rows::Half(colour) => self.half(colour, transfer, canvas, rows, row),
            Rows::Shrink(colour, scratch) => {
                self.shrink(colour, scratch, transfer, canvas, rows, row)
            }
        }
    }

    /// Shown at its own size: each output pixel is one sample, and each pair of columns shares
    /// its chroma terms.
    fn native<S: Samples>(
        &self,
        tables: &Native,
        transfer: &Transfer,
        canvas: &mut Canvas<'_>,
        rows: Range<usize>,
        row: impl Fn(usize) -> S,
    ) {
        let (left, width) = (self.left, self.width);
        for out_y in rows {
            let samples = row(self.top + out_y);
            canvas.row(out_y, |pixels| {
                let pixel =
                    |x: usize, terms: [i32; 3]| tables.pixel(samples.luma(x), terms, transfer);
                let mut column = 0;
                let mut x = left;
                if x % 2 == 1 {
                    pixels[0] = pixel(x, tables.terms(samples.chroma(x / 2)));
                    (column, x) = (1, x + 1);
                }
                for pair in pixels[column..].as_chunks_mut::<2>().0 {
                    let terms = tables.terms(samples.chroma(x / 2));
                    pair[0] = pixel(x, terms);
                    pair[1] = pixel(x + 1, terms);
                    x += 2;
                }
                if (width - column) % 2 == 1 {
                    let x = left + width - 1;
                    pixels[width - 1] = pixel(x, tables.terms(samples.chroma(x / 2)));
                }
            });
        }
    }

    /// Half width and height, as when fitting 4K in 1080p. The four luma samples
    /// and two chroma pairs give exact means in 1/256 steps without scratch rows.
    /// Read both chroma rows even for 4:2:0: an odd top crop can straddle rows.
    fn half<S: Samples>(
        &self,
        colour: &Fixed,
        transfer: &Transfer,
        canvas: &mut Canvas<'_>,
        rows: Range<usize>,
        row: impl Fn(usize) -> S,
    ) {
        for out_y in rows {
            let y = self.top + 2 * out_y;
            let (top, bottom) = (row(y), row(y + 1));
            canvas.row(out_y, |pixels| {
                for (column, pixel) in pixels.iter_mut().enumerate() {
                    let x = self.left + 2 * column;
                    let luma = i32::from(top.luma(x))
                        + i32::from(top.luma(x + 1))
                        + i32::from(bottom.luma(x))
                        + i32::from(bottom.luma(x + 1));
                    let (cb0, cr0) = top.chroma(x / 2);
                    let (cb1, cr1) = bottom.chroma(x / 2);
                    let [r, g, b] = colour.rgb(
                        luma * 64,
                        (i32::from(cb0) + i32::from(cb1)) * 128,
                        (i32::from(cr0) + i32::from(cr1)) * 128,
                    );
                    *pixel = transfer.pixel(r, g, b);
                }
            });
        }
    }

    /// Shrunk: each output pixel averages its whole box of source samples. Each output row sums
    /// its box of source rows per column (luma) and per sample pair (Cb and Cr), then runs the
    /// totals into prefix sums over the visible columns, so the total of any box is the
    /// difference of two prefix sums, however wide the box. `scratch` keeps the rows, and the
    /// output columns while the widths stay, from frame to frame.
    fn shrink<S: Samples>(
        &self,
        colour: &Fixed,
        scratch: &mut Shrink,
        transfer: &Transfer,
        canvas: &mut Canvas<'_>,
        rows: Range<usize>,
        row: impl Fn(usize) -> S,
    ) {
        let (left, width, height) = (self.left, self.width, self.height);
        let (scaled_w, scaled_h) = (canvas.width, canvas.height);
        // Chroma totals per sample pair, from the pair of the first visible column to the pair
        // of the last (an odd last column reads its pair's chroma). Visible column `c` reads
        // pair `(c + left % 2) / 2`.
        let first_pair = left / 2;
        let pairs = (left + width - 1) / 2 - first_pair + 1;
        let odd = left % 2;
        if scratch.columns_for != (width, scaled_w) {
            // The visible columns of each output column: `x0..x1`, at least one.
            scratch.columns.clear();
            scratch.columns.extend((0..scaled_w).map(|x| {
                let x0 = x * width / scaled_w;
                (x0, ((x + 1) * width / scaled_w).max(x0 + 1))
            }));
            scratch.widest = scratch
                .columns
                .iter()
                .map(|(x0, x1)| x1 - x0)
                .max()
                .unwrap_or(1);
            scratch.columns_for = (width, scaled_w);
        }
        let Shrink {
            columns,
            widest,
            luma,
            blue,
            red,
            prefix,
            reciprocals,
            ..
        } = scratch;
        // Each output row fills the totals before it reads them.
        luma.resize(width, 0);
        blue.resize(pairs, 0);
        red.resize(pairs, 0);
        // Luma, Cb and Cr totals of visible columns `0..index`, chroma counted once per column.
        prefix.resize(width + 1, [0; 3]);
        // Filled at the first output row: no box has zero rows.
        reciprocals.resize(*widest + 1, 0);
        let mut reciprocal_rows = 0;
        for out_y in rows {
            let y0 = out_y * height / scaled_h;
            let y1 = ((out_y + 1) * height / scaled_h).max(y0 + 1);
            luma.fill(0);
            blue.fill(0);
            red.fill(0);
            for y in y0..y1 {
                let samples = row(self.top + y);
                samples.add_luma(left, luma);
                samples.add_chroma(first_pair, blue, red);
            }
            let mut total = [0u64; 3];
            for (column, (&sample, sum)) in luma.iter().zip(&mut prefix[1..]).enumerate() {
                let pair = (column + odd) / 2;
                total[0] += u64::from(sample);
                total[1] += u64::from(blue[pair]);
                total[2] += u64::from(red[pair]);
                *sum = total;
            }
            let box_rows = y1 - y0;
            if box_rows != reciprocal_rows {
                for (count, reciprocal) in reciprocals.iter_mut().enumerate().skip(1) {
                    *reciprocal = mean_reciprocal((box_rows * count) as u64);
                }
                reciprocal_rows = box_rows;
            }
            canvas.row(out_y, |pixels| {
                for (pixel, &(x0, x1)) in pixels.iter_mut().zip(columns.iter()) {
                    let (end, start) = (prefix[x1], prefix[x0]);
                    let reciprocal = reciprocals[x1 - x0];
                    let [r, g, b] = colour.rgb(
                        mean(end[0] - start[0], reciprocal),
                        mean(end[1] - start[1], reciprocal),
                        mean(end[2] - start[2], reciprocal),
                    );
                    *pixel = transfer.pixel(r, g, b);
                }
            });
        }
    }
}

/// The output frame and its orientation. Upright rows are filled in place; turned rows go
/// through one row buffer, the converter's.
struct Canvas<'a> {
    /// The output rows from `first_row` on (all of them for a turned frame).
    rgba: &'a mut [u8],
    rotation: u32,
    /// The picture before turning.
    width: usize,
    height: usize,
    /// The output row that `rgba` starts with: 0 unless an upright frame converts in bands.
    first_row: usize,
    row: &'a mut Vec<[u8; 4]>,
}

impl Canvas<'_> {
    fn row(&mut self, out_y: usize, fill: impl FnOnce(&mut [[u8; 4]])) {
        let width = self.width;
        if self.rotation == 0 {
            let out_y = out_y - self.first_row;
            let row = &mut self.rgba[out_y * width * 4..(out_y + 1) * width * 4];
            fill(row.as_chunks_mut().0);
            return;
        }
        self.row.resize(width, [0; 4]);
        fill(self.row.as_mut_slice());
        for (out_x, pixel) in self.row.iter().enumerate() {
            // (column, row, output width) of the turned frame.
            let (target_x, target_y, stride) = match self.rotation {
                90 => (self.height - out_y - 1, out_x, self.height),
                180 => (width - out_x - 1, self.height - out_y - 1, width),
                _ => (out_y, width - out_x - 1, self.height),
            };
            let target = (target_y * stride + target_x) * 4;
            self.rgba[target..target + 4].copy_from_slice(pixel);
        }
    }
}

/// Fixed-point bits of the reciprocal that turns a box's sum into its mean.
const MEAN_BITS: u32 = 24;

/// The multiplier that turns the sum of `count` 8-bit samples into their mean in 1/256 steps.
fn mean_reciprocal(count: u64) -> u64 {
    ((256u64 << MEAN_BITS) + count / 2) / count.max(1)
}

/// The mean of a box in 1/256 of a sample step (0 to 65,280), rounded.
#[inline]
fn mean(sum: u64, reciprocal: u64) -> i32 {
    ((sum * reciprocal + (1 << (MEAN_BITS - 1))) >> MEAN_BITS) as i32
}

/// The planes of a checked buffer.
struct Planes<'a> {
    buffer: &'a [u8],
    layout: Layout,
    stride: usize,
    chroma: usize,
    second: usize,
}

impl<'a> Planes<'a> {
    fn new(buffer: &'a [u8], format: &Format) -> Self {
        let stride = format.stride as usize;
        let luma = stride * format.rows as usize;
        let quarter = (stride / 2) * (format.rows as usize).div_ceil(2);
        Self {
            buffer,
            layout: format.layout,
            stride,
            chroma: luma,
            second: luma + quarter,
        }
    }
}

/// Fixed-point bits of the colour coefficients.
const COEFFICIENT_BITS: u32 = 12;
/// The shift from a coefficient times a mean in 1/256 steps to an 8-bit component.
const FIXED_SHIFT: u32 = COEFFICIENT_BITS + 8;
/// Added to every fixed-point component so that it stays positive: after the shift, a
/// component `v` (-1,024 to 1,023) is the index `v + 1,024` of `Transfer::table`.
const BIAS: i32 = 1 << (FIXED_SHIFT + 10);

/// The YCbCr-to-RGB conversion in fixed point: coefficients scaled by 2^12, applied to means
/// in 1/256 of a sample step.
struct Fixed {
    luma_offset: i32,
    luma_scale: i32,
    red_cr: i32,
    green_cb: i32,
    green_cr: i32,
    blue_cb: i32,
}

impl Fixed {
    fn new(matrix: Matrix, full_range: bool) -> Self {
        let (kr, kb) = match matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
        };
        let kg = 1.0 - kr - kb;
        let (luma_offset, luma_scale, chroma_scale) = if full_range {
            (0, 1.0, 1.0)
        } else {
            (16, 255.0 / 219.0, 255.0 / 224.0)
        };
        let fixed = |value: f64| (value * f64::from(1 << COEFFICIENT_BITS)).round() as i32;
        Self {
            luma_offset: luma_offset << 8,
            luma_scale: fixed(luma_scale),
            red_cr: fixed(2.0 * (1.0 - kr) * chroma_scale),
            green_cb: fixed(2.0 * (1.0 - kb) * kb / kg * chroma_scale),
            green_cr: fixed(2.0 * (1.0 - kr) * kr / kg * chroma_scale),
            blue_cb: fixed(2.0 * (1.0 - kb) * chroma_scale),
        }
    }

    /// The luma term of a mean in 1/256 steps, rounded and biased (`BIAS`).
    #[inline]
    fn luma(&self, luma: i32) -> i32 {
        (luma - self.luma_offset) * self.luma_scale + (1 << (FIXED_SHIFT - 1)) + BIAS
    }

    /// The biased fixed-point RGB of means in 1/256 steps. The largest sum of terms, about
    /// 65,280 x 1.16 + 32,768 x 2.12 times 2^12, plus the bias of 2^30, stays below 2^31; the
    /// smallest stays above zero.
    #[inline]
    fn rgb(&self, luma: i32, cb: i32, cr: i32) -> [i32; 3] {
        let y = self.luma(luma);
        let (cb, cr) = (cb - (128 << 8), cr - (128 << 8));
        [
            y + self.red_cr * cr,
            y - self.green_cb * cb - self.green_cr * cr,
            y + self.blue_cb * cb,
        ]
    }
}

/// `Fixed` for single samples as table lookups: the luma term of each 8-bit value, and each
/// chroma term of each 8-bit value. A sample is its own mean (`value << 8`), so both give
/// the same pixel.
struct Native {
    luma: [i32; 256],
    red_cr: [i32; 256],
    green_cb: [i32; 256],
    green_cr: [i32; 256],
    blue_cb: [i32; 256],
}

impl Native {
    fn new(colour: &Fixed) -> Self {
        let term = |coefficient: i32| -> [i32; 256] {
            std::array::from_fn(|value| coefficient * (((value as i32) << 8) - (128 << 8)))
        };
        Self {
            luma: std::array::from_fn(|value| colour.luma((value as i32) << 8)),
            red_cr: term(colour.red_cr),
            green_cb: term(colour.green_cb),
            green_cr: term(colour.green_cr),
            blue_cb: term(colour.blue_cb),
        }
    }

    /// The chroma terms of one sample pair, which both its columns share.
    #[inline]
    fn terms(&self, (cb, cr): (u8, u8)) -> [i32; 3] {
        let (cb, cr) = (usize::from(cb), usize::from(cr));
        [
            self.red_cr[cr],
            -self.green_cb[cb] - self.green_cr[cr],
            self.blue_cb[cb],
        ]
    }

    #[inline]
    fn pixel(&self, luma: u8, [red, green, blue]: [i32; 3], transfer: &Transfer) -> [u8; 4] {
        let y = self.luma[usize::from(luma)];
        transfer.pixel(y + red, y + green, y + blue)
    }
}

/// Clamping to 8 bits and the transfer in one lookup: the transfer table's value for each
/// biased fixed-point component, after the shift.
struct Transfer {
    table: [u8; 2048],
}

impl Transfer {
    fn new(transfer: &[u8; 256]) -> Self {
        Self {
            table: std::array::from_fn(|index| {
                transfer[(index as i32 - 1024).clamp(0, 255) as usize]
            }),
        }
    }

    #[inline]
    fn component(&self, value: i32) -> u8 {
        self.table[(value >> FIXED_SHIFT) as usize & 2047]
    }

    #[inline]
    fn pixel(&self, red: i32, green: i32, blue: i32) -> [u8; 4] {
        [
            self.component(red),
            self.component(green),
            self.component(blue),
            255,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(layout: Layout, width: u32, height: u32, stride: u32) -> Format {
        Format {
            layout,
            rows: height,
            stride,
            left: 0,
            top: 0,
            width,
            height,
            matrix: Matrix::Bt601,
            full_range: true,
            transfer_709: false,
            rotation: 0,
        }
    }

    /// A full-range BT.601 NV12 frame whose left half is pure red and right half pure blue.
    fn halves(width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        // Full-range BT.601: red is (76, 85, 255), blue is (29, 255, 107).
        let mut bytes = vec![0; w * h + w * h.div_ceil(2)];
        for y in 0..h {
            for x in 0..w {
                bytes[y * w + x] = if x < w / 2 { 76 } else { 29 };
            }
        }
        for y in 0..h.div_ceil(2) {
            for x in 0..w / 2 {
                let (cb, cr) = if x * 2 < w / 2 { (85, 255) } else { (255, 107) };
                bytes[w * h + y * w + x * 2] = cb;
                bytes[w * h + y * w + x * 2 + 1] = cr;
            }
        }
        bytes
    }

    fn near(pixel: &[u8], expected: [u8; 3]) -> bool {
        pixel[..3]
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 3)
            && pixel[3] == 255
    }

    #[test]
    fn nv12_converts_with_its_matrix_and_shrinks_by_whole_boxes() {
        let bytes = halves(8, 4);
        let pixels = convert(&bytes, &format(Layout::Nv12, 8, 4, 8), (4, 4)).unwrap();
        assert_eq!((pixels.width, pixels.height), (4, 2));
        let rows: Vec<&[u8]> = pixels.rgba.chunks(4).collect();
        assert!(near(rows[0], [255, 0, 0]), "{:?}", rows[0]);
        assert!(near(rows[1], [255, 0, 0]), "{:?}", rows[1]);
        assert!(near(rows[2], [0, 0, 255]), "{:?}", rows[2]);
        assert!(near(rows[3], [0, 0, 255]), "{:?}", rows[3]);
    }

    #[test]
    fn quarter_turns_put_the_left_half_where_it_belongs_upright() {
        let bytes = halves(8, 4);
        for (rotation, size, red_first) in [
            (90, (4, 8), true),
            (180, (8, 4), false),
            (270, (4, 8), false),
        ] {
            let mut format = format(Layout::Nv12, 8, 4, 8);
            format.rotation = rotation;
            let pixels = convert(&bytes, &format, (8, 8)).unwrap();
            assert_eq!((pixels.width, pixels.height), size, "{rotation}");
            let first = &pixels.rgba[..4];
            let expected = if red_first { [255, 0, 0] } else { [0, 0, 255] };
            assert!(near(first, expected), "{rotation}: {first:?}");
        }
    }

    #[test]
    fn limited_range_bt709_white_and_black_are_full_scale() {
        // Limited range: Y 16..235, chroma 128 is neutral.
        let mut bytes = vec![235, 235, 16, 16];
        bytes.extend_from_slice(&[128, 128]);
        let mut format = format(Layout::Nv12, 2, 2, 2);
        format.matrix = Matrix::Bt709;
        format.full_range = false;
        let pixels = convert(&bytes, &format, (2, 2)).unwrap();
        assert!(near(&pixels.rgba[..4], [255, 255, 255]));
        assert!(near(&pixels.rgba[8..12], [0, 0, 0]));
    }

    #[test]
    fn every_layout_reads_its_own_chroma_position() {
        // A 2x2 neutral-gray frame in each layout: every output pixel is the same gray.
        let gray = |pixels: &Pixels| {
            pixels
                .rgba
                .chunks(4)
                .all(|pixel| near(pixel, [128, 128, 128]))
        };
        let cases: [(Layout, Vec<u8>, u32); 5] = [
            (Layout::Nv12, vec![128, 128, 128, 128, 128, 128], 2),
            (Layout::I420, vec![128, 128, 128, 128, 128, 128], 2),
            (Layout::Yv12, vec![128, 128, 128, 128, 128, 128], 2),
            (Layout::Yuy2, vec![128; 8], 4),
            (Layout::P010, [0u8, 128].repeat(6), 4),
        ];
        for (layout, bytes, stride) in cases {
            let pixels = convert(&bytes, &format(layout, 2, 2, stride), (2, 2)).unwrap();
            assert!(gray(&pixels), "{layout:?}: {:?}", pixels.rgba);
        }
    }

    #[test]
    fn geometry_outside_the_buffer_is_rejected_before_reading() {
        let bytes = halves(8, 4);
        let mut cropped = format(Layout::Nv12, 8, 4, 8);
        cropped.top = 1;
        assert!(convert(&bytes, &cropped, (8, 8)).is_err());
        let mut wide = format(Layout::Nv12, 8, 4, 8);
        wide.left = 2;
        assert!(convert(&bytes, &wide, (8, 8)).is_err());
        assert!(convert(&bytes[..40], &format(Layout::Nv12, 8, 4, 8), (8, 8)).is_err());
        let mut turned = format(Layout::Nv12, 8, 4, 8);
        turned.rotation = 45;
        assert!(convert(&bytes, &turned, (8, 8)).is_err());
        assert!(convert(&bytes, &format(Layout::Nv12, 8, 4, 8), (0, 8)).is_err());
    }

    /// Chroma is shared by a pair of columns, so a picture whose last column is odd reads the
    /// pair's chroma one column (one sample pair) beyond it. A decoder type whose stride ends
    /// exactly at that odd column used to read past the buffer and panic in the helper; it is
    /// refused as a mismatched format instead, while the same picture in an even stride
    /// converts.
    #[test]
    fn an_odd_last_column_needs_its_chroma_pair_inside_the_stride() {
        // Two rows of a 3-pixel picture: the stride that ends at its odd last column, the one
        // padded to the next even column, and the bytes either needs (`Format::required`).
        let length = |layout, stride: u32| {
            let stride = stride as usize;
            match layout {
                Layout::Nv12 | Layout::P010 => stride * 3,
                Layout::I420 | Layout::Yv12 => stride * 2 + (stride / 2) * 2,
                Layout::Yuy2 => stride * 2,
            }
        };
        for (layout, odd, even) in [
            (Layout::Nv12, 3, 4),
            (Layout::I420, 3, 4),
            (Layout::Yv12, 3, 4),
            (Layout::P010, 6, 8),
            (Layout::Yuy2, 6, 8),
        ] {
            let tight = vec![128; length(layout, odd)];
            let result = std::panic::catch_unwind(|| {
                convert(&tight, &format(layout, 3, 2, odd), (3, 2)).map(|pixels| pixels.width)
            });
            assert!(
                matches!(result, Ok(Err(ref error)) if error.kind() == io::ErrorKind::InvalidData),
                "{layout:?}: {result:?}"
            );
            let padded = vec![128; length(layout, even)];
            let pixels = convert(&padded, &format(layout, 3, 2, even), (3, 2)).unwrap();
            assert_eq!((pixels.width, pixels.height), (3, 2), "{layout:?}");
        }
    }

    /// The converter before the row-wise fixed-point one: a float mean of each box, sample by
    /// sample. The fast converter must match it within one step.
    fn reference(buffer: &[u8], format: &Format, bound: (u32, u32)) -> Pixels {
        let (scaled_w, scaled_h) =
            fitted(format.width, format.height, format.rotation, bound).unwrap();
        let (output_w, output_h) = if format.rotation == 90 || format.rotation == 270 {
            (scaled_h, scaled_w)
        } else {
            (scaled_w, scaled_h)
        };
        let mut rgba = vec![0; output_length(output_w, output_h).unwrap()];
        let planes = ReferencePlanes::new(buffer, format);
        let coefficients = Coefficients::new(format.matrix, format.full_range);
        let table = format.transfer_709.then(transfer_709);
        let (width, height) = (format.width as usize, format.height as usize);
        let (scaled_w, scaled_h) = (scaled_w as usize, scaled_h as usize);
        for out_y in 0..scaled_h {
            let y0 = out_y * height / scaled_h;
            let y1 = ((out_y + 1) * height / scaled_h).max(y0 + 1);
            for out_x in 0..scaled_w {
                let x0 = out_x * width / scaled_w;
                let x1 = ((out_x + 1) * width / scaled_w).max(x0 + 1);
                let (mut luma, mut blue, mut red) = (0u64, 0u64, 0u64);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let (sample_y, sample_cb, sample_cr) =
                            planes.sample(format.left as usize + x, format.top as usize + y);
                        luma += u64::from(sample_y);
                        blue += u64::from(sample_cb);
                        red += u64::from(sample_cr);
                    }
                }
                let count = ((y1 - y0) * (x1 - x0)) as f64;
                let mut pixel =
                    coefficients.rgb(luma as f64 / count, blue as f64 / count, red as f64 / count);
                if let Some(table) = &table {
                    for component in &mut pixel {
                        *component = table[usize::from(*component)];
                    }
                }
                let (target_x, target_y) = match format.rotation {
                    90 => (scaled_h - out_y - 1, out_x),
                    180 => (scaled_w - out_x - 1, scaled_h - out_y - 1),
                    270 => (out_y, scaled_w - out_x - 1),
                    _ => (out_x, out_y),
                };
                let target = (target_y * output_w as usize + target_x) * 4;
                rgba[target..target + 4].copy_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }
        Pixels {
            width: output_w,
            height: output_h,
            rgba,
        }
    }

    /// 8-bit samples of a checked buffer.
    struct ReferencePlanes<'a> {
        buffer: &'a [u8],
        layout: Layout,
        stride: usize,
        chroma: usize,
        second: usize,
    }

    impl<'a> ReferencePlanes<'a> {
        fn new(buffer: &'a [u8], format: &Format) -> Self {
            let stride = format.stride as usize;
            let luma = stride * format.rows as usize;
            let quarter = (stride / 2) * (format.rows as usize).div_ceil(2);
            Self {
                buffer,
                layout: format.layout,
                stride,
                chroma: luma,
                second: luma + quarter,
            }
        }

        /// (Y, Cb, Cr) at a luma position; chroma is the sample covering it.
        #[inline]
        fn sample(&self, x: usize, y: usize) -> (u8, u8, u8) {
            let b = self.buffer;
            match self.layout {
                Layout::Nv12 => {
                    let chroma = self.chroma + (y / 2) * self.stride + (x / 2) * 2;
                    (b[y * self.stride + x], b[chroma], b[chroma + 1])
                }
                Layout::P010 => {
                    // The high byte of each little-endian 16-bit sample keeps its top eight bits.
                    let chroma = self.chroma + (y / 2) * self.stride + (x / 2) * 4;
                    (b[y * self.stride + x * 2 + 1], b[chroma + 1], b[chroma + 3])
                }
                Layout::I420 | Layout::Yv12 => {
                    let offset = (y / 2) * (self.stride / 2) + x / 2;
                    let (cb, cr) = if self.layout == Layout::I420 {
                        (self.chroma + offset, self.second + offset)
                    } else {
                        (self.second + offset, self.chroma + offset)
                    };
                    (b[y * self.stride + x], b[cb], b[cr])
                }
                Layout::Yuy2 => {
                    let pair = y * self.stride + (x / 2) * 4;
                    (b[pair + (x % 2) * 2], b[pair + 1], b[pair + 3])
                }
            }
        }
    }

    struct Coefficients {
        luma_offset: f64,
        luma_scale: f64,
        chroma_scale: f64,
        red_cr: f64,
        green_cb: f64,
        green_cr: f64,
        blue_cb: f64,
    }

    impl Coefficients {
        fn new(matrix: Matrix, full_range: bool) -> Self {
            let (kr, kb) = match matrix {
                Matrix::Bt601 => (0.299, 0.114),
                Matrix::Bt709 => (0.2126, 0.0722),
            };
            let kg = 1.0 - kr - kb;
            let (luma_offset, luma_scale, chroma_scale) = if full_range {
                (0.0, 1.0, 1.0)
            } else {
                (16.0, 255.0 / 219.0, 255.0 / 224.0)
            };
            Self {
                luma_offset,
                luma_scale,
                chroma_scale,
                red_cr: 2.0 * (1.0 - kr),
                green_cb: 2.0 * (1.0 - kb) * kb / kg,
                green_cr: 2.0 * (1.0 - kr) * kr / kg,
                blue_cb: 2.0 * (1.0 - kb),
            }
        }

        fn rgb(&self, luma: f64, cb: f64, cr: f64) -> [u8; 3] {
            let y = (luma - self.luma_offset) * self.luma_scale;
            let cb = (cb - 128.0) * self.chroma_scale;
            let cr = (cr - 128.0) * self.chroma_scale;
            let clamp = |value: f64| value.round().clamp(0.0, 255.0) as u8;
            [
                clamp(y + self.red_cr * cr),
                clamp(y - self.green_cb * cb - self.green_cr * cr),
                clamp(y + self.blue_cb * cb),
            ]
        }
    }

    /// A frame of `layout` whose samples vary in every row and column, so boxes, chroma pairs
    /// and crops all show.
    fn patterned(layout: Layout, rows: u32, stride: u32) -> Vec<u8> {
        let format = Format {
            layout,
            rows,
            stride,
            ..format(layout, 1, 1, stride)
        };
        let length = format.required().unwrap();
        (0..length)
            .map(|index| ((index * 37 + (index / stride as usize) * 11) % 256) as u8)
            .collect()
    }

    // A common 4K to 1080p fit. The full fixed-point box filter is an exact
    // reference, including half-column chroma, odd crop rows and turned output.
    #[test]
    fn half_size_matches_box_filter_without_full_width_scratch() {
        let mut converter = Converter::default();
        for (layout, stride) in [
            (Layout::Nv12, 20),
            (Layout::I420, 20),
            (Layout::Yv12, 20),
            (Layout::P010, 40),
            (Layout::Yuy2, 40),
        ] {
            let bytes = patterned(layout, 10, stride);
            for (top, rotation) in [(0, 0), (1, 90), (1, 180), (0, 270)] {
                let format = Format {
                    rows: 10,
                    left: 2,
                    top,
                    rotation,
                    transfer_709: top == 1,
                    ..format(layout, 16, 8, stride)
                };
                let mut actual = Vec::new();
                let size = converter
                    .convert_into(&bytes, &format, (8, 8), &mut actual)
                    .unwrap();
                let turned = matches!(rotation, 90 | 270);
                assert_eq!(size, if turned { (4, 8) } else { (8, 4) });

                let colour = Colour::new((format.matrix, format.full_range, format.transfer_709));
                let mut expected = vec![0; 8 * 4 * 4];
                Geometry::new(&format).convert(
                    &Planes::new(&bytes, &format),
                    &mut Rows::Shrink(&colour.fixed, &mut Shrink::default()),
                    &colour.transfer,
                    &mut Canvas {
                        rgba: &mut expected,
                        rotation,
                        width: 8,
                        height: 4,
                        first_row: 0,
                        row: &mut Vec::new(),
                    },
                    0..4,
                );
                assert_eq!(actual, expected, "{format:?}");
            }
        }
        assert!(
            converter
                .scratch
                .shrinks
                .iter()
                .all(|s| s.luma.capacity() == 0),
            "half-size conversion allocated a full-width luma row"
        );
    }

    /// One converter kept through every case, as a decoder keeps it while sizes, layouts and
    /// colour change, must convert each frame as a new one does.
    #[test]
    fn the_fast_converter_matches_the_sample_by_sample_reference() {
        let mut kept = Converter::default();
        let cases = [
            (Layout::Nv12, 1),
            (Layout::I420, 1),
            (Layout::Yv12, 1),
            (Layout::P010, 2),
            (Layout::Yuy2, 2),
        ];
        let mut compared = 0;
        for (layout, bytes_per_column) in cases {
            for (width, height, left, top, bound) in [
                (16, 8, 0, 0, (16, 8)),
                (17, 9, 1, 1, (40, 40)),
                (17, 9, 1, 1, (5, 7)),
                (30, 20, 2, 0, (13, 6)),
                (24, 12, 0, 2, (7, 3)),
                (9, 30, 0, 0, (1, 1)),
            ] {
                let stride = (left + width + 3) / 2 * 2 * bytes_per_column;
                let rows = top + height + 1;
                let bytes = patterned(layout, rows, stride);
                for rotation in [0, 90, 180, 270] {
                    for (matrix, full_range, transfer_709) in [
                        (Matrix::Bt601, true, false),
                        (Matrix::Bt709, false, true),
                        (Matrix::Bt709, true, false),
                        (Matrix::Bt601, false, true),
                    ] {
                        let format = Format {
                            layout,
                            rows,
                            stride,
                            left,
                            top,
                            width,
                            height,
                            matrix,
                            full_range,
                            transfer_709,
                            rotation,
                        };
                        let fast = convert(&bytes, &format, bound).unwrap();
                        let mut rgba = Vec::new();
                        let size = kept
                            .convert_into(&bytes, &format, bound, &mut rgba)
                            .unwrap();
                        assert_eq!(size, (fast.width, fast.height));
                        assert!(
                            rgba == fast.rgba,
                            "{format:?} within {bound:?}: kept converter"
                        );
                        let slow = reference(&bytes, &format, bound);
                        assert_eq!((fast.width, fast.height), (slow.width, slow.height));
                        let worst = fast
                            .rgba
                            .iter()
                            .zip(&slow.rgba)
                            .map(|(fast, slow)| fast.abs_diff(*slow))
                            .max()
                            .unwrap();
                        // One step before the transfer curve, which is steepest near black
                        // (a step of 1 there becomes up to 4 in sRGB).
                        let allowed = if transfer_709 { 4 } else { 1 };
                        assert!(
                            worst <= allowed,
                            "{format:?} within {bound:?}: off by {worst}"
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert_eq!(compared, 5 * 6 * 4 * 4);
    }

    /// A large upright frame converted in bands on several threads, even bands or not, must
    /// equal the same frame converted whole on one; a turned one stays whole.
    #[test]
    fn large_frames_convert_in_bands_exactly_as_whole() {
        let mut whole = Converter {
            threads: 1,
            ..Converter::default()
        };
        let mut banded = [3, 4].map(|threads| Converter {
            threads,
            ..Converter::default()
        });
        for (layout, bytes_per_column) in [
            (Layout::Nv12, 1),
            (Layout::I420, 1),
            (Layout::P010, 2),
            (Layout::Yuy2, 2),
        ] {
            // Native 1026 x 518 (cropped), and 1100 x 600 shrunk to 1050 x 573.
            for (width, height, left, top, bound) in [
                (1026, 518, 2, 1, (2000, 2000)),
                (1100, 600, 0, 0, (1050, 1050)),
            ] {
                let stride = (left + width + 3) / 2 * 2 * bytes_per_column;
                let rows = top + height + 1;
                let bytes = patterned(layout, rows, stride);
                for rotation in [0, 90] {
                    let format = Format {
                        layout,
                        rows,
                        stride,
                        left,
                        top,
                        width,
                        height,
                        matrix: Matrix::Bt709,
                        full_range: false,
                        transfer_709: true,
                        rotation,
                    };
                    let mut expected = Vec::new();
                    let size = whole
                        .convert_into(&bytes, &format, bound, &mut expected)
                        .unwrap();
                    assert!(size.0 as usize * size.1 as usize >= BAND_PIXELS);
                    for converter in &mut banded {
                        let mut rgba = Vec::new();
                        let banded_size = converter
                            .convert_into(&bytes, &format, bound, &mut rgba)
                            .unwrap();
                        assert_eq!(banded_size, size);
                        assert!(
                            rgba == expected,
                            "{format:?} within {bound:?} in {} bands",
                            converter.threads
                        );
                    }
                }
            }
        }
    }
}
