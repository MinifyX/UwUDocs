//! File names and types for uploads and for the viewer.

/// The content type the server stores for a file name, from its extension.
pub fn content_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "heic" => "image/heic",
        "tif" | "tiff" => "image/tiff",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

/// A day as the list shows it, `14.12.2026`, from Unix seconds (UTC).
pub fn date(unix: i64) -> String {
    let (y, m, d) = civil(unix.div_euclid(86_400));
    format!("{d:02}.{m:02}.{y}")
}

/// The suggested name of a new scan, without extension.
pub fn scan_name(unix: i64) -> String {
    format!("Scan {}", date(unix))
}

/// The file name for an upload: the person's name (trimmed, without path separators), with the
/// extension the content needs.
pub fn upload_name(typed: &str, fallback: &str, extension: &str) -> String {
    let clean: String = typed.trim().chars().map(|c| if matches!(c, '/' | '\\' | '\0') { '-' } else { c }).collect();
    let base = if clean.is_empty() { fallback.to_owned() } else { clean };
    let has = base.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case(extension));
    if has || extension.is_empty() { base } else { format!("{base}.{extension}") }
}

/// Days since 1970-01-01 to (year, month, day); Howard Hinnant's `civil_from_days`.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_from_extensions() {
        assert_eq!(content_type("Rechnung.PDF"), "application/pdf");
        assert_eq!(content_type("foto.jpeg"), "image/jpeg");
        assert_eq!(content_type("ohne"), "application/octet-stream");
    }

    #[test]
    fn dates_and_names() {
        assert_eq!(date(0), "01.01.1970");
        assert_eq!(date(1_797_206_400), "14.12.2026");
        assert_eq!(date(951_782_400), "29.02.2000");
        assert_eq!(scan_name(1_797_206_400), "Scan 14.12.2026");
        assert_eq!(upload_name("  Arzt/Rechnung ", "Scan", "pdf"), "Arzt-Rechnung.pdf");
        assert_eq!(upload_name("brief.PDF", "Scan", "pdf"), "brief.PDF");
        assert_eq!(upload_name("", "Scan 1", "pdf"), "Scan 1.pdf");
        assert_eq!(upload_name("foto.jpg", "x", ""), "foto.jpg");
    }
}
