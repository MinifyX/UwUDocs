//! Scanned pages as pictures: faint scans made readable, and photos lying on the scanner cut out
//! and stood upright. Runs as its own process (`uwudocs-server picture …`, stdin to stdout,
//! memory-limited like the OCR programs), so a picture that makes this panic only ends that run.
//! No learning beyond the small face detector: background, contrast and sharpness are plain
//! arithmetic.

use std::io::{Read, Write};

/// An RGB picture, 3 bytes a pixel, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// Width, height, channels (1 or 3) and pixels of a binary PNM (P5 gray or P6 colour, 8 bits),
/// as pdftoppm writes them.
pub fn pnm(b: &[u8]) -> Option<(usize, usize, usize, &[u8])> {
    let channels = match b.get(..2)? {
        b"P5" => 1,
        b"P6" => 3,
        _ => return None,
    };
    let mut fields = Vec::new();
    let mut i = 2;
    while fields.len() < 3 {
        while b.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        if b[i] == b'#' {
            while *b.get(i)? != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while b.get(i)?.is_ascii_digit() {
            i += 1;
        }
        fields.push(std::str::from_utf8(&b[start..i]).ok()?.parse::<usize>().ok()?);
    }
    let (w, h, max) = (fields[0], fields[1], fields[2]);
    if max != 255 || w < 3 || h < 3 {
        return None;
    }
    let px = b.get(i + 1..i + 1 + w.checked_mul(h)?.checked_mul(channels)?)?;
    Some((w, h, channels, px))
}

impl Rgb {
    pub fn from_pnm(b: &[u8]) -> Option<Rgb> {
        let (w, h, c, px) = pnm(b)?;
        let px = if c == 3 { px.to_vec() } else { px.iter().flat_map(|&v| [v, v, v]).collect() };
        Some(Rgb { w, h, px })
    }

    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.w + x) * 3;
        [self.px[i], self.px[i + 1], self.px[i + 2]]
    }

    pub fn luma(&self) -> Vec<u8> {
        self.px.as_chunks::<3>().0.iter().map(|p| luma(p[0], p[1], p[2])).collect()
    }

    pub fn crop(&self, b: &Area) -> Rgb {
        let mut px = Vec::with_capacity(b.w * b.h * 3);
        for y in b.y..b.y + b.h {
            let row = (y * self.w + b.x) * 3;
            px.extend_from_slice(&self.px[row..row + b.w * 3]);
        }
        Rgb { w: b.w, h: b.h, px }
    }

    /// Turned clockwise by 90, 180 or 270 degrees.
    pub fn turned(&self, deg: u16) -> Rgb {
        let (w, h) = if deg % 180 == 90 { (self.h, self.w) } else { (self.w, self.h) };
        let mut px = vec![0; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                // Where the new pixel (x, y) was before turning.
                let (sx, sy) = match deg {
                    90 => (y, self.h - 1 - x),
                    180 => (self.w - 1 - x, self.h - 1 - y),
                    270 => (self.w - 1 - y, x),
                    _ => (x, y),
                };
                px[(y * w + x) * 3..][..3].copy_from_slice(&self.at(sx, sy));
            }
        }
        Rgb { w, h, px }
    }

    /// Smaller by a whole factor (mean of each square), so the long side is at most `max`.
    pub fn shrunk(&self, max: usize) -> Rgb {
        let f = self.w.max(self.h).div_ceil(max).max(1);
        let (w, h) = (self.w / f, self.h / f);
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for dy in 0..f {
                    for dx in 0..f {
                        let p = self.at(x * f + dx, y * f + dy);
                        (0..3).for_each(|c| sum[c] += u32::from(p[c]));
                    }
                }
                px.extend(sum.map(|s| (s / (f * f) as u32) as u8));
            }
        }
        Rgb { w, h, px }
    }

    pub fn jpeg(&self) -> anyhow::Result<Vec<u8>> {
        let mut out = Vec::new();
        let enc = jpeg_encoder::Encoder::new(&mut out, 88);
        enc.encode(&self.px, u16::try_from(self.w)?, u16::try_from(self.h)?, jpeg_encoder::ColorType::Rgb)?;
        Ok(out)
    }

    pub fn pgm(&self) -> Vec<u8> {
        let mut out = format!("P5\n{} {}\n255\n", self.w, self.h).into_bytes();
        out.extend(self.luma());
        out
    }
}

fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000) as u8
}

/// The value below which `q` of the values lie.
fn percentile(values: &[u8], q: f64) -> u8 {
    let mut hist = [0usize; 256];
    values.iter().for_each(|&v| hist[usize::from(v)] += 1);
    let want = (q * values.len() as f64).ceil() as usize;
    let mut seen = 0;
    hist.iter()
        .position(|&c| {
            seen += c;
            seen >= want.max(1)
        })
        .unwrap_or(255) as u8
}

/// A faint, grey or unevenly lit scan made readable: the paper evened out to white, the ink
/// pulled dark, edges sharpened a little. Colour stays.
pub fn enhance(img: &Rgb) -> Rgb {
    const BLOCK: usize = 32;
    let (w, h) = (img.w, img.h);
    let y = img.luma();
    // The paper's brightness per block (its bright end: ink is dark), smoothed over neighbours.
    let (bw, bh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let mut blocks = vec![0f32; bw * bh];
    let mut cell = Vec::with_capacity(BLOCK * BLOCK);
    for by in 0..bh {
        for bx in 0..bw {
            cell.clear();
            for yy in by * BLOCK..((by + 1) * BLOCK).min(h) {
                cell.extend_from_slice(&y[yy * w + bx * BLOCK..yy * w + ((bx + 1) * BLOCK).min(w)]);
            }
            blocks[by * bw + bx] = f32::from(percentile(&cell, 0.9));
        }
    }
    let smooth: Vec<f32> = (0..bw * bh)
        .map(|i| {
            let (bx, by) = ((i % bw) as isize, (i / bw) as isize);
            let mut s = Vec::with_capacity(9);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (x, y) = (bx + dx, by + dy);
                    if x >= 0 && y >= 0 && (x as usize) < bw && (y as usize) < bh {
                        s.push(blocks[y as usize * bw + x as usize]);
                    }
                }
            }
            s.iter().sum::<f32>() / s.len() as f32
        })
        .collect();
    let paper = |x: usize, yy: usize| -> f32 {
        // Bilinear between block centres.
        let fx = ((x as f32 + 0.5) / BLOCK as f32 - 0.5).clamp(0.0, (bw - 1) as f32);
        let fy = ((yy as f32 + 0.5) / BLOCK as f32 - 0.5).clamp(0.0, (bh - 1) as f32);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(bw - 1), (y0 + 1).min(bh - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let row = |r: usize| smooth[r * bw + x0] * (1.0 - tx) + smooth[r * bw + x1] * tx;
        (row(y0) * (1.0 - ty) + row(y1) * ty).max(40.0)
    };
    let mut flat = vec![0u8; w * h * 3];
    for yy in 0..h {
        for x in 0..w {
            let k = 255.0 / paper(x, yy);
            for c in 0..3 {
                let i = (yy * w + x) * 3 + c;
                flat[i] = (f32::from(img.px[i]) * k).min(255.0) as u8;
            }
        }
    }
    // Tinted paper (yellowed, a colour cast): each channel's paper to white.
    for c in 0..3 {
        let channel: Vec<u8> = flat.iter().skip(c).step_by(3).copied().collect();
        let paper = f32::from(percentile(&channel, 0.6)).max(1.0);
        let gain = (250.0 / paper).clamp(1.0, 1.5);
        flat.iter_mut().skip(c).step_by(3).for_each(|v| *v = (f32::from(*v) * gain).min(255.0) as u8);
    }
    // Levels: the darkest ink to black, near-white to white, mid-tones darker (faint strokes).
    let fy: Vec<u8> = flat.as_chunks::<3>().0.iter().map(|p| luma(p[0], p[1], p[2])).collect();
    let ink = f32::from(percentile(&fy, 0.002)).min(160.0);
    let white = 235.0;
    let mut map = [0u8; 256];
    for (v, m) in map.iter_mut().enumerate() {
        let t = ((v as f32 - ink) / (white - ink)).clamp(0.0, 1.0);
        *m = (255.0 * t.powf(1.4)).round() as u8;
    }
    let mut out: Vec<u8> = flat.iter().map(|&v| map[usize::from(v)]).collect();
    // Unsharp mask on brightness: the same lift for all three channels keeps the colour.
    let ly: Vec<u8> = out.as_chunks::<3>().0.iter().map(|p| luma(p[0], p[1], p[2])).collect();
    for yy in 1..h - 1 {
        for x in 1..w - 1 {
            let mut s = 0u32;
            for dy in 0..3 {
                for dx in 0..3 {
                    s += u32::from(ly[(yy + dy - 1) * w + x + dx - 1]);
                }
            }
            let lift = 0.6 * (f32::from(ly[yy * w + x]) - s as f32 / 9.0);
            for c in 0..3 {
                let i = (yy * w + x) * 3 + c;
                out[i] = (f32::from(out[i]) + lift).clamp(0.0, 255.0) as u8;
            }
        }
    }
    Rgb { w, h, px: out }
}

/// A scanner streak: rows `start..end` across the page, or columns when `vertical`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Streak {
    pub vertical: bool,
    pub start: usize,
    pub end: usize,
}

/// More streaks than this on one page are a pattern (lined paper, a grid), not dirt.
const MAX_STREAKS: usize = 6;
/// Thickest streak in pixels, also how far above and below a line its surroundings are looked
/// at: 4 at 100 dpi, 7 on an A4 page drawn 3500 pixels high (about 0.6 mm).
fn thickest(w: usize, h: usize) -> usize {
    (w.max(h) / 500).max(4)
}

/// Brightness and colourfulness (brightest minus darkest channel) of every pixel.
struct Plane {
    w: usize,
    h: usize,
    reach: usize,
    l: Vec<u8>,
    c: Vec<u8>,
}

impl Plane {
    fn of(img: &Rgb) -> Plane {
        let (l, c) = img
            .px
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| (luma(p[0], p[1], p[2]), p.iter().max().unwrap_or(&0) - p.iter().min().unwrap_or(&0)))
            .unzip();
        Plane { w: img.w, h: img.h, reach: thickest(img.w, img.h), l, c }
    }

    /// Columns as rows: vertical streaks are found like horizontal ones.
    fn transposed(&self) -> Plane {
        let mut t =
            Plane { w: self.h, h: self.w, reach: self.reach, l: vec![0; self.l.len()], c: vec![0; self.c.len()] };
        for y in 0..self.h {
            for x in 0..self.w {
                t.l[x * self.h + y] = self.l[y * self.w + x];
                t.c[x * self.h + y] = self.c[y * self.w + x];
            }
        }
        t
    }

    fn ink(&self, i: usize, paper: u8, tint: u8) -> bool {
        u16::from(self.l[i]) + 60 < u16::from(paper) || u16::from(self.c[i]) > u16::from(tint) + 60
    }

    fn paper(&self, x: usize, y: usize, paper: u8, tint: u8) -> bool {
        let i = y * self.w + x;
        u16::from(self.l[i]) + 20 >= u16::from(paper) && u16::from(self.c[i]) <= u16::from(tint) + 20
    }

    /// Part of a thin line across (darker or more colourful than a little above or below it), or
    /// ink, under which a line cannot be told apart. `y` at least `reach` from the top and bottom.
    fn line(&self, x: usize, y: usize, paper: u8, tint: u8) -> bool {
        let (i, up, down) = (y * self.w + x, (y - self.reach) * self.w + x, (y + self.reach) * self.w + x);
        let lighter = self.l[up].max(self.l[down]);
        let greyer = self.c[up].min(self.c[down]);
        self.ink(i, paper, tint)
            || u16::from(self.l[i]) + 20 <= u16::from(lighter)
            || u16::from(self.c[i]) >= u16::from(greyer) + 25
    }

    /// Bands of rows (start, end) with a thin line across nearly the whole width, away from the
    /// outermost hundredth of the page (where scans have dark borders).
    fn candidates(&self, paper: u8, tint: u8) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let m = w / 100;
        let (lo, hi) = ((h / 100).max(self.reach), h - (h / 100).max(self.reach + 3));
        let along = w - 2 * m;
        let row = |y: usize| {
            (lo..hi).contains(&y) && (m..w - m).filter(|&x| self.line(x, y, paper, tint)).count() * 10 >= along * 6
        };
        let mut out = Vec::new();
        let mut y = lo;
        while y < hi {
            if !row(y) {
                y += 1;
                continue;
            }
            let start = y;
            while y < hi && row(y) {
                y += 1;
            }
            let across = (m..w - m).filter(|&x| (start..y).any(|yy| self.line(x, yy, paper, tint))).count();
            if y - start <= self.reach && across * 10 >= along * 9 {
                out.push((start, y));
            }
        }
        out
    }

    /// The band runs with paper above and below it through both empty margins (left and right of
    /// `content`, the columns holding ink) up to the page's edges.
    fn through_margins(&self, (y0, y1): (usize, usize), content: Option<(usize, usize)>, paper: u8, tint: u8) -> bool {
        let (w, off) = (self.w, self.reach / 2);
        let clean = |x: usize| {
            (y0..y1).any(|y| self.line(x, y, paper, tint))
                && self.paper(x, y0 - off - 1, paper, tint)
                && self.paper(x, y1 + off, paper, tint)
        };
        let mostly = |a: usize, b: usize| b > a && (a..b).filter(|&x| clean(x)).count() * 10 >= (b - a) * 8;
        // The strip next to the edge: a line printed up to 2 mm before the paper's edge misses it.
        let (edge, strip, gap, least) = (w / 200, w / 100, w / 200, w * 3 / 200);
        let (left, right) = content.map_or((w / 2, w / 2), |(a, b)| (a.saturating_sub(gap), (b + gap).min(w)));
        left >= edge + least
            && right + least + edge <= w
            && mostly(edge, edge + strip)
            && mostly(w - edge - strip, w - edge)
            && mostly(edge, left)
            && mostly(right, w - edge)
    }

    /// Ink close above and below the band within `content`: it crosses text or runs between its
    /// lines. A rule or bar in the letterhead or footer, or anything in a blank stretch, has
    /// none on at least one side and stays (cleaning there gains little, losing a real line much).
    fn amid_text(&self, (y0, y1): (usize, usize), content: Option<(usize, usize)>, paper: u8, tint: u8) -> bool {
        let Some((a, b)) = content else { return false };
        let (near, off) = ((self.w.max(self.h) * 3 / 200).max(8), self.reach / 2);
        let inked = |ys: std::ops::Range<usize>| {
            let n = ys
                .flat_map(|y| (a..b).map(move |x| (x, y)))
                .filter(|&(x, y)| self.ink(y * self.w + x, paper, tint))
                .count();
            n * 50 >= b - a
        };
        // Not the pixel or two the scan blurred the band into (see `through_margins`).
        inked(y0.saturating_sub(off + 1 + near)..y0 - off) && inked(y1 + off..(y1 + off + near).min(self.h))
    }
}

/// Where most of the ink lies along one axis (from the 0.5 % to the 99.5 % point of its mass):
/// a punched hole or a speck in the margin does not widen it. `None` for no ink.
fn extent(mass: &[u32]) -> Option<(usize, usize)> {
    let total: u64 = mass.iter().map(|&m| u64::from(m)).sum();
    if total == 0 {
        return None;
    }
    let at = |q: u64| {
        let mut seen = 0;
        mass.iter().position(|&m| {
            seen += u64::from(m);
            seen * 1000 > total * q
        })
    };
    Some((at(5)?, at(995)?))
}

/// Scanner streaks: lines 1–4 pixels thick across the whole page (or down it), from dust or dirt
/// on the scanner's glass. A printed line (a table, an underline, a signature line, a rule under
/// the letterhead) ends where the text ends, at the latest where the printer stops a few
/// millimetres before the paper's edge; a streak runs on through both empty margins to the edge
/// of the scan. In doubt, none.
pub fn find_streaks(img: &Rgb) -> Vec<Streak> {
    if img.w < 200 || img.h < 200 {
        return Vec::new();
    }
    let flat = Plane::of(img);
    let (paper, tint) = (percentile(&flat.l, 0.9), percentile(&flat.c, 0.5));
    let tall = flat.transposed();
    let across = flat.candidates(paper, tint);
    let down = tall.candidates(paper, tint);
    // Where the ink lies, without the lines found.
    let (w, h) = (flat.w, flat.h);
    let mut skip_row = vec![false; h];
    let mut skip_col = vec![false; w];
    for (skip, bands) in [(&mut skip_row, &across), (&mut skip_col, &down)] {
        let n = skip.len();
        for &(a, b) in bands {
            skip[a.saturating_sub(flat.reach)..(b + flat.reach).min(n)].fill(true);
        }
    }
    let (mut cols, mut rows) = (vec![0u32; w], vec![0u32; h]);
    for y in (0..h).filter(|&y| !skip_row[y]) {
        for x in (0..w).filter(|&x| !skip_col[x]) {
            if flat.ink(y * w + x, paper, tint) {
                cols[x] += 1;
                rows[y] += 1;
            }
        }
    }
    let (wide, high) = (extent(&cols), extent(&rows));
    let across: Vec<_> = across.into_iter().filter(|&b| flat.through_margins(b, wide, paper, tint)).collect();
    let down: Vec<_> = down.into_iter().filter(|&b| tall.through_margins(b, high, paper, tint)).collect();
    if across.len() + down.len() > MAX_STREAKS {
        return Vec::new();
    }
    let across = across.into_iter().filter(|&b| flat.amid_text(b, wide, paper, tint));
    let down = down.into_iter().filter(|&b| tall.amid_text(b, high, paper, tint));
    across
        .map(|(start, end)| Streak { vertical: false, start, end })
        .chain(down.map(|(start, end)| Streak { vertical: true, start, end }))
        .collect()
}

/// The streaks wiped out, with the pixel or two beside them the scan blurred: each pixel in
/// between from the ones just outside, so paper stays paper and a letter it crossed stays whole.
/// Nothing else changes.
pub fn remove_streaks(img: &mut Rgb, streaks: &[Streak]) {
    let (w, blur) = (img.w, thickest(img.w, img.h).div_ceil(4));
    for s in streaks {
        let (along, a, b) = (if s.vertical { img.h } else { img.w }, s.start - blur - 1, s.end + blur);
        for i in 0..along {
            let at = |k: usize| if s.vertical { (i * w + k) * 3 } else { (k * w + i) * 3 };
            let (pa, pb) = (at(a), at(b));
            for k in a + 1..b {
                let t = (k - a) as f32 / (b - a) as f32;
                for c in 0..3 {
                    let v = f32::from(img.px[pa + c]) * (1.0 - t) + f32::from(img.px[pb + c]) * t;
                    img.px[at(k) + c] = v.round() as u8;
                }
            }
        }
    }
}

/// A rectangle in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// Prints and pictures on the page: solid areas that are not paper. Text is too thin to stay
/// after the opening step; an ID card or a logo is too small. Largest first.
pub fn find_photos(img: &Rgb) -> Vec<Area> {
    let small = img.shrunk(600);
    let (w, h) = (small.w, small.h);
    let f = img.w as f32 / w as f32;
    // Not paper: darker than paper or coloured.
    let mut mask: Vec<bool> = small
        .px
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| {
            let (hi, lo) = (p.iter().max().copied().unwrap_or(0), p.iter().min().copied().unwrap_or(0));
            luma(p[0], p[1], p[2]) < 215 || hi - lo > 40
        })
        .collect();
    // Opening (erode, then dilate) removes text and specks; closing fills light parts of a photo.
    let step = |m: &[bool], grow: bool, r: isize| -> Vec<bool> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as isize, (i / w) as isize);
                let mut any = false;
                let mut all = true;
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (xx, yy) = (x + dx, y + dy);
                        let v = xx >= 0
                            && yy >= 0
                            && xx < w as isize
                            && yy < h as isize
                            && m[yy as usize * w + xx as usize];
                        any |= v;
                        all &= v;
                    }
                }
                if grow { any } else { all }
            })
            .collect()
    };
    let raw = mask.clone();
    mask = step(&mask, false, 2);
    mask = step(&mask, true, 2);
    mask = step(&mask, true, 4);
    mask = step(&mask, false, 4);
    // Connected areas, with their box.
    let mut seen = vec![false; w * h];
    let mut found = Vec::new();
    for start in 0..w * h {
        if !mask[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1, mut count) = (w, h, 0, 0, 0usize);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            count += 1;
            let mut push = |j: usize| {
                if mask[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
        let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
        let fill = count as f32 / (bw * bh) as f32;
        if fill > 0.4 {
            for (x, y, bw, bh) in cut(&raw, w, (x0, y0, bw, bh)) {
                if bw * bh * 100 >= w * h * 2 && bw.min(bh) * 6 > bw.max(bh) {
                    found.push((bw * bh, x, y, bw, bh));
                }
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
        .into_iter()
        .map(|(_, x, y, bw, bh)| {
            // Back to full size, a little inside the edge: no paper border in the photo.
            let inset = |v: usize| ((v as f32 * f) as usize).min(img.w.max(img.h));
            let (mut a, mut b) = (inset(x), inset(y));
            let (mut aw, mut bhh) = (inset(bw).min(img.w - a), inset(bh).min(img.h - b));
            let m = aw.min(bhh) / 100;
            a += m;
            b += m;
            aw = aw.saturating_sub(2 * m).max(1);
            bhh = bhh.saturating_sub(2 * m).max(1);
            Area { x: a, y: b, w: aw.min(img.w - a), h: bhh.min(img.h - b) }
        })
        .collect()
}

/// Photos laid side by side: the box cut where a whole column or row inside it is paper.
fn cut(mask: &[bool], w: usize, (x, y, bw, bh): (usize, usize, usize, usize)) -> Vec<(usize, usize, usize, usize)> {
    let ink = |cx: usize, cy: usize| mask[cy * w + cx];
    let col = |cx: usize| (y..y + bh).filter(|&cy| ink(cx, cy)).count() * 50 <= bh;
    let row = |cy: usize| (x..x + bw).filter(|&cx| ink(cx, cy)).count() * 50 <= bw;
    // A paper gap, away from the box's edges.
    let gap = |n: usize, paper: &dyn Fn(usize) -> bool| {
        let mut run = 0;
        for i in 2..n.saturating_sub(2) {
            if paper(i) {
                run += 1;
            } else {
                if run >= 1 {
                    return Some((i - run, i));
                }
                run = 0;
            }
        }
        None
    };
    if let Some((a, b)) = gap(bw, &|i| col(x + i)) {
        let mut out = cut(mask, w, (x, y, a, bh));
        out.extend(cut(mask, w, (x + b, y, bw - b, bh)));
        return out;
    }
    if let Some((a, b)) = gap(bh, &|i| row(y + i)) {
        let mut out = cut(mask, w, (x, y, bw, a));
        out.extend(cut(mask, w, (x, y + b, bw, bh - b)));
        return out;
    }
    vec![(x, y, bw, bh)]
}

/// Detector score of a face that is surely one.
const CLEAR_FACE: f64 = 4.0;
const FACE_MODEL: &[u8] = include_bytes!("../assets/seeta_fd_frontal_v1.0.bin");

/// How far to turn a photo clockwise to stand it upright: where faces are found upright, else
/// where the sky is (much brighter and bluer at one edge), else not at all.
pub fn upright(img: &Rgb) -> u16 {
    let small = img.shrunk(640);
    // Too small for a face (and for the detector's windows).
    if small.w.min(small.h) < 48 {
        return 0;
    }
    let Some(mut detector) = face_detector() else { return 0 };
    let mut best = (0u16, 0f64);
    let mut upright_score = 0.0;
    for deg in [0u16, 90, 180, 270] {
        let t = small.turned(deg);
        let gray = t.luma();
        let faces = detector.detect(&rustface::ImageData::new(&gray, t.w as u32, t.h as u32));
        let score: f64 = faces.iter().map(|f| f.score()).sum();
        if deg == 0 {
            upright_score = score;
        }
        if score > best.1 {
            best = (deg, score);
        }
    }
    if best.1 >= CLEAR_FACE && best.1 > upright_score * 1.5 {
        return best.0;
    }
    if upright_score > 0.0 { 0 } else { sky(&small) }
}

fn face_detector() -> Option<Box<dyn rustface::Detector>> {
    let model = rustface::read_model(std::io::Cursor::new(FACE_MODEL)).ok()?;
    let mut detector = rustface::create_detector_with_model(model);
    detector.set_min_face_size(24);
    detector.set_score_thresh(2.0);
    detector.set_pyramid_scale_factor(0.8);
    detector.set_slide_window_step(4, 4);
    Some(detector)
}

/// The share of the picture (0–1) the largest upright face covers: a photo of a person, not a paper.
pub fn largest_face(img: &Rgb) -> f32 {
    let small = img.shrunk(640);
    if small.w.min(small.h) < 48 {
        return 0.0;
    }
    let Some(mut detector) = face_detector() else { return 0.0 };
    let gray = small.luma();
    let faces = detector.detect(&rustface::ImageData::new(&gray, small.w as u32, small.h as u32));
    let biggest = faces.iter().map(|f| f.bbox().width() as f32 * f.bbox().height() as f32).fold(0.0, f32::max);
    biggest / (small.w * small.h) as f32
}

/// Colour spread below this is a gray picture, also one with an even tint (yellowed paper, film).
const MIN_COLOUR: f32 = 15.0;

/// How much the colours vary, whatever the tint: X-rays, CT, MRI and ultrasound have next to none.
fn colour_spread(img: &Rgb) -> f32 {
    let small = img.shrunk(320);
    let n = (small.w * small.h) as f32;
    let axes = |p: &[u8; 3]| {
        let [r, g, b] = p.map(f32::from);
        [r - g, (r + g) / 2.0 - b]
    };
    let px = small.px.as_chunks::<3>().0;
    let mut mean = [0f32; 2];
    px.iter().map(axes).for_each(|a| (0..2).for_each(|i| mean[i] += a[i] / n));
    let spread: f32 = px.iter().map(axes).map(|a| (0..2).map(|i| (a[i] - mean[i]).powi(2)).sum::<f32>() / n).sum();
    spread.sqrt()
}

/// Surely an everyday photo: in colour and with a clear face. Everything else may be a medical
/// picture (X-ray, CT, endoscopy, a wound), so the person decides whether it leaves UwUDocs.
pub fn everyday(photo: &Rgb) -> bool {
    if colour_spread(photo) < MIN_COLOUR {
        return false;
    }
    let small = photo.shrunk(640);
    if small.w.min(small.h) < 48 {
        return false;
    }
    let Some(mut detector) = face_detector() else { return false };
    let gray = small.luma();
    let faces = detector.detect(&rustface::ImageData::new(&gray, small.w as u32, small.h as u32));
    faces.iter().any(|f| f.score() >= CLEAR_FACE)
}

/// The edge that looks like sky, as the turn that puts it on top.
fn sky(img: &Rgb) -> u16 {
    let strip = |deg: u16| {
        // The top tenth after turning by `deg`.
        let t = img.turned(deg);
        let rows = (t.h / 10).max(1);
        let px = &t.px[..rows * t.w * 3];
        let n = (px.len() / 3) as f32;
        let (mut l, mut blue) = (0f32, 0f32);
        for p in px.as_chunks::<3>().0 {
            l += f32::from(luma(p[0], p[1], p[2]));
            blue += f32::from(p[2]) - f32::from(p[0]);
        }
        (l / n, blue / n)
    };
    let sides: Vec<(u16, (f32, f32))> = [0u16, 90, 180, 270].into_iter().map(|d| (d, strip(d))).collect();
    let (deg, (l, blue)) = sides.iter().copied().max_by(|a, b| a.1.0.total_cmp(&b.1.0)).unwrap_or((0, (0.0, 0.0)));
    let opposite = sides.iter().find(|s| s.0 == (deg + 180) % 360).map_or(255.0, |s| s.1.0);
    if deg != 0 && blue > 15.0 && l - opposite > 50.0 { deg } else { 0 }
}

/// Smaller tilts are not worth touching the page, larger ones are more likely a mistake.
pub const TILT: std::ops::RangeInclusive<f32> = 0.5..=8.0;

/// How far (degrees clockwise) the page has to be turned for its lines to lie level; 0 when they
/// do or when that is not sure. Looks for the slope at which the lower edges of letters, rules and
/// pictures fall into the fewest rows; every part of the page has to agree.
pub fn tilt(img: &Rgb) -> f32 {
    let small = img.shrunk(1200);
    let (w, h, l) = (small.w, small.h, small.luma());
    let (mx, my) = (w / 25, h / 25);
    let mut edges: Vec<(f32, f32)> = Vec::new();
    for y in my..h.saturating_sub(my + 2) {
        for x in mx..w - mx {
            if u16::from(l[y * w + x]) + 50 < u16::from(l[(y + 2) * w + x]) {
                edges.push((x as f32, y as f32));
            }
        }
    }
    if edges.len() < 400 {
        return 0.0;
    }
    // Sharpness of the rows when lines go down by `slope` degrees to the right.
    let sharp = |points: &[(f32, f32)], slope: f32| -> f64 {
        let t = slope.to_radians().tan();
        let mut rows = vec![0u32; h + w];
        for &(x, y) in points {
            let row = (y - (x - w as f32 / 2.0) * t + w as f32 / 2.0) as usize;
            rows[row.min(h + w - 1)] += 1;
        }
        rows.iter().map(|&n| f64::from(n) * f64::from(n)).sum()
    };
    let best = |points: &[(f32, f32)]| -> f32 {
        let step = points.len().div_ceil(20_000);
        let points: Vec<_> = points.iter().copied().step_by(step).collect();
        let top = |it: &mut dyn Iterator<Item = f32>| {
            it.map(|a| (a, sharp(&points, a))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0.0, |a| a.0)
        };
        let rough = top(&mut (-36..=36).map(|i| i as f32 / 4.0));
        top(&mut (-5..=5).map(|i| rough + i as f32 / 20.0))
    };
    let slope = best(&edges);
    if !TILT.contains(&slope.abs()) || sharp(&edges, slope) < 1.25 * sharp(&edges, 0.0) {
        return 0.0;
    }
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    // Left, right, upper and lower half.
    let agree = (0..4).all(|half| {
        let inside = |p: &(f32, f32)| match half {
            0 => p.0 < cx,
            1 => p.0 >= cx,
            2 => p.1 < cy,
            _ => p.1 >= cy,
        };
        let part: Vec<_> = edges.iter().copied().filter(inside).collect();
        // Too little on it to tell.
        part.len() * 5 < edges.len() || part.len() < 300 || (best(&part) - slope).abs() <= 1.0
    });
    if agree { -slope } else { 0.0 }
}

/// Bare paper, but for specks, the shadow at its edges and what shines through from the front.
/// A drawing, a photo or a few written words are more.
pub fn empty(img: &Rgb) -> bool {
    let (mx, my) = (img.w / 20, img.h / 20);
    let inner = img.crop(&Area { x: mx, y: my, w: img.w - 2 * mx, h: img.h - 2 * my });
    let l = inner.luma();
    let paper = percentile(&l, 0.5);
    let darker = |by: u8| l.iter().filter(|&&v| v < paper.saturating_sub(by)).count() as f64 / l.len() as f64;
    paper > 170 && darker(70) < 0.0002 && darker(25) < 0.004
}

/// Length-prefixed parts on stdout: 4 bytes little endian, then the bytes.
pub(crate) fn frame(out: &mut Vec<u8>, part: &[u8]) {
    out.extend_from_slice(&(part.len() as u32).to_le_bytes());
    out.extend_from_slice(part);
}

/// The parts of `frame`d output.
pub fn frames(mut b: &[u8]) -> Option<Vec<&[u8]>> {
    let mut parts = Vec::new();
    while !b.is_empty() {
        let len = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
        parts.push(b.get(4..4 + len)?);
        b = &b[4 + len..];
    }
    Some(parts)
}

/// `uwudocs-server picture enhance | streaks | photos | faces`, a PNM on stdin.
/// enhance: the page as JPEG, then as gray PGM (for OCR), then how many streaks were wiped out.
/// streaks: the same without making it lighter, nothing when there are no streaks. photos: each photo as JPEG, upright,
/// then "1" when it is surely an everyday photo (see `everyday`), else "0".
/// faces: the share of the largest face, as text. look: `tilt`, `empty` (1 or 0) and the number of
/// streaks, as text.
pub fn main(args: &[String]) -> anyhow::Result<()> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let img = Rgb::from_pnm(&input).ok_or_else(|| anyhow::anyhow!("not a binary PNM"))?;
    drop(input);
    let mut out = Vec::new();
    match args.first().map(String::as_str) {
        // Both with the streaks wiped out; `streaks` prints nothing when there are none.
        Some(how @ ("enhance" | "streaks")) => {
            let streaks = find_streaks(&img);
            let mut img = img;
            remove_streaks(&mut img, &streaks);
            if how == "enhance" || !streaks.is_empty() {
                let better = if how == "enhance" { enhance(&img) } else { img };
                frame(&mut out, &better.jpeg()?);
                frame(&mut out, &better.pgm());
                frame(&mut out, streaks.len().to_string().as_bytes());
            }
        }
        Some("photos") => {
            for area in find_photos(&img) {
                let photo = img.crop(&area);
                let photo = photo.turned(upright(&photo));
                frame(&mut out, &photo.jpeg()?);
                frame(&mut out, if everyday(&photo) { b"1" } else { b"0" });
            }
        }
        Some("look") => {
            out.extend(format!("{} {} {}", tilt(&img), u8::from(empty(&img)), find_streaks(&img).len()).bytes());
        }
        Some("faces") => out.extend(largest_face(&img).to_string().bytes()),
        _ => anyhow::bail!("picture enhance | streaks | photos | faces | look"),
    }
    std::io::stdout().write_all(&out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Rgb {
        Rgb { w, h, px: (0..w * h).flat_map(|i| f(i % w, i / w)).collect() }
    }

    /// Lines of "words" going down by `slope` degrees to the right.
    fn sloping(slope: f32) -> Rgb {
        let t = slope.to_radians().tan();
        page(1000, 1400, |x, y| {
            let row = y as f32 - (x as f32 - 500.0) * t;
            let line = (row / 40.0).floor();
            let ink = (150..850).contains(&x)
                && (200.0..1200.0).contains(&row)
                && row.rem_euclid(40.0) < 14.0
                && (x + line as usize * 17) % 60 < 45
                && x % 7 < 4;
            if ink { [30; 3] } else { [250; 3] }
        })
    }

    #[test]
    fn tilted_pages_are_measured() {
        for slope in [-5.0f32, -2.6, -0.8, 1.5, 4.0] {
            let t = tilt(&sloping(slope));
            assert!((t + slope).abs() < 0.3, "{slope}: {t}");
        }
        assert_eq!(tilt(&sloping(0.0)), 0.0);
        assert_eq!(tilt(&sloping(0.2)), 0.0);
        assert_eq!(tilt(&page(1000, 1400, |_, _| [250; 3])), 0.0);
        // Two halves tilted differently: neither is right for all of it.
        let (a, b) = (sloping(-3.0), sloping(3.0));
        assert_eq!(tilt(&page(1000, 1400, |x, y| if x < 500 { a.at(x, y) } else { b.at(x, y) })), 0.0);
        // Noise has no lines.
        let noise = page(1000, 1400, |x, y| [((x * 7919 + y * 104_729 + x * y * 31) % 251) as u8; 3]);
        assert_eq!(tilt(&noise), 0.0);
    }

    #[test]
    fn empty_is_only_bare_paper() {
        let bare = |x: usize, y: usize| -> [u8; 3] { [if (x + y).is_multiple_of(9) { 244 } else { 250 }; 3] };
        assert!(empty(&page(1000, 1400, bare)));
        // The edge of the sheet, a speck and faint letters from the other side.
        assert!(empty(&page(1000, 1400, |x, y| match (x, y) {
            (_, 0..=8) => [40; 3],
            (600..=605, 700..=704) => [20; 3],
            (300..=360, 900..=920) if x % 3 == 0 => [215; 3],
            _ => bare(x, y),
        })));
        // A signature, a page of light pencil, a dark photo: something is on it.
        assert!(!empty(&page(1000, 1400, |x, y| if (300..500).contains(&x) && (700..704).contains(&y) {
            [40; 3]
        } else {
            bare(x, y)
        })));
        assert!(!empty(&page(1000, 1400, |x, y| if y % 50 < 3 && x > 200 && x < 800 { [205; 3] } else { bare(x, y) })));
        assert!(!empty(&page(1000, 1400, |_, _| [90; 3])));
    }

    #[test]
    fn turning_and_frames() {
        let img = page(3, 2, |x, y| [(x + 10 * y) as u8, 0, 0]);
        let t = img.turned(90);
        assert_eq!((t.w, t.h), (2, 3));
        // The bottom-left pixel goes to the top-left when turned clockwise.
        assert_eq!(t.at(0, 0), img.at(0, 1));
        assert_eq!(img.turned(90).turned(270), img);
        assert_eq!(img.turned(180).turned(180), img);
        let mut out = Vec::new();
        frame(&mut out, b"ab");
        frame(&mut out, b"");
        assert_eq!(frames(&out).unwrap(), [&b"ab"[..], &b""[..]]);
        assert!(frames(&[9, 0, 0, 0, 1]).is_none());
        assert!(Rgb::from_pnm(&img.turned(90).turned(90).pgm()).is_none(), "2 rows are too few");
        assert_eq!(Rgb::from_pnm(&page(3, 3, |_, _| [7, 7, 7]).pgm()).unwrap().at(2, 2), [7, 7, 7]);
        assert!(pnm(b"P6\n99999 99999\n255\n").is_none());
    }

    #[test]
    fn finds_a_photo_but_not_text() {
        // White A4-ish page, a row of "text" strokes, and a coloured photo in the lower half.
        let img = page(600, 840, |x, y| {
            if (100..140).contains(&y) && x % 6 < 2 && (60..540).contains(&x) {
                [20, 20, 20]
            } else if (400..700).contains(&y) && (150..450).contains(&x) {
                [(x % 200) as u8, 120, (y % 255) as u8]
            } else {
                [250, 250, 250]
            }
        });
        let found = find_photos(&img);
        assert_eq!(found.len(), 1, "{found:?}");
        let a = found[0];
        assert!(a.x >= 148 && a.x < 165 && a.y >= 398 && a.y < 415 && a.w > 260 && a.h > 260, "{a:?}");
        // Two passport photos side by side, a thin paper gap between them.
        let two = page(1200, 1680, |x, y| {
            if (100..560).contains(&y) && ((100..400).contains(&x) || (408..708).contains(&x)) {
                [(x % 200) as u8, 90, (y % 255) as u8]
            } else {
                [250, 250, 250]
            }
        });
        assert_eq!(find_photos(&two).len(), 2, "{:?}", find_photos(&two));
        let text_only = page(600, 840, |x, y| if y % 20 < 3 && x % 6 < 2 { [20, 20, 20] } else { [250, 250, 250] });
        assert!(find_photos(&text_only).is_empty());
    }

    #[test]
    fn medical_pictures_are_no_everyday_photos() {
        // A CT slice: gray tissue on black; the same on yellowed film.
        let slice = |x: usize, y: usize| {
            let r = x.abs_diff(200).pow(2) + y.abs_diff(200).pow(2);
            if r < 150 * 150 { 90 + ((x * 7 + y * 3) % 120) as u8 } else { 5 }
        };
        let ct = page(400, 400, |x, y| [slice(x, y); 3]);
        let film = page(400, 400, |x, y| {
            let v = slice(x, y);
            [v, (u32::from(v) * 95 / 100) as u8, (u32::from(v) * 85 / 100) as u8]
        });
        assert!(colour_spread(&ct) < 1.0);
        assert!(colour_spread(&film) < MIN_COLOUR, "{}", colour_spread(&film));
        // In colour but without a face (endoscopy, a wound): still not sure.
        let red = page(400, 400, |x, y| [180 + (x % 60) as u8, (y % 120) as u8, (x * y % 90) as u8]);
        assert!(colour_spread(&red) > MIN_COLOUR);
        for img in [&ct, &film, &red] {
            assert!(!everyday(img));
        }
    }

    #[test]
    fn enhancing_whitens_paper_and_darkens_faint_ink() {
        // Grey, unevenly lit paper with faint strokes.
        let img = page(256, 256, |x, y| {
            let paper = 170 + (x / 8) as u8;
            if y % 16 < 2 { [paper - 60; 3] } else { [paper; 3] }
        });
        let out = enhance(&img);
        let l = out.luma();
        assert!(l[5 * 256 + 128] > 245, "paper {}", l[5 * 256 + 128]);
        assert!(l[16 * 256 + 128] < 100, "ink {}", l[16 * 256 + 128]);
    }

    const PAPER: [u8; 3] = [246, 245, 242];
    const INK: [u8; 3] = [30, 30, 35];

    /// A letter at 100 dpi: margins of 12 %, lines of "letters" (boxes with 2-pixel strokes),
    /// `extra` drawn on top where it says so.
    fn letter(extra: impl Fn(usize, usize) -> Option<[u8; 3]>) -> Rgb {
        page(827, 1170, |x, y| {
            if let Some(p) = extra(x, y) {
                return p;
            }
            let (tx, ty) = (x.wrapping_sub(100), y.wrapping_sub(140));
            let in_text = tx < 627 && ty < 900 && ty % 30 < 14;
            let (cx, cy) = (tx % 11, ty % 30);
            if in_text && (tx / 11) % 7 != 6 && (cx < 2 || cx == 7 || cy < 2 || cy == 13) && cx < 8 {
                INK
            } else {
                PAPER
            }
        })
    }

    fn row(
        y: std::ops::Range<usize>,
        x: std::ops::Range<usize>,
        c: [u8; 3],
    ) -> impl Fn(usize, usize) -> Option<[u8; 3]> {
        move |xx, yy| (y.contains(&yy) && x.contains(&xx)).then_some(c)
    }

    #[test]
    fn a_streak_across_text_is_wiped_out_and_the_letters_stay() {
        // Yellow-green, 2 pixels, edge to edge, through the text line at 230 (letters at 230–243).
        let clean = letter(|_, _| None);
        let mut img = letter(row(234..236, 0..827, [190, 215, 70]));
        let found = find_streaks(&img);
        assert_eq!(found, [Streak { vertical: false, start: 234, end: 236 }]);
        remove_streaks(&mut img, &found);
        for y in 0..img.h {
            for x in 0..img.w {
                if !(233..237).contains(&y) {
                    assert_eq!(img.at(x, y), clean.at(x, y), "untouched at {x},{y}");
                }
            }
        }
        // In the margin paper again; a letter's upright stroke goes on through.
        assert_eq!(img.at(20, 234), PAPER);
        assert_eq!(img.at(100, 235), INK, "stroke of the first letter");
        assert_eq!(img.at(104, 235), PAPER, "inside the letter");
        assert!(find_streaks(&img).is_empty());
    }

    #[test]
    fn a_grey_streak_down_the_page_is_found() {
        let img = letter(row(0..1170, 400..401, [150, 150, 150]));
        assert_eq!(find_streaks(&img), [Streak { vertical: true, start: 400, end: 401 }]);
    }

    fn none(extra: &dyn Fn(usize, usize) -> Option<[u8; 3]>, what: &str) {
        assert!(find_streaks(&letter(extra)).is_empty(), "{what}");
    }

    // Several tests, not one: unoptimised the search takes a while, and tests run side by side.
    #[test]
    fn printed_lines_stay() {
        // A table: lines from one side of the text to the other, and down between its columns.
        none(
            &|x, y| {
                let inside = (90..740).contains(&x) && (500..700).contains(&y);
                (inside && (y % 40 == 20 || x % 130 == 90 || y == 699 || x == 739)).then_some(INK)
            },
            "table",
        );
        none(&row(245..247, 100..400, INK), "underline");
        none(&row(1080..1081, 450..700, INK), "signature line");
        // A rule under the letterhead, as wide as the text, and one a printer draws as wide as it can.
        none(&row(120..122, 100..727, [200, 30, 40]), "rule under the letterhead");
        none(&row(120..122, 25..802, [200, 30, 40]), "rule up to where printing stops");
    }

    #[test]
    fn bars_photos_borders_and_frames_are_no_streaks() {
        // Not lines: a thick bar, a photo, a dark border of the scan, a frame round the page.
        none(&row(1100..1120, 0..827, [90, 90, 90]), "thick bar");
        none(
            &|x, y| {
                ((300..500).contains(&x) && (1050..1160).contains(&y)).then_some([(x % 90) as u8, 120, (y % 200) as u8])
            },
            "photo",
        );
        none(&|x, y| (x < 6 + y / 300 || y > 1164).then_some([20, 20, 20]), "dark border");
        none(
            &|x, y| {
                let (a, b) = (x.abs_diff(413), y.abs_diff(585));
                ((a == 388 && b <= 560) || (b == 560 && a <= 388)).then_some(INK)
            },
            "frame round the page",
        );
    }

    #[test]
    fn a_pattern_is_no_dirt() {
        // Lined paper: ten lines edge to edge are a pattern.
        none(&|_, y| (y % 100 == 50 && y < 1050).then_some([150, 170, 210]), "lined paper");
        assert_eq!(
            find_streaks(&letter(|_, y| (y % 100 == 50 && y < 450).then_some([150, 170, 210]))).len(),
            3,
            "the one in the top margin stays"
        );
    }

    /// Text in the box `x`×`y` on a page `w`×`h`, `extra` on top.
    fn sheet(
        (w, h): (usize, usize),
        x: std::ops::Range<usize>,
        y: std::ops::Range<usize>,
        extra: impl Fn(usize, usize) -> Option<[u8; 3]>,
    ) -> Rgb {
        page(w, h, |px, py| {
            if let Some(p) = extra(px, py) {
                return p;
            }
            let (tx, ty) = (px.wrapping_sub(x.start), py.wrapping_sub(y.start));
            let in_text = px < x.end && py < y.end && tx < x.len() && ty % 30 < 14;
            let (cx, cy) = (tx % 11, ty % 30);
            if in_text && (tx / 11) % 7 != 6 && (cx < 2 || cx == 7 || cy < 2 || cy == 13) && cx < 8 {
                INK
            } else {
                PAPER
            }
        })
    }

    // Lines that belong on the page, as found on real ones (letter at 100 dpi: 827×1170).
    #[test]
    fn real_lines_near_the_edge_stay() {
        // Table up to narrow margins of 5 %, rows and columns.
        none(
            &|x, y| {
                let inside = (41..786).contains(&x) && (500..700).contains(&y);
                (inside && (y % 25 == 0 || x % 105 == 41 || x == 785)).then_some(INK)
            },
            "table with 5 % margins",
        );
        // A form: lines up to 2 mm (8 px) before the paper's edge, with and without text crossing.
        none(&row(600..601, 8..819, INK), "form line 2 mm before the edge");
        none(&row(234..236, 8..819, [120, 120, 120]), "form line 2 mm before the edge through text");
        // Invoice: rules between every row across the text's width.
        none(
            &|x, y| ((100..727).contains(&x) && (400..900).contains(&y) && y % 30 == 25).then_some(INK),
            "invoice rows",
        );
        // A frame round the text, 4 % from the edge.
        none(
            &|x, y| {
                let (a, b) = (x.abs_diff(413), y.abs_diff(585));
                ((a == 380 && b <= 550) || (b == 550 && a <= 380)).then_some(INK)
            },
            "frame round the text",
        );
    }

    #[test]
    fn letterheads_fax_lines_and_shadows_stay() {
        let red = [200, 30, 40];
        // A coloured bar across the whole sheet in the letterhead, thin and thick, above and
        // below a logo, and one in the footer.
        none(&row(30..32, 0..827, red), "thin bar to the edge at the top");
        none(&row(30..50, 0..827, red), "thick bar to the edge");
        none(
            &|x, y| {
                row(110..112, 0..827, red)(x, y).or(((40..95).contains(&y) && (100..260).contains(&x)).then_some(red))
            },
            "thin bar under the logo",
        );
        none(&row(1100..1102, 0..827, [40, 90, 160]), "bar in the footer");
        // Fax header: a line of small print right at the top, with a rule under it.
        none(
            &|x, y| {
                ((8..14).contains(&y) && x % 7 < 4 && (6..820).contains(&x)).then_some(INK).or((y == 17).then_some(INK))
            },
            "fax header",
        );
        // A table tilted by a degree in the scan.
        none(
            &|x, y| {
                let yy = y as f32 + (x as f32 - 413.0) * 0.0175;
                ((90..740).contains(&x) && (500.0..700.0).contains(&yy) && (yy as usize) % 40 == 20).then_some(INK)
            },
            "tilted table",
        );
        // A soft dark shadow along the left and the bottom edge.
        none(
            &|x, y| {
                let d = x.min(1169 - y);
                (d < 30).then(|| {
                    let v = (40 + d * 7) as u8;
                    [v, v, v]
                })
            },
            "shadow at the edge",
        );
    }

    #[test]
    fn landscape_tables_stay_and_streaks_go() {
        let table = |x: usize, y: usize| {
            ((58..1112).contains(&x) && (300..600).contains(&y) && y.is_multiple_of(30)).then_some(INK)
        };
        assert!(find_streaks(&sheet((1170, 827), 100..1070, 100..730, table)).is_empty(), "landscape table");
        let streak = |x: usize, y: usize| table(x, y).or((y == 165).then_some([150, 150, 150]));
        assert_eq!(
            find_streaks(&sheet((1170, 827), 100..1070, 100..730, streak)),
            [Streak { vertical: false, start: 165, end: 166 }]
        );
    }

    /// Dust on the glass darkens what lies under it: ink stays ink.
    fn dusted(mut img: Rgb, vertical: bool, at: std::ops::Range<usize>, c: [u8; 3]) -> Rgb {
        for y in 0..img.h {
            for x in 0..img.w {
                if at.contains(if vertical { &x } else { &y }) {
                    let i = (y * img.w + x) * 3;
                    for k in 0..3 {
                        img.px[i + k] = img.px[i + k].min(c[k]);
                    }
                }
            }
        }
        img
    }

    #[test]
    fn faint_and_feed_streaks_go() {
        let clean = || letter(|_, _| None);
        assert_eq!(
            find_streaks(&dusted(clean(), false, 235..236, [218, 218, 218])),
            [Streak { vertical: false, start: 235, end: 236 }],
            "very light grey"
        );
        assert_eq!(
            find_streaks(&dusted(clean(), true, 300..302, [120, 120, 120])),
            [Streak { vertical: true, start: 300, end: 302 }],
            "down the page, as the feeder draws it"
        );
        // Between two lines of a paragraph, crossing no letter.
        assert_eq!(
            find_streaks(&dusted(clean(), false, 250..252, [140, 140, 140])),
            [Streak { vertical: false, start: 250, end: 252 }],
            "between lines"
        );
    }

    #[test]
    fn sky_on_top() {
        // Bright blue band on the left edge: turning clockwise by 90 puts it on top.
        let img = page(200, 120, |x, _| if x < 30 { [120, 170, 250] } else { [60, 70, 40] });
        assert_eq!(upright(&img), 90);
        let plain = page(200, 120, |_, _| [90, 90, 90]);
        assert_eq!(upright(&plain), 0);
        assert_eq!(upright(&page(20, 30, |_, _| [9, 9, 9])), 0);
        assert_eq!(largest_face(&img), 0.0, "no face in a landscape");
    }
}
