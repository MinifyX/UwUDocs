//! CT and MRI studies to look through: which slices make up a body volume, that volume small
//! enough for a browser, and single slices in full. Runs in the `dicom` process like the rest of
//! `dicom`. All pictures come out in the patient's axes: x to the left side, y to the back, z to
//! the head, so every scanner's slices can be shown from above, from the front and from the side.

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use dicom_dictionary_std::tags;
use dicom_object::DefaultDicomObject;
use dicom_pixeldata::{ConvertOptions, DecodedPixelData};
use serde::{Deserialize, Serialize};

use crate::dicom::{DICOMDIR, Source, THREADS, heads, modality, numbers, text, with_pixels};

/// Voxels of a volume at most (2 bytes each): what a phone still takes.
const MAX_VOXELS: usize = 20_000_000;
/// Fewer slices make no body to cut in other directions.
const MIN_SLICES: usize = 8;

/// Slices that belong together.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub modality: String,
    /// The slices fill a body evenly: it can be cut in every direction.
    pub volume: bool,
    /// Columns and rows of a slice as stored.
    pub size: [usize; 2],
    /// Millimetres between columns, rows and slices.
    pub spacing: [f64; 3],
    /// For x, y and z: which stored direction it is (0 columns, 1 rows, 2 slices), and whether that
    /// runs the other way.
    pub axes: [usize; 3],
    pub flip: [bool; 3],
    /// Centre and width of the brightness window the file asks for.
    pub window: Option<[f64; 2]>,
    /// Low values are shown bright.
    pub invert: bool,
    /// Values are halved to fit 16 bits with a sign.
    pub half: bool,
    /// File and frame of each slice, along the body.
    pub slices: Vec<(usize, u32)>,
}

struct Slice {
    uid: String,
    series: Series,
    number: i64,
    acquisition: i64,
    frames: u32,
    file: usize,
    /// Position, and the directions of columns, rows and slices.
    at: Option<([f64; 3], [[f64; 3]; 3])>,
    series_number: i64,
}

fn dot(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn slice(file: usize, o: &DefaultDicomObject) -> Option<Slice> {
    let first = |tag| numbers(o, tag).first().copied();
    let int = |tag| first(tag).map_or(0, |v| v as i64);
    if first(tags::SAMPLES_PER_PIXEL).unwrap_or(1.0) != 1.0 {
        return None;
    }
    let size = [int(tags::COLUMNS), int(tags::ROWS)].map(|v| usize::try_from(v).unwrap_or(0));
    if size.contains(&0) {
        return None;
    }
    let photometric = text(o, tags::PHOTOMETRIC_INTERPRETATION);
    if !photometric.starts_with("MONOCHROME") {
        return None;
    }
    let position: Option<[f64; 3]> = numbers(o, tags::IMAGE_POSITION_PATIENT).try_into().ok();
    let along: Option<[f64; 6]> = numbers(o, tags::IMAGE_ORIENTATION_PATIENT).try_into().ok();
    let at = position.zip(along).and_then(|(p, d)| {
        let (r, c) = ([d[0], d[1], d[2]], [d[3], d[4], d[5]]);
        let n = [r[1] * c[2] - r[2] * c[1], r[2] * c[0] - r[0] * c[2], r[0] * c[1] - r[1] * c[0]];
        let finite = p.iter().chain(&d).all(|v| v.is_finite());
        (finite && (dot(&n, &n) - 1.0).abs() < 0.05).then_some((p, [r, c, n]))
    });
    let spacing = numbers(o, tags::PIXEL_SPACING);
    let spacing = match spacing[..] {
        [row, col] if row > 0.0 && col > 0.0 && row.is_finite() && col.is_finite() => [col, row, 1.0],
        _ => [1.0; 3],
    };
    let window = first(tags::WINDOW_CENTER).zip(first(tags::WINDOW_WIDTH)).filter(|w| w.1 >= 1.0).map(|w| [w.0, w.1]);
    let unsigned = int(tags::PIXEL_REPRESENTATION) == 0;
    let most = 2f64.powi(int(tags::BITS_STORED).clamp(1, 32) as i32 - i32::from(!unsigned));
    let slope = first(tags::RESCALE_SLOPE).unwrap_or(1.0).abs();
    let half = most * slope + first(tags::RESCALE_INTERCEPT).unwrap_or(0.0) > 32768.0;
    let number = int(tags::SERIES_NUMBER);
    let name = text(o, tags::SERIES_DESCRIPTION);
    Some(Slice {
        uid: text(o, tags::SERIES_INSTANCE_UID),
        number: int(tags::INSTANCE_NUMBER),
        acquisition: int(tags::ACQUISITION_NUMBER),
        frames: u32::try_from(int(tags::NUMBER_OF_FRAMES)).unwrap_or(1).max(1),
        file,
        at,
        series_number: number,
        series: Series {
            name: if name.is_empty() { format!("Serie {number}") } else { name },
            modality: modality(&text(o, tags::MODALITY)).to_owned(),
            volume: false,
            size,
            spacing,
            axes: [0, 1, 2],
            flip: [false; 3],
            window: if half { window.map(|w| w.map(|v| v / 2.0)) } else { window },
            invert: photometric.starts_with("MONOCHROME1"),
            half,
            slices: Vec::new(),
        },
    })
}

/// The slices in their order along the body at even distances, a missing one replaced by its
/// neighbour, and that distance; `None` when they do not make up a body.
fn even(group: &[Slice]) -> Option<(Vec<(usize, u32)>, f64)> {
    if group.len() < MIN_SLICES || group.iter().any(|s| s.frames != 1) {
        return None;
    }
    let (_, dirs) = group[0].at?;
    let mut at: Vec<(f64, &Slice)> = group.iter().map(|s| Some((dot(&s.at?.0, &dirs[2]), s))).collect::<Option<_>>()?;
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut gaps: Vec<f64> = at.windows(2).map(|w| w[1].0 - w[0].0).collect();
    gaps.sort_by(f64::total_cmp);
    let step = gaps[gaps.len() / 2];
    if step < 0.01 || gaps[0] < 0.5 * step || gaps[gaps.len() - 1] > 3.5 * step {
        return None;
    }
    // Slices pushed sideways (a tilted scanner) would come out slanted.
    let (a, b) = (at[0].1.at?.0, at[at.len() - 1].1.at?.0);
    let way = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let length = at[at.len() - 1].0 - at[0].0;
    if dot(&way, &dirs[0]).hypot(dot(&way, &dirs[1])) > 0.03 * length {
        return None;
    }
    let count = (length / step).round() as usize + 1;
    let mut next = 0;
    let slices = (0..count)
        .map(|k| {
            let want = at[0].0 + k as f64 * length / (count - 1) as f64;
            while next + 1 < at.len() && (at[next + 1].0 - want).abs() <= (at[next].0 - want).abs() {
                next += 1;
            }
            (at[next].1.file, 0)
        })
        .collect();
    Some((slices, length / (count - 1) as f64))
}

/// Which stored direction runs along x, y and z, and whether backwards.
fn axes(dirs: &[[f64; 3]; 3]) -> ([usize; 3], [bool; 3]) {
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let fit = |o: &[usize; 3]| (0..3).map(|a| dirs[o[a]][a].abs()).sum::<f64>();
    let best = ORDERS.into_iter().max_by(|a, b| fit(a).total_cmp(&fit(b))).expect("orders");
    (best, [0, 1, 2].map(|a| dirs[best[a]][a] < 0.0))
}

fn grouped(mut group: Vec<Slice>) -> Series {
    let mut series = group[0].series.clone();
    if let Some((slices, step)) = even(&group) {
        series.volume = true;
        series.slices = slices;
        series.spacing[2] = step;
        (series.axes, series.flip) = axes(&group[0].at.expect("even slices have a place").1);
    } else {
        group.sort_by_key(|s| (s.number, s.file));
        series.slices = group.iter().flat_map(|s| (0..s.frames).map(|f| (s.file, f))).collect();
    }
    series
}

/// The gray series of a study, by their number. Slices of one series that lie differently (an
/// overview beside the slices) or were taken again are series of their own.
pub fn list(src: &mut Source) -> Vec<Series> {
    let mut all: Vec<Slice> = Vec::new();
    heads(src, |file, o| {
        if o.meta().media_storage_sop_class_uid().trim_end_matches('\0') != DICOMDIR {
            all.extend(slice(file, o));
        }
    });
    let key = |s: &Slice| {
        let lies = s.at.map_or([0; 6], |(_, d)| {
            [d[0][0], d[0][1], d[0][2], d[1][0], d[1][1], d[1][2]].map(|v| (v * 50.0).round() as i64)
        });
        (s.series_number, s.uid.clone(), s.series.size, lies)
    };
    all.sort_by_cached_key(key);
    let mut out = Vec::new();
    let mut rest = all.into_iter().peekable();
    while let Some(first) = rest.next() {
        let k = key(&first);
        let mut group = vec![first];
        while let Some(s) = rest.next_if(|s| key(s) == k) {
            group.push(s);
        }
        let whole = even(&group).is_some();
        let mut parts: std::collections::BTreeMap<i64, Vec<Slice>> = std::collections::BTreeMap::new();
        for s in group {
            parts.entry(if whole { 0 } else { s.acquisition }).or_default().push(s);
        }
        // Only worth it when the parts are bodies: else they stay one pile.
        if parts.len() > 1 && !parts.values().all(|p| even(p).is_some()) {
            parts = [(0, parts.into_values().flatten().collect())].into();
        }
        let n = parts.len();
        for (i, part) in parts.into_values().enumerate() {
            let mut s = grouped(part);
            if n > 1 {
                s.name = format!("{} ({})", s.name, i + 1);
            }
            out.push(s);
        }
    }
    out
}

/// The values of one frame: Hounsfield units for CT.
fn values(px: &DecodedPixelData, frame: u32, s: &Series) -> Option<Vec<i16>> {
    if px.columns() as usize != s.size[0] || px.rows() as usize != s.size[1] {
        return None;
    }
    let v: Vec<f32> = px.to_vec_frame_with_options(frame, &ConvertOptions::new()).ok()?;
    let by = if s.half { 0.5 } else { 1.0 };
    (v.len() == s.size[0] * s.size[1]).then(|| v.iter().map(|v| (v * by).round() as i16).collect())
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Shape {
    /// Values along x, y and z, x running fastest.
    pub size: [usize; 3],
    /// Millimetres from one to the next.
    pub spacing: [f64; 3],
}

/// The whole series in the patient's axes, made smaller by whole factors where it is finest, as
/// 16-bit values packed with zlib.
pub fn volume(src: &Source, s: &Series) -> anyhow::Result<(Shape, Vec<u8>)> {
    let stored = [s.size[0], s.size[1], s.slices.len()];
    let mut by = [1usize; 3];
    let small = |by: [usize; 3]| [0, 1, 2].map(|i| stored[i].div_ceil(by[i]));
    while small(by).iter().try_fold(1usize, |a, &b| a.checked_mul(b)).is_none_or(|n| n > MAX_VOXELS) {
        // Slices of a pile are not put together: only their pixels.
        if s.volume && s.spacing[2] * (by[2] as f64) < s.spacing[0] * by[0] as f64 {
            by[2] += 1;
        } else {
            by[0] += 1;
            by[1] += 1;
        }
        anyhow::ensure!(by[0] < 1000, "too many slices");
    }
    let n = small(by);
    let size = s.axes.map(|i| n[i]);
    let strides = [1, size[0], size[0] * size[1]];
    // Where the stored value (column, row, slice) goes.
    let place = |c: [usize; 3]| -> usize {
        (0..3)
            .map(|a| {
                let i = c[s.axes[a]];
                strides[a] * if s.flip[a] { size[a] - 1 - i } else { i }
            })
            .sum()
    };
    let sums = Mutex::new(vec![0i32; n[0] * n[1] * n[2]]);
    let (next, good) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(s.slices.len()) {
            let mut src = src.clone();
            let (sums, next, good) = (&sums, &next, &good);
            scope.spawn(move || {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(file, frame)) = s.slices.get(k) else { break };
                    let Some(v) = src.get(file).and_then(|b| with_pixels(b, |px| values(px, frame, s))) else {
                        continue;
                    };
                    good.fetch_add(1, Ordering::Relaxed);
                    let mut small = vec![(0i32, 0i32); n[0] * n[1]];
                    for (row, line) in v.chunks_exact(stored[0]).enumerate() {
                        for (col, &v) in line.iter().enumerate() {
                            let p = &mut small[row / by[1] * n[0] + col / by[0]];
                            *p = (p.0 + i32::from(v), p.1 + 1);
                        }
                    }
                    let mut sums = sums.lock().expect("volume lock");
                    for (i, (sum, count)) in small.into_iter().enumerate() {
                        sums[place([i % n[0], i / n[0], k / by[2]])] += sum / count;
                    }
                }
            });
        }
    });
    anyhow::ensure!(good.into_inner() * 2 > s.slices.len(), "the slices could not be decoded");
    let sums = sums.into_inner().expect("volume lock");
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let slab_axis = (0..3).find(|&a| s.axes[a] == 2).expect("slices run along one axis");
    let mut line = Vec::with_capacity(size[0] * 2);
    for (y, row) in sums.chunks_exact(size[0]).enumerate() {
        line.clear();
        for (x, v) in row.iter().enumerate() {
            let at = [x, y % size[1], y / size[1]][slab_axis];
            let k = if s.flip[slab_axis] { size[slab_axis] - 1 - at } else { at };
            // The last ones may be fewer.
            let slices = by[2].min(stored[2] - k * by[2]) as i32;
            line.extend(((v / slices) as i16).to_le_bytes());
        }
        z.write_all(&line)?;
    }
    let spacing = s.axes.map(|i| s.spacing[i] * stored[i] as f64 / n[i] as f64);
    Ok((Shape { size, spacing }, z.finish()?))
}

/// Slice `n`, counted along the patient's axis, in full: width, height, values.
pub fn single(src: &mut Source, s: &Series, n: usize) -> anyhow::Result<(usize, usize, Vec<u8>)> {
    let along = (0..3).find(|&a| s.axes[a] == 2).expect("slices run along one axis");
    let count = s.slices.len();
    anyhow::ensure!(n < count, "no slice {n}");
    let (file, frame) = s.slices[if s.flip[along] { count - 1 - n } else { n }];
    let v = src
        .get(file)
        .and_then(|b| with_pixels(b, |px| values(px, frame, s)))
        .ok_or_else(|| anyhow::anyhow!("the slice could not be decoded"))?;
    let [u, w] = match along {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let (width, height) = (s.size[s.axes[u]], s.size[s.axes[w]]);
    let mut out = Vec::with_capacity(v.len() * 2);
    for y in 0..height {
        for x in 0..width {
            let i = if s.flip[u] { width - 1 - x } else { x };
            let j = if s.flip[w] { height - 1 - y } else { y };
            let (col, row) = if s.axes[u] == 0 { (i, j) } else { (j, i) };
            out.extend(v[row * s.size[0] + col].to_le_bytes());
        }
    }
    Ok((width, height, out))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use dicom_core::{PrimitiveValue, VR};
    use dicom_dictionary_std::uids;
    use dicom_object::mem::InMemElement;
    use dicom_object::{FileMetaTableBuilder, InMemDicomObject};

    use super::*;

    /// How slices are taken: the directions of columns and rows, and the way to the next slice.
    type Lie = [[f64; 3]; 3];

    /// Slice `k` of 6 × 5 pixels, 2 mm apart, slices 3 mm: every value says where it lies in the body.
    fn taken(series: i32, lie: Lie, k: usize) -> Vec<u8> {
        let start = [0, 1, 2].map(|a| 100.0 + lie[2][a] * 3.0 * k as f64);
        let pixels: Vec<u8> = (0..30)
            .flat_map(|i| {
                let (col, row) = ((i % 6) as f64 * 2.0, (i / 6) as f64 * 2.0);
                let at = [0, 1, 2].map(|a| start[a] + lie[0][a] * col + lie[1][a] * row);
                (stored(at) as u16).to_le_bytes()
            })
            .collect();
        let s = |t, vr, v: &str| InMemElement::new(t, vr, PrimitiveValue::from(v));
        let us = |t, v: u16| InMemElement::new(t, VR::US, PrimitiveValue::from(v));
        let list = |v: &[f64]| v.iter().map(f64::to_string).collect::<Vec<_>>().join("\\");
        let o = InMemDicomObject::from_element_iter([
            s(tags::SOP_CLASS_UID, VR::UI, uids::CT_IMAGE_STORAGE),
            s(tags::SOP_INSTANCE_UID, VR::UI, &format!("1.2.{series}.{k}")),
            s(tags::MODALITY, VR::CS, "CT"),
            s(tags::SERIES_INSTANCE_UID, VR::UI, &format!("1.2.{series}")),
            s(tags::SERIES_NUMBER, VR::IS, &series.to_string()),
            s(tags::INSTANCE_NUMBER, VR::IS, &k.to_string()),
            s(tags::IMAGE_POSITION_PATIENT, VR::DS, &list(&start)),
            s(tags::IMAGE_ORIENTATION_PATIENT, VR::DS, &list(&[lie[0], lie[1]].concat())),
            s(tags::PIXEL_SPACING, VR::DS, "2\\2"),
            s(tags::RESCALE_INTERCEPT, VR::DS, "-1024"),
            s(tags::RESCALE_SLOPE, VR::DS, "1"),
            s(tags::WINDOW_CENTER, VR::DS, "40"),
            s(tags::WINDOW_WIDTH, VR::DS, "400"),
            us(tags::SAMPLES_PER_PIXEL, 1),
            s(tags::PHOTOMETRIC_INTERPRETATION, VR::CS, "MONOCHROME2"),
            us(tags::ROWS, 5),
            us(tags::COLUMNS, 6),
            us(tags::BITS_ALLOCATED, 16),
            us(tags::BITS_STORED, 12),
            us(tags::HIGH_BIT, 11),
            us(tags::PIXEL_REPRESENTATION, 0),
            InMemElement::new(tags::PIXEL_DATA, VR::OW, PrimitiveValue::from(pixels)),
        ]);
        let mut out = Vec::new();
        let meta = FileMetaTableBuilder::new().transfer_syntax(uids::EXPLICIT_VR_LITTLE_ENDIAN);
        o.with_meta(meta).unwrap().write_all(&mut out).unwrap();
        out
    }

    fn stored(at: [f64; 3]) -> f64 {
        (at[0] - 60.0) + 7.0 * (at[1] - 60.0) + 13.0 * (at[2] - 60.0)
    }

    fn zip(files: &[Vec<u8>]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (i, b) in files.iter().enumerate() {
            z.start_file(i.to_string(), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    const AXIAL: Lie = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn numbers_of(bytes: &[u8]) -> Vec<f64> {
        bytes.as_chunks::<2>().0.iter().map(|b| f64::from(i16::from_le_bytes(*b)) + 1024.0).collect()
    }

    #[test]
    fn every_way_of_taking_slices_lands_in_the_body_axes() {
        let feet_first = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];
        let sagittal = [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]];
        let coronal = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
        for (lie, along) in [(AXIAL, 2), (feet_first, 2), (sagittal, 0), (coronal, 1)] {
            // Stored in no order.
            let files: Vec<_> = [3, 0, 7, 1, 9, 2, 8, 4, 6, 5].map(|k| taken(1, lie, k)).into();
            let file = zip(&files);
            let mut src = Source::open(&file).unwrap();
            let list = list(&mut src);
            assert_eq!(list.len(), 1);
            let s = &list[0];
            assert!(s.volume && s.axes[along] == 2, "{s:?}");
            assert_eq!((s.window, s.slices.len()), (Some([40.0, 400.0]), 10));
            let (shape, packed) = volume(&src, s).unwrap();
            assert_eq!(shape.spacing.map(f64::round), [0, 1, 2].map(|a| if a == along { 3.0 } else { 2.0 }));
            let mut raw = Vec::new();
            flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut raw).unwrap();
            let v = numbers_of(&raw);
            let at = |x, y, z| v[(z * shape.size[1] + y) * shape.size[0] + x];
            // One step to the left side, the back and the head.
            assert_eq!(at(1, 0, 0) - at(0, 0, 0), shape.spacing[0].round());
            assert_eq!(at(0, 1, 0) - at(0, 0, 0), 7.0 * shape.spacing[1].round());
            assert_eq!(at(0, 0, 1) - at(0, 0, 0), 13.0 * shape.spacing[2].round());
            // A single slice shows the same.
            let (w, h, one) = single(&mut src, s, 4).unwrap();
            let one = numbers_of(&one);
            for (j, i) in [(0, 0), (h - 1, 1), (2, w - 1)] {
                let same = [at(4, i, j), at(i, 4, j), at(i, j, 4)][along];
                assert_eq!(one[j * w + i], same);
            }
        }
    }

    #[test]
    fn what_is_no_body_stays_a_pile() {
        let few: Vec<_> = (0..3).map(|k| taken(1, AXIAL, k)).collect();
        // One missing is filled by its neighbour, a large hole is not.
        let gap: Vec<_> = (0..12).filter(|k| *k != 5).map(|k| taken(2, AXIAL, k)).collect();
        let hole: Vec<_> = (0..20).filter(|k| !(5..12).contains(k)).map(|k| taken(3, AXIAL, k)).collect();
        // The scanner tilted: every slice a little further to the back.
        let tilted: Vec<_> = (0..12).map(|k| taken(4, [AXIAL[0], AXIAL[1], [0.0, 0.3, 1.0]], k)).collect();
        // An overview from the side in the same series.
        let mut mixed: Vec<_> = (0..12).map(|k| taken(5, AXIAL, k)).collect();
        mixed.push(taken(5, [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]], 0));
        let file = zip(&[few, gap, hole, tilted, mixed].concat());
        let list = list(&mut Source::open(&file).unwrap());
        let mut found: Vec<_> = list.iter().map(|s| (s.name.as_str(), s.volume, s.slices.len())).collect();
        found.sort_unstable();
        assert_eq!(
            found,
            [
                ("Serie 1", false, 3),
                ("Serie 2", true, 12),
                ("Serie 3", false, 13),
                ("Serie 4", false, 12),
                ("Serie 5", false, 1),
                ("Serie 5", true, 12),
            ]
        );
    }
}
