//! Getting the text out of a document: the text layer of a PDF (pdftotext), or OCR with
//! Tesseract for pictures and scanned pages (drawn with pdftoppm). Every page is also checked for
//! its orientation (Tesseract OSD); pages lying wrong are turned in the PDF itself (`pdf`). Scanned
//! pages get a quality check: how sure the OCR was, how dark, faint or blurred the page is. Every
//! program gets its input on stdin and writes to stdout: no plaintext ever touches the disk. Mails
//! (.eml) are read in process.

use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;

/// Programs running at the same time on the whole server.
const AT_ONCE: usize = 2;
/// At most this many sure words on a page that holds photos (flyers and manuals have dozens).
pub const MAX_PHOTO_WORDS: u32 = 5;
/// Only the first pages are read.
pub const MAX_PAGES: u32 = 20;
/// Output of a text program, and of a picture or PDF program.
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
const MAX_PICTURE: u64 = 64 * 1024 * 1024;
/// Address space per program: a picture that unpacks to gigabytes makes it fail, not the server.
const MAX_MEMORY: u64 = 1024 * 1024 * 1024;
/// A page whose text layer has fewer letters and digits than this counts as scanned.
const MIN_TEXT_CHARS: usize = 40;
/// Tesseract's orientation confidence below which a page is left as it lies.
const MIN_TURN_CONFIDENCE: f32 = 2.0;

pub struct Extractor {
    pub tesseract: String,
    pub pdftotext: String,
    pub pdftoppm: String,
    /// The program that changes PDFs: this server's own binary, `pdf` subcommand.
    pub pdftool: String,
    pub languages: String,
    pub timeout: Duration,
    running: Semaphore,
    /// LibreOffice, for showing Office files as PDF (UWUDOCS_SOFFICE).
    pub soffice: String,
    /// Poppler's program that writes a PDF anew, for damaged ones (UWUDOCS_PDFTOCAIRO).
    pub pdftocairo: String,
    /// What a PDF's pictures are like (UWUDOCS_PDFIMAGES).
    pub pdfimages: String,
    /// HEIC and AVIF photos (UWUDOCS_HEIF_DEC).
    pub heif_dec: String,
    /// TIFF, also with several pages (UWUDOCS_TIFF2PDF).
    pub tiff2pdf: String,
    /// Office conversions at once, apart from `running`: one takes up to `OFFICE_TIMEOUT`.
    converting: Semaphore,
}

/// Longest an Office conversion may take before LibreOffice is killed.
const OFFICE_TIMEOUT: Duration = Duration::from_secs(90);
/// Longest a DICOM study may take: a thousand compressed slices on a small machine.
const DICOM_TIMEOUT: Duration = Duration::from_secs(300);
/// LibreOffice settings for converting: no macros, links never updated, formulas not computed on
/// load, every web request through a proxy that does not exist.
const OFFICE_PROFILE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Writer/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>2</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>2</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="OOXMLRecalcMode" oor:op="fuse"><value>1</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="ODFRecalcMode" oor:op="fuse"><value>1</value></prop></item>
<item oor:path="/org.openoffice.Inet/Settings"><prop oor:name="ooInetProxyType" oor:op="fuse"><value>1</value></prop></item>
<item oor:path="/org.openoffice.Inet/Settings"><prop oor:name="ooInetHTTPProxyName" oor:op="fuse"><value>127.0.0.1</value></prop></item>
<item oor:path="/org.openoffice.Inet/Settings"><prop oor:name="ooInetHTTPProxyPort" oor:op="fuse"><value>9</value></prop></item>
<item oor:path="/org.openoffice.Inet/Settings"><prop oor:name="ooInetHTTPSProxyName" oor:op="fuse"><value>127.0.0.1</value></prop></item>
<item oor:path="/org.openoffice.Inet/Settings"><prop oor:name="ooInetHTTPSProxyPort" oor:op="fuse"><value>9</value></prop></item>
<item oor:path="/org.openoffice.Inet/Settings"><prop oor:name="ooInetNoProxy" oor:op="fuse"><value></value></prop></item>
</oor:items>
"#;

impl Default for Extractor {
    fn default() -> Self {
        let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_owned());
        let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        Self {
            tesseract: env("UWUDOCS_TESSERACT", "tesseract"),
            pdftotext: env("UWUDOCS_PDFTOTEXT", "pdftotext"),
            pdftoppm: env("UWUDOCS_PDFTOPPM", "pdftoppm"),
            pdftool: env("UWUDOCS_PDFTOOL", &me),
            languages: env("UWUDOCS_OCR_LANGUAGES", "deu+eng"),
            timeout: Duration::from_secs(60),
            running: Semaphore::new(AT_ONCE),
            soffice: env("UWUDOCS_SOFFICE", "soffice"),
            pdftocairo: env("UWUDOCS_PDFTOCAIRO", "pdftocairo"),
            pdfimages: env("UWUDOCS_PDFIMAGES", "pdfimages"),
            heif_dec: env("UWUDOCS_HEIF_DEC", "heif-dec"),
            tiff2pdf: env("UWUDOCS_TIFF2PDF", "tiff2pdf"),
            converting: Semaphore::new(1),
        }
    }
}

impl Extractor {
    /// With other programs, e.g. stand-ins in tests.
    pub fn with_programs(tesseract: &str, pdftotext: &str, pdftoppm: &str) -> Self {
        Self {
            tesseract: tesseract.into(),
            pdftotext: pdftotext.into(),
            pdftoppm: pdftoppm.into(),
            timeout: Duration::from_secs(10),
            ..Self::default()
        }
    }
}

/// How a scanned page looks: brightness and contrast (0–255) and sharpness (mean edge strength).
/// Contrast is paper (median) minus ink (darkest 0.1 %), so a sparse white page is not "faint".
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Looks {
    pub brightness: f32,
    pub contrast: f32,
    pub sharpness: f32,
}

/// A photo cut out of a scan.
#[derive(Debug, Clone, Default)]
pub struct Photo {
    pub jpeg: Vec<u8>,
    /// Surely an everyday photo, no medical picture (see `picture::everyday`).
    pub everyday: bool,
}

/// One page as read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Page {
    pub text: String,
    /// Read by OCR: a scan or a photo.
    pub ocr: bool,
    /// Tesseract's mean word confidence, 0–100.
    pub confidence: Option<f32>,
    /// Words OCR read with confidence (see `from_tsv`).
    #[serde(default)]
    pub words: u32,
    pub looks: Option<Looks>,
    /// Photos lying on this page (cut out, upright), found only where OCR read no words.
    #[serde(skip)]
    pub photos: Vec<Photo>,
    /// Degrees it lay turned clockwise; the PDF has it upright now, a picture only in the viewer.
    pub turned: i64,
}

pub struct Read {
    pub pages: Vec<Page>,
    /// The PDF with every page upright, when some were not.
    pub upright: Option<Vec<u8>>,
}

impl Read {
    /// All pages, separated by form feeds like pdftotext does.
    pub fn text(&self) -> String {
        self.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(PAGE_BREAK)
    }
}

/// Between the pages of a stored text.
pub const PAGE_BREAK: &str = "\n\x0c";

/// Readers accept the header anywhere in the first KiB, and some banks' PDFs put bytes before it.
pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

pub(crate) fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"II*\0")
        || bytes.starts_with(b"MM\0*")
        || (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"GIF8")
        || bytes.starts_with(b"BM")
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Tesseract's TSV: words with their line and confidence, put back into lines and paragraphs.
/// None when it is no TSV.
fn from_tsv(tsv: &str) -> Option<(String, Option<f32>, u32)> {
    let mut rows = tsv.lines();
    if !rows.next()?.starts_with("level\t") {
        return None;
    }
    let (mut text, mut line, mut weight, mut sum, mut words) = (String::new(), None, 0.0f32, 0.0f32, 0);
    for row in rows {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" || c[11].trim().is_empty() {
            continue;
        }
        let here = (c[2], c[3], c[4]);
        match line {
            Some((b, _, _)) if b != here.0 => text.push_str("\n\n"),
            Some(l) if l != here => text.push('\n'),
            Some(_) => text.push(' '),
            None => {}
        }
        line = Some(here);
        text.push_str(c[11]);
        if let Ok(conf) = c[10].parse::<f32>()
            && conf >= 0.0
        {
            let w = c[11].chars().count() as f32;
            weight += w;
            sum += conf * w;
            // A real word: read with confidence, mostly letters. Photos give noise, not these.
            let letters = c[11].chars().filter(|ch| ch.is_alphabetic()).count();
            if conf >= 85.0 && letters >= 3 && letters * 4 >= c[11].chars().count() * 3 {
                words += 1;
            }
        }
    }
    Some((text, (weight > 0.0).then_some(sum / weight), words))
}

/// The text layer page by page: pdftotext ends every page with a form feed.
fn layers(layer: &str) -> Vec<&str> {
    let mut layers: Vec<&str> = layer.split('\x0c').collect();
    if layers.last().is_some_and(|l| l.trim().is_empty()) && layers.len() > 1 {
        layers.pop();
    }
    layers
}

/// How a page looks (see `picture::tilt` and its neighbours).
#[derive(Debug, Default, Clone, Copy)]
pub struct Look {
    /// Degrees clockwise that would level its lines.
    pub tilt: f32,
    pub empty: bool,
    pub streaks: bool,
}

/// A page without a usable text layer: drawn and read by OCR.
fn scanned(layer: Option<&str>) -> bool {
    layer.is_none_or(|l| letters(l) < MIN_TEXT_CHARS || uwudocs_recognize::pages::garbled(l))
}

/// Brightness, contrast and sharpness of a binary PGM (what `pdftoppm -gray` writes).
fn looks(pgm: &[u8]) -> Option<Looks> {
    let (w, h, channels, px) = crate::picture::pnm(pgm)?;
    if channels != 1 {
        return None;
    }
    let max = 255;
    let n = px.len() as f64;
    let mean = px.iter().map(|&p| f64::from(p)).sum::<f64>() / n;
    let mut hist = [0u64; 256];
    px.iter().for_each(|&p| hist[usize::from(p)] += 1);
    let percentile = |q: f64| {
        let mut seen = 0u64;
        hist.iter()
            .position(|&c| {
                seen += c;
                seen as f64 >= q * n
            })
            .unwrap_or(255) as f64
    };
    let spread = percentile(0.5) - percentile(0.001);
    // Sharpness: mean absolute Laplacian over pixels that are part of an edge (ink), so blank
    // paper does not count as blurred.
    let (mut edges, mut count) = (0.0f64, 0u64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let at = |dx: usize, dy: usize| f64::from(px[(y + dy - 1) * w + x + dx - 1]);
            let lap = (4.0 * at(1, 1) - at(0, 1) - at(2, 1) - at(1, 0) - at(1, 2)).abs();
            if lap > 8.0 {
                edges += lap;
                count += 1;
            }
        }
    }
    let scale = 255.0 / max as f64;
    Some(Looks {
        brightness: (mean * scale) as f32,
        contrast: (spread * scale) as f32,
        sharpness: if count == 0 { 0.0 } else { (edges / count as f64 * scale) as f32 },
    })
}

/// The largest picture in `pdfimages -list`: width, height, dpi.
fn largest_picture(list: &str) -> Option<(u32, u32, u32)> {
    list.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| f.get(i)?.parse::<u32>().ok();
            if *f.get(2)? != "image" {
                return None;
            }
            let (w, h, x, y) = (n(3)?, n(4)?, n(12)?, n(13)?);
            // Square inches on the paper: a logo or stamp is no scan.
            let area = f64::from(w) / f64::from(x.max(1)) * f64::from(h) / f64::from(y.max(1));
            (area >= 12.0).then_some((w, h, x))
        })
        .max_by_key(|p| u64::from(p.0) * u64::from(p.1))
}

/// Tesseract's OSD: how far to turn the picture clockwise to stand it upright.
fn turn_from_osd(osd: &str) -> Option<i64> {
    let value = |key: &str| osd.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
    let rotate: i64 = value("Rotate:")?.parse().ok()?;
    let confidence: f32 = value("Orientation confidence:")?.parse().ok()?;
    (confidence >= MIN_TURN_CONFIDENCE && matches!(rotate, 90 | 180 | 270)).then_some(rotate)
}

impl Extractor {
    /// The document's text, or `None` when it is no kind this can read or every program failed.
    pub async fn text(&self, bytes: &[u8]) -> Option<String> {
        self.read(bytes).await.map(|r| r.text())
    }

    /// The document page by page, or `None` when it is no kind this can read or nothing came out.
    pub async fn read(&self, bytes: &[u8]) -> Option<Read> {
        if is_pdf(bytes) {
            let read = self.read_pdf(bytes).await;
            if read.is_none() {
                // Only the reason, never content: the server must not leak what it reads.
                tracing::warn!("PDF without text: no text layer and OCR failed (encrypted, damaged or too slow?)");
            }
            return read;
        }
        if is_picture(bytes) {
            let mut page = Page { ocr: true, turned: self.orientation(bytes).await.unwrap_or(0), ..Page::default() };
            // shortcut: pictures are not decoded here, so no brightness/sharpness check; OCR's own
            // orientation detection (psm 1) reads them even when they lie turned.
            if !self.ocr_into(bytes, &mut page).await {
                tracing::warn!("picture without text: OCR failed or took too long");
                return None;
            }
            return Some(Read { pages: vec![page], upright: None });
        }
        // Plain text and the like: taken as it is when it is valid UTF-8.
        let text = std::str::from_utf8(bytes).ok().filter(|t| !t.contains('\0')).map(str::to_owned);
        if text.is_none() {
            let head: String = bytes.iter().take(8).map(|b| format!("{b:02x}")).collect();
            tracing::warn!("unknown file type, starts with {head}");
        }
        Some(Read { pages: vec![Page { text: text?, ..Page::default() }], upright: None })
    }

    /// The PDF's text layer, all pages.
    async fn layer(&self, pdf: &[u8]) -> String {
        let layer = self.run(&self.pdftotext, &["-layout", "-enc", "UTF-8", "-", "-"], pdf, MAX_OUTPUT).await;
        layer.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    }

    /// Whether a PDF has a text layer: words that can be searched and copied.
    pub async fn has_words(&self, pdf: &[u8]) -> bool {
        self.layer(pdf).await.split_whitespace().nth(4).is_some()
    }

    async fn read_pdf(&self, pdf: &[u8]) -> Option<Read> {
        let layer = self.layer(pdf).await;
        let layers = layers(&layer);
        let known = !layer.is_empty();
        let mut pages = Vec::new();
        let mut turns = Vec::new();
        for n in 1..=MAX_PAGES {
            let layer_n = layers.get(n as usize - 1).copied();
            if known && layer_n.is_none() {
                break;
            }
            let scanned = scanned(layer_n);
            let mut page = Page { text: layer_n.unwrap_or_default().to_owned(), ocr: scanned, ..Page::default() };
            // pdftoppm fails for a page past the end: that is where the document stops.
            let Some(pgm) = self.render(pdf, n).await else {
                if layer_n.is_none() {
                    break;
                }
                pages.push(page);
                continue;
            };
            page.turned = self.orientation(&pgm).await.unwrap_or(0);
            if page.turned != 0 {
                turns.push(format!("{n}:{}", page.turned));
            } else if scanned {
                self.ocr_into(&pgm, &mut page).await;
                if page.words <= MAX_PHOTO_WORDS {
                    page.photos = self.photos_of(pdf, n).await;
                }
            }
            pages.push(page);
        }
        let upright = if turns.is_empty() { None } else { self.pdf(&["rotate", &turns.join(",")], pdf).await };
        // Turned scans are read from the upright PDF (or turned by OCR itself when that failed).
        for (i, page) in pages.iter_mut().enumerate() {
            if page.turned != 0 && page.ocr {
                let n = u32::try_from(i + 1).ok()?;
                if let Some(pgm) = self.render(upright.as_deref().unwrap_or(pdf), n).await {
                    self.ocr_into(&pgm, page).await;
                }
            }
        }
        pages.iter().any(|p| !p.text.trim().is_empty() || !p.photos.is_empty()).then_some(Read { pages, upright })
    }

    /// One page as a gray picture (PGM).
    async fn render(&self, pdf: &[u8], n: u32) -> Option<Vec<u8>> {
        let p = n.to_string();
        // -scale-to bounds the picture however large the page claims to be.
        let args = ["-r", "200", "-scale-to", "3500", "-gray", "-f", &p, "-l", &p, "-singlefile", "-"];
        self.run(&self.pdftoppm, &args, pdf, MAX_PICTURE).await.filter(|b| !b.is_empty())
    }

    /// Page `n` as a JPEG: small for choosing pages, `large` for reading on a phone.
    pub async fn thumbnail(&self, pdf: &[u8], n: u32, large: bool) -> Option<Vec<u8>> {
        let p = n.to_string();
        let (r, px) = if large { ("150", "1200") } else { ("50", "320") };
        let args = ["-r", r, "-scale-to", px, "-f", &p, "-l", &p, "-singlefile", "-"];
        let ppm = self.run(&self.pdftoppm, &args, pdf, MAX_PICTURE).await.filter(|b| !b.is_empty())?;
        crate::picture::Rgb::from_pnm(&ppm)?.jpeg().ok()
    }

    /// One page in colour (PPM); nothing that is no picture goes on to `picture`.
    async fn render_colour(&self, pdf: &[u8], n: u32) -> Option<Vec<u8>> {
        let p = n.to_string();
        let args = ["-r", "200", "-scale-to", "3500", "-f", &p, "-l", &p, "-singlefile", "-"];
        self.run(&self.pdftoppm, &args, pdf, MAX_PICTURE).await.filter(|b| crate::picture::pnm(b).is_some())
    }

    /// The photos lying on page `n`, cut out and upright.
    pub async fn photos_of(&self, pdf: &[u8], n: u32) -> Vec<Photo> {
        let Some(ppm) = self.render_colour(pdf, n).await else { return Vec::new() };
        let Some(out) = self.run(&self.pdftool, &["picture", "photos"], &ppm, MAX_PICTURE).await else {
            return Vec::new();
        };
        let parts = crate::picture::frames(&out).unwrap_or_default();
        parts.as_chunks::<2>().0.iter().map(|[j, sure]| Photo { jpeg: j.to_vec(), everyday: *sure == b"1" }).collect()
    }

    /// Width, height and dots per inch of the largest picture on the first pages of a PDF, i.e. of
    /// a scan; None for a PDF without pictures.
    pub async fn scan_size(&self, pdf: &[u8]) -> Option<(u32, u32, u32)> {
        let out = self.run(&self.pdfimages, &["-list", "-l", "3", "-"], pdf, MAX_OUTPUT).await?;
        largest_picture(&String::from_utf8_lossy(&out))
    }

    /// The JPEG as a one-page PDF.
    pub async fn jpeg_pdf(&self, jpeg: &[u8]) -> Option<Vec<u8>> {
        crate::pdf::jpeg_size(jpeg)?;
        self.pdf(&["append", ""], jpeg).await
    }

    /// The share of a JPEG (0–1) the largest face covers; `None` when that cannot be told.
    pub async fn face_share(&self, jpeg: &[u8]) -> Option<f32> {
        let ppm = self.render_colour(&self.jpeg_pdf(jpeg).await?, 1).await?;
        let out = self.run(&self.pdftool, &["picture", "faces"], &ppm, MAX_OUTPUT).await?;
        String::from_utf8_lossy(&out).trim().parse().ok()
    }

    /// Page `n` with its scanner streaks wiped out (see `picture::find_streaks`) and, when
    /// `lighten`, made readable (see `picture::enhance`), then read again: the JPEG, its size in
    /// pixels, the page as read from it and how many streaks went. `None` when neither was asked
    /// for or found.
    pub async fn enhance_page(&self, pdf: &[u8], n: u32, lighten: bool) -> Option<(Vec<u8>, u32, u32, Page, u32)> {
        let ppm = self.render_colour(pdf, n).await?;
        let how = if lighten { "enhance" } else { "streaks" };
        let out = self.run(&self.pdftool, &["picture", how], &ppm, MAX_PICTURE).await?;
        let parts = crate::picture::frames(&out)?;
        let (jpeg, pgm) = (parts.first()?, parts.get(1)?);
        let streaks = std::str::from_utf8(parts.get(2)?).ok()?.parse().ok()?;
        let (w, h, _, _) = crate::picture::pnm(pgm)?;
        let mut page = Page::default();
        if !self.ocr_into(pgm, &mut page).await {
            return None;
        }
        Some((jpeg.to_vec(), u32::try_from(w).ok()?, u32::try_from(h).ok()?, page, streaks))
    }

    /// What page `n` looks like; nothing is read.
    pub async fn look(&self, pdf: &[u8], n: u32) -> Option<Look> {
        let ppm = self.render_colour(pdf, n).await?;
        let out = self.run(&self.pdftool, &["picture", "look"], &ppm, MAX_OUTPUT).await?;
        let out = String::from_utf8_lossy(&out);
        let mut f = out.split_whitespace();
        Some(Look {
            tilt: f.next()?.parse().ok()?,
            empty: f.next()? == "1",
            streaks: f.next()?.parse::<u32>().ok()? > 0,
        })
    }

    /// The pages (from 1) of a PDF with `pages` pages that are scans: no usable text layer.
    pub async fn scanned_pages(&self, pdf: &[u8], pages: u32) -> Vec<u32> {
        let layer = self.layer(pdf).await;
        let layers = layers(&layer);
        (1..=pages.min(MAX_PAGES)).filter(|&n| scanned(layers.get(n as usize - 1).copied())).collect()
    }

    async fn orientation(&self, picture: &[u8]) -> Option<i64> {
        let out =
            self.run(&self.tesseract, &["stdin", "stdout", "--psm", "0", "-l", "osd"], picture, MAX_OUTPUT).await?;
        turn_from_osd(&String::from_utf8_lossy(&out))
    }

    /// Reads the page by OCR; false when that failed.
    async fn ocr_into(&self, picture: &[u8], page: &mut Page) -> bool {
        let args = ["stdin", "stdout", "--psm", "1", "-l", &self.languages, "tsv"];
        let Some(out) = self.run(&self.tesseract, &args, picture, MAX_OUTPUT).await else { return false };
        let out = String::from_utf8_lossy(&out);
        let (text, confidence, words) = from_tsv(&out).unwrap_or_else(|| (out.into_owned(), None, 0));
        page.text = text;
        page.confidence = confidence;
        page.words = words;
        page.looks = looks(picture);
        page.ocr = true;
        true
    }

    /// Runs `pdf <args>` (see `crate::pdf`) on `input`.
    pub async fn pdf(&self, args: &[&str], input: &[u8]) -> Option<Vec<u8>> {
        let args: Vec<&str> = std::iter::once("pdf").chain(args.iter().copied()).collect();
        self.run(&self.pdftool, &args, input, MAX_PICTURE).await.filter(|b| !b.is_empty())
    }

    /// An Office file (`ext`: its extension, which LibreOffice needs for CSV) as PDF. LibreOffice
    /// reads only files, so the plaintext lies in a private temporary directory while it runs.
    pub async fn office_pdf(&self, input: &[u8], ext: &str) -> Result<Vec<u8>, &'static str> {
        self.office_pdf_as(input, ext, None).await
    }

    /// `filter`: LibreOffice's import filter with its options, where the file alone does not say enough.
    pub async fn office_pdf_as(&self, input: &[u8], ext: &str, filter: Option<&str>) -> Result<Vec<u8>, &'static str> {
        const FAILED: &str = "Umwandlung fehlgeschlagen";
        let _turn = self.converting.acquire().await.map_err(|_| FAILED)?;
        let dir = TempDir::new().map_err(|e| {
            tracing::warn!("soffice: no temporary directory: {e}");
            FAILED
        })?;
        // No fetching while converting: linked pictures, OLE links and Calc's WEBSERVICE could
        // reach other hosts (or local files) from inside the server.
        let user = dir.0.join("profile/user");
        std::fs::create_dir_all(&user).map_err(|_| FAILED)?;
        std::fs::write(user.join("registrymodifications.xcu"), OFFICE_PROFILE).map_err(|_| FAILED)?;
        let file = dir.0.join(format!("in.{ext}"));
        tokio::fs::write(&file, input).await.map_err(|_| FAILED)?;
        let mut cmd = tokio::process::Command::new(&self.soffice);
        cmd.arg(format!("-env:UserInstallation=file://{}/profile", dir.0.display()))
            .args(["--headless", "--norestore"])
            .args(filter.map(|f| format!("--infilter={f}")))
            .args(["--convert-to", "pdf", "--outdir"])
            .arg(&dir.0)
            .arg(&file)
            // Fontconfig's cache and the like go to the temporary directory, not the data volume.
            .env("HOME", &dir.0)
            // Its own temporary files too: a killed run must not leave plaintext in /tmp.
            .env("TMPDIR", &dir.0)
            .env("http_proxy", "http://127.0.0.1:9")
            .env("https_proxy", "http://127.0.0.1:9")
            .env("no_proxy", "")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Its own process group: the wrapper starts soffice.bin, which must die with it.
            .process_group(0)
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| {
            tracing::warn!("soffice: cannot start: {e}");
            "Umwandlung nicht verfügbar"
        })?;
        // Killed on every way out but a finished run, also when the request is dropped (client gone):
        // kill_on_drop alone reaches only the wrapper, not soffice.bin.
        let mut group = Group(child.id().and_then(|p| i32::try_from(p).ok()));
        let status = match tokio::time::timeout(OFFICE_TIMEOUT, child.wait()).await {
            Ok(s) => s.map_err(|_| FAILED)?,
            Err(_) => {
                tracing::warn!("soffice: took longer than {} s", OFFICE_TIMEOUT.as_secs());
                return Err(FAILED);
            }
        };
        group.0 = None;
        let pdf = tokio::fs::read(dir.0.join("in.pdf")).await.unwrap_or_default();
        if !status.success() || !is_pdf(&pdf) || pdf.len() > crate::documents::MAX_UPLOAD {
            tracing::debug!("soffice: {status}, {} bytes", pdf.len());
            return Err(FAILED);
        }
        Ok(pdf)
    }

    /// Runs a program with `input` on stdin. `None` when it is missing, fails or takes too long.
    async fn run(&self, program: &str, args: &[&str], input: &[u8], limit: u64) -> Option<Vec<u8>> {
        let _turn = self.running.acquire().await.ok()?;
        self.run_for(self.timeout, program, args, input, limit).await
    }

    /// What a DICOM file or a ZIP of them says about itself; `None` when there are no pictures in it.
    pub async fn dicom_info(&self, input: &[u8]) -> Option<crate::health::Health> {
        let _turn = self.converting.acquire().await.ok()?;
        let out = self.run_for(DICOM_TIMEOUT, &self.pdftool, &["dicom", "info"], input, MAX_OUTPUT).await?;
        serde_json::from_slice(&out).ok()
    }

    /// Its pictures as a PDF (see `dicom::pdf`).
    pub async fn dicom_pdf(&self, input: &[u8]) -> Result<Vec<u8>, &'static str> {
        const FAILED: &str = "Die Bilder lassen sich nicht umwandeln";
        let _turn = self.converting.acquire().await.map_err(|_| FAILED)?;
        let limit = crate::documents::MAX_UPLOAD as u64;
        let pdf = self.run_for(DICOM_TIMEOUT, &self.pdftool, &["dicom", "pdf"], input, limit).await;
        pdf.filter(|b| is_pdf(b)).ok_or(FAILED)
    }

    /// Runs `dicom <args>` (see `ct`) on a study; one after the other with other conversions.
    pub async fn dicom_ct(&self, args: &[&str], input: &[u8]) -> Option<Vec<u8>> {
        let _turn = self.converting.acquire().await.ok()?;
        let args: Vec<&str> = std::iter::once("dicom").chain(args.iter().copied()).collect();
        self.run_for(DICOM_TIMEOUT, &self.pdftool, &args, input, crate::documents::MAX_UPLOAD as u64).await
    }

    /// The PDF written anew by Poppler, which reads many damaged ones; None when it cannot either.
    pub async fn repaired_pdf(&self, pdf: &[u8]) -> Option<Vec<u8>> {
        let limit = crate::documents::MAX_UPLOAD as u64;
        self.run(&self.pdftocairo, &["-pdf", "-", "-"], pdf, limit).await.filter(|b| is_pdf(b))
    }

    /// A HEIC or AVIF photo as a one-page PDF.
    pub async fn heif_pdf(&self, photo: &[u8]) -> Option<Vec<u8>> {
        let jpeg = self.run_on_files(&self.heif_dec, &["-q", "90", "in", "out.jpg"], photo, "out.jpg").await?;
        self.jpeg_pdf(&jpeg).await.filter(|b| is_pdf(b))
    }

    /// A TIFF as a PDF with all its pages.
    pub async fn tiff_pdf(&self, tiff: &[u8]) -> Option<Vec<u8>> {
        // Unpacked and packed again (-n -z): JPEG data taken over as it is can come out as an empty page.
        let args = ["-n", "-z", "-o", "out.pdf", "in"];
        self.run_on_files(&self.tiff2pdf, &args, tiff, "out.pdf").await.filter(|b| is_pdf(b))
    }

    /// For programs that only take files: runs in a directory of its own (see `TempDir`) with the
    /// input as `in`, and returns the file `out`.
    async fn run_on_files(&self, program: &str, args: &[&str], input: &[u8], out: &str) -> Option<Vec<u8>> {
        let _turn = self.converting.acquire().await.ok()?;
        let dir = TempDir::new().ok()?;
        tokio::fs::write(dir.0.join("in"), input).await.ok()?;
        let mut cmd = tokio::process::Command::new(program);
        limit_memory(&mut cmd);
        cmd.args(args).current_dir(&dir.0).env("TMPDIR", &dir.0).kill_on_drop(true);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // Its exit code says little: tiff2pdf also complains about files it converted.
        tokio::time::timeout(self.timeout, cmd.status()).await.ok()?.ok()?;
        let out = dir.0.join(out);
        let size = tokio::fs::metadata(&out).await.ok()?.len();
        if size == 0 || size > crate::documents::MAX_UPLOAD as u64 {
            return None;
        }
        tokio::fs::read(&out).await.ok()
    }

    async fn run_for(
        &self,
        longest: Duration,
        program: &str,
        args: &[&str],
        input: &[u8],
        limit: u64,
    ) -> Option<Vec<u8>> {
        // Why a program failed, without its output: the server must not leak what it reads. The
        // first line of its error output names the error (poppler, Tesseract), not the content.
        let name = format!("{} {}", program.rsplit('/').next().unwrap_or(program), args.first().unwrap_or(&""));
        let mut cmd = tokio::process::Command::new(program);
        limit_memory(&mut cmd);
        let mut child = match cmd
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            // One thread per Tesseract run: the slots, not OpenMP, decide how much runs at once.
            .env("OMP_THREAD_LIMIT", "1")
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("{name}: cannot start: {e}");
                return None;
            }
        };
        let mut stdin = child.stdin.take()?;
        let mut stdout = child.stdout.take()?;
        let stderr = child.stderr.take()?;
        let work = async move {
            let feed = async move {
                let _ = stdin.write_all(input).await;
            };
            let mut out = Vec::new();
            let mut limited = (&mut stdout).take(limit);
            let (_, read, errors) = tokio::join!(feed, limited.read_to_end(&mut out), first_line(stderr));
            read.map_err(|e| format!("reading its output: {e}"))?;
            if out.len() as u64 >= limit {
                // Cut off: the program would block writing the rest until the timeout.
                let _ = child.start_kill();
                return Err(format!("output over {limit} bytes"));
            }
            let status = child.wait().await.map_err(|e| e.to_string())?;
            if status.success() { Ok(out) } else { Err(format!("{status}: {errors}")) }
        };
        match tokio::time::timeout(longest, work).await {
            Ok(Ok(out)) => Some(out),
            Ok(Err(why)) => {
                tracing::debug!("{name}: {why}");
                None
            }
            Err(_) => {
                tracing::warn!("{name}: took longer than {} s", longest.as_secs());
                None
            }
        }
    }
}

/// What makes a scanned page hard to read, in words for the person. Empty when all is well.
pub fn issues(p: &Page) -> Vec<String> {
    let mut why = Vec::new();
    if !p.ocr || uwudocs_recognize::pages::blank(&p.text) {
        return why;
    }
    if let Some(c) = p.confidence
        && c < 70.0
    {
        why.push(format!("Text schwer lesbar (OCR-Sicherheit {c:.0} %)"));
    }
    if let Some(l) = p.looks {
        if l.brightness < 90.0 {
            why.push("sehr dunkel".to_owned());
        }
        if l.contrast < 100.0 {
            why.push("blass, wenig Kontrast".to_owned());
        }
        if l.sharpness > 0.0 && l.sharpness < 18.0 {
            why.push("unscharf".to_owned());
        }
    }
    why
}

/// `issues` of every page; with several pages each says which.
pub fn quality(pages: &[Page]) -> Vec<String> {
    let several = pages.len() > 1;
    pages
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let why = issues(p);
            (!why.is_empty())
                .then(|| if several { format!("Seite {}: {}", i + 1, why.join(", ")) } else { why.join(", ") })
        })
        .collect()
}

/// A mail's text for recognition and search: sender, recipients, date and subject as lines, then
/// the text bodies (HTML turned into text). Attachments are left out.
pub fn mail_text(bytes: &[u8]) -> Option<String> {
    let m = mail_parser::MessageParser::default().parse(bytes)?;
    let people = |a| people(a).join(", ");
    let mut text = format!("Von: {}\nAn: {}\n", people(m.from()), people(m.to()));
    if let Some(d) = m.date() {
        text += &format!("Datum: {:02}.{:02}.{}\n", d.day, d.month, d.year);
    }
    text += &format!("Betreff: {}\n", m.subject().unwrap_or_default());
    for body in (0..).map_while(|i| m.body_text(i)) {
        text += "\n";
        text += &body;
    }
    Some(text)
}

/// A private temporary directory (0700), removed with everything in it when dropped.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!("uwudocs-{}", &crate::random_token()[..16]));
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A child's process group (see `process_group(0)`), killed whole when dropped while still set.
struct Group(Option<i32>);

impl Drop for Group {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        if let Some(pid) = self.0 {
            // SAFETY: plain syscall; the group id is the child's pid, which is still ours (not reaped).
            unsafe { kill(-pid, 9) };
        }
    }
}

/// A mail's addresses as `Name <address>`, or whichever of the two is there.
pub fn people(a: Option<&mail_parser::Address>) -> Vec<String> {
    let all = a.into_iter().flat_map(|a| a.iter());
    all.map(|p| match (p.name(), p.address()) {
        (Some(n), Some(a)) => format!("{n} <{a}>"),
        (n, a) => n.or(a).unwrap_or_default().to_owned(),
    })
    .collect()
}

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn limit_memory(cmd: &mut tokio::process::Command) {
    unsafe extern "C" {
        fn setrlimit(resource: i32, rlim: *const [u64; 2]) -> i32;
    }
    const RLIMIT_AS: i32 = 9;
    // SAFETY: runs in the forked child before exec; setrlimit is async-signal-safe and allocates nothing.
    unsafe {
        cmd.pre_exec(|| {
            if setrlimit(RLIMIT_AS, &[MAX_MEMORY, MAX_MEMORY]) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
}

// shortcut: no per-program memory limit elsewhere; compose's mem_limit bounds the container.
#[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
fn limit_memory(_: &mut tokio::process::Command) {}

/// The first line of a program's error output, at most 200 bytes; the rest is read and dropped,
/// so the program never blocks on a full pipe.
async fn first_line(mut r: impl tokio::io::AsyncRead + Unpin) -> String {
    let (mut kept, mut buf) = (Vec::new(), [0u8; 1024]);
    while let Ok(n @ 1..) = r.read(&mut buf).await {
        let room = 200usize.saturating_sub(kept.len());
        kept.extend_from_slice(&buf[..n.min(room)]);
    }
    String::from_utf8_lossy(&kept).lines().next().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_osd_and_looks() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   5\t1\t1\t1\t1\t1\t0\t0\t9\t9\t90\tSehr\n5\t1\t1\t1\t1\t2\t0\t0\t9\t9\t50\tgeehrte\n\
                   5\t1\t1\t1\t2\t1\t0\t0\t9\t9\t-1\t \n5\t1\t2\t1\t1\t1\t0\t0\t9\t9\t80\tGruss\n";
        let (text, conf, words) = from_tsv(tsv).unwrap();
        assert_eq!(words, 1, "only Sehr is sure enough");
        assert_eq!(text, "Sehr geehrte\n\nGruss");
        assert!((conf.unwrap() - (90.0 * 4.0 + 50.0 * 7.0 + 80.0 * 5.0) / 16.0).abs() < 0.01);
        assert!(from_tsv("Praxis Dr. Muster").is_none());
        let osd = "Page number: 0\nOrientation in degrees: 180\nRotate: 180\nOrientation confidence: 12.5\n";
        assert_eq!(turn_from_osd(osd), Some(180));
        assert_eq!(turn_from_osd(&osd.replace("12.5", "0.4")), None);
        // White page with one black bar: bright, sharp edges.
        let (w, h) = (20usize, 10usize);
        let mut pgm = format!("P5\n# c\n{w} {h}\n255\n").into_bytes();
        pgm.extend((0..w * h).map(|i| if (i % w) < 4 { 0 } else { 255 }));
        let l = looks(&pgm).unwrap();
        assert!(l.brightness > 150.0 && l.contrast > 50.0 && l.sharpness > 100.0, "{l:?}");
        assert!(looks(b"P5\n99999 99999\n255\n").is_none());
        let bad = Page { ocr: true, text: "x".repeat(50), confidence: Some(41.0), ..Page::default() };
        assert_eq!(quality(&[bad]), ["Text schwer lesbar (OCR-Sicherheit 41 %)"]);
    }

    #[test]
    fn pdf_header_may_come_late() {
        assert!(is_pdf(b"%PDF-1.7\n"));
        assert!(is_pdf(b"\r\n\xef\xbb\xbf%PDF-1.4\n"));
        assert!(!is_pdf(b"Hallo %PD"));
    }

    #[test]
    fn the_scan_is_the_largest_picture() {
        let list = "page   num  type   width height color comp bpc  enc interp  object ID x-ppi y-ppi size ratio\n\
                    ----\n   1     0 image    2480  3508  rgb     3   8  jpeg   no         8  0   300   300 1200K 4.7%\n   \
                    1     1 image     100   100  gray    1   8  image  no         9  0    72    72  1K 10%\n";
        assert_eq!(super::largest_picture(list), Some((2480, 3508, 300)));
        let logo = "   1     0 image     600   300  rgb     3   8  jpeg   no         8  0   300   300 10K 4.7%\n";
        assert_eq!(super::largest_picture(logo), None);
        assert_eq!(super::largest_picture(""), None);
    }

    #[test]
    fn mail_text_has_headers_and_html_body() {
        let eml =
            b"From: Shop <rechnung@shop.example>\r\nTo: mini@example.com\r\nDate: Mon, 1 Dec 2025 10:00:00 +0100\r\n\
Subject: Ihre Rechnung 4711\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Gesamtbetrag <b>42,00 EUR</b></p>";
        let text = super::mail_text(eml).unwrap();
        assert!(
            text.starts_with("Von: Shop <rechnung@shop.example>\nAn: mini@example.com\nDatum: 01.12.2025\n"),
            "{text}"
        );
        assert!(text.contains("Betreff: Ihre Rechnung 4711\n"), "{text}");
        assert!(text.contains("Gesamtbetrag 42,00 EUR"), "{text}");
        assert!(!text.contains("<p>"), "{text}");
    }
}
