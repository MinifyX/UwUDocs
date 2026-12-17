//! Changing PDFs: turning pages, taking some pages out, putting two PDFs together. Runs as its
//! own process (`uwudocs-server pdf …`, stdin to stdout, memory-limited like the OCR programs):
//! a hostile PDF that makes the parser panic or eat memory takes down that run, not the server.

use std::io::{Read, Write};

use lopdf::{Document, Object, ObjectId};

/// Attributes a page inherits from its page tree (PDF 32000 §7.7.3.4).
const INHERITED: &[&[u8]] = &[b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

fn load(bytes: &[u8]) -> anyhow::Result<Document> {
    let doc = Document::load_mem(bytes)?;
    anyhow::ensure!(!doc.is_encrypted(), "encrypted PDF");
    Ok(doc)
}

fn save(mut doc: Document) -> anyhow::Result<Vec<u8>> {
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// The value of an inheritable attribute: on the page or the nearest ancestor.
fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut id = page;
    for _ in 0..32 {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(v) = dict.get(key) {
            return Some(v.clone());
        }
        id = dict.get(b"Parent").and_then(Object::as_reference).ok()?;
    }
    None
}

/// Turns pages clockwise: `turns` holds (page number from 1, degrees).
pub fn rotate(bytes: &[u8], turns: &[(u32, i64)]) -> anyhow::Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let pages = doc.get_pages();
    for (n, deg) in turns {
        let Some(&id) = pages.get(n) else { continue };
        let now = inherited(&doc, id, b"Rotate").and_then(|o| o.as_i64().ok()).unwrap_or(0);
        doc.get_dictionary_mut(id)?.set("Rotate", (now + deg).rem_euclid(360));
    }
    save(doc)
}

/// Only these pages (numbers from 1), in their order.
pub fn keep(bytes: &[u8], wanted: &[u32]) -> anyhow::Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let all: Vec<u32> = doc.get_pages().keys().copied().collect();
    anyhow::ensure!(wanted.iter().all(|w| all.contains(w)), "no such page");
    let gone: Vec<u32> = all.into_iter().filter(|p| !wanted.contains(p)).collect();
    doc.delete_pages(&gone);
    save(doc)
}

/// The pages of `b` after those of `a`.
pub fn append(a: &[u8], b: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut doc = load(a)?;
    let mut other = load(b)?;
    other.renumber_objects_with(doc.max_id + 1);
    let root_pages = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let moved: Vec<ObjectId> = other.get_pages().values().copied().collect();
    // Pages leave their tree: what they inherited from it goes onto them.
    let mut fixed = Vec::new();
    for &id in &moved {
        let mut page = other.get_dictionary(id)?.clone();
        for key in INHERITED {
            if !page.has(key)
                && let Some(v) = inherited(&other, id, key)
            {
                page.set(*key, v);
            }
        }
        page.set("Parent", root_pages);
        fixed.push((id, page));
    }
    doc.max_id = other.max_id;
    for (id, obj) in std::mem::take(&mut other.objects) {
        doc.objects.insert(id, obj);
    }
    for (id, page) in fixed {
        doc.objects.insert(id, Object::Dictionary(page));
    }
    let tree = doc.get_dictionary_mut(root_pages)?;
    let mut kids = tree.get(b"Kids")?.as_array()?.clone();
    kids.extend(moved.iter().map(|id| Object::Reference(*id)));
    let count = i64::try_from(doc.get_pages().len() + moved.len())?;
    let tree = doc.get_dictionary_mut(root_pages)?;
    tree.set("Kids", kids);
    tree.set("Count", count);
    save(doc)
}

/// Pages replaced by pictures: `pictures` holds (page number from 1, JPEG, width, height in
/// pixels). The page keeps its size; a turn it had is in the picture already, so it goes.
pub fn images(bytes: &[u8], pictures: &[(u32, &[u8], u32, u32)]) -> anyhow::Result<Vec<u8>> {
    use lopdf::{Stream, dictionary};
    let mut doc = load(bytes)?;
    let pages = doc.get_pages();
    for &(n, jpeg, w, h) in pictures {
        let id = *pages.get(&n).ok_or_else(|| anyhow::anyhow!("no page {n}"))?;
        let rect = |o: Option<Object>| -> Option<Vec<f32>> {
            o?.as_array().ok()?.iter().map(|v| v.as_float().ok()).collect::<Option<Vec<f32>>>().filter(|r| r.len() == 4)
        };
        let b = rect(inherited(&doc, id, b"CropBox"))
            .or_else(|| rect(inherited(&doc, id, b"MediaBox")))
            .unwrap_or_else(|| vec![0.0, 0.0, 595.0, 842.0]);
        let turned = inherited(&doc, id, b"Rotate").and_then(|o| o.as_i64().ok()).unwrap_or(0).rem_euclid(180) == 90;
        let (pw, ph) = ((b[2] - b[0]).abs(), (b[3] - b[1]).abs());
        let (pw, ph) = if turned { (ph, pw) } else { (pw, ph) };
        let image = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => i64::from(w), "Height" => i64::from(h),
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode",
            },
            jpeg.to_vec(),
        ));
        let content =
            doc.add_object(Stream::new(dictionary! {}, format!("q {pw} 0 0 {ph} 0 0 cm /Im0 Do Q").into_bytes()));
        let page = doc.get_dictionary_mut(id)?;
        page.set("MediaBox", vec![0.into(), 0.into(), pw.into(), ph.into()]);
        page.remove(b"CropBox");
        page.set("Rotate", 0);
        page.set("Contents", content);
        page.set("Resources", dictionary! {"XObject" => dictionary! {"Im0" => image}});
    }
    save(doc)
}

/// Width, height and colour components (1 or 3) of a baseline or progressive JPEG, from its
/// frame header; None for anything else (CMYK, lossless, not a JPEG).
pub fn jpeg_size(b: &[u8]) -> Option<(u32, u32, u8)> {
    if b.get(..3)? != [0xFF, 0xD8, 0xFF] {
        return None;
    }
    let mut i = 2;
    loop {
        if *b.get(i)? != 0xFF {
            return None;
        }
        let marker = *b.get(i + 1)?;
        if marker == 0xFF {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]));
        if matches!(marker, 0xC0..=0xC2) {
            let h = u32::from(u16::from_be_bytes([*b.get(i + 5)?, *b.get(i + 6)?]));
            let w = u32::from(u16::from_be_bytes([*b.get(i + 7)?, *b.get(i + 8)?]));
            let c = *b.get(i + 9)?;
            return (w > 0 && h > 0 && matches!(c, 1 | 3)).then_some((w, h, c));
        }
        if len < 2 || marker == 0xDA {
            return None;
        }
        i += 2 + len;
    }
}

/// A one-page PDF showing the JPEG, the page A4 wide.
pub fn picture(jpeg: &[u8]) -> anyhow::Result<Vec<u8>> {
    use lopdf::{Stream, dictionary};
    let (w, h, c) = jpeg_size(jpeg).ok_or_else(|| anyhow::anyhow!("not a JPEG"))?;
    let (pw, ph) = (595.0_f32, 595.0 * h as f32 / w as f32);
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => i64::from(w), "Height" => i64::from(h),
            "ColorSpace" => if c == 1 { "DeviceGray" } else { "DeviceRGB" }, "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        jpeg.to_vec(),
    ));
    let content = doc.add_object(Stream::new(dictionary! {}, format!("q {pw} 0 0 {ph} 0 0 cm /Im0 Do Q").into_bytes()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()],
        "Resources" => dictionary! {"XObject" => dictionary! {"Im0" => image}},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1}),
    );
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", catalog);
    save(doc)
}

/// PDFs and JPEGs one after another, as one PDF.
pub fn join(parts: &[&[u8]]) -> anyhow::Result<Vec<u8>> {
    let as_pdf = |p: &[u8]| if jpeg_size(p).is_some() { picture(p) } else { Ok(p.to_vec()) };
    let (first, rest) = parts.split_first().ok_or_else(|| anyhow::anyhow!("nothing to join"))?;
    let mut out = as_pdf(first)?;
    for p in rest {
        out = append(&out, &as_pdf(p)?)?;
    }
    Ok(out)
}

pub fn page_count(bytes: &[u8]) -> anyhow::Result<usize> {
    Ok(load(bytes)?.get_pages().len())
}

/// `uwudocs-server pdf rotate 1:90,3:180 | keep 1,2 | append <len of each but the last, comma-separated>
/// | images … | count`. `append` takes PDFs and JPEGs.
pub fn main(args: &[String]) -> anyhow::Result<()> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let nums = |s: &str| -> anyhow::Result<Vec<u32>> { s.split(',').map(|n| Ok(n.parse()?)).collect() };
    let out = match (args.first().map(String::as_str), args.get(1)) {
        (Some("rotate"), Some(spec)) => {
            let turns = spec
                .split(',')
                .map(|t| {
                    let (p, d) = t.split_once(':').ok_or_else(|| anyhow::anyhow!("page:degrees"))?;
                    Ok((p.parse()?, d.parse()?))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            rotate(&input, &turns)?
        }
        (Some("keep"), Some(spec)) => keep(&input, &nums(spec)?)?,
        (Some("append"), Some(lens)) => {
            let mut parts = Vec::new();
            let mut rest = input.as_slice();
            for len in lens.split(',').filter(|l| !l.is_empty()) {
                let len: usize = len.parse()?;
                anyhow::ensure!(len <= rest.len(), "length past the input");
                let (part, more) = rest.split_at(len);
                parts.push(part);
                rest = more;
            }
            parts.push(rest);
            join(&parts)?
        }
        (Some("count"), None) => page_count(&input)?.to_string().into_bytes(),
        // images 1:1654:2339,3:… ; stdin: the PDF, then each JPEG, as `picture::frames`.
        (Some("images"), Some(spec)) => {
            let parts = crate::picture::frames(&input).ok_or_else(|| anyhow::anyhow!("bad frames"))?;
            let specs: Vec<(u32, u32, u32)> = spec
                .split(',')
                .map(|t| {
                    let v: Vec<u32> = t.split(':').map(str::parse).collect::<Result<_, _>>()?;
                    anyhow::ensure!(v.len() == 3, "page:width:height");
                    Ok((v[0], v[1], v[2]))
                })
                .collect::<anyhow::Result<_>>()?;
            anyhow::ensure!(parts.len() == specs.len() + 1, "one JPEG per page");
            let pics: Vec<_> = specs.iter().zip(&parts[1..]).map(|(&(n, w, h), j)| (n, *j, w, h)).collect();
            images(parts[0], &pics)?
        }
        _ => anyhow::bail!("pdf rotate <page:deg,…> | keep <pages> | append <len> | images <page:w:h,…> | count"),
    };
    std::io::stdout().write_all(&out)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};

    /// A PDF with one page per text, each page's content naming it.
    pub fn sample(texts: &[&str]) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
        let resources = doc.add_object(dictionary! {"Font" => dictionary! {"F1" => font}});
        let kids: Vec<Object> = texts
            .iter()
            .map(|t| {
                let content = format!("BT /F1 12 Tf 72 720 Td ({t}) Tj ET");
                let c = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
                doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c}).into()
            })
            .collect();
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => kids, "Count" => i64::try_from(texts.len()).unwrap(),
                "Resources" => resources, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            }),
        );
        let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn texts(pdf: &[u8]) -> Vec<String> {
        let doc = Document::load_mem(pdf).unwrap();
        doc.get_pages()
            .values()
            .map(|&id| {
                let c = doc.get_page_content(id);
                String::from_utf8_lossy(&c).split('(').nth(1).unwrap().split(')').next().unwrap().to_owned()
            })
            .collect()
    }

    #[test]
    fn keep_append_and_rotate() {
        let pdf = sample(&["eins", "zwei", "drei"]);
        assert_eq!(texts(&keep(&pdf, &[1, 3]).unwrap()), ["eins", "drei"]);
        assert!(keep(&pdf, &[4]).is_err());
        let both = append(&keep(&pdf, &[2]).unwrap(), &sample(&["vier"])).unwrap();
        assert_eq!(texts(&both), ["zwei", "vier"]);
        let doc = Document::load_mem(&both).unwrap();
        // The appended page keeps what it inherited from its old tree.
        let id = doc.get_pages()[&2];
        assert!(inherited(&doc, id, b"MediaBox").is_some() && inherited(&doc, id, b"Resources").is_some());
        let turned = rotate(&pdf, &[(2, 90), (3, -90)]).unwrap();
        let doc = Document::load_mem(&turned).unwrap();
        let rot = |n: u32| inherited(&doc, doc.get_pages()[&n], b"Rotate").and_then(|o| o.as_i64().ok());
        assert_eq!((rot(1), rot(2), rot(3)), (None, Some(90), Some(270)));
        assert_eq!(page_count(&pdf).unwrap(), 3);
        assert!(load(b"no pdf").is_err());
    }

    #[test]
    fn pdfs_and_jpegs_joined() {
        let jpeg = crate::picture::Rgb { w: 4, h: 6, px: vec![200; 72] }.jpeg().unwrap();
        assert_eq!(jpeg_size(&jpeg), Some((4, 6, 3)));
        assert_eq!(jpeg_size(b"\xFF\xD8\xFF"), None);
        assert_eq!(jpeg_size(b"%PDF"), None);
        // Cut short anywhere: no panic, no size.
        for n in 0..jpeg.len().min(200) {
            let _ = jpeg_size(&jpeg[..n]);
        }
        let out = join(&[&sample(&["eins"]), &jpeg, &sample(&["zwei", "drei"])]).unwrap();
        assert_eq!(page_count(&out).unwrap(), 4);
        let doc = Document::load_mem(&out).unwrap();
        assert!(String::from_utf8_lossy(&doc.get_page_content(doc.get_pages()[&2])).contains("/Im0 Do"));
        assert!(join(&[&sample(&["eins"]), b"no pdf"]).is_err());
    }

    #[test]
    fn page_becomes_picture() {
        let pdf = rotate(&sample(&["eins", "zwei"]), &[(2, 90)]).unwrap();
        let jpeg = crate::picture::Rgb { w: 4, h: 6, px: vec![200; 72] }.jpeg().unwrap();
        let out = images(&pdf, &[(2, &jpeg, 4, 6)]).unwrap();
        let doc = Document::load_mem(&out).unwrap();
        assert!(String::from_utf8_lossy(&doc.get_page_content(doc.get_pages()[&1])).contains("(eins)"));
        let id = doc.get_pages()[&2];
        assert!(String::from_utf8_lossy(&doc.get_page_content(id)).contains("/Im0 Do"));
        assert_eq!(inherited(&doc, id, b"Rotate").and_then(|o| o.as_i64().ok()), Some(0));
        assert!(images(&pdf, &[(5, &jpeg, 4, 6)]).is_err());
    }
}
