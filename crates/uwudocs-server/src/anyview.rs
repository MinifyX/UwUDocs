//! Any file as a PDF, so the viewer has something to show for every document. Told apart by what
//! is in the file, not by its name. Where nothing can draw a file, its page says why and shows what
//! can be read from it: there is always a page.

use std::io::{Cursor, Read};

use lopdf::{Document, Object, Stream, dictionary};

use crate::extract::{Extractor, is_pdf};

/// Formats LibreOffice opens, by extension; used where the bytes say nothing better.
const OFFICE: &[&str] = &[
    "doc", "docx", "docm", "dot", "dotx", "dotm", "odt", "ott", "fodt", "rtf", "wps", "wpd", "sxw", "pages", "xls",
    "xlsx", "xlsm", "xlsb", "xlt", "xltx", "ods", "ots", "fods", "csv", "tsv", "sxc", "numbers", "ppt", "pptx", "pptm",
    "pps", "ppsx", "pot", "potx", "odp", "otp", "fodp", "sxi", "key", "odg", "fodg", "vsd", "vsdx", "pub", "wmf",
    "emf", "pcx", "ppm", "pgm", "pbm",
];
/// Pictures LibreOffice draws on one page. What it cannot read it takes for text: many pages of nonsense.
const PICTURES: &[&str] =
    &["png", "jpg", "gif", "webp", "bmp", "psd", "tif", "pcx", "ppm", "pgm", "pbm", "wmf", "emf", "svg"];
/// Text shown at most.
const MAX_TEXT: usize = 1024 * 1024;
/// Entries of an archive listed at most.
const MAX_ENTRIES: usize = 2000;
const LINES_PER_PAGE: usize = 60;
const CHARS_PER_LINE: usize = 95;

const LOCKED: &str = "Diese Datei ist mit einem Passwort geschützt und lässt sich deshalb hier nicht anzeigen.";
const BROKEN: &str = "Diese Datei ist beschädigt oder unvollständig. Das hier ließ sich noch lesen:";
const FOREIGN: &str = "Für diese Art Datei gibt es keine Ansicht. Das steckt darin:";

#[derive(Debug, PartialEq, Clone, Copy)]
enum Way {
    Pdf,
    /// Through LibreOffice, with this extension.
    Office(&'static str),
    Heif,
    Tiff,
    Jpeg2000,
    Outlook,
    Mail,
    Text,
    Archive,
    Locked,
    Unknown,
}

/// What a file is; `ct` and the name only decide where the bytes do not.
fn way(b: &[u8], name: &str, ct: &str) -> Way {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    let known = OFFICE.iter().copied().find(|e| *e == ext);
    if is_pdf(b) {
        return Way::Pdf;
    }
    for (magic, as_ext) in
        [(&b"\x89PNG"[..], "png"), (b"\xFF\xD8\xFF", "jpg"), (b"GIF8", "gif"), (b"8BPS", "psd"), (b"{\\rtf", "rtf")]
    {
        if b.starts_with(magic) {
            return Way::Office(as_ext);
        }
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return Way::Office("webp");
    }
    // "BM" alone also starts plain texts: the reserved bytes of the header must be zero.
    if b.starts_with(b"BM") && b.get(6..10) == Some(&[0; 4]) {
        return Way::Office("bmp");
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        return Way::Tiff;
    }
    if b.get(4..12) == Some(b"jP  \r\n\x87\n") || b.starts_with(b"\xFF\x4F\xFF\x51") {
        return Way::Jpeg2000;
    }
    const HEIF: [&[u8]; 8] = [b"heic", b"heix", b"hevc", b"heim", b"mif1", b"msf1", b"avif", b"avis"];
    if b.get(4..8) == Some(b"ftyp") && b.get(8..12).is_some_and(|k| HEIF.contains(&k)) {
        return Way::Heif;
    }
    if b.starts_with(b"PK\x03\x04") {
        return zip_way(b).or(known.map(Way::Office)).unwrap_or(Way::Archive);
    }
    if b.starts_with(b"\xD0\xCF\x11\xE0") {
        return ole_way(b).or(known.map(Way::Office)).unwrap_or(Way::Unknown);
    }
    if ext == "eml" || ct.starts_with("message/rfc822") {
        return Way::Mail;
    }
    if let Some(text) = decode(b) {
        let head: String = text.trim_start().chars().take(400).collect::<String>().to_ascii_lowercase();
        if head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg")) {
            return Way::Office("svg");
        }
        if head.starts_with("<!doctype html") || head.starts_with("<html") || matches!(ext, "html" | "htm") {
            return Way::Office("html");
        }
        // Text is only something else where the name says a table or a flat document.
        return match known {
            Some(e @ ("csv" | "tsv" | "fodt" | "fods" | "fodp" | "fodg")) => Way::Office(e),
            _ => Way::Text,
        };
    }
    known.map_or(Way::Unknown, Way::Office)
}

fn zip_way(b: &[u8]) -> Option<Way> {
    let mut z = zip::ZipArchive::new(Cursor::new(b)).ok()?;
    let mut kind = String::new();
    if let Ok(f) = z.by_name("mimetype") {
        let _ = f.take(200).read_to_string(&mut kind);
    }
    for (what, ext) in [("text", "odt"), ("spreadsheet", "ods"), ("presentation", "odp"), ("graphics", "odg")] {
        if kind.trim().starts_with(&format!("application/vnd.oasis.opendocument.{what}")) {
            return Some(Way::Office(ext));
        }
    }
    if !z.file_names().flatten().any(|n| n == "[Content_Types].xml") {
        return None;
    }
    [("word/", "docx"), ("xl/", "xlsx"), ("ppt/", "pptx")]
        .into_iter()
        .find(|(dir, _)| z.file_names().flatten().any(|n| n.starts_with(dir)))
        .map(|(_, ext)| Way::Office(ext))
}

fn ole_way(b: &[u8]) -> Option<Way> {
    let f = cfb::CompoundFile::open(Cursor::new(b)).ok()?;
    let has = |p: &str| f.exists(p);
    Some(if has("/EncryptedPackage") {
        Way::Locked
    } else if has("/__properties_version1.0") {
        Way::Outlook
    } else if has("/WordDocument") {
        Way::Office("doc")
    } else if has("/Workbook") || has("/Book") {
        Way::Office("xls")
    } else if has("/PowerPoint Document") {
        Way::Office("ppt")
    } else {
        return None;
    })
}

fn utf16(b: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
    String::from_utf16_lossy(&units)
}

/// Text in one of the usual encodings; None for binary data.
pub(crate) fn decode(b: &[u8]) -> Option<String> {
    let text = match b {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => match std::str::from_utf8(b) {
            Ok(t) => t.to_owned(),
            Err(_) => b.iter().map(|&c| windows_1252(c)).collect(),
        },
    };
    let odd = text.chars().filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}' | '\u{1b}')).count();
    (odd * 200 <= text.chars().count()).then_some(text)
}

fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    if (0x80..0xA0).contains(&b) { HIGH[usize::from(b - 0x80)] } else { char::from(b) }
}

/// An Outlook mail (.msg) as text.
fn outlook(b: &[u8]) -> Option<String> {
    let mut f = cfb::CompoundFile::open(Cursor::new(b)).ok()?;
    let mut bytes = |path: String| {
        let mut out = Vec::new();
        f.open_stream(path).ok()?.take(MAX_TEXT as u64).read_to_end(&mut out).ok()?;
        Some(out)
    };
    // 001F: UTF-16, 001E: the old 8-bit strings, 0102: bytes (HTML).
    let mut read = |path: &str| {
        let text = match bytes(format!("{path}001F")) {
            Some(wide) => utf16(&wide, u16::from_le_bytes),
            None => decode(&bytes(format!("{path}001E")).or_else(|| bytes(format!("{path}0102")))?)?,
        };
        Some(text.trim_matches('\0').to_owned()).filter(|t| !t.trim().is_empty())
    };
    let mut out = String::new();
    for (label, id) in [("Von", "0C1A"), ("An", "0E04"), ("Cc", "0E03"), ("Betreff", "0037")] {
        if let Some(v) = read(&format!("/__substg1.0_{id}")) {
            out += &format!("{label}: {v}\n");
        }
    }
    let body = match read("/__substg1.0_1000") {
        Some(text) => Some(text),
        None => read("/__substg1.0_1013").map(|html| mail_parser::decoders::html::html_to_text(&html)),
    };
    out += &format!("\n{}\n", body.unwrap_or_else(|| "(Der Text der Mail ist nicht lesbar.)".into()));
    let mut names = Vec::new();
    for n in 0..200 {
        let dir = format!("/__attach_version1.0_#{n:08X}");
        let name = match read(&format!("{dir}/__substg1.0_3707")) {
            Some(long) => Some(long),
            None => read(&format!("{dir}/__substg1.0_3704")),
        };
        match name {
            Some(name) => names.push(name),
            None => break,
        }
    }
    if !names.is_empty() {
        out += &format!("\nAnhänge:\n- {}\n", names.join("\n- "));
    }
    Some(out)
}

fn size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} Byte"),
        1024..1_048_576 => format!("{} KB", n / 1024),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0).replace('.', ","),
    }
}

fn archive(b: &[u8]) -> Option<String> {
    let mut z = zip::ZipArchive::new(Cursor::new(b)).ok()?;
    let count = z.len();
    let mut out = format!("ZIP-Archiv, Einträge: {count}\n\n");
    for i in 0..count.min(MAX_ENTRIES) {
        if let Ok(f) = z.by_index_raw(i) {
            let name = f.name().unwrap_or("(Name nicht lesbar)".into());
            out += &format!("{name}  ({})\n", size(f.size()));
        }
    }
    if count > MAX_ENTRIES {
        out += &format!("… und {} weitere\n", count - MAX_ENTRIES);
    }
    Some(out)
}

/// What can be told about any bytes: readable pieces and the start as hex.
fn insides(b: &[u8]) -> String {
    let mut out = String::new();
    let runs = b[..b.len().min(MAX_TEXT)].split(|c| !(0x20..0x7F).contains(c)).filter(|r| r.len() >= 8);
    for run in runs.take(100) {
        out += &format!("{}\n", String::from_utf8_lossy(&run[..run.len().min(200)]));
    }
    if !out.is_empty() {
        out += "\n";
    }
    out += "Anfang der Datei:\n";
    for (i, row) in b[..b.len().min(512)].chunks(16).enumerate() {
        let hex: Vec<String> = row.iter().map(|c| format!("{c:02x}")).collect();
        out += &format!("{:04x}  {}\n", i * 16, hex.join(" "));
    }
    out
}

/// A JPEG 2000 picture as a one-page PDF: PDFs take it as it is.
fn jpeg2000(b: &[u8]) -> Option<Vec<u8>> {
    let four = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let (w, h) = if b.starts_with(b"\xFF\x4F") {
        (four(8)?.checked_sub(four(16)?)?, four(12)?.checked_sub(four(20)?)?)
    } else {
        let at = b.windows(4).take(4096).position(|w| w == b"ihdr")?;
        (four(at + 8)?, four(at + 4)?)
    };
    if w == 0 || h == 0 {
        return None;
    }
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let image = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => i64::from(w), "Height" => i64::from(h),
            "Filter" => "JPXDecode",
        },
        b.to_vec(),
    ));
    let height = 595.0 * h as f32 / w as f32;
    let draw = format!("q 595 0 0 {height:.2} 0 0 cm /Im0 Do Q");
    let content = doc.add_object(Stream::new(dictionary! {}, draw.into_bytes()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => tree, "Contents" => content,
        "Resources" => dictionary! {"XObject" => dictionary! {"Im0" => image}},
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), height.into()],
    });
    finish(doc, tree, vec![page.into()])
}

fn finish(mut doc: Document, tree: lopdf::ObjectId, kids: Vec<Object>) -> Option<Vec<u8>> {
    let count = i64::try_from(kids.len()).ok()?;
    doc.objects.insert(tree, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => count}));
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => tree});
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).ok()?;
    Some(out)
}

/// Plain text as a PDF, drawn here without any program: this one cannot fail. Letters outside
/// Latin-1 (and a few signs) become "?"; `text_pdf` tries LibreOffice first, which has them all.
fn plain_pdf(text: &str) -> Vec<u8> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let chars: Vec<char> = line.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect();
        if chars.is_empty() {
            lines.push(String::new());
        }
        lines.extend(chars.chunks(CHARS_PER_LINE).map(|c| c.iter().collect()));
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier", "Encoding" => "WinAnsiEncoding",
    });
    let mut kids: Vec<Object> = Vec::new();
    for page in lines.chunks(LINES_PER_PAGE) {
        let mut content = b"BT /F1 9 Tf 12 TL 40 790 Td".to_vec();
        for line in page {
            content.extend(b" (");
            content.extend(crate::dicom::win_ansi(line));
            content.extend(b") Tj T*");
        }
        content.extend(b" ET");
        let content = doc.add_object(Stream::new(dictionary! {}, content));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => content,
            "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}},
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        kids.push(page.into());
    }
    finish(doc, tree, kids).expect("a PDF in memory")
}

/// Text as a PDF; true when it is drawn as well as it can be.
async fn text_pdf(ex: &Extractor, text: &str) -> (Vec<u8>, bool) {
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = &text[..end];
    let latin = text.chars().all(|c| c.is_ascii() || ('\u{a0}'..='\u{ff}').contains(&c) || "€„“”‘’…–—•".contains(c));
    if !latin {
        // The byte order mark tells LibreOffice that it is UTF-8.
        let marked = [b"\xEF\xBB\xBF", text.as_bytes()].concat();
        if let Ok(pdf) = ex.office_pdf(&marked, "txt").await {
            return (pdf, true);
        }
    }
    (plain_pdf(text), latin)
}

/// A table as text: LibreOffice has to be told what separates the columns (";" in most German ones,
/// where the comma is in the amounts) and how the letters are written.
async fn table(ex: &Extractor, bytes: &[u8], ext: &str) -> Option<Vec<u8>> {
    let text = decode(bytes)?;
    let line = text.lines().next().unwrap_or_default();
    // The last of the most frequent: ";" before "," at a draw.
    let sep = [',', '\t', ';'].into_iter().max_by_key(|c| line.matches(*c).count())?;
    // Every column as text (2): otherwise "42,00" turns into 42, and dates and long numbers change too.
    let columns = text.lines().take(1000).map(|l| l.matches(sep).count() + 1).max()?.min(200);
    let as_text: Vec<String> = (1..=columns).map(|c| format!("{c}/2")).collect();
    // Separator, quotes, UTF-8 (76), from line 1, columns.
    let filter = format!("CSV:{},34,76,1,{}", u32::from(sep), as_text.join("/"));
    ex.office_pdf_as(text.as_bytes(), ext, Some(&filter)).await.ok()
}

/// Through LibreOffice; None when it fails, or took the file for a text it is not.
async fn office(ex: &Extractor, bytes: &[u8], ext: &str) -> Option<Vec<u8>> {
    let pdf = ex.office_pdf(bytes, ext).await.ok()?;
    if PICTURES.contains(&ext) && Document::load_mem(&pdf).is_ok_and(|d| d.get_pages().len() != 1) {
        return None;
    }
    Some(pdf)
}

/// As a PDF by the programs for its kind; None when there is none or it failed.
async fn drawn(ex: &Extractor, bytes: &[u8], way: Way) -> Option<Vec<u8>> {
    match way {
        Way::Pdf => ex.repaired_pdf(bytes).await,
        Way::Office(ext @ ("csv" | "tsv")) => table(ex, bytes, ext).await,
        Way::Office(ext) => office(ex, bytes, ext).await,
        Way::Heif => ex.heif_pdf(bytes).await,
        Way::Tiff => match ex.tiff_pdf(bytes).await {
            Some(pdf) => Some(pdf),
            None => office(ex, bytes, "tif").await,
        },
        Way::Jpeg2000 => jpeg2000(bytes),
        _ => None,
    }
}

/// The text of files that are neither PDF nor a picture OCR takes as it is: Office files, HEIC
/// photos, Outlook mails, texts in old encodings. None: not one of these, or nothing came out.
// shortcut: one text for the whole file. As pages they would be taken for scans to split.
pub(crate) async fn text(ex: &Extractor, bytes: &[u8], name: &str, ct: &str) -> Option<String> {
    let text = match way(bytes, name, ct) {
        Way::Text | Way::Office("csv" | "tsv") => decode(bytes)?,
        Way::Outlook => outlook(bytes)?,
        way @ (Way::Office(_) | Way::Heif | Way::Jpeg2000) => {
            let pdf = drawn(ex, bytes, way).await?;
            ex.text(&pdf).await?.replace(crate::extract::PAGE_BREAK, "\n")
        }
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

/// The file as a PDF, whatever it is, and whether that is worth keeping (a program that failed may
/// work the next time). `text` is what was read from it, for files nothing can draw.
pub(crate) async fn pdf(ex: &Extractor, bytes: &[u8], name: &str, ct: &str, text: &str) -> (Vec<u8>, bool) {
    let way = way(bytes, name, ct);
    if let Some(pdf) = drawn(ex, bytes, way).await {
        return (pdf, true);
    }
    let locked = way == Way::Locked || (way == Way::Pdf && bytes.windows(8).any(|w| w == b"/Encrypt"));
    let whole = match way {
        Way::Mail => crate::extract::mail_text(bytes),
        Way::Outlook => outlook(bytes),
        Way::Archive => archive(bytes),
        Way::Text => decode(bytes),
        // What no program could draw is often still text (a table, a web page).
        Way::Office("csv" | "tsv" | "html" | "svg") => decode(bytes),
        _ => None,
    };
    if let Some(t) = whole.filter(|t| !t.trim().is_empty()) {
        let (pdf, good) = text_pdf(ex, &t).await;
        return (pdf, good && !matches!(way, Way::Office(_)));
    }
    let mut page = format!("{name}\n{}\n\n", size(bytes.len() as u64));
    if bytes.iter().all(u8::is_ascii_whitespace) {
        page += "Diese Datei ist leer.\n";
    } else if locked {
        page += &format!("{LOCKED}\n");
    } else {
        page += if way == Way::Unknown { FOREIGN } else { BROKEN };
        page += "\n\n";
        page += &if text.trim().is_empty() { insides(bytes) } else { text.to_owned() };
    }
    let (pdf, _) = text_pdf(ex, &page).await;
    // Broken for good, or only a program out of order: tried again at the next look.
    (pdf, locked || way == Way::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bytes_decide_not_the_name() {
        for (b, name, want) in [
            (&b"%PDF-1.7"[..], "a.jpg", Way::Pdf),
            (b"\xFF\xD8\xFF\xE0", "scan.pdf", Way::Office("jpg")),
            (b"II*\0", "a.pdf", Way::Tiff),
            (b"\0\0\0\x18ftypheic", "a", Way::Heif),
            (b"BM Rechnung", "a.txt", Way::Text),
            (b"BM\x10\0\0\0\0\0\0\0", "a", Way::Office("bmp")),
            (b"a;b\n1;2", "a.csv", Way::Office("csv")),
            (b"{\"a\":1}", "a.json", Way::Text),
            (b"<!DOCTYPE html><p>x", "a", Way::Office("html")),
            (b"From: a@b.c\r\n\r\nHallo", "a.eml", Way::Mail),
            (b"\x7fELF\0\0\0\x01\x02\x03", "a.bin", Way::Unknown),
            (b"PK\x03\x04kaputt", "a.docx", Way::Office("docx")),
            (b"PK\x03\x04kaputt", "a.zip", Way::Archive),
        ] {
            assert_eq!(way(b, name, ""), want, "{name}");
        }
    }

    #[test]
    fn text_in_the_usual_encodings() {
        assert_eq!(decode("Grüße €".as_bytes()).as_deref(), Some("Grüße €"));
        assert_eq!(decode(b"Gr\xfc\xdfe \x80").as_deref(), Some("Grüße €"));
        assert_eq!(decode(b"\xFF\xFEh\0i\0").as_deref(), Some("hi"));
        assert_eq!(decode(&(0..=255).collect::<Vec<u8>>()), None);
    }

    #[test]
    fn an_outlook_mail_as_text() {
        let mut f = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        f.create_storage("/__attach_version1.0_#00000000").unwrap();
        for (path, bytes) in [
            ("/__properties_version1.0", vec![0; 32]),
            ("/__substg1.0_0037001F", wide("Ihre Rechnung")),
            ("/__substg1.0_0C1A001E", b"M\xfcller".to_vec()),
            ("/__substg1.0_1000001F", wide("Betrag: 12 €")),
            ("/__attach_version1.0_#00000000/__substg1.0_3707001F", wide("rechnung.pdf")),
        ] {
            std::io::Write::write_all(&mut f.create_stream(path).unwrap(), &bytes).unwrap();
        }
        f.flush().unwrap();
        let bytes = f.into_inner().into_inner();
        assert_eq!(way(&bytes, "a", ""), Way::Outlook);
        let text = outlook(&bytes).unwrap();
        assert_eq!(text, "Von: Müller\nBetreff: Ihre Rechnung\n\nBetrag: 12 €\n\nAnhänge:\n- rechnung.pdf\n");
    }

    /// With the real programs, in the image: every file of the directory in UWUDOCS_SAMPLES becomes a
    /// PDF that Poppler draws. Prints which ones only got an explaining page.
    #[tokio::test]
    #[ignore = "needs the programs of the image and a directory of files"]
    async fn real_files() {
        let mut files: Vec<_> =
            std::fs::read_dir(std::env::var("UWUDOCS_SAMPLES").unwrap()).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        let files = std::sync::Arc::new(files);
        // Several at once, each with programs of its own: LibreOffice alone takes seconds for every file.
        let all: Vec<_> = (0..6)
            .map(|k| {
                let files = files.clone();
                tokio::spawn(async move {
                    let mut ex = Extractor::default();
                    // By itself it would be this test.
                    ex.pdftool = "/usr/local/bin/uwudocs-server".into();
                    let mut bad = Vec::new();
                    for path in files.iter().skip(k).step_by(6) {
                        bad.extend(real_file(&ex, path).await);
                    }
                    bad
                })
            })
            .collect();
        let mut bad = Vec::new();
        for part in all {
            bad.extend(part.await.unwrap());
        }
        assert!(bad.is_empty(), "nothing to see: {bad:?}");
    }

    async fn real_file(ex: &Extractor, path: &std::path::Path) -> Option<String> {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(path).unwrap();
        let start = std::time::Instant::now();
        // As the page picture does it: a sound PDF is drawn as it is.
        let own = is_pdf(&bytes) && ex.thumbnail(&bytes, 1, false).await.is_some();
        let (pdf, keep) = pdf(ex, &bytes, &name, "", "").await;
        let took = start.elapsed().as_millis();
        let pages = Document::load_mem(&pdf).map_or(0, |d| d.get_pages().len());
        let drawn = ex.thumbnail(&pdf, 1, false).await.is_some();
        let found = super::text(ex, &bytes, &name, "").await.unwrap_or_default().split_whitespace().count();
        let text = ex.text(&pdf).await.unwrap_or_default();
        let explained = [LOCKED, BROKEN, FOREIGN].iter().any(|t| text.contains(t.get(..20).unwrap()));
        let head: String = text.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
        println!(
            "{name}: {pages} S., own {own}, keep {keep}, erklärt {explained}, {found} Wörter gelesen, {took} ms: {head}"
        );
        (pages == 0 || !drawn).then_some(name)
    }

    /// Whatever the bytes, and with no program at all: a PDF with at least one page.
    #[tokio::test]
    async fn every_file_gets_a_page() {
        let mut ex = Extractor::with_programs("/nope", "/nope", "/nope");
        for p in [&mut ex.soffice, &mut ex.pdftool, &mut ex.pdftocairo, &mut ex.heif_dec, &mut ex.tiff2pdf] {
            *p = "/nope".into();
        }
        let noise: Vec<u8> = (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let mut files: Vec<(Vec<u8>, usize)> =
            vec![(Vec::new(), 1), (noise.clone(), 1), ("Zeile\n".repeat(200).into_bytes(), 4)];
        for magic in [
            &b"%PDF-1.4 /Encrypt"[..],
            b"\x89PNG",
            b"\xFF\xD8\xFF",
            b"II*\0",
            b"\0\0\0\x18ftypheic",
            b"\0\0\0\x0cjP  \r\n\x87\n",
            b"\xFF\x4F\xFF\x51",
            b"PK\x03\x04",
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1",
            b"RIFF0000WEBP",
            b"{\\rtf",
            b"<svg",
        ] {
            files.push((magic.to_vec(), 1));
            files.push(([magic, &noise[..]].concat(), 1));
        }
        for (b, at_least) in files {
            for name in ["a", "a.pdf", "a.docx", "a.eml", "a.msg", "Ünï.zip"] {
                // The long text is only long where it is taken as text.
                let at_least = if matches!(name, "a.eml") { 1 } else { at_least };
                let (pdf, _) = pdf(&ex, &b, name, "", "").await;
                let pages = Document::load_mem(&pdf).expect("a PDF").get_pages().len();
                assert!(pages >= at_least, "{name}, {:?}", &b[..b.len().min(8)]);
            }
        }
    }
}
