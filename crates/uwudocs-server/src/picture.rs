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
    if best.1 >= 4.0 && best.1 > upright_score * 1.5 {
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

/// Length-prefixed parts on stdout: 4 bytes little endian, then the bytes.
fn frame(out: &mut Vec<u8>, part: &[u8]) {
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

/// `uwudocs-server picture enhance | photos | faces`, a PNM on stdin.
/// enhance: the page as JPEG, then as gray PGM (for OCR). photos: each photo as JPEG, upright.
/// faces: the share of the largest face, as text.
pub fn main(args: &[String]) -> anyhow::Result<()> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let img = Rgb::from_pnm(&input).ok_or_else(|| anyhow::anyhow!("not a binary PNM"))?;
    drop(input);
    let mut out = Vec::new();
    match args.first().map(String::as_str) {
        Some("enhance") => {
            let better = enhance(&img);
            frame(&mut out, &better.jpeg()?);
            frame(&mut out, &better.pgm());
        }
        Some("photos") => {
            for area in find_photos(&img) {
                let photo = img.crop(&area);
                let photo = photo.turned(upright(&photo));
                frame(&mut out, &photo.jpeg()?);
            }
        }
        Some("faces") => out.extend(largest_face(&img).to_string().bytes()),
        _ => anyhow::bail!("picture enhance | photos | faces"),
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
