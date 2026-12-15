//! Reads documents like the server does (pdftotext, else OCR) to build a test set for the
//! recognition from real files, which never go into the repo.
//!   printf 'path\tname\n' | extract > texts.json
//! Prints a JSON list of {"name", "text"}.

use std::io::BufRead as _;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let ex = uwudocs_server::extract::Extractor::default();
    let mut out = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        let Some((path, name)) = line.split_once('\t') else { continue };
        let bytes = std::fs::read(path).unwrap_or_default();
        let text = ex.text(&bytes).await.unwrap_or_default();
        eprintln!("{name}: {} Zeichen", text.len());
        out.push(serde_json::json!({ "name": name, "text": text }));
    }
    println!("{}", serde_json::Value::Array(out));
}
