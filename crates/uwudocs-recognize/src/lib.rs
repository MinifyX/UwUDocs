//! Recognising what a document is from its text, without AI: rules for German invoices,
//! doctor's invoices (GOÄ) and doctor's reports. Ideas taken from paperless-ngx (matching by
//! keywords) and invoice2data (fields by labelled patterns), written anew.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Invoice from a doctor, dentist or hospital.
    MedicalInvoice,
    /// Doctor's letter, findings, lab results, and the practice's other papers (consent, information).
    MedicalReport,
    Invoice,
    /// Payslip (Brutto/Netto, Lohn- und Gehaltsabrechnung).
    Payslip,
    /// Tax office letters, tax certificates.
    Tax,
    /// Contracts, powers of attorney, consent forms, notices of termination.
    Contract,
    /// Insurance policies and their information sheets.
    Insurance,
    /// Certificates and confirmations: Meldebescheinigung, Zeugnis, Urkunde.
    Certificate,
    Other,
}

/// What was recognised. Every field may be missing; amounts are in cents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fields {
    pub kind: Option<Kind>,
    pub title: Option<String>,
    pub sender: Option<String>,
    pub doctor: Option<String>,
    /// ISO date (YYYY-MM-DD) the document was written.
    pub date: Option<String>,
    /// ISO date payment is due.
    pub due: Option<String>,
    pub total_cents: Option<i64>,
    pub iban: Option<String>,
    pub invoice_number: Option<String>,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid pattern")
}

static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(\d{1,3}(?:\.\d{3})*|\d+),(\d{2})\s*(?:€|EUR\b)|(?:€|EUR)\s*(\d{1,3}(?:\.\d{3})*|\d+),(\d{2})")
});
static TOTAL_LABEL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(gesamtbetrag|rechnungsbetrag|endbetrag|zu zahlen|zahlbetrag|gesamtsumme|summe|betrag)"));
static DATE: LazyLock<Regex> = LazyLock::new(|| re(r"\b(\d{1,2})\.(\d{1,2})\.(\d{4}|\d{2})\b"));
static DATE_LABEL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(rechnungsdatum|datum|ausgestellt am|befunddatum|untersuchung am)"));
static DUE_LABEL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(zahlbar bis|fällig (?:am|bis)|zahlungsziel|bitte bis|spätestens)"));
static DUE_DAYS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:innerhalb|binnen)\s+(?:von\s+)?(\d{1,3})\s+tag"));
static IBAN: LazyLock<Regex> = LazyLock::new(|| re(r"\b([A-Z]{2}\d{2}(?:\s?[A-Z0-9]{4}){3,7}(?:\s?[A-Z0-9]{1,3})?)\b"));
static INVOICE_NO: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(?:rechnungs-?\s?(?:nr|nummer)|rechnung\s+nr|re-?nr|beleg-?nr)\.?\s*:?\s*([A-Z0-9][A-Z0-9/\-]{2,30})")
});
static DOCTOR: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b((?:Prof\.[ \t]*)?Dr\.[ \t]*(?:med\.[ \t]*(?:dent\.[ \t]*)?|rer\.[ \t]*nat\.[ \t]*)?(?:[A-ZÄÖÜ][a-zäöüß]+[ \t-]){0,2}[A-ZÄÖÜ][a-zäöüß]+)",
    )
});

/// Keywords and their weight per kind, written lower case without umlauts (see `fold`), so OCR
/// that loses the dots still matches. A keyword near the top (the heading) counts double.
const RULES: &[(Kind, &[(&str, u32)])] = &[
    (
        Kind::Payslip,
        &[
            ("brutto/netto", 4),
            ("brutto-netto", 4),
            ("lohnabrechnung", 4),
            ("gehaltsabrechnung", 4),
            ("entgeltabrechnung", 4),
            ("verdienstabrechnung", 4),
            ("auszahlungsbetrag", 2),
            ("gesamt-brutto", 2),
            ("steuerbrutto", 2),
            ("sv-brutto", 2),
            ("lohnart", 1),
        ],
    ),
    (
        Kind::Tax,
        &[
            ("lohnsteuerbescheinigung", 5),
            ("steuerbescheid", 4),
            ("einkommensteuer", 2),
            ("finanzamt", 2),
            ("bundeszentralamt fur steuern", 3),
            ("identifikationsnummer", 2),
            ("steuernummer", 1),
            ("steuerliche erfassung", 3),
        ],
    ),
    (
        Kind::MedicalInvoice,
        &[
            ("gebuhrenordnung fur arzte", 4),
            ("gebuhrenordnung fur zahnarzte", 4),
            ("gebuhrenziffer", 3),
            ("steigerungssatz", 3),
            ("privatliquidation", 4),
            ("arztrechnung", 4),
            ("zahnarztrechnung", 4),
            ("heil- und kostenplan", 3),
        ],
    ),
    (
        Kind::MedicalReport,
        &[
            ("arztbrief", 4),
            ("patientenaufklarung", 4),
            ("aufklarungsbogen", 4),
            ("befundbericht", 4),
            ("epikrise", 4),
            ("arztliche mitteilung", 4),
            ("entlassungsbericht", 4),
            ("anamnese", 2),
            ("diagnose", 2),
            ("befund", 2),
            ("laborwerte", 2),
            ("therapie", 1),
            ("kollegin", 1),
            ("kollege", 1),
        ],
    ),
    (
        Kind::Invoice,
        &[
            ("rechnungsnummer", 3),
            ("rechnungsnr", 3),
            ("rechnungsdatum", 3),
            ("invoice", 3),
            ("rechnung", 2),
            ("quittung", 3),
            ("receipt", 3),
            ("zahlungsbeleg", 3),
            ("kassenbon", 3),
            ("eigenbeleg", 4),
            ("payment details", 3),
            ("beleg", 1),
            ("gesamtbetrag", 1),
            ("zahlbar", 1),
            ("mwst", 1),
            ("umsatzsteuer", 1),
            ("ust-id", 1),
            ("nettobetrag", 1),
            ("bestellnummer", 1),
        ],
    ),
    (
        Kind::Contract,
        &[
            ("arbeitsvertrag", 5),
            ("ausbildungsvertrag", 5),
            ("mietvertrag", 5),
            ("kontovertrag", 5),
            ("kaufvertrag", 5),
            ("vertrag", 2),
            ("vollmacht", 4),
            ("vereinbarung", 3),
            ("einwilligungserklarung", 5),
            ("einverstandniserklarung", 5),
            ("einwilligung", 2),
            ("kundigung", 3),
            ("vertragsparteien", 2),
            ("unterschrift", 1),
        ],
    ),
    (
        Kind::Insurance,
        &[
            ("versicherungsschein", 4),
            ("versicherungspolice", 4),
            ("versicherungsschutz", 3),
            ("versicherungsnehmer", 3),
            ("basisinformationsblatt", 3),
            ("produktinformationsblatt", 3),
            ("versicherungsbeitrag", 2),
            ("versicherung", 1),
        ],
    ),
    (
        Kind::Certificate,
        &[
            ("meldebescheinigung", 5),
            ("zeugnis", 4),
            ("urkunde", 4),
            ("zertifikat", 3),
            ("bescheinigung", 3),
            ("sozialversicherungsausweis", 4),
            ("bestatigung", 1),
        ],
    ),
];

/// Words that only count as a whole word (`goa` would match inside many words).
static MEDICAL_FEE_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"(goa|goz|go-a)"));
/// Something medical somewhere in the text; doctor's invoices and reports need it.
const MEDICAL_CONTEXT: &[&str] =
    &["praxis", "dr. med", "arztin", "facharzt", "zahnarzt", "klinik", "krankenhaus", "patient", "arztlich"];
/// The heading: keywords here count double.
const HEAD_CHARS: usize = 400;
/// Below this score nothing is sure enough: "Sonstiges".
const MIN_SCORE: u32 = 3;

/// Lower case, umlauts without dots (OCR often drops them), ß as ss.
fn fold(s: &str) -> String {
    s.to_lowercase().replace('ä', "a").replace('ö', "o").replace('ü', "u").replace('ß', "ss")
}

fn score(text: &str, head: &str, words: &[(&str, u32)]) -> u32 {
    words
        .iter()
        .filter(|(w, _)| text.contains(w))
        .map(|(w, weight)| if head.contains(w) { weight * 2 } else { *weight })
        .sum()
}

/// The kind with the most weight. Medical kinds only with something medical in the text, a
/// doctor's invoice only if it also reads like an invoice.
fn classify(text: &str) -> Kind {
    let folded = fold(text);
    let mut cut = HEAD_CHARS.min(folded.len());
    while !folded.is_char_boundary(cut) {
        cut -= 1;
    }
    let head = &folded[..cut];
    let medical = MEDICAL_CONTEXT.iter().any(|w| folded.contains(w));
    let invoice = score(&folded, head, RULES.iter().find(|(k, _)| *k == Kind::Invoice).map_or(&[][..], |r| r.1));
    let mut best = (Kind::Other, 0);
    for (kind, words) in RULES {
        let mut s = score(&folded, head, words);
        if *kind == Kind::MedicalInvoice {
            s += 4 * u32::from(MEDICAL_FEE_CODE.is_match(&folded));
            if !medical || invoice == 0 {
                continue;
            }
            s += invoice;
        }
        if *kind == Kind::MedicalReport && !medical {
            continue;
        }
        if s > best.1 {
            best = (*kind, s);
        }
    }
    // A consent or agreement for the patient of a practice belongs with the medical papers.
    if best.0 == Kind::Contract && medical && folded.contains("patient") {
        return Kind::MedicalReport;
    }
    if best.1 >= MIN_SCORE { best.0 } else { Kind::Other }
}

/// Raised whenever the rules change: stored documents read with an older version are sorted again.
pub const VERSION: u32 = 2;

pub fn recognize(text: &str) -> Fields {
    let kind = classify(text);
    let medical = matches!(kind, Kind::MedicalInvoice | Kind::MedicalReport);

    let date = labelled_date(text, &DATE_LABEL).or_else(|| DATE.captures_iter(text).find_map(|c| iso(&c)));
    let due = labelled_date(text, &DUE_LABEL).or_else(|| {
        let days: i64 = DUE_DAYS.captures(text)?.get(1)?.as_str().parse().ok()?;
        add_days(date.as_deref()?, days)
    });
    let sender = sender(text);
    // "Dr." elsewhere is a managing director or a lawyer, not the doctor.
    let doctor =
        DOCTOR.captures(text).filter(|_| medical).map(|c| c[1].split_whitespace().collect::<Vec<_>>().join(" "));
    let mut f = Fields {
        kind: Some(kind),
        sender,
        doctor,
        date,
        due: if matches!(kind, Kind::Invoice | Kind::MedicalInvoice) { due } else { None },
        total_cents: if matches!(kind, Kind::Invoice | Kind::MedicalInvoice) { total(text) } else { None },
        iban: IBAN.captures_iter(text).map(|c| c[1].replace(' ', "")).find(|i| iban_valid(i)),
        invoice_number: INVOICE_NO
            .captures(text)
            .map(|c| c[1].to_owned())
            .filter(|n| n.chars().any(|ch| ch.is_ascii_digit())),
        title: None,
    };
    f.title = Some(title(&f));
    f
}

fn title(f: &Fields) -> String {
    let kind = match f.kind {
        Some(Kind::MedicalInvoice) => "Arztrechnung",
        Some(Kind::MedicalReport) => "Arzt-Unterlage",
        Some(Kind::Invoice) => "Rechnung",
        Some(Kind::Payslip) => "Lohnabrechnung",
        Some(Kind::Tax) => "Steuer",
        Some(Kind::Contract) => "Vertrag",
        Some(Kind::Insurance) => "Versicherung",
        Some(Kind::Certificate) => "Bescheinigung",
        _ => "Dokument",
    };
    let who = f.doctor.as_deref().or(f.sender.as_deref());
    let mut t = kind.to_owned();
    if let Some(w) = who {
        t.push(' ');
        t.push_str(w);
    }
    if let Some(d) = &f.date {
        t.push_str(" vom ");
        t.push_str(&german_date(d));
    }
    t
}

fn german_date(iso: &str) -> String {
    let p: Vec<&str> = iso.split('-').collect();
    format!("{}.{}.{}", p[2], p[1], p[0])
}

/// First line with letters that is not a label or a date: usually the letterhead.
fn sender(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.len() >= 3 && l.chars().filter(|c| c.is_alphabetic()).count() >= 3)
        .find(|l| !DATE.is_match(l) && !l.to_lowercase().starts_with("seite") && !l.to_lowercase().contains("rechnung"))
        .map(|l| l.chars().take(80).collect())
}

/// Whether `s` is a real calendar date written YYYY-MM-DD.
pub fn valid_iso_date(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    let [y, m, d] = p[..] else { return false };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return false;
    }
    match (y.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>()) {
        (Ok(y), Ok(m), Ok(d)) => (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m),
        _ => false,
    }
}

fn iso(c: &regex::Captures) -> Option<String> {
    let d: u32 = c[1].parse().ok()?;
    let m: u32 = c[2].parse().ok()?;
    let mut y: u32 = c[3].parse().ok()?;
    if y < 100 {
        y += 2000;
    }
    (1..=31).contains(&d).then_some(())?;
    (1..=12).contains(&m).then_some(())?;
    (1990..=2100).contains(&y).then_some(())?;
    (d <= days_in_month(y, m)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

fn days_in_month(y: u32, m: u32) -> u32 {
    match m {
        2 if (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn add_days(iso: &str, days: i64) -> Option<String> {
    let p: Vec<u32> = iso.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (mut y, mut m, mut d) = (p[0], p[1], p[2]);
    for _ in 0..days.clamp(0, 366) {
        d += 1;
        if d > days_in_month(y, m) {
            d = 1;
            m += 1;
            if m > 12 {
                m = 1;
                y += 1;
            }
        }
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// A date on the same line as the label, or on the next line.
fn labelled_date(text: &str, label: &Regex) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if let Some(m) = label.find(line) {
            let rest = &line[m.end()..];
            let found = DATE.captures(rest).or_else(|| lines.get(i + 1).and_then(|l| DATE.captures(l)));
            if let Some(d) = found.and_then(|c| iso(&c)) {
                return Some(d);
            }
        }
    }
    None
}

fn cents(c: &regex::Captures) -> Option<i64> {
    let (euros, ct) = match (c.get(1), c.get(2), c.get(3), c.get(4)) {
        (Some(e), Some(ct), _, _) | (_, _, Some(e), Some(ct)) => (e.as_str(), ct.as_str()),
        _ => return None,
    };
    let euros: i64 = euros.replace('.', "").parse().ok()?;
    euros.checked_mul(100)?.checked_add(ct.parse().ok()?)
}

/// The amount on a total line; otherwise the largest amount in the text.
fn total(text: &str) -> Option<i64> {
    let labelled = text
        .lines()
        .filter(|l| TOTAL_LABEL.is_match(l))
        .filter_map(|l| AMOUNT.captures_iter(l).filter_map(|c| cents(&c)).last())
        .max();
    labelled.or_else(|| AMOUNT.captures_iter(text).filter_map(|c| cents(&c)).max())
}

/// ISO 13616 check digits (mod 97).
fn iban_valid(iban: &str) -> bool {
    if !(15..=34).contains(&iban.len()) || !iban.is_ascii() {
        return false;
    }
    let rearranged = format!("{}{}", &iban[4..], &iban[..4]);
    let mut rem: u32 = 0;
    for ch in rearranged.chars() {
        let v = match ch.to_digit(36) {
            Some(v) => v,
            None => return false,
        };
        for digit in v.to_string().chars() {
            rem = (rem * 10 + digit.to_digit(10).expect("digit")) % 97;
        }
    }
    rem == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOAE: &str = "Praxis Dr. med. Erika Musterfrau
Fachärztin für Innere Medizin
Musterstraße 1, 12345 Musterstadt

Herrn Max Mustermann
Rechnungsdatum: 03.11.2026
Rechnungsnummer: R-2026/0815

Privatrechnung nach GOÄ
Ziffer 1  Beratung  Faktor 2,3  10,72 €
Ziffer 5  Untersuchung  Faktor 2,3  10,72 €
Gesamtbetrag: 1.021,44 €
Bitte überweisen Sie den Betrag innerhalb von 30 Tagen auf
IBAN DE89 3704 0044 0532 0130 00";

    #[test]
    fn medical_invoice() {
        let f = recognize(GOAE);
        assert_eq!(f.kind, Some(Kind::MedicalInvoice));
        assert_eq!(f.doctor.as_deref(), Some("Dr. med. Erika Musterfrau"));
        assert_eq!(f.date.as_deref(), Some("2026-11-03"));
        assert_eq!(f.due.as_deref(), Some("2026-12-03"));
        assert_eq!(f.total_cents, Some(102_144));
        assert_eq!(f.iban.as_deref(), Some("DE89370400440532013000"));
        assert_eq!(f.invoice_number.as_deref(), Some("R-2026/0815"));
        assert_eq!(f.title.as_deref(), Some("Arztrechnung Dr. med. Erika Musterfrau vom 03.11.2026"));
    }

    #[test]
    fn report_has_no_due_date() {
        let f = recognize(
            "Klinik am Beispielpark\nArztbrief\nDatum: 01.02.2026\nSehr geehrte Frau Kollegin,\nDiagnose: unauffällig\nBefund: o. B.\nTherapie: keine",
        );
        assert_eq!(f.kind, Some(Kind::MedicalReport));
        assert_eq!(f.date.as_deref(), Some("2026-02-01"));
        assert_eq!(f.due, None);
        assert_eq!(f.sender.as_deref(), Some("Klinik am Beispielpark"));
    }

    #[test]
    fn plain_invoice_with_due_label_and_euro_prefix() {
        let f = recognize(
            "Beispiel GmbH\nRechnung Nr. 4711\nDatum 15.12.2026\nSumme EUR 49,90\nZahlbar bis: 29.12.2026\nMwSt 19 %",
        );
        assert_eq!(f.kind, Some(Kind::Invoice));
        assert_eq!(f.total_cents, Some(4990));
        assert_eq!(f.due.as_deref(), Some("2026-12-29"));
        assert_eq!(f.invoice_number.as_deref(), Some("4711"));
    }

    #[test]
    fn rejects_bad_dates_and_ibans() {
        let f = recognize("Notiz vom 31.02.2026\nIBAN DE00 3704 0044 0532 0130 00");
        assert_eq!(f.kind, Some(Kind::Other));
        assert_eq!(f.date, None);
        assert_eq!(f.iban, None);
        assert_eq!(recognize("").kind, Some(Kind::Other));
    }

    #[test]
    fn other_kinds_are_not_doctors_invoices() {
        let kind = |t: &str| recognize(t).kind.unwrap();
        // Payslips mention "Faktor", tax certificates "Krankenkasse": neither is medical.
        assert_eq!(
            kind("Abrechnung der Brutto/Netto-Bezüge\nLohnart Faktor 3\nGesamt-Brutto 2.000,00 €\nKrankenkasse AOK"),
            Kind::Payslip
        );
        assert_eq!(kind("Ausdruck der elektronischen Lohnsteuerbescheinigung für 2025\nBruttoarbeitslohn"), Kind::Tax);
        assert_eq!(kind("AV-Postvollmacht\nHiermit bevollmächtige ich\nUnterschrift"), Kind::Contract);
        assert_eq!(
            kind("Basisinformationsblatt\nWo bin ich versichert? Versicherungsschutz weltweit"),
            Kind::Insurance
        );
        assert_eq!(kind("Meldebescheinigung zur Sozialversicherung gemäß § 25 DEÜV"), Kind::Certificate);
        assert_eq!(kind("Einwilligungserklärung\nZahnarzt Beispiel\nSehr geehrte/r Patient/in"), Kind::MedicalReport);
        // OCR without umlaut dots still counts.
        assert_eq!(kind("Einverstandniserklarung\nzur Datenweitergabe"), Kind::Contract);
        assert_eq!(kind("Ihr Zugang zu Arbeitnehmer online\nErstpasswort: abc"), Kind::Other);
        assert_eq!(recognize("Abrechnung der Brutto/Netto-Bezüge\nDr. Chef GmbH").doctor, None);
    }

    #[test]
    fn iso_date_check() {
        assert!(valid_iso_date("2028-02-29"));
        assert!(!valid_iso_date("2026-02-29"));
        assert!(!valid_iso_date("2026-2-01"));
        assert!(!valid_iso_date("x"));
    }

    #[test]
    fn month_end_and_huge_numbers() {
        assert_eq!(add_days("2026-12-20", 30).as_deref(), Some("2027-01-19"));
        assert_eq!(add_days("2028-02-28", 1).as_deref(), Some("2028-02-29"));
        assert_eq!(total("Betrag 99999999999999999999,00 €"), None);
    }
}
