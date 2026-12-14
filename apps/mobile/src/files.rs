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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_from_extensions() {
        assert_eq!(content_type("Rechnung.PDF"), "application/pdf");
        assert_eq!(content_type("foto.jpeg"), "image/jpeg");
        assert_eq!(content_type("ohne"), "application/octet-stream");
    }
}
