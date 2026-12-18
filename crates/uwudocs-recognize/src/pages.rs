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
    score_new(start, prev, page).0
}

/// `starts_new` with the reasons that speak for a new document, in words for the person.
fn score_new(start: &str, prev: &str, page: &str) -> (i32, Vec<String>) {
    let mut score = 0;
    let mut why = Vec::new();
    let first = matches!(marker(page), Some((1, _)));
    match marker(page) {
        Some((1, of)) => {
            score += 4;
            why.push(match of {
                Some(of) => format!("„Seite 1 von {of}“ beginnt neu"),
                None => "„Seite 1“ beginnt neu".to_owned(),
            });
        }
        Some(_) => score -= 6,
        None => {}
    }
    match marker(prev) {
        Some((n, Some(of))) if n == of => {
            score += 2;
            why.push(format!("Seite davor war die letzte („Seite {n} von {of}“)"));
        }
        Some((n, Some(of))) if n < of => score -= 6,
        _ => {}
    }
    let new_sender = sender(&head(page));
    match (sender(&head(start)), &new_sender) {
        (Some(a), Some(b)) if !same_sender(&a, b) => {
            score += 3;
            why.push(format!("neuer Absender: {b}"));
        }
        (Some(_), Some(_)) => score -= 2,
        _ => {}
    }
    let new_date = first_date(page);
    if let (Some(a), Some(b)) = (first_date(start), &new_date) {
        // Letters of one document carry one date; one months away is another letter.
        let d = super::purchase::days_between(&a, b).unwrap_or(0);
        let when = if d > 0 { "später" } else { "früher" };
        match d.abs() {
            0 => score -= 1,
            n if n > 60 => {
                score += 3;
                why.push(match n / 372 {
                    0 | 1 => format!("Datum {} Monate {when}", (n + 15) / 31),
                    y => format!("Datum {y} Jahre {when}"),
                });
            }
            n => {
                score += 2;
                why.push(if n >= 31 { format!("Datum einen Monat {when}") } else { format!("Datum {n} Tage {when}") });
            }
        }
    }
    // A first page names who wrote it or when; an enclosure numbered on its own does not.
    if !first && new_sender.is_none() && new_date.is_none() {
        score -= 4;
    }
    let ls = lines(page);
    if ls.iter().take(40).any(|l| SALUTATION.is_match(l)) {
        score += 1;
        why.push("neue Anrede".to_owned());
    }
    // A header line of three words or more, again at the top of the page before, over rows that
    // begin with a date: a table (a report, a statement) going on; its dates are no letter dates.
    let prev_head = lines(prev).into_iter().take(HEAD_LINES).collect::<Vec<_>>();
    let rows = ls.iter().filter(|l| DATE.find(l).is_some_and(|m| m.start() == 0)).count() >= 2;
    let repeated = |l: &&str| rows && l.split_whitespace().count() >= 3 && prev_head.contains(l);
    if ls.iter().take(HEAD_LINES).any(repeated) {
        score -= 4;
    }
    if let Some(h) = ls.iter().take(10).find(|l| DOC_NOUN.is_match(l) && !repeated(l)) {
        score += 1;
        why.push(format!("neue Überschrift: {}", h.chars().take(40).collect::<String>()));
    }
    if lines(prev).iter().rev().take(10).any(|l| CLOSING.is_match(l)) {
        score += 1;
        why.push("Grußformel am Ende der Seite davor".to_owned());
    }
    (score, why)
}

/// A second copy within the scan ("Kopie zur Vorlage bei der Krankenkasse", "Duplikat"): no new
/// document.
static COPY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(kopie zur vorlage|zur vorlage bei|zweitschrift|duplikat|^\W*kopie\W*$|^\W*copy\W*$|rechnungskopie|kopie für ihre unterlagen)",
    )
});
/// Share of common words for "the same page again" (with the same date: not next month's bill).
const SAME_PAGE: f64 = 0.7;
/// A billing office (factoring) writes a cover letter and a transfer form ahead of the doctor's bill.
static BILLING_OFFICE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(abrechnungsstelle|verrechnungsstelle|abrechnungszentrum|abrechnungsgesellschaft|factoring|abgetreten)")
});

fn page_words(page: &str) -> std::collections::HashSet<String> {
    fold(page).split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).map(str::to_owned).collect()
}

fn same_page(a: &std::collections::HashSet<String>, b: &std::collections::HashSet<String>) -> bool {
    a.len() >= 10 && b.len() >= 10 && a.intersection(b).count() as f64 / a.union(b).count() as f64 >= SAME_PAGE
}

/// From this score a page surely begins another document: the scan is split without asking.
const SURE: i32 = 5;
/// From this score it may: the person is asked.
const MAYBE: i32 = 3;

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

/// Indexes of the pages where another document begins (never 0), each with whether that is
/// sure. Blank pages neither start nor end a document.
pub fn cuts(pages: &[&str]) -> Vec<(usize, bool)> {
    cuts_why(pages).into_iter().map(|c| (c.0, c.1)).collect()
}

/// `cuts` with the reasons for each cut. A copy of an earlier page, and the bill behind a billing
/// office's cover letter, begin nothing new.
pub fn cuts_why(pages: &[&str]) -> Vec<(usize, bool, Vec<String>)> {
    let words: Vec<_> = pages.iter().map(|p| page_words(p)).collect();
    let bills: Vec<_> =
        pages.iter().map(|p| super::purchase::bill_numbers(&p.chars().take(8000).collect::<String>())).collect();
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut prev: Option<usize> = None;
    // The billing office's exception covers one paper behind its letter (the doctor's bill).
    let mut bill_seen = false;
    for (i, page) in pages.iter().enumerate() {
        if blank(page) {
            continue;
        }
        if let (Some(s), Some(p)) = (start, prev) {
            let (score, why) = score_new(pages[s], pages[p], page);
            let copy = lines(page).iter().take(HEAD_LINES).any(|l| COPY.is_match(l))
                || (0..i).any(|j| same_page(&words[j], &words[i]) && first_date(pages[j]) == first_date(page))
                // The same bill number again: a copy, or the bill behind its cover letter.
                || (!bills[i].is_empty() && (0..i).any(|j| !bills[j].is_disjoint(&bills[i])));
            // Only a letter from months before or after is another document there.
            let billed = BILLING_OFFICE.is_match(pages[s])
                && !bill_seen
                && !BILLING_OFFICE.is_match(page)
                && first_date(pages[s])
                    .zip(first_date(page))
                    .and_then(|(a, b)| super::purchase::days_between(&a, &b))
                    .is_none_or(|d| d.abs() <= 60);
            if score >= MAYBE && !copy && !billed {
                out.push((i, score >= SURE, why));
                start = Some(i);
                bill_seen = false;
            } else if billed
                && score >= MAYBE
                && (sender(&head(page)).is_some() || marker(page).is_some_and(|m| m.0 == 1))
            {
                bill_seen = true;
            }
        }
        start.get_or_insert(i);
        prev = Some(i);
    }
    out
}

/// The sure ones of `cuts`.
pub fn split_points(pages: &[&str]) -> Vec<usize> {
    cuts(pages).into_iter().filter(|c| c.1).map(|c| c.0).collect()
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
    fn a_table_going_on_is_not_split() {
        let page = |d: &str| {
            format!(
                "Datum Typ Textzeile Interne ID Betrag\n{d} Zahlung Gebühr 4711 10,00 €\n{d} Zahlung Gebühr 4712 12,00 €"
            )
        };
        let (a, b, c) = (page("03.11.2026"), page("24.11.2026"), page("10.02.2027"));
        assert!(cuts(&[&a, &b, &c]).is_empty());
    }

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
    fn a_letter_with_other_papers_behind_it() {
        // A phone bill, its blank back, then a fine from months before without a letterhead found.
        let bill = "Telefon Beispiel GmbH · Postfach 1 · 12345 Musterstadt\nIhre Rechnung\nDatum: 14.09.2026\nSehr geehrter Herr Muster,\nanbei Ihre Rechnung.\nMit freundlichen Grüßen";
        let fine = "Anhörung im Bußgeldverfahren\nDatum: 09.03.2026\nSehr geehrter Herr Muster,\nIhnen wird vorgeworfen, zu schnell gefahren zu sein.";
        let fine2 = "Beweisfoto und Messprotokoll\nGemessene Geschwindigkeit 61 km/h";
        assert_eq!(cuts(&[bill, "", fine, fine2]), vec![(2, true)]);
        // The same letter's second page stays with it.
        assert!(cuts(&[LETTER_A1, LETTER_A2]).is_empty());
        // A page that only might begin another document is a question.
        let maybe = "Anlage\nDatum: 01.06.2026\nÜbersicht der Leistungen";
        assert_eq!(cuts(&["Beispiel GmbH\nRechnung\nDatum: 14.09.2026\nText", maybe]), vec![(1, false)]);
    }

    #[test]
    fn says_why_and_leaves_copies_and_billing_offices_together() {
        let why = cuts_why(&[LETTER_A1, LETTER_A2, "  ", LETTER_B]);
        assert_eq!(why.len(), 1);
        assert_eq!(why[0].0, 3);
        assert!(why[0].2.contains(&"neuer Absender: Muster Versicherung AG".to_owned()), "{:?}", why[0].2);
        assert!(why[0].2.contains(&"Datum einen Monat später".to_owned()), "{:?}", why[0].2);
        assert!(why[0].2.contains(&"neue Anrede".to_owned()));
        // The bill and its copy for the health insurer are one document.
        let bill = "Praxis Dr. med. Erika Musterfrau\nRechnung\nDatum: 03.11.2026\nSehr geehrte Frau Muster,\nfür die Behandlung berechne ich\nBeratung Untersuchung Blutentnahme Laborleistung Befundbericht\nGesamtbetrag 87,12 €\nSeite 1 von 1";
        let copy = format!("Kopie zur Vorlage bei der Krankenkasse\n{bill}");
        assert!(cuts(&[bill, &copy]).is_empty());
        // Cover letter of a billing office, transfer form, the doctor's bill: one document.
        let cover = "Muster Abrechnung GmbH · Postfach 1 · 12345 Musterstadt\nDatum: 05.11.2026\nSehr geehrte Frau Muster,\nIhr Arzt hat die Forderung an uns abgetreten. Bitte überweisen Sie den Betrag.\nMit freundlichen Grüßen";
        let form = "SEPA-Überweisung\nEmpfänger Muster Abrechnung GmbH\nBetrag 87,12";
        assert!(cuts(&[cover, form, bill]).is_empty());
        // Without the billing office the bill would begin a new document.
        let other = cover.replace("die Forderung an uns abgetreten", "uns beauftragt");
        assert_eq!(cuts(&[&other, form, bill]).len(), 1);
        // A copy the OCR read differently, known by its bill number.
        let numbered = bill.replace("Rechnung\n", "Rechnung\nRechnungsnummer: X-2026-0042\n");
        let reread =
            numbered.replace("Beratung Untersuchung", "Beratunq Untersuchunq").replace("Sehr geehrte", "Sehr qeehrte");
        assert!(cuts(&[cover, form, &numbered, "", &reread]).is_empty());
        // Two bills of the same billing office in one pile: two documents.
        let cover2 = cover.replace("05.11.2026", "20.11.2026");
        let bill2 = bill.replace("03.11.2026", "18.11.2026").replace("87,12", "41,50");
        assert_eq!(cuts(&[cover, form, bill, &cover2, &bill2]).iter().map(|c| c.0).collect::<Vec<_>>(), [3]);
        // A letter without date behind the bill is no part of it either.
        let letter = "Muster Versicherung AG · Postfach 1 · 54321 Beispielstadt\nBeitragsmitteilung\nSehr geehrter Herr Muster,\nIhr Beitrag ändert sich.";
        assert_eq!(cuts(&[cover, form, bill, letter]).iter().map(|c| c.0).collect::<Vec<_>>(), [3]);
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
