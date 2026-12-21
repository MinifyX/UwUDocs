//! Is a file written to its end? A scanner creates a file first and fills it over minutes, with
//! pauses, so size and change time alone do not tell.

/// `Some(false)`: empty, or the end its format demands is missing. `None`: the format has no such mark.
pub fn whole(b: &[u8]) -> Option<bool> {
    let tail = |n: usize| &b[b.len().saturating_sub(n)..];
    let has = |part: &[u8], mark: &[u8]| part.windows(mark.len()).any(|w| w == mark);
    // Empty, or space reserved and nothing written yet.
    if b.iter().all(|&x| x == 0) {
        return Some(false);
    }
    if has(&b[..b.len().min(1024)], b"%PDF-") {
        // Some writers pad the end.
        let end = b.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
        return Some(has(&b[end.saturating_sub(2048)..end], b"%%EOF"));
    }
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let end = b.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
        return Some(b[..end].ends_with(&[0xFF, 0xD9]));
    }
    if b.starts_with(b"\x89PNG") {
        return Some(has(tail(64), b"IEND"));
    }
    // ZIP and everything built on it (Office): the directory comes last, before a comment of up to 64 KiB.
    if b.starts_with(b"PK\x03\x04") {
        return Some(has(tail(22 + 65_535), b"PK\x05\x06"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::whole;

    #[test]
    fn tells_unfinished_files() {
        let pdf = b"%PDF-1.4\n1 0 obj\nstream ... endstream\nstartxref\n9\n%%EOF\r\n";
        assert_eq!(whole(pdf), Some(true));
        assert_eq!(whole(&[pdf.as_slice(), &[0; 5000]].concat()), Some(true), "padded");
        for cut in 0..pdf.len() - 7 {
            assert_ne!(whole(&pdf[..cut]), Some(true), "cut at {cut}");
        }
        assert_eq!(whole(b""), Some(false));
        assert_eq!(whole(&[0; 4096]), Some(false), "only reserved");
        assert_eq!(whole(b"\xFF\xD8\xFF\xE0 picture \xFF\xD9"), Some(true));
        assert_eq!(whole(b"\xFF\xD8\xFF\xE0 pict"), Some(false));
        assert_eq!(whole(b"\x89PNG\r\n\x1a\n data IEND\xAE\x42\x60\x82"), Some(true));
        assert_eq!(whole(b"\x89PNG\r\n\x1a\n data"), Some(false));
        assert_eq!(whole(b"PK\x03\x04 word/document.xml PK\x05\x06 0123456789"), Some(true));
        assert_eq!(whole(b"PK\x03\x04 word/docu"), Some(false));
        assert_eq!(whole(b"just text"), None);
    }
}
