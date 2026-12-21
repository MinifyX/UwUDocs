//! The same paper scanned twice. No two scans read alike: OCR swaps letters, drops a line, reads
//! columns in another order. So words may differ by a letter, while the numbers (dates, amounts,
//! bill numbers) decide: next month's bill has the same words, but other numbers.

use std::collections::HashSet;

/// Share of all words of both texts found in both, give or take a letter.
const SAME_WORDS: f64 = 0.75;
/// Share of the shorter list of numbers found in the other, and how many there must be.
const SAME_NUMBERS: f64 = 0.75;
/// The same when a date or an amount was not read on both, so nothing else tells two bills apart.
const SURE_NUMBERS: f64 = 0.9;
const MIN_NUMBERS: usize = 4;
const MIN_WORDS: usize = 25;
const MAX_CHARS: usize = 40_000;

pub struct Print {
    words: HashSet<String>,
    /// Digits and letters of everything with 4+ digits: "14.05.2024" is "14052024".
    numbers: HashSet<String>,
}

impl Print {
    pub fn new(pages: &[&str]) -> Self {
        let text: String = pages.iter().flat_map(|p| p.chars().chain(['\n'])).take(MAX_CHARS).collect();
        let text = crate::areas::fold(&text);
        let words = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 4 && !w.chars().any(|c| c.is_ascii_digit()))
            .map(str::to_owned)
            .collect();
        let numbers = text
            .split_whitespace()
            .filter(|t| t.chars().filter(char::is_ascii_digit).count() >= 4)
            .map(|t| t.chars().filter(|c| c.is_alphanumeric()).collect())
            .collect();
        Self { words, numbers }
    }

    /// Whether the text shows this day (yyyy-mm-dd), written the German way or as it is.
    fn shows_date(&self, iso: &str) -> bool {
        let mut p = iso.split('-');
        let (Some(y), Some(m), Some(d)) = (p.next(), p.next(), p.next()) else { return false };
        let short = y.get(2..).unwrap_or(y);
        [format!("{d}{m}{y}"), format!("{d}{m}{short}"), format!("{y}{m}{d}")].iter().any(|n| self.numbers.contains(n))
    }

    fn shows_total(&self, cents: i64) -> bool {
        self.numbers.iter().any(|n| n.trim_end_matches(char::is_alphabetic) == cents.to_string())
    }
}

/// What was recognised on a paper.
pub struct Facts<'a> {
    pub date: Option<&'a str>,
    pub total: Option<i64>,
}

pub fn same_paper(a: &Print, fa: &Facts, b: &Print, fb: &Facts) -> bool {
    if a.words.len().min(b.words.len()) < MIN_WORDS || a.numbers.len().min(b.numbers.len()) < MIN_NUMBERS {
        return false;
    }
    // Different facts are fine only when each paper shows both: then another one was picked.
    let date = match (fa.date, fb.date) {
        (Some(x), Some(y)) if x != y && !(a.shows_date(y) && b.shows_date(x)) => return false,
        (Some(_), Some(_)) => true,
        _ => false,
    };
    let total = match (fa.total, fb.total) {
        (Some(x), Some(y)) if x != y && !(a.shows_total(y) && b.shows_total(x)) => return false,
        (x, y) => x.is_some() == y.is_some(),
    };
    let numbers = a.numbers.intersection(&b.numbers).count() as f64 / a.numbers.len().min(b.numbers.len()) as f64;
    if numbers < if date && total { SAME_NUMBERS } else { SURE_NUMBERS } {
        return false;
    }
    // Words read the same first; only the rest is compared letter by letter.
    let exact = a.words.intersection(&b.words).count();
    let mut left: Vec<&String> = b.words.difference(&a.words).collect();
    let near = a
        .words
        .difference(&b.words)
        .filter(|w| left.iter().position(|x| one_off(w, x)).map(|i| left.swap_remove(i)).is_some())
        .count();
    let common = (exact + near) as f64;
    common / (a.words.len() + b.words.len()) as f64 * 2.0 >= SAME_WORDS
}

/// At most one letter swapped, missing or too many (words of 5+ letters).
fn one_off(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (a, b) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if a.len() < 5 || b.len() - a.len() > 1 {
        return false;
    }
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    a.len() - start - end <= 1 && b.len() - start - end <= 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "Prüfbescheinigung nach Richtlinie Erika Beispiel Musterweg 4 12345 Musterstadt\n\
        Hauptuntersuchung Nr. 77A123456/A 14.05.2024 10:15 Kennzeichen AB-CD 123 Fahrzeugnummer WVWZZZ1JZXW000001\n\
        Hersteller Volkswagen Erstzulassung 04/2011 Wegstrecke 184.306 Gesamtmasse 1890 letzte Untersuchung 05/2022\n\
        Untersuchungsergebnis ohne festgestellte Mängel Prüfplakette wurde zugeteilt Sehr geehrte Kundin geehrter Kunde\n\
        haben Fahrzeug untersucht keine Mängel festgestellt Scheinwerfer Abblendlicht links Einstellung hoch behoben\n\
        nachfolgend aufgeführten Hinweise stellen Zeitpunkt Untersuchung keine Mängel angesprochenen Bauteile\n\
        Rechnung Nr. 77A123456/R Prüfentgelt 118,07 EUR Steuer 22,43 EUR Gesamtbetrag 140,50 EUR Telefon 01234 567890";

    fn same(a: &str, fa: (Option<&str>, Option<i64>), b: &str, fb: (Option<&str>, Option<i64>)) -> bool {
        let f = |(date, total)| Facts { date, total };
        let (pa, pb) = (Print::new(&[a]), Print::new(&[b]));
        let r = same_paper(&pa, &f(fa), &pb, &f(fb));
        assert_eq!(r, same_paper(&pb, &f(fb), &pa, &f(fa)), "either way round");
        r
    }

    #[test]
    fn one_paper_read_twice() {
        // The second scan: letters misread, a number broken, words lost, another date and amount picked.
        let again = REPORT
            .replace("Prüfplakette", "Prüfplaketle")
            .replace("Hersteller", "Hersteiler")
            .replace("angesprochenen", "angesprachenen")
            .replace("Volkswagen", "V0LKSWAGEN-")
            .replace("184.306", "184,g06")
            .replace("Wegstrecke", "");
        let day = Some("2024-05-14");
        assert!(same(REPORT, (day, Some(14050)), &again, (day, Some(14050))));
        assert!(same(REPORT, (day, Some(14050)), &again, (day, Some(11807))), "another amount of the same paper");
        assert!(same(REPORT, (day, Some(14050)), REPORT, (None, None)));
    }

    #[test]
    fn the_next_one_is_no_copy() {
        let day = Some("2024-05-14");
        let next = REPORT
            .replace("14.05.2024", "16.05.2026")
            .replace("77A123456", "91B654321")
            .replace("184.306", "301.114")
            .replace("05/2022", "05/2024");
        assert!(!same(REPORT, (day, Some(14050)), &next, (Some("2026-05-16"), Some(14050))));
        // Even when no date was recognised.
        assert!(!same(REPORT, (None, Some(14050)), &next, (None, Some(14050))));
        let dearer = REPORT.replace("140,50", "149,90");
        assert!(!same(REPORT, (day, Some(14050)), &dearer, (day, Some(14990))));
        assert!(!same("kurz 1234", (None, None), "kurz 1234", (None, None)));
    }

    #[test]
    fn one_letter() {
        assert!(one_off("pruefer", "prufer") && one_off("rechnung", "rechnunq") && one_off("achsee", "achse"));
        assert!(!one_off("rechnung", "rechmumg") && !one_off("haus", "maus") && !one_off("rechnung", "rechnungen"));
    }
}
