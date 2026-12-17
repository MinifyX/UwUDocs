//! Pages of a scan: where a new document begins in a pile scanned as one PDF, whether a document
//! goes on in another one, and whether a text layer is garbage.

use std::sync::LazyLock;

use regex::Regex;

use super::{DATE, DOC_NOUN, SALUTATION, fold, re, sender};

/// "Seite 2 von 3", "Seite 2/3", "Page 2 of 3", "Blatt 2".
static MARKER: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:seite|page|blatt)\s+(\d{1,3})(?:\s*(?:von|of|/)\s*(\d{1,3}))?\b"));
static CLOSING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(mit freundlichen grü|freundliche grü|viele grü|beste grü|hochachtungsvoll|kind regards|best regards|sincerely)",
    )
});
/// Lines of a page that hold its letterhead.
const HEAD_LINES: usize = 12;

fn lines(page: &str) -> Vec<&str> {
    page.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// Page number and page count printed on the page.
pub fn marker(page: &str) -> Option<(u32, Option<u32>)> {
    let c = MARKER.captures(page)?;
    let n: u32 = c[1].parse().ok()?;
    let of = c.get(2).and_then(|m| m.as_str().parse().ok());
    (n >= 1 && of.is_none_or(|of| of >= n)).then_some((n, of))
}

/// Next to nothing on it: the back of a one-sided letter in a duplex scan.
pub fn blank(page: &str) -> bool {
    page.chars().filter(|c| c.is_alphanumeric()).count() < 15
}

/// A text layer of symbol soup (fonts without a usable encoding): read the page by OCR instead.
pub fn garbled(text: &str) -> bool {
    // Letters, digits and any non-ASCII symbol; ASCII punctuation (rules like "____") does not count.
    let shown: Vec<char> =
        text.chars().filter(|c| c.is_alphanumeric() || (!c.is_ascii() && !c.is_whitespace())).collect();
    if shown.len() < 40 {
        return false;
    }
    let plain = shown.iter().filter(|c| c.is_ascii_alphanumeric() || "äöüÄÖÜß".contains(**c)).count();
    // Words of the language: a run of 3+ letters with a vowel.
    let words = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 3 && w.chars().any(|c| "aeiouäöüyAEIOUÄÖÜY".contains(c)))
        .count();
    plain * 100 < shown.len() * 70 || words * 25 < shown.len()
}

/// The top of a page without its prose: letterheads are short lines, body text long ones.
fn head(page: &str) -> String {
    lines(page).into_iter().take(HEAD_LINES).filter(|l| l.chars().count() <= 80).collect::<Vec<_>>().join("\n")
}

/// The same sender, allowing for OCR slips and longer forms ("TÜV Rheinland Kraftfahrt GmbH").
fn same_sender(a: &str, b: &str) -> bool {
    let (a, b) = (fold(a), fold(b));
    if a.contains(&b) || b.contains(&a) {
        return true;
    }
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<std::collections::HashSet<_>>();
    let (wa, wb) = (words(&a), words(&b));
    wa.intersection(&wb).count() * 2 >= wa.len().min(wb.len()).max(1)
}

fn first_date(page: &str) -> Option<String> {
    DATE.captures(&head(page)).and_then(|c| super::iso(&c))
}

/// How much page `page` looks like the first page of a new document after `prev` (the page
/// before) in a part that began with `start`.
pub fn starts_new(start: &str, prev: &str, page: &str) -> i32 {
    let mut score = 0;
    match marker(page) {
        Some((1, _)) => score += 4,
        Some(_) => score -= 6,
        None => {}
    }
    match marker(prev) {
        Some((n, Some(of))) if n == of => score += 2,
        Some((n, Some(of))) if n < of => score -= 6,
        _ => {}
    }
    let new_sender = sender(&head(page));
    match (sender(&head(start)), &new_sender) {
        (Some(a), Some(b)) if !same_sender(&a, b) => score += 3,
        (Some(_), Some(_)) => score -= 2,
        _ => {}
    }
    let new_date = first_date(page);
    if let (Some(a), Some(b)) = (first_date(start), &new_date) {
        score += if a == *b { -1 } else { 2 };
    }
    // A first page names who wrote it or when; an enclosure numbered on its own does not.
    if new_sender.is_none() && new_date.is_none() {
        score -= 4;
    }
    let ls = lines(page);
    if ls.iter().take(40).any(|l| SALUTATION.is_match(l)) {
        score += 1;
    }
    if ls.iter().take(10).any(|l| DOC_NOUN.is_match(l)) {
        score += 1;
    }
    if lines(prev).iter().rev().take(10).any(|l| CLOSING.is_match(l)) {
        score += 1;
    }
    score
}

const NEW_DOCUMENT: i32 = 4;

/// The signals behind `starts_new`, for tuning.
pub fn explain(start: &str, prev: &str, page: &str) -> String {
    format!(
        "marker={:?} prev={:?} sender {:?} -> {:?} date {:?} -> {:?} score={}",
        marker(page),
        marker(prev),
        sender(&head(start)),
        sender(&head(page)),
        first_date(start),
        first_date(page),
        starts_new(start, prev, page)
    )
}

/// Indexes of the pages where another document begins (never 0). Blank pages neither start nor
/// end a document.
pub fn split_points(pages: &[&str]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut prev: Option<usize> = None;
    for (i, page) in pages.iter().enumerate() {
        if blank(page) {
            continue;
        }
        if let (Some(s), Some(p)) = (start, prev)
            && starts_new(pages[s], pages[p], page) >= NEW_DOCUMENT
        {
            out.push(i);
            start = Some(i);
        }
        start.get_or_insert(i);
        prev = Some(i);
    }
    out
}

/// How surely `next` (the first page of another document) goes on from `last` (the last page of
/// this one): 2 by page numbers, 1 for a page without letterhead, date or salutation after a page
/// without closing, 0 not at all.
pub fn continues(last: &str, next: &str) -> u8 {
    match (marker(last), marker(next)) {
        (_, Some((1, _))) => return 0,
        (Some((a, Some(of))), Some((b, of2))) if b == a + 1 && of2.is_none_or(|x| x == of) => return 2,
        (Some((a, None)), Some((b, _))) if b == a + 1 => return 2,
        (Some((a, Some(of))), _) if a >= of => return 0,
        _ => {}
    }
    if blank(next) || lines(last).iter().rev().take(10).any(|l| CLOSING.is_match(l)) {
        return 0;
    }
    let h = head(next);
    let headless = sender(&h).is_none()
        && !DATE.is_match(&h)
        && !lines(next).iter().take(40).any(|l| SALUTATION.is_match(l))
        && !lines(next).iter().take(6).any(|l| DOC_NOUN.is_match(l));
    u8::from(headless)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER_A1: &str = "Beispiel GmbH · Musterweg 1 · 12345 Musterstadt\nRechnung\nDatum: 03.11.2026\nSehr geehrte Damen und Herren,\nanbei die Rechnung.\nSeite 1 von 2";
    const LETTER_A2: &str =
        "Beispiel GmbH\nPosition 2 und 3\nGesamtbetrag 40,00 €\nMit freundlichen Grüßen\nSeite 2 von 2";
    const LETTER_B: &str = "Muster Versicherung AG · Postfach 1 · 54321 Beispielstadt\nBeitragsmitteilung\nDatum: 12.12.2026\nSehr geehrter Herr Muster,\nIhr Beitrag ändert sich.\nMit freundlichen Grüßen";
    const LETTER_C: &str = "Beispiel GmbH · Musterweg 1 · 12345 Musterstadt\nRechnung\nDatum: 03.12.2026\nSehr geehrte Damen und Herren,\nanbei die Rechnung für Dezember.";

    #[test]
    fn splits_a_pile_into_letters() {
        // A, its blank back, B, a second bill of A's sender (other date).
        assert_eq!(split_points(&[LETTER_A1, LETTER_A2, "  ", LETTER_B, LETTER_C]), vec![3, 4]);
        // One letter over two pages stays one.
        assert!(split_points(&[LETTER_A1, LETTER_A2]).is_empty());
        let contract = "Arbeitsvertrag\n§ 1 Beginn\nDas Arbeitsverhältnis beginnt am 01.01.2027.";
        let page2 = "§ 2 Tätigkeit\nDer Arbeitnehmer wird als Entwickler eingestellt.";
        assert!(split_points(&[contract, page2, page2]).is_empty());
    }

    #[test]
    fn finds_continuations() {
        assert_eq!(continues(LETTER_A1, LETTER_A2), 2);
        assert_eq!(continues(LETTER_A2, LETTER_B), 0);
        assert_eq!(continues("Text ohne Ende, es geht weiter", "und hier geht der Text weiter ohne Kopf"), 1);
    }

    #[test]
    fn garbage_layers() {
        assert!(garbled(
            "¢£¤¥¦¤¢§ÿ̈¥¥ª¦«  ¬\u{AD}®¯¬°ÿ±ÿ²³¬ÿ¬´µÿ±ÿ²¶·¸¹º»¸¹µÿ¼½¶ÿ³¾¹½¹¶¿ÀÁÂ¹µÿ¬¶Ã·³³½µ¸ÿÃÄ¶ÿ¬Àµ¼¹¿½µ¾¹¶µ¹ÂÅ¹µ 01234562ÿ689"
        ));
        assert!(!garbled("Sehr geehrte Damen und Herren, anbei erhalten Sie die Rechnung für November 2026."));
    }
}
