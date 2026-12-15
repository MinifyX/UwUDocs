//! Getting the text out of a document: the text layer of a PDF (pdftotext), or OCR with
//! Tesseract for pictures and scanned PDFs (pages drawn with pdftoppm). Every program gets the
//! document on stdin and writes to stdout: no plaintext ever touches the disk. Mails (.eml) are
//! read in process.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;

/// Programs running at the same time on the whole server.
const AT_ONCE: usize = 2;
/// Scanned PDFs: only the first pages are read.
const MAX_PAGES: u32 = 20;
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
/// Address space per program: a picture that unpacks to gigabytes makes it fail, not the server.
const MAX_MEMORY: u64 = 1024 * 1024 * 1024;
/// A PDF whose text layer has fewer letters and digits than this counts as scanned.
const MIN_TEXT_CHARS: usize = 40;

pub struct Extractor {
    pub tesseract: String,
    pub pdftotext: String,
    pub pdftoppm: String,
    pub languages: String,
    pub timeout: Duration,
    running: Semaphore,
}

impl Default for Extractor {
    fn default() -> Self {
        let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_owned());
        Self {
            tesseract: env("UWUDOCS_TESSERACT", "tesseract"),
            pdftotext: env("UWUDOCS_PDFTOTEXT", "pdftotext"),
            pdftoppm: env("UWUDOCS_PDFTOPPM", "pdftoppm"),
            languages: env("UWUDOCS_OCR_LANGUAGES", "deu+eng"),
            timeout: Duration::from_secs(60),
            running: Semaphore::new(AT_ONCE),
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

/// Readers accept the header anywhere in the first KiB, and some banks' PDFs put bytes before it.
fn is_pdf(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

fn is_picture(bytes: &[u8]) -> bool {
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

impl Extractor {
    /// The document's text, or `None` when it is no kind this can read or every program failed.
    pub async fn text(&self, bytes: &[u8]) -> Option<String> {
        if is_pdf(bytes) {
            let layer = self.run(&self.pdftotext, &["-layout", "-enc", "UTF-8", "-", "-"], bytes).await;
            let layer = layer.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            if letters(&layer) >= MIN_TEXT_CHARS {
                return Some(layer);
            }
            let text = self.ocr_pdf(bytes).await.or(Some(layer).filter(|l| !l.trim().is_empty()));
            if text.is_none() {
                // Only the reason, never content: the server must not leak what it reads.
                tracing::warn!("PDF without text: no text layer and OCR failed (encrypted, damaged or too slow?)");
            }
            return text;
        }
        if is_picture(bytes) {
            let text = self.ocr(bytes).await;
            if text.is_none() {
                tracing::warn!("picture without text: OCR failed or took too long");
            }
            return text;
        }
        // Plain text and the like: taken as it is when it is valid UTF-8.
        let text = std::str::from_utf8(bytes).ok().filter(|t| !t.contains('\0')).map(str::to_owned);
        if text.is_none() {
            let head: String = bytes.iter().take(8).map(|b| format!("{b:02x}")).collect();
            tracing::warn!("unknown file type, starts with {head}");
        }
        text
    }

    async fn ocr(&self, picture: &[u8]) -> Option<String> {
        let out = self.run(&self.tesseract, &["stdin", "stdout", "-l", &self.languages], picture).await?;
        Some(String::from_utf8_lossy(&out).into_owned())
    }

    async fn ocr_pdf(&self, pdf: &[u8]) -> Option<String> {
        let mut pages = Vec::new();
        for page in 1..=MAX_PAGES {
            let p = page.to_string();
            // -scale-to bounds the picture however large the page claims to be.
            let args = ["-r", "200", "-scale-to", "3500", "-gray", "-png", "-f", &p, "-l", &p, "-singlefile", "-"];
            // pdftoppm fails for a page past the end: that is where the document stops.
            let Some(png) = self.run(&self.pdftoppm, &args, pdf).await.filter(|b| !b.is_empty()) else { break };
            if let Some(text) = self.ocr(&png).await {
                pages.push(text);
            }
        }
        (!pages.is_empty()).then(|| pages.join("\n\x0c"))
    }

    /// Runs a program with `input` on stdin. `None` when it is missing, fails or takes too long.
    async fn run(&self, program: &str, args: &[&str], input: &[u8]) -> Option<Vec<u8>> {
        let _turn = self.running.acquire().await.ok()?;
        let mut cmd = tokio::process::Command::new(program);
        limit_memory(&mut cmd);
        let mut child = cmd
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            // One thread per Tesseract run: the slots, not OpenMP, decide how much runs at once.
            .env("OMP_THREAD_LIMIT", "1")
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let mut stdout = child.stdout.take()?;
        let work = async move {
            let feed = async move {
                let _ = stdin.write_all(input).await;
            };
            let mut out = Vec::new();
            let mut limited = (&mut stdout).take(MAX_OUTPUT);
            let (_, read) = tokio::join!(feed, limited.read_to_end(&mut out));
            read.ok()?;
            if out.len() as u64 >= MAX_OUTPUT {
                // Cut off: the program would block writing the rest until the timeout.
                let _ = child.start_kill();
                return None;
            }
            child.wait().await.ok()?.success().then_some(out)
        };
        tokio::time::timeout(self.timeout, work).await.ok()?
    }
}

/// A mail's text for recognition and search: sender, recipients, date and subject as lines, then
/// the text bodies (HTML turned into text). Attachments are left out.
pub fn mail_text(bytes: &[u8]) -> Option<String> {
    let m = mail_parser::MessageParser::default().parse(bytes)?;
    let people = |a: Option<&mail_parser::Address>| {
        let all = a.into_iter().flat_map(|a| a.iter());
        all.map(|p| match (p.name(), p.address()) {
            (Some(n), Some(a)) => format!("{n} <{a}>"),
            (n, a) => n.or(a).unwrap_or_default().to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
    };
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

#[cfg(test)]
mod tests {
    use super::is_pdf;

    #[test]
    fn pdf_header_may_come_late() {
        assert!(is_pdf(b"%PDF-1.7\n"));
        assert!(is_pdf(b"\r\n\xef\xbb\xbf%PDF-1.4\n"));
        assert!(!is_pdf(b"Hallo %PD"));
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
