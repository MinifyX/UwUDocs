//! Car papers: the vehicle's plate and identification number (FIN/VIN), and the next date that
//! matters for it (next main inspection, end of insurance or leasing).

use std::sync::LazyLock;

use regex::Regex;

use super::{MONTHS, dates, days_in_month, labelled_date, month, re};

/// Keywords of car papers, folded like `super::RULES`.
pub(super) const WORDS: &[(&str, u32)] = &[
    ("zulassungsbescheinigung", 5),
    ("fahrzeugschein", 5),
    ("fahrzeugbrief", 5),
    ("hauptuntersuchung", 4),
    ("untersuchungsbericht", 3),
    ("prufplakette", 3),
    ("abgasuntersuchung", 3),
    ("kraftfahrzeugsteuer", 5),
    ("kfz-steuer", 4),
    ("kfz-haftpflicht", 4),
    ("kfz-versicherung", 4),
    ("teilkasko", 3),
    ("vollkasko", 3),
    ("fahrzeug-identifizierungsnummer", 4),
    ("fahrzeugidentifizierungsnummer", 4),
    ("fahrgestellnummer", 3),
    ("amtliches kennzeichen", 3),
    ("amtl. kennzeichen", 3),
    ("erstzulassung", 3),
    ("kilometerstand", 2),
    ("km-stand", 2),
    ("leasingvertrag", 3),
    ("leasingrate", 2),
    ("reifenwechsel", 2),
    ("inspektion", 1),
    ("werkstatt", 1),
    ("dekra", 2),
];

/// "Kennzeichen: KR-AB 123", "amtl. Kennz. M AB 1234E".
static PLATE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i:kennzeichen|kennz\.)[^\n\w]{0,20}(?:\n[^\S\n]*)?\b([A-ZÄÖÜ]{1,3})[ -]([A-Z]{1,2})[ -]?(\d{1,4}[EH]?)\b")
});
/// 17 characters without I, O and Q; behind its label, or alone on car papers.
static VIN_LABELLED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i:\bfin\b|fahrzeug-?ident\w*|fahrgestell-?(?:nummer|nr\.?)|\bvin\b)[^\n\w]{0,20}(?:\n[^\S\n]*)?\b([A-HJ-NPR-Z0-9]{17})\b",
    )
});
static VIN: LazyLock<Regex> = LazyLock::new(|| re(r"\b([A-HJ-NPR-Z0-9]{17})\b"));
/// "Nächste HU: 05/2027", "nächster Termin Mai 2027", "HU fällig 05.2027".
static NEXT_INSPECTION: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)(?:nächste[rn]?\s+(?:hu|hauptuntersuchung|termin|prüfung)|hu\s+fällig|prüfplakette)\D{{0,25}}?(?:(\d{{1,2}})\s*[/.]\s*(\d{{4}}|\d{{2}})\b|({MONTHS})\.?\s+(\d{{4}}))"
    ))
});
static ENDS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(vertragsende|vertragsablauf|ablauf(?:datum)?|leasingende|laufzeit\s+bis|endet\s+am|gültig\s+bis|versichert\s+bis)",
    )
});

fn valid_vin(v: &str) -> bool {
    v.chars().filter(char::is_ascii_digit).count() >= 4 && v.chars().filter(char::is_ascii_alphabetic).count() >= 2
}

pub(super) fn plate(text: &str) -> Option<String> {
    let c = PLATE.captures(text)?;
    Some(format!("{}-{} {}", c[1].to_uppercase(), &c[2], &c[3]))
}

pub(super) fn vin(text: &str, car_paper: bool) -> Option<String> {
    let labelled = VIN_LABELLED.captures_iter(text).map(|c| c[1].to_owned()).find(|v| valid_vin(v));
    labelled.or_else(|| {
        car_paper.then(|| VIN.captures_iter(text).map(|c| c[1].to_owned()).find(|v| valid_vin(v))).flatten()
    })
}

/// The next date for the car: the month of the next inspection (its last day), else the end of
/// a contract.
pub(super) fn due(text: &str) -> Option<String> {
    if let Some(c) = NEXT_INSPECTION.captures(text) {
        let (m, y) = match (c.get(1), c.get(2)) {
            (Some(m), Some(y)) => (m.as_str().parse::<u32>().ok()?, y.as_str().parse::<u32>().ok()?),
            _ => (month(c.get(3)?.as_str())?, c.get(4)?.as_str().parse::<u32>().ok()?),
        };
        let y = if y < 100 { 2000 + y } else { y };
        if (1..=12).contains(&m) {
            return Some(format!("{y:04}-{m:02}-{:02}", days_in_month(y, m)));
        }
    }
    labelled_date(text, &dates(text), &ENDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plate_vin_and_next_inspection() {
        assert_eq!(plate("Amtl. Kennzeichen: KR-AB 123").as_deref(), Some("KR-AB 123"));
        assert_eq!(plate("Kennzeichen\n  M AB1234E").as_deref(), Some("M-AB 1234E"));
        assert_eq!(plate("Kennzahl 12"), None);
        assert_eq!(vin("FIN: WVWZZZ1KZAW000001", false).as_deref(), Some("WVWZZZ1KZAW000001"));
        assert_eq!(vin("Bestellnummer ABCDEFGHJKLMNPRST", true), None);
        assert_eq!(due("Nächste HU: 05/2027").as_deref(), Some("2027-05-31"));
        assert_eq!(due("nächster Termin Februar 2028").as_deref(), Some("2028-02-29"));
        assert_eq!(due("Vertragsende: 31.03.2027").as_deref(), Some("2027-03-31"));
    }
}
