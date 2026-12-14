//! Scanned pages (JPEG) as one PDF, so a scan is one document like a scan from ML Kit. The JPEGs
//! go in unchanged (DCTDecode); each page is A4 wide and as tall as the picture needs.

use std::fmt::Write as _;

/// A4 width in PDF points.
const PAGE_WIDTH: f64 = 595.0;

/// One PDF with a page per JPEG. Fails on a picture that is not a baseline/progressive JPEG.
pub fn from_jpegs(pages: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("Der Scan hat keine Seiten.".into());
    }
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    // Objects: 1 catalog, 2 pages, then per page: page, image, content.
    let count = pages.len();
    let page_ids: Vec<usize> = (0..count).map(|i| 3 + 3 * i).collect();

    let mut object = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };

    object(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids = page_ids.iter().fold(String::new(), |mut s, id| {
        let _ = write!(s, "{id} 0 R ");
        s
    });
    object(&mut out, format!("<< /Type /Pages /Kids [{}] /Count {count} >>", kids.trim_end()).as_bytes());

    for (i, jpeg) in pages.iter().enumerate() {
        let info = jpeg_info(jpeg).ok_or_else(|| format!("Seite {} ist kein JPEG.", i + 1))?;
        let (image, content) = (page_ids[i] + 1, page_ids[i] + 2);
        let height = (PAGE_WIDTH * f64::from(info.height) / f64::from(info.width)).round();
        object(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_WIDTH} {height}] \
                 /Resources << /XObject << /Im0 {image} 0 R >> >> /Contents {content} 0 R >>"
            )
            .as_bytes(),
        );
        let space = match info.components {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        // Adobe's CMYK JPEGs are stored inverted.
        let decode = if info.components == 4 { " /Decode [1 0 1 0 1 0 1 0]" } else { "" };
        let mut body = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {space} \
             /BitsPerComponent 8 /Filter /DCTDecode{decode} /Length {} >>\nstream\n",
            info.width,
            info.height,
            jpeg.len()
        )
        .into_bytes();
        body.extend_from_slice(jpeg);
        body.extend_from_slice(b"\nendstream");
        object(&mut out, &body);
        let draw = format!("q {PAGE_WIDTH} 0 0 {height} 0 0 cm /Im0 Do Q");
        object(&mut out, format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).as_bytes());
    }

    let xref = out.len();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for offset in &offsets {
        let _ = writeln!(table, "{offset:010} 00000 n ");
    }
    let _ = write!(table, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1);
    out.extend_from_slice(table.as_bytes());
    Ok(out)
}

#[derive(Debug, PartialEq, Eq)]
struct JpegInfo {
    width: u16,
    height: u16,
    components: u8,
}

/// Size and colour components from the JPEG's frame header (SOF0..SOF15 without DHT/JPG/DAC).
fn jpeg_info(data: &[u8]) -> Option<JpegInfo> {
    if data.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    loop {
        // Markers may be padded with extra 0xFF bytes.
        while *data.get(i)? == 0xFF && *data.get(i + 1)? == 0xFF {
            i += 1;
        }
        if *data.get(i)? != 0xFF {
            return None;
        }
        let marker = *data.get(i + 1)?;
        i += 2;
        match marker {
            0xD8 | 0x01 | 0xD0..=0xD7 => continue,
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([*data.get(i)?, *data.get(i + 1)?]));
        if len < 2 {
            return None;
        }
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let seg = data.get(i + 2..i + len)?;
            let height = u16::from_be_bytes([*seg.get(1)?, *seg.get(2)?]);
            let width = u16::from_be_bytes([*seg.get(3)?, *seg.get(4)?]);
            let components = *seg.get(5)?;
            return (width > 0 && height > 0).then_some(JpegInfo { width, height, components });
        }
        i = i.checked_add(len)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest useful JPEG head: SOI, an APP0 to skip, SOF0 for `w`×`h`, EOI.
    fn jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08];
        j.extend_from_slice(&h.to_be_bytes());
        j.extend_from_slice(&w.to_be_bytes());
        j.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9]);
        j
    }

    #[test]
    fn reads_the_frame_header() {
        assert_eq!(jpeg_info(&jpeg(1240, 1754)), Some(JpegInfo { width: 1240, height: 1754, components: 3 }));
        assert_eq!(jpeg_info(b"\x89PNG"), None);
        assert_eq!(jpeg_info(&[0xFF, 0xD8, 0xFF]), None);
        assert_eq!(jpeg_info(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00]), None);
    }

    #[test]
    fn one_page_per_jpeg_with_a_valid_xref() {
        let pdf = from_jpegs(&[jpeg(1000, 2000), jpeg(800, 600)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/MediaBox [0 0 595 1190]"));
        assert!(text.contains("/MediaBox [0 0 595 446]"));
        // Every xref offset points at its object.
        let xref_at: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        let table = String::from_utf8_lossy(&pdf[xref_at..]);
        assert!(table.starts_with("xref\n"));
        for (n, line) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let offset: usize = line[..10].parse().unwrap();
            assert!(pdf[offset..].starts_with(format!("{} 0 obj", n + 1).as_bytes()), "object {}", n + 1);
        }
    }

    #[test]
    fn refuses_no_pages_and_non_jpegs() {
        assert!(from_jpegs(&[]).is_err());
        assert_eq!(from_jpegs(&[b"nope".to_vec()]).unwrap_err(), "Seite 1 ist kein JPEG.");
    }
}
