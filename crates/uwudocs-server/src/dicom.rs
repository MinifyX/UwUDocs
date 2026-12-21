//! DICOM: CT, MRI, X-ray and ultrasound pictures as patients get them, one file or a ZIP of the
//! whole CD. The document stays as it came; for the viewer it becomes a PDF with one picture per
//! page, series by series. Runs as its own process (`uwudocs-server dicom …`, stdin to stdout,
//! memory-limited): a hostile file takes down that run, not the server.

use std::io::{Cursor, Read, Write};
use std::process::{Command, Stdio};

use dicom_dictionary_std::tags;
use dicom_object::{DefaultDicomObject, OpenFileOptions, Tag};
use dicom_pixeldata::{BitDepthOption, ConvertOptions, PixelDecoder};
use lopdf::{Document, Object, Stream, dictionary};

use crate::health::{Health, german};

/// Pictures in one PDF at most.
const MAX_IMAGES: usize = 5000;
/// One unpacked file of a ZIP at most.
const MAX_FILE: u64 = 256 * 1024 * 1024;
/// Longer sides are shrunk to this (X-rays have up to 4000 pixels).
const MAX_SIDE: usize = 2500;
/// Files decoded at once.
pub(crate) const THREADS: usize = 4;
/// The table of contents of a DICOM CD, no picture.
pub(crate) const DICOMDIR: &str = "1.2.840.10008.1.3.10";

/// Whether it is worth looking for DICOM pictures: a DICOM file or a ZIP.
pub fn maybe(b: &[u8]) -> bool {
    is_dicom(b) || b.starts_with(b"PK\x03\x04")
}

fn is_dicom(b: &[u8]) -> bool {
    b.get(128..132) == Some(b"DICM")
}

/// One file or the DICOM files of a ZIP.
#[derive(Clone)]
pub enum Source<'a> {
    File(&'a [u8]),
    Zip(zip::ZipArchive<Cursor<&'a [u8]>>),
}

impl<'a> Source<'a> {
    pub fn open(b: &'a [u8]) -> anyhow::Result<Self> {
        if is_dicom(b) { Ok(Self::File(b)) } else { Ok(Self::Zip(zip::ZipArchive::new(Cursor::new(b))?)) }
    }

    fn len(&self) -> usize {
        match self {
            Self::File(_) => 1,
            Self::Zip(z) => z.len(),
        }
    }

    /// File `i` when it is DICOM; others (a viewer program, texts) are read no further than their start.
    pub fn get(&mut self, i: usize) -> Option<Vec<u8>> {
        match self {
            Self::File(b) => Some(b.to_vec()),
            Self::Zip(z) => {
                let mut f = z.by_index(i).ok()?.take(MAX_FILE);
                let mut out = Vec::new();
                f.by_ref().take(132).read_to_end(&mut out).ok()?;
                if !is_dicom(&out) {
                    return None;
                }
                f.read_to_end(&mut out).ok()?;
                (f.limit() > 0).then_some(out)
            }
        }
    }
}

pub(crate) fn text(o: &DefaultDicomObject, tag: Tag) -> String {
    let v = o.get(tag).and_then(|e| e.to_str().ok()).unwrap_or_default();
    v.split(['^', '_', '\0']).flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ")
}

pub(crate) fn numbers(o: &DefaultDicomObject, tag: Tag) -> Vec<f64> {
    o.get(tag).and_then(|e| e.to_multi_float64().ok()).unwrap_or_default()
}

/// What is needed to put a file in its place, read without its pixels.
struct Info {
    file: usize,
    frames: u32,
    series: String,
    series_number: i64,
    number: i64,
    /// Where the slice lies along the body.
    z: f64,
    name: String,
    /// Height of a pixel by its width.
    ratio: f64,
}

struct Study {
    images: Vec<Info>,
    health: Health,
}

pub(crate) fn modality(code: &str) -> &str {
    match code {
        "MR" => "MRT",
        "US" => "Ultraschall",
        "CR" | "DX" | "RG" => "Röntgen",
        "MG" => "Mammografie",
        "PT" => "PET",
        "NM" => "Szintigrafie",
        "XA" | "RF" => "Durchleuchtung",
        "IO" | "PX" => "Zahnröntgen",
        "ES" => "Endoskopie",
        "OP" | "OPT" => "Augenaufnahme",
        "" => "Aufnahme",
        other => other,
    }
}

/// What the first picture says about the whole study.
struct Head {
    kind: String,
    what: String,
    patient: String,
    place: String,
    doctor: String,
    /// ISO date.
    date: Option<String>,
}

impl Head {
    fn of(o: &DefaultDicomObject) -> Self {
        let date = text(o, tags::STUDY_DATE).replace(['.', '-'], "");
        Self {
            kind: modality(&text(o, tags::MODALITY)).to_owned(),
            what: [tags::STUDY_DESCRIPTION, tags::BODY_PART_EXAMINED]
                .map(|t| text(o, t))
                .into_iter()
                .find(|w| !w.is_empty())
                .unwrap_or_default(),
            patient: text(o, tags::PATIENT_NAME),
            place: text(o, tags::INSTITUTION_NAME),
            doctor: text(o, tags::REFERRING_PHYSICIAN_NAME),
            date: (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
                .then(|| format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..])),
        }
    }
}

/// What every DICOM file says about itself, without its pixels.
pub(crate) fn heads(src: &mut Source, mut each: impl FnMut(usize, &DefaultDicomObject)) {
    for file in 0..src.len() {
        let Some(bytes) = src.get(file) else { continue };
        if let Ok(o) = OpenFileOptions::new().read_until(tags::PIXEL_DATA).from_reader(Cursor::new(bytes)) {
            each(file, &o);
        }
    }
}

/// Looks through all files; an error when none holds pictures.
fn study(src: &mut Source) -> anyhow::Result<Study> {
    let mut images = Vec::new();
    let mut head = None;
    heads(src, |file, o| {
        let class = o.meta().media_storage_sop_class_uid();
        if class.trim_end_matches('\0') == DICOMDIR || o.get(tags::ROWS).is_none() {
            return;
        }
        let int = |tag| numbers(o, tag).first().map_or(0, |v| *v as i64);
        let spacing = Some(numbers(o, tags::PIXEL_SPACING)).filter(|s| s.len() == 2 && s[0] > 0.0 && s[1] > 0.0);
        images.push(Info {
            file,
            frames: u32::try_from(int(tags::NUMBER_OF_FRAMES)).unwrap_or(1).max(1),
            series: text(o, tags::SERIES_INSTANCE_UID),
            series_number: int(tags::SERIES_NUMBER),
            number: int(tags::INSTANCE_NUMBER),
            z: numbers(o, tags::IMAGE_POSITION_PATIENT).get(2).copied().unwrap_or(0.0),
            name: text(o, tags::SERIES_DESCRIPTION),
            ratio: spacing.map_or(1.0, |s| (s[0] / s[1]).clamp(0.1, 10.0)),
        });
        head.get_or_insert_with(|| Head::of(o));
    });
    let head = head.ok_or_else(|| anyhow::anyhow!("no DICOM pictures"))?;
    images.sort_by(|a, b| {
        (a.series_number, &a.series, a.number)
            .cmp(&(b.series_number, &b.series, b.number))
            .then(a.z.total_cmp(&b.z))
            .then(a.file.cmp(&b.file))
    });
    let count: usize = images.iter().map(|i| i.frames as usize).sum();
    anyhow::ensure!(count <= MAX_IMAGES, "more than {MAX_IMAGES} pictures");
    let title = if head.what.is_empty() { head.kind } else { format!("{}: {}", head.kind, head.what) };
    let mut out = format!("Medizinische Bilder (DICOM)\nUntersuchung: {title}\n");
    for (label, v) in [
        ("Datum", head.date.as_deref().map(german).unwrap_or_default()),
        ("Patient", head.patient),
        ("Einrichtung", head.place.clone()),
        ("Überwiesen von", head.doctor),
    ] {
        if !v.is_empty() {
            out += &format!("{label}: {v}\n");
        }
    }
    out.push('\n');
    for s in images.chunk_by(|a, b| a.series == b.series) {
        let n: u32 = s.iter().map(|i| i.frames).sum();
        out += &format!("{} ({n} {})\n", series_name(&s[0]), if n == 1 { "Bild" } else { "Bilder" });
    }
    let health = Health {
        format: "dicom".into(),
        title,
        sender: Some(head.place).filter(|p| !p.is_empty()),
        date: head.date,
        text: out,
        pages: u32::try_from(count)?,
    };
    Ok(Study { images, health })
}

fn series_name(i: &Info) -> String {
    if i.name.is_empty() {
        format!("Serie {}", i.series_number)
    } else {
        format!("Serie {}: {}", i.series_number, i.name)
    }
}

struct Picture {
    jpeg: Vec<u8>,
    w: usize,
    h: usize,
    gray: bool,
}

/// The file unpacked by DCMTK, for what the decoder here cannot read: lossy JPEG with 12 bits.
fn dcmdjpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut child = Command::new("dcmdjpeg")
        .args(["-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut out = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(move || stdin.write_all(bytes));
        child.stdout.take()?.take(MAX_FILE).read_to_end(&mut out).ok()
    })?;
    child.wait().ok()?.success().then_some(out)
}

/// `f` on the unpacked pixels of a file; `None` when they cannot be unpacked.
pub(crate) fn with_pixels<T>(bytes: Vec<u8>, f: impl Fn(&dicom_pixeldata::DecodedPixelData) -> Option<T>) -> Option<T> {
    let run = |b: &[u8]| {
        let o = OpenFileOptions::new().from_reader(Cursor::new(b)).ok()?;
        f(&o.decode_pixel_data().ok()?)
    };
    run(&bytes).or_else(|| run(&dcmdjpeg(&bytes)?))
}

/// The frames of one file, with the brightness window the file itself asks for.
fn decode(bytes: Vec<u8>, frames: u32, quality: u8) -> Vec<Option<Picture>> {
    let open = |b: &[u8]| OpenFileOptions::new().from_reader(Cursor::new(b)).ok();
    let mut object = open(&bytes);
    if object.as_ref().is_none_or(|o| o.decode_pixel_data().is_err()) {
        object = dcmdjpeg(&bytes).and_then(|b| open(&b));
    }
    let pixels = object.as_ref().and_then(|o| o.decode_pixel_data().ok());
    let options = ConvertOptions::new().with_bit_depth(BitDepthOption::Force8Bit);
    (0..frames)
        .map(|n| {
            let img = pixels.as_ref()?.to_dynamic_image_with_options(n, &options).ok()?;
            let gray = !img.color().has_color();
            let rgb = img.into_rgb8();
            let (w, h) = (rgb.width() as usize, rgb.height() as usize);
            let rgb = crate::picture::Rgb { w, h, px: rgb.into_raw() }.shrunk(MAX_SIDE);
            let (w16, h16) = (u16::try_from(rgb.w).ok()?, u16::try_from(rgb.h).ok()?);
            let mut jpeg = Vec::new();
            let enc = jpeg_encoder::Encoder::new(&mut jpeg, quality);
            if gray {
                enc.encode(&rgb.luma(), w16, h16, jpeg_encoder::ColorType::Luma).ok()?;
            } else {
                enc.encode(&rgb.px, w16, h16, jpeg_encoder::ColorType::Rgb).ok()?;
            }
            Some(Picture { jpeg, w: rgb.w, h: rgb.h, gray })
        })
        .collect()
}

/// Every picture on a page of its own, under it its series and number. One that cannot be decoded
/// keeps its page and says so; an error when that is all of them.
pub fn pdf(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut src = Source::open(bytes)?;
    let images = study(&mut src)?.images;
    // Large studies a little coarser, so the PDF stays loadable; the original has every bit.
    let quality = if images.len() > 300 { 82 } else { 92 };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(images.len()) {
            let mut src = src.clone();
            let (next, done, images) = (&next, &done, &images);
            scope.spawn(move || {
                loop {
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(i) = images.get(n) else { break };
                    let pics = src.get(i.file).map(|b| decode(b, i.frames, quality)).unwrap_or_default();
                    done.lock().expect("pictures lock").push((n, pics));
                }
            });
        }
    });
    let mut pictures = done.into_inner().expect("pictures lock");
    pictures.sort_by_key(|p| p.0);
    anyhow::ensure!(pictures.iter().any(|p| p.1.iter().any(Option::is_some)), "no picture could be decoded");

    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
    });
    let mut kids: Vec<Object> = Vec::new();
    let mut pictures = pictures.into_iter();
    for series in images.chunk_by(|a, b| a.series == b.series) {
        let total: u32 = series.iter().map(|i| i.frames).sum();
        let mut k = 0;
        for info in series {
            let mut pics = pictures.next().map(|p| p.1).unwrap_or_default().into_iter();
            for _ in 0..info.frames {
                k += 1;
                let caption = format!("{} · Bild {k} von {total}", series_name(info));
                kids.push(page(&mut doc, tree, font, pics.next().flatten(), info.ratio, &caption).into());
            }
        }
    }
    let count = i64::try_from(kids.len())?;
    doc.objects.insert(tree, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => count}));
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => tree});
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

fn page(
    doc: &mut Document,
    tree: lopdf::ObjectId,
    font: lopdf::ObjectId,
    pic: Option<Picture>,
    ratio: f64,
    caption: &str,
) -> lopdf::ObjectId {
    const WIDTH: f64 = 595.0;
    const FOOT: f64 = 24.0;
    let mut resources = dictionary! {"Font" => dictionary! {"F1" => font}};
    let mut content = b"0 g 0 0 5000 9000 re f 0.8 g BT /F1 11 Tf 12 8 Td (".to_vec();
    content.extend(win_ansi(caption));
    content.extend(b") Tj ET ");
    let height = if let Some(p) = pic {
        let h = WIDTH * p.h as f64 / p.w as f64 * ratio;
        content.extend(format!("q {WIDTH} 0 0 {h:.2} 0 {FOOT} cm /Im0 Do Q").bytes());
        let image = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => p.w as i64, "Height" => p.h as i64,
                "ColorSpace" => if p.gray { "DeviceGray" } else { "DeviceRGB" }, "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            p.jpeg,
        ));
        resources.set("XObject", dictionary! {"Im0" => image});
        h
    } else {
        content.extend(b"BT /F1 14 Tf 60 320 Td (");
        content.extend(win_ansi("Dieses Bild lässt sich hier nicht anzeigen, im Original ist es enthalten."));
        content.extend(b") Tj ET");
        WIDTH
    };
    let content = doc.add_object(Stream::new(dictionary! {}, content));
    doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => tree, "Contents" => content, "Resources" => resources,
        "MediaBox" => vec![0.into(), 0.into(), (WIDTH as f32).into(), ((height + FOOT) as f32).into()],
    })
}

/// Text for a PDF string: Latin-1, the rest as "?", brackets escaped.
pub(crate) fn win_ansi(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => out.extend([b'\\', c as u8]),
            ' '..='~' | '\u{a0}'..='\u{ff}' => out.push(c as u32 as u8),
            '€' => out.push(0x80),
            '„' => out.push(0x84),
            '…' => out.push(0x85),
            '‘' => out.push(0x91),
            '’' => out.push(0x92),
            '“' => out.push(0x93),
            '”' => out.push(0x94),
            '•' => out.push(0x95),
            '–' => out.push(0x96),
            '—' => out.push(0x97),
            _ => out.push(b'?'),
        }
    }
    out
}

/// `uwudocs-server dicom info | pdf | series | volume <series> | slice <series> <n>`, the file on
/// stdin. info: `Health` as JSON; series: `ct::Series` as a JSON list. volume and slice take one of
/// them and print, as `picture::frames`, the shape as JSON and the values (see `ct`).
pub fn main(args: &[String]) -> anyhow::Result<()> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let out = match args.first().map(String::as_str) {
        Some("info") => serde_json::to_vec(&study(&mut Source::open(&input)?)?.health)?,
        Some("pdf") => pdf(&input)?,
        Some("series") => serde_json::to_vec(&crate::ct::list(&mut Source::open(&input)?))?,
        Some(what @ ("volume" | "slice")) => {
            let series = serde_json::from_str(args.get(1).map_or("", String::as_str))?;
            let mut src = Source::open(&input)?;
            let mut out = Vec::new();
            let (shape, values) = if what == "volume" {
                let (shape, values) = crate::ct::volume(&src, &series)?;
                (serde_json::to_vec(&shape)?, values)
            } else {
                let n = args.get(2).map_or("", String::as_str).parse()?;
                let (w, h, values) = crate::ct::single(&mut src, &series, n)?;
                (serde_json::to_vec(&serde_json::json!({ "size": [w, h] }))?, values)
            };
            crate::picture::frame(&mut out, &shape);
            crate::picture::frame(&mut out, &values);
            out
        }
        _ => anyhow::bail!("dicom info | pdf | series | volume <series> | slice <series> <n>"),
    };
    std::io::stdout().write_all(&out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dicom_core::{PrimitiveValue, VR};
    use dicom_dictionary_std::uids;
    use dicom_object::mem::InMemElement;
    use dicom_object::{FileMetaTableBuilder, InMemDicomObject};

    /// A CT slice of 16 × 8 pixels, uncompressed.
    fn slice(series: i32, number: i32) -> Vec<u8> {
        let s = |t, vr, v: &str| InMemElement::new(t, vr, PrimitiveValue::from(v));
        let us = |t, v: u16| InMemElement::new(t, VR::US, PrimitiveValue::from(v));
        let pixels: Vec<u8> = (0..128u16).flat_map(|i| (i * 16).to_le_bytes()).collect();
        let o = InMemDicomObject::from_element_iter([
            s(tags::SOP_CLASS_UID, VR::UI, uids::CT_IMAGE_STORAGE),
            s(tags::SOP_INSTANCE_UID, VR::UI, &format!("1.2.3.{series}.{number}")),
            s(tags::STUDY_DATE, VR::DA, "20261103"),
            s(tags::MODALITY, VR::CS, "CT"),
            s(tags::INSTITUTION_NAME, VR::LO, "Radiologie Beispielstadt"),
            s(tags::STUDY_DESCRIPTION, VR::LO, "KOPF^Test_Protokoll"),
            s(tags::SERIES_DESCRIPTION, VR::LO, "Knochen (fein)"),
            s(tags::PATIENT_NAME, VR::PN, "Muster^Erika"),
            s(tags::SERIES_INSTANCE_UID, VR::UI, &format!("1.2.3.{series}")),
            s(tags::SERIES_NUMBER, VR::IS, &series.to_string()),
            s(tags::INSTANCE_NUMBER, VR::IS, &number.to_string()),
            us(tags::SAMPLES_PER_PIXEL, 1),
            s(tags::PHOTOMETRIC_INTERPRETATION, VR::CS, "MONOCHROME2"),
            us(tags::ROWS, 8),
            us(tags::COLUMNS, 16),
            s(tags::PIXEL_SPACING, VR::DS, "0.5\\0.5"),
            us(tags::BITS_ALLOCATED, 16),
            us(tags::BITS_STORED, 12),
            us(tags::HIGH_BIT, 11),
            us(tags::PIXEL_REPRESENTATION, 0),
            s(tags::WINDOW_CENTER, VR::DS, "1000"),
            s(tags::WINDOW_WIDTH, VR::DS, "2000"),
            InMemElement::new(tags::PIXEL_DATA, VR::OW, PrimitiveValue::from(pixels)),
        ]);
        let meta = FileMetaTableBuilder::new().transfer_syntax(uids::EXPLICIT_VR_LITTLE_ENDIAN);
        let mut out = Vec::new();
        o.with_meta(meta).unwrap().write_all(&mut out).unwrap();
        out
    }

    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, b) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn a_cd_becomes_a_pdf_in_order() {
        // As on a CD: files without extension, a viewer program, a text.
        let cd = zipped(&[
            ("cdviewer.exe", &[b'M'; 500]),
            ("0000/0000", &slice(2, 1)),
            ("0000/0001", &slice(1, 10)),
            ("0000/0002", &slice(1, 9)),
            ("LIESMICH.TXT", b"kurz"),
        ]);
        assert!(maybe(&cd) && maybe(&slice(1, 1)) && !maybe(b"%PDF-1.4"));
        let h = study(&mut Source::open(&cd).unwrap()).unwrap().health;
        assert_eq!((h.title.as_str(), h.pages), ("CT: KOPF Test Protokoll", 3));
        assert_eq!(h.date.as_deref(), Some("2026-11-03"));
        assert_eq!(h.sender.as_deref(), Some("Radiologie Beispielstadt"));
        assert!(h.text.contains("Datum: 03.11.2026"), "{}", h.text);
        assert!(h.text.contains("Serie 1: Knochen (fein) (2 Bilder)"), "{}", h.text);
        let doc = Document::load_mem(&pdf(&cd).unwrap()).unwrap();
        let pages: Vec<String> = doc
            .get_pages()
            .values()
            .map(|&id| String::from_utf8_lossy(&doc.get_page_content(id)).into_owned())
            .collect();
        assert_eq!(pages.len(), 3);
        assert!(pages.iter().all(|p| p.contains("/Im0 Do")), "all decoded: {pages:?}");
        assert!(pages[0].contains("Bild 1 von 2") && pages[0].contains("Knochen \\(fein\\)"));
        assert!(pages[2].contains("Serie 2") && pages[2].contains("Bild 1 von 1"));
    }

    #[test]
    fn other_files_are_refused() {
        let zip = zipped(&[("a.txt", b"hallo")]);
        for b in [&zip[..], b"PK\x03\x04", &[0; 200], &slice(1, 1)[..150]] {
            assert!(Source::open(b).and_then(|mut s| study(&mut s)).is_err());
        }
    }

    #[test]
    fn common_compressions_have_a_decoder() {
        use dicom_encoding::transfer_syntax::TransferSyntaxIndex;
        // 12-bit lossy JPEG is left to `dcmdjpeg`. JPEG baseline, extended, lossless (2 ×), JPEG-LS (2 ×), JPEG 2000 (2 ×), RLE.
        for uid in ["4.50", "4.51", "4.57", "4.70", "4.80", "4.81", "4.90", "4.91", "5"] {
            let ts = dicom_transfer_syntax_registry::TransferSyntaxRegistry
                .get(&format!("1.2.840.10008.1.2.{uid}"))
                .unwrap();
            assert!(ts.can_decode_all(), "{uid}");
        }
    }
}
