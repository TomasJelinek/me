//! A small JPEG encoder for decoding measurements and pixel-equivalence tests, so that
//! the fixtures need no encoder dependency: 8-bit YCbCr at 4:4:4 or 4:2:0, baseline or
//! progressive with successive approximation (libjpeg's standard script), optimized
//! Huffman tables, and optional ICC profile and EXIF orientation segments. Speed is not
//! a goal; the DCT is a plain separable float transform.
#![allow(dead_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampling {
    /// Full-resolution chroma.
    S444,
    /// Chroma halved in both directions.
    S420,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub quality: u8,
    pub sampling: Sampling,
    pub progressive: bool,
    /// An ICC profile to embed in one APP2 segment (at most 65,519 bytes).
    pub icc: Option<Vec<u8>>,
    /// An EXIF orientation (1 to 8) to record in an APP1 segment.
    pub orientation: Option<u16>,
}

/// Natural (row-major) index of each zigzag position.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// ITU-T T.81 Annex K tables, natural order.
const LUMA_QUANT: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA_QUANT: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// IJG quality scaling; result in natural order.
fn scaled(table: &[u16; 64], quality: u8) -> [u16; 64] {
    let quality = u32::from(quality.clamp(1, 100));
    let scale = if quality < 50 {
        5000 / quality
    } else {
        200 - quality * 2
    };
    table.map(|value| ((u32::from(value) * scale + 50) / 100).clamp(1, 255) as u16)
}

/// One component's quantized coefficients in zigzag order, on the MCU-padded block grid.
struct Component {
    id: u8,
    h: usize,
    v: usize,
    table: usize,
    /// Blocks per row and rows of the padded grid (interleaved scans).
    padded: (usize, usize),
    /// Blocks per row and rows that a non-interleaved scan covers.
    covered: (usize, usize),
    blocks: Vec<[i16; 64]>,
}

impl Component {
    fn block(&self, x: usize, y: usize) -> &[i16; 64] {
        &self.blocks[y * self.padded.0 + x]
    }
}

pub fn encode(rgb: &[u8], width: u32, height: u32, options: &Options) -> Vec<u8> {
    let (width, height) = (width as usize, height as usize);
    assert_eq!(rgb.len(), width * height * 3);
    let (h_max, v_max) = match options.sampling {
        Sampling::S444 => (1, 1),
        Sampling::S420 => (2, 2),
    };
    let mcus = (width.div_ceil(8 * h_max), height.div_ceil(8 * v_max));
    let quant = [
        scaled(&LUMA_QUANT, options.quality),
        scaled(&CHROMA_QUANT, options.quality),
    ];
    let mut planes = [
        Vec::with_capacity(width * height),
        Vec::with_capacity(width * height),
        Vec::with_capacity(width * height),
    ];
    for pixel in rgb.as_chunks::<3>().0 {
        let (r, g, b) = (
            f32::from(pixel[0]),
            f32::from(pixel[1]),
            f32::from(pixel[2]),
        );
        planes[0].push(0.299 * r + 0.587 * g + 0.114 * b);
        planes[1].push(-0.168_736 * r - 0.331_264 * g + 0.5 * b + 128.0);
        planes[2].push(0.5 * r - 0.418_688 * g - 0.081_312 * b + 128.0);
    }
    let [luma, cb, cr] = planes;
    let chroma = |plane: Vec<f32>| match options.sampling {
        Sampling::S444 => (plane, width, height),
        Sampling::S420 => {
            let (w, h) = (width.div_ceil(2), height.div_ceil(2));
            let mut reduced = Vec::with_capacity(w * h);
            for y in 0..h {
                for x in 0..w {
                    let mut sum = 0.0;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (2 * x + dx).min(width - 1);
                        let sy = (2 * y + dy).min(height - 1);
                        sum += plane[sy * width + sx];
                    }
                    reduced.push(sum / 4.0);
                }
            }
            (reduced, w, h)
        }
    };
    let basis = dct_basis();
    let mut components = Vec::new();
    for (index, (plane, pw, ph)) in [(luma, width, height), chroma(cb), chroma(cr)]
        .into_iter()
        .enumerate()
    {
        let (h, v) = if index == 0 { (h_max, v_max) } else { (1, 1) };
        let table = usize::from(index > 0);
        let padded = (mcus.0 * h, mcus.1 * v);
        let mut blocks = Vec::with_capacity(padded.0 * padded.1);
        for by in 0..padded.1 {
            for bx in 0..padded.0 {
                blocks.push(forward(&plane, pw, ph, bx, by, &quant[table], &basis));
            }
        }
        components.push(Component {
            id: index as u8 + 1,
            h,
            v,
            table,
            padded,
            covered: (pw.div_ceil(8), ph.div_ceil(8)),
            blocks,
        });
    }

    let mut out = vec![0xFF, 0xD8];
    segment(
        &mut out,
        0xE0,
        &[b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0],
    );
    if let Some(orientation) = options.orientation {
        // "Exif\0\0", then a big-endian TIFF structure with one IFD0 entry.
        let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        exif.extend_from_slice(&orientation.to_be_bytes());
        exif.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        segment(&mut out, 0xE1, &exif);
    }
    if let Some(icc) = &options.icc {
        let mut app2 = b"ICC_PROFILE\0\x01\x01".to_vec();
        app2.extend_from_slice(icc);
        segment(&mut out, 0xE2, &app2);
    }
    let mut dqt = Vec::new();
    for (id, table) in quant.iter().enumerate() {
        dqt.push(id as u8);
        dqt.extend(ZIGZAG.iter().map(|&natural| table[natural] as u8));
    }
    segment(&mut out, 0xDB, &dqt);
    let mut sof = vec![8];
    sof.extend_from_slice(&(height as u16).to_be_bytes());
    sof.extend_from_slice(&(width as u16).to_be_bytes());
    sof.push(3);
    for component in &components {
        sof.extend_from_slice(&[
            component.id,
            ((component.h << 4) | component.v) as u8,
            component.table as u8,
        ]);
    }
    segment(
        &mut out,
        if options.progressive { 0xC2 } else { 0xC0 },
        &sof,
    );
    let scans: Vec<Scan> = if options.progressive {
        let all = vec![0, 1, 2];
        vec![
            Scan::new(all.clone(), 0, 0, 0, 1),
            Scan::new(vec![0], 1, 5, 0, 2),
            Scan::new(vec![2], 1, 63, 0, 1),
            Scan::new(vec![1], 1, 63, 0, 1),
            Scan::new(vec![0], 6, 63, 0, 2),
            Scan::new(vec![0], 1, 63, 2, 1),
            Scan::new(all, 0, 0, 1, 0),
            Scan::new(vec![2], 1, 63, 1, 0),
            Scan::new(vec![1], 1, 63, 1, 0),
            Scan::new(vec![0], 1, 63, 1, 0),
        ]
    } else {
        vec![Scan::new(vec![0, 1, 2], 0, 63, 0, 0)]
    };
    for scan in &scans {
        let mut counter = Entropy::counting();
        scan.run(&components, mcus, &mut counter);
        let mut writer = Entropy::writing(&counter);
        let mut dht = Vec::new();
        for (class, tables) in [(0u8, &writer.dc), (1u8, &writer.ac)] {
            for (id, table) in tables.iter().enumerate() {
                if let Some(table) = table {
                    dht.push((class << 4) | id as u8);
                    dht.extend_from_slice(&table.bits);
                    dht.extend_from_slice(&table.values);
                }
            }
        }
        if !dht.is_empty() {
            segment(&mut out, 0xC4, &dht);
        }
        let mut sos = vec![scan.components.len() as u8];
        for &index in &scan.components {
            let table = components[index].table as u8;
            sos.extend_from_slice(&[components[index].id, (table << 4) | table]);
        }
        sos.extend_from_slice(&[scan.ss as u8, scan.se as u8, (scan.ah << 4) | scan.al]);
        segment(&mut out, 0xDA, &sos);
        scan.run(&components, mcus, &mut writer);
        out.extend_from_slice(&writer.finish());
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&(data.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(data);
}

/// `basis[u * 8 + x] = C(u) / 2 * cos((2x + 1) u pi / 16)`.
fn dct_basis() -> [f32; 64] {
    let mut basis = [0.0; 64];
    for u in 0..8 {
        let scale = if u == 0 {
            std::f32::consts::FRAC_1_SQRT_2
        } else {
            1.0
        } / 2.0;
        for x in 0..8 {
            basis[u * 8 + x] =
                scale * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos();
        }
    }
    basis
}

fn forward(
    plane: &[f32],
    width: usize,
    height: usize,
    bx: usize,
    by: usize,
    quant: &[u16; 64],
    basis: &[f32; 64],
) -> [i16; 64] {
    let mut samples = [0.0f32; 64];
    for y in 0..8 {
        let sy = (by * 8 + y).min(height - 1);
        for x in 0..8 {
            let sx = (bx * 8 + x).min(width - 1);
            samples[y * 8 + x] = plane[sy * width + sx] - 128.0;
        }
    }
    let mut rows = [0.0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            rows[y * 8 + u] = (0..8).map(|x| basis[u * 8 + x] * samples[y * 8 + x]).sum();
        }
    }
    let mut block = [0i16; 64];
    for (position, &natural) in ZIGZAG.iter().enumerate() {
        let (v, u) = (natural / 8, natural % 8);
        let value: f32 = (0..8).map(|y| basis[v * 8 + y] * rows[y * 8 + u]).sum();
        block[position] = (value / f32::from(quant[natural])).round() as i16;
    }
    block
}

struct Scan {
    components: Vec<usize>,
    ss: usize,
    se: usize,
    ah: u8,
    al: u8,
}

impl Scan {
    fn new(components: Vec<usize>, ss: usize, se: usize, ah: u8, al: u8) -> Self {
        Self {
            components,
            ss,
            se,
            ah,
            al,
        }
    }

    fn run(&self, components: &[Component], mcus: (usize, usize), entropy: &mut Entropy) {
        entropy.reset();
        if self.components.len() > 1 {
            // Interleaved: every component's blocks of one MCU in turn.
            for my in 0..mcus.1 {
                for mx in 0..mcus.0 {
                    for &index in &self.components {
                        let component = &components[index];
                        for y in 0..component.v {
                            for x in 0..component.h {
                                let block =
                                    component.block(mx * component.h + x, my * component.v + y);
                                self.block(index, component.table, block, entropy);
                            }
                        }
                    }
                }
            }
        } else {
            let index = self.components[0];
            let component = &components[index];
            entropy.table = component.table;
            for y in 0..component.covered.1 {
                for x in 0..component.covered.0 {
                    self.block(index, component.table, component.block(x, y), entropy);
                }
            }
        }
        entropy.flush_eobrun();
    }

    fn block(&self, index: usize, table: usize, block: &[i16; 64], entropy: &mut Entropy) {
        match (self.ss, self.ah) {
            (0, 0) => {
                let dc = i32::from(block[0]) >> self.al;
                let diff = dc - entropy.predictions[index];
                entropy.predictions[index] = dc;
                let (size, bits) = magnitude(diff);
                entropy.dc_symbol(table, size as u8);
                entropy.bits(bits, size);
                if self.se > 0 {
                    baseline_ac(block, table, entropy);
                }
            }
            (0, _) => entropy.bits(u32::from((block[0] >> self.al) as u16 & 1), 1),
            (_, 0) => self.ac_first(block, entropy),
            _ => self.ac_refine(block, entropy),
        }
    }

    fn ac_first(&self, block: &[i16; 64], entropy: &mut Entropy) {
        let mut run = 0;
        for &value in &block[self.ss..=self.se] {
            let value = i32::from(value);
            let magnitude_value = value.abs() >> self.al;
            if magnitude_value == 0 {
                run += 1;
                continue;
            }
            entropy.flush_eobrun();
            while run > 15 {
                entropy.ac_symbol(entropy.table, 0xF0);
                run -= 16;
            }
            let size = 32 - magnitude_value.leading_zeros();
            let bits = if value < 0 {
                !magnitude_value as u32
            } else {
                magnitude_value as u32
            };
            entropy.ac_symbol(entropy.table, ((run << 4) | size) as u8);
            entropy.bits(bits, size);
            run = 0;
        }
        if run > 0 {
            entropy.eobrun += 1;
            if entropy.eobrun == 0x7FFF {
                entropy.flush_eobrun();
            }
        }
    }

    fn ac_refine(&self, block: &[i16; 64], entropy: &mut Entropy) {
        let mut absolute = [0i32; 64];
        let mut last_new = 0;
        for k in self.ss..=self.se {
            absolute[k] = i32::from(block[k]).abs() >> self.al;
            if absolute[k] == 1 {
                last_new = k;
            }
        }
        let mut run = 0u32;
        let mut pending: Vec<u8> = Vec::new();
        for k in self.ss..=self.se {
            let value = absolute[k];
            if value == 0 {
                run += 1;
                continue;
            }
            while run > 15 && k <= last_new {
                entropy.flush_eobrun();
                entropy.ac_symbol(entropy.table, 0xF0);
                run -= 16;
                entropy.raw_bits(&pending);
                pending.clear();
            }
            if value > 1 {
                pending.push((value & 1) as u8);
                continue;
            }
            entropy.flush_eobrun();
            entropy.ac_symbol(entropy.table, ((run << 4) | 1) as u8);
            entropy.bits(u32::from(block[k] > 0), 1);
            entropy.raw_bits(&pending);
            pending.clear();
            run = 0;
        }
        if run > 0 || !pending.is_empty() {
            entropy.eobrun += 1;
            entropy.correction.extend_from_slice(&pending);
            if entropy.eobrun == 0x7FFF || entropy.correction.len() > 1000 - 64 + 1 {
                entropy.flush_eobrun();
            }
        }
    }
}

fn baseline_ac(block: &[i16; 64], table: usize, entropy: &mut Entropy) {
    let mut run = 0;
    for &value in &block[1..] {
        if value == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            entropy.ac_symbol(table, 0xF0);
            run -= 16;
        }
        let (size, bits) = magnitude(i32::from(value));
        entropy.ac_symbol(table, ((run << 4) | size) as u8);
        entropy.bits(bits, size);
        run = 0;
    }
    if run > 0 {
        entropy.ac_symbol(table, 0x00);
    }
}

/// The JPEG size category of `value` and its appended bits.
fn magnitude(value: i32) -> (u32, u32) {
    let size = 32 - value.unsigned_abs().leading_zeros();
    let bits = if value < 0 { value - 1 } else { value } as u32;
    (size, bits & ((1u32 << size) - 1))
}

struct Table {
    bits: [u8; 16],
    values: Vec<u8>,
    codes: Vec<(u16, u8)>,
}

/// Counts symbols on the first pass, writes the scan on the second.
struct Entropy {
    counting: bool,
    dc_counts: [[u64; 257]; 2],
    ac_counts: [[u64; 257]; 2],
    dc: [Option<Table>; 2],
    ac: [Option<Table>; 2],
    predictions: [i32; 3],
    /// The AC table of a progressive AC scan's component.
    table: usize,
    eobrun: u32,
    correction: Vec<u8>,
    buffer: u64,
    filled: u32,
    out: Vec<u8>,
}

impl Entropy {
    fn counting() -> Self {
        Self {
            counting: true,
            dc_counts: [[0; 257]; 2],
            ac_counts: [[0; 257]; 2],
            dc: [None, None],
            ac: [None, None],
            predictions: [0; 3],
            table: 0,
            eobrun: 0,
            correction: Vec::new(),
            buffer: 0,
            filled: 0,
            out: Vec::new(),
        }
    }

    fn writing(counts: &Entropy) -> Self {
        let mut writer = Self::counting();
        writer.counting = false;
        for id in 0..2 {
            writer.dc[id] = optimal(&counts.dc_counts[id]);
            writer.ac[id] = optimal(&counts.ac_counts[id]);
        }
        writer
    }

    fn reset(&mut self) {
        self.predictions = [0; 3];
        self.eobrun = 0;
        self.correction.clear();
    }

    fn dc_symbol(&mut self, table: usize, symbol: u8) {
        if self.counting {
            self.dc_counts[table][usize::from(symbol)] += 1;
        } else {
            let (code, length) =
                self.dc[table].as_ref().expect("counted").codes[usize::from(symbol)];
            self.bits(u32::from(code), u32::from(length));
        }
    }

    fn ac_symbol(&mut self, table: usize, symbol: u8) {
        if self.counting {
            self.ac_counts[table][usize::from(symbol)] += 1;
        } else {
            let (code, length) =
                self.ac[table].as_ref().expect("counted").codes[usize::from(symbol)];
            self.bits(u32::from(code), u32::from(length));
        }
    }

    fn flush_eobrun(&mut self) {
        if self.eobrun > 0 {
            let size = 31 - self.eobrun.leading_zeros();
            self.ac_symbol(self.table, (size << 4) as u8);
            self.bits(self.eobrun, size);
            self.eobrun = 0;
            let correction = std::mem::take(&mut self.correction);
            self.raw_bits(&correction);
        }
    }

    fn raw_bits(&mut self, bits: &[u8]) {
        for &bit in bits {
            self.bits(u32::from(bit), 1);
        }
    }

    fn bits(&mut self, value: u32, length: u32) {
        if self.counting || length == 0 {
            return;
        }
        self.buffer = (self.buffer << length) | u64::from(value & ((1u32 << length) - 1));
        self.filled += length;
        while self.filled >= 8 {
            self.filled -= 8;
            let byte = (self.buffer >> self.filled) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0);
            }
        }
    }

    fn finish(&mut self) -> Vec<u8> {
        if self.filled > 0 {
            let pad = 8 - self.filled;
            self.bits((1 << pad) - 1, pad);
        }
        std::mem::take(&mut self.out)
    }
}

/// ITU-T T.81 Annex K.2 code lengths, limited to 16 bits, with one reserved code point so
/// that no code is all ones; `None` without symbols.
fn optimal(counts: &[u64; 257]) -> Option<Table> {
    if counts[..256].iter().all(|&count| count == 0) {
        return None;
    }
    let mut frequency = *counts;
    frequency[256] = 1;
    let mut size = [0usize; 257];
    let mut others = [usize::MAX; 257];
    loop {
        let smallest = |skip: usize, frequency: &[u64; 257]| {
            (0..257)
                .filter(|&i| i != skip && frequency[i] > 0)
                .min_by_key(|&i| (frequency[i], std::cmp::Reverse(i)))
        };
        let Some(mut c1) = smallest(usize::MAX, &frequency) else {
            break;
        };
        let Some(mut c2) = smallest(c1, &frequency) else {
            break;
        };
        frequency[c1] += frequency[c2];
        frequency[c2] = 0;
        size[c1] += 1;
        while others[c1] != usize::MAX {
            c1 = others[c1];
            size[c1] += 1;
        }
        others[c1] = c2;
        size[c2] += 1;
        while others[c2] != usize::MAX {
            c2 = others[c2];
            size[c2] += 1;
        }
    }
    let mut bits = [0usize; 33];
    for &length in &size {
        if length > 0 {
            bits[length] += 1;
        }
    }
    for i in (17..=32).rev() {
        while bits[i] > 0 {
            let mut j = i - 2;
            while bits[j] == 0 {
                j -= 1;
            }
            bits[i] -= 2;
            bits[i - 1] += 1;
            bits[j + 1] += 2;
            bits[j] -= 1;
        }
    }
    let mut longest = 16;
    while bits[longest] == 0 {
        longest -= 1;
    }
    bits[longest] -= 1;
    // Symbols ordered by their original code size, then value; lengths per Annex K.
    let mut order: Vec<usize> = (0..256).filter(|&i| size[i] > 0).collect();
    order.sort_by_key(|&i| (size[i], i));
    let mut values = Vec::new();
    let mut table_bits = [0u8; 16];
    let mut remaining = order.into_iter();
    for length in 1..=16 {
        table_bits[length - 1] = bits[length] as u8;
        for _ in 0..bits[length] {
            values.push(remaining.next().expect("one value per code") as u8);
        }
    }
    let mut codes = vec![(0u16, 0u8); 256];
    let mut code = 0u32;
    let mut next = 0;
    for length in 1..=16u8 {
        for _ in 0..table_bits[usize::from(length) - 1] {
            codes[usize::from(values[next])] = (code as u16, length);
            next += 1;
            code += 1;
        }
        code <<= 1;
    }
    Some(Table {
        bits: table_bits,
        values,
        codes,
    })
}
