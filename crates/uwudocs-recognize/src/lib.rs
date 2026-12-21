//! Recognising what a document is from its text, without AI: rules for German invoices,
//! doctor's invoices (GOÄ) and doctor's reports. Ideas taken from paperless-ngx (matching by
//! keywords) and invoice2data (fields by labelled patterns), written anew.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

mod contract;
pub mod pages;
pub mod purchase;
mod vehicle;

pub use contract::important;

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
    /// Car papers: registration, inspection report, car tax and insurance, leasing.
    Vehicle,
    /// How to use or build a thing: Bedienungsanleitung, Montageanleitung.
    Manual,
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
    /// The car's plate ("KR-AB 123") and identification number (FIN/VIN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vin: Option<String>,
    /// ISO date a notice of termination must arrive by ("kündbar bis").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_by: Option<String>,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid pattern")
}

/// 1.234,56 € · EUR 49,90 · 39,26 Euro · EUR 45.15 (English).
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(\d{1,3}(?:\.\d{3})*|\d+),(\d{2})\s*(?:€|EUR\b|Euro\b)|(?:€|EUR)\s*(\d{1,3}(?:\.\d{3})*|\d+),(\d{2})\b|(?:€|EUR)\s*(\d+)\.(\d{2})\b|\b(\d+)\.(\d{2})\s*(?:€|EUR\b)",
    )
});
/// An amount without a currency sign, for lines that name the currency elsewhere ("Total EUR inkl. MwSt. 653,00").
static BARE_AMOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"\b(\d{1,3}(?:\.\d{3})*|\d+),(\d{2})\b"));
static CURRENCY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(€|\beur\b|\beuro\b)"));
static TOTAL_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(gesamtbetrag|rechnungsbetrag|endbetrag|zu zahlen|zahlbetrag|gesamtsumme|gesamtpreis|summe|betrag|total|payout|amount due)",
    )
});
/// Lines that hold part of the total, or nothing left to pay.
static NOT_TOTAL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(netto|\bnet\b|ohne (?:mwst|ust|steuer)|excl|exkl|zzgl|mwst\.?-betrag|enthaltene mwst|offener betrag|zwischensumme|subtotal)",
    )
});
const MONTHS: &str = "januar|jänner|january|jan|februar|february|feb|märz|maerz|march|mär|mar|april|apr|mai|may|juni|june|jun|juli|july|jul|august|aug|september|sept|sep|oktober|october|okt|oct|november|nov|dezember|december|dez|dec";
/// 3.11.2026, 3.11.26, 2026-11-03, 03/11/2026, 3. November 2026, 3 Nov. 2026, November 3, 2026.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)\b(?:(\d{{1,2}})\.(\d{{1,2}})\.(\d{{4}}|\d{{2}})|(\d{{4}})-(\d{{2}})-(\d{{2}})|(\d{{1,2}})/(\d{{1,2}})/(\d{{4}})|(\d{{1,2}})\.?\s+({MONTHS})\.?\s+(\d{{4}})|({MONTHS})\.?\s+(\d{{1,2}}),?\s+(\d{{4}}))\b"
    ))
});
/// Dates of birth are never the document's date.
static BIRTH: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(geburt|geb\.|geboren|birth|fecha nac)"));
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
            ("dac7", 4),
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
            ("bescheinigung", 3),
            ("sozialversicherungsausweis", 4),
            ("bestatigung", 1),
        ],
    ),
    (
        Kind::Manual,
        &[
            ("bedienungsanleitung", 5),
            ("betriebsanleitung", 5),
            ("gebrauchsanleitung", 5),
            ("gebrauchsanweisung", 5),
            ("montageanleitung", 5),
            ("aufbauanleitung", 5),
            ("installationsanleitung", 5),
            ("einbauanleitung", 5),
            ("kurzanleitung", 5),
            ("schnellstartanleitung", 5),
            ("benutzerhandbuch", 5),
            ("user manual", 5),
            ("instruction manual", 5),
            ("owner's manual", 5),
            ("quick start guide", 5),
            ("sicherheitshinweise", 1),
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
static CONTRACT_REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| re(r"vertrags(?:konto|kontonummer|nummer|nr|partner|-nr|-nummer)"));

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
    // Reference fields on bills ("Vertragskonto 5678") do not make a bill a contract.
    let folded = CONTRACT_REFERENCE.replace_all(&fold(text), "").into_owned();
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
    // Car insurance and car tax belong with the car.
    let car = score(&folded, head, vehicle::WORDS);
    if car > best.1 || (car >= 4 && matches!(best.0, Kind::Insurance | Kind::Tax | Kind::Contract)) {
        best = (Kind::Vehicle, car);
    }
    // A consent or agreement for the patient of a practice belongs with the medical papers.
    if best.0 == Kind::Contract && medical && folded.contains("patient") {
        return Kind::MedicalReport;
    }
    if best.1 >= MIN_SCORE { best.0 } else { Kind::Other }
}

/// Raised whenever the rules change: stored documents read with an older version are sorted again.
pub const VERSION: u32 = 12;

pub fn recognize(text: &str) -> Fields {
    let kind = classify(text);
    let medical = matches!(kind, Kind::MedicalInvoice | Kind::MedicalReport);

    let found = dates(text);
    let date = labelled_date(text, &found, &DATE_LABEL).or_else(|| found.first().map(|d| d.2.clone()));
    let due = labelled_date(text, &found, &DUE_LABEL).or_else(|| {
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
        due: match kind {
            Kind::Invoice | Kind::MedicalInvoice => due,
            Kind::Vehicle => vehicle::due(text),
            _ => None,
        },
        total_cents: if matches!(kind, Kind::Invoice | Kind::MedicalInvoice) { total(text) } else { None },
        iban: IBAN.captures_iter(text).map(|c| c[1].replace(' ', "")).find(|i| iban_valid(i)),
        plate: vehicle::plate(text),
        vin: vehicle::vin(text, kind == Kind::Vehicle),
        invoice_number: INVOICE_NO
            .captures(text)
            .map(|c| c[1].to_owned())
            .filter(|n| n.chars().any(|ch| ch.is_ascii_digit())),
        title: None,
        cancel_by: None,
    };
    f.cancel_by = contract::cancel_by(text, f.date.as_deref());
    f.title = Some(title(&f, text));
    // Several cars: the plate says which one.
    if kind == Kind::Vehicle
        && let (Some(t), Some(p)) = (&mut f.title, &f.plate)
        && !t.contains(p.as_str())
    {
        *t = format!("{t} · {p}");
    }
    f
}

static SUBJECT_LABEL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\W*(?:betreff|betr\.|betrifft|subject|ihr anliegen)\s*:?\s*(.*)$"));
static SALUTATION: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^\s*(?:sehr geehrte|guten tag|hallo\b|liebe[rs]?\b|hi\b|dear\b|moin\b|servus\b|grüß gott)")
});
/// Words that name what a document is: a line with one of them is likely its heading.
static DOC_NOUN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(bescheinigung|bestätigung|bescheid|rechnung|abrechnung|mitteilung|vertrag|vereinbarung|vollmacht|kündigung|zertifikat|urkunde|zeugnis|erklärung|einwilligung|aufklärung|antrag|mahnung|erinnerung|police|versicherungsschein|gutschrift|quittung|beleg|befund|arztbrief|bericht|fragebogen|nachweis|auskunft|angebot|bestellung|lieferschein|kontoauszug|anmeldung|abmeldung|protokoll|anamnese|rezept|attest|check|invoice|receipt|confirmation|certificate|statement)",
    )
});
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(@|www\.|https?:|\bseite\s+\d|\bpage\s+\d|\b\d{5}\s+\p{L}|(str\.|straße|strasse|strabße)\s*\d|\b(str\.|postfach|tel\.|telefon|fax|iban|bic)\b|^\s*(herrn?|frau)\s*$)",
    )
});
/// Labels after a heading on the same line ("… Datum: 15.12.2022").
static LABEL_TAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s+(datum|date|seite|page|kundennummer|kunden-nr\.?|rechnungsnummer|nr\.)\s*:.*$"));
/// A heading does not end in a word that needs more after it ("Bescheinigung über die").
static DANGLING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(die|der|das|den|dem|des|ein|eine|über|für|und|oder|sowie|zur|zum|von|vom|mit|an|in|im|auf|of|the|and|for|to)$",
    )
});
static PERIOD: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\bfür\s+({MONTHS})\.?\s+(\d{{4}})\b")));

/// One heading line, cleaned; None when it does not read like one.
fn heading(line: &str) -> Option<String> {
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = LABEL_TAIL.replace(&line, "");
    let line = line.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, ')' | '"' | '“' | '”'));
    // Reference codes ("BCU5-7K2Q", "RE-2024-118") are not headings.
    let code = line
        .split_whitespace()
        .any(|w| w.chars().count() >= 5 && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(char::is_alphabetic));
    let unbalanced = line.matches(')').count() > line.matches('(').count();
    let letters = line.chars().filter(|c| c.is_alphabetic()).count();
    let digits = line.chars().filter(|c| c.is_ascii_digit()).count();
    let words = line.split_whitespace().count();
    let ok = letters >= 5
        && digits * 4 <= letters
        && words <= 14
        && line.chars().count() <= 110
        && !NOISE.is_match(line)
        && !code
        && !unbalanced;
    ok.then(|| line.to_owned())
}

/// A heading continued on the next lines ("Bestätigung" / "über die Reservierung …").
fn continued(lines: &[&str], i: usize) -> Option<String> {
    let mut t = heading(lines[i])?;
    for next in lines.iter().skip(i + 1).take(2) {
        let n = next.trim();
        let goes_on = t.ends_with('-') || n.chars().next().is_some_and(char::is_lowercase);
        let Some(h) = heading(n).filter(|_| goes_on) else { break };
        t = if t.ends_with('-') { format!("{t}{h}") } else { format!("{t} {h}") };
    }
    Some(t)
}

/// What the document is about, as its author put it: the subject line, the line above the
/// salutation (DIN 5008), or a heading naming the kind of document near the top.
pub fn subject(text: &str) -> Option<String> {
    // PDF text keeps the layout: columns are runs of spaces apart, the left one is the letter.
    let lines: Vec<&str> =
        text.lines().filter_map(|l| l.split("   ").map(str::trim).find(|c| !c.is_empty())).take(60).collect();
    // A whole subject starts like one and does not break off mid-phrase.
    let whole = |t: String| {
        let t = SUBJECT_LABEL.captures(&t).map_or_else(|| t.clone(), |c| c[1].trim().to_owned());
        (t.chars().count() >= 4 && !t.chars().next().is_some_and(char::is_lowercase) && !DANGLING.is_match(&t))
            .then_some(t)
    };
    for (i, l) in lines.iter().enumerate() {
        if let Some(c) = SUBJECT_LABEL.captures(l) {
            let rest = c[1].trim();
            let h = if rest.is_empty() { lines.get(i + 1).and_then(|n| heading(n)) } else { heading(rest) };
            if let Some(h) = h.and_then(whole) {
                return Some(h);
            }
        }
    }
    // The line above the salutation, with a lowercase start joined to the line before it.
    let above = lines.iter().position(|l| SALUTATION.is_match(l)).and_then(|s| {
        let k = lines[..s].iter().rev().take(4).position(|l| heading(l).is_some() && !DATE.is_match(l))?;
        let i = s - 1 - k;
        let lower = lines[i].chars().next().is_some_and(char::is_lowercase);
        let start = if i > 0 && lower && heading(lines[i - 1]).is_some() { i - 1 } else { i };
        continued(&lines, start).and_then(whole)
    });
    // A line that names the kind of document beats a slogan above the salutation.
    let noun = || {
        lines
            .iter()
            .take(25)
            .enumerate()
            .filter(|(_, l)| DOC_NOUN.is_match(l))
            .find_map(|(i, _)| continued(&lines, i).and_then(whole))
    };
    match above {
        Some(a) if DOC_NOUN.is_match(&a) => Some(a),
        a => noun().or(a),
    }
}

/// A title is short; long subjects are cut at a dash or the last whole word.
fn shorten(t: &str) -> String {
    if let Some((head, _)) =
        t.split_once(" - ").or_else(|| t.split_once(" – ")).filter(|(h, _)| h.split_whitespace().count() >= 2)
    {
        return head.to_owned();
    }
    if t.chars().count() <= 70 {
        return t.to_owned();
    }
    let cut: String = t.chars().take(70).collect();
    format!("{} …", cut.rsplit_once(' ').map_or(cut.as_str(), |c| c.0))
}

fn month_name(m: u32) -> &'static str {
    [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ][(m as usize).saturating_sub(1).min(11)]
}

fn title(f: &Fields, text: &str) -> String {
    if f.kind == Some(Kind::Payslip)
        && let Some(c) = PERIOD.captures(text)
        && let Some(m) = month(&c[1])
    {
        return format!("Lohnabrechnung {} {}", month_name(m), &c[2]);
    }
    // An invoice is named by what was bought and where: "Amazon: In-Ear-Monitor".
    if f.kind == Some(Kind::Invoice)
        && let Some((item, more)) = items(text)
    {
        let item = if more > 0 { format!("{item} + {more} weitere") } else { item };
        return match shop(f, text) {
            // "Secretlab TITAN Evo" names its shop already.
            Some(s) if !item.to_lowercase().starts_with(&s.split('.').next().unwrap_or(&s).to_lowercase()) => {
                format!("{s}: {item}")
            }
            _ => item,
        };
    }
    if let Some(s) = subject(text).map(|s| shorten(&s)) {
        // Only kind words ("Rechnung", "Auftragsbestätigung / Rechnung") say too little alone:
        // they get sender and date like the fallback.
        let generic = s
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
            .all(|w| DOC_NOUN.is_match(w) || matches!(w.to_lowercase().as_str(), "und" | "and" | "ihre" | "your"));
        return if generic { named(&s, f) } else { s };
    }
    fallback(f)
}

/// The head of an invoice's table of items: a column naming the item and one for amount or price.
static ITEM_HEAD: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(beschreibung|bezeichnung|artikel|description|leistung|produkt|item)"));
static ITEM_HEAD_NUM: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(menge|anzahl|qty|quantity|preis|betrag|price|amount)"));
static PRICE: LazyLock<Regex> = LazyLock::new(|| re(r"\d,\d{2}\b|\d\.\d{2}\b"));
/// The table has ended.
static ITEMS_END: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^\s*(zwischensumme|gesamt|summe|subtotal|total|net\b|netto|umsatzsteuer|steuer|mwst|ust\b|enthaltene)")
});
/// Rows that are no item: shipping, labels, the address block.
static NOT_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(inhaber|versand|porto|shipping|lieferung|lieferanschrift|warenpost|\bdhl\b|\bdpd\b|\bgls\b|hermes|verpackung|rabatt|gutschein|discount|^\(|inkl\.|exkl\.|^ohne\b|^netto|^brutto|\bust\b|mwst)",
    )
});
/// Where a long product name can be cut: "Nux B-7 In-Ear Monitor-System mit Lade-Case …".
static ITEM_CUT: LazyLock<Regex> = LazyLock::new(|| re(r"\p{L},|,\s|\s[-–|]\s|\s(?:mit|für|inkl\.|with|for)\s|\s\("));

/// The item cell of a row: the longest run of words with letters; item numbers and prices are not.
fn item_cell(row: &str) -> Option<String> {
    row.split("  ")
        .map(|c| POSITION.replace(c.trim(), "").into_owned())
        .filter(|c| {
            // "39,26 Euro" is a price, not a name.
            let letters = AMOUNT.replace_all(c, "").chars().filter(|ch| ch.is_alphabetic()).count();
            let digits = c.chars().filter(|ch| ch.is_ascii_digit()).count();
            // One word with a digit is an item number ("402033-001", "11-SB3_B").
            let code = !c.contains(' ') && digits > 0;
            letters >= 4
                && digits <= letters
                && !code
                && !c.ends_with(':')
                && !NOT_ITEM.is_match(c)
                && !ITEMS_END.is_match(c)
                && !EMAIL.is_match(c)
                && !c.contains("www.")
        })
        .max_by_key(|c| c.chars().filter(|ch| ch.is_alphabetic()).count())
        .map(|c| {
            let c = c.split_whitespace().collect::<Vec<_>>().join(" ");
            let c = ITEM_CUT
                .find_iter(&c)
                // "Adapter,4K": the cut is after the letter.
                .map(|m| {
                    m.start() + m.as_str().chars().next().filter(|ch| ch.is_alphabetic()).map_or(0, char::len_utf8)
                })
                .find(|&i| c[..i].split(' ').count() >= 2)
                .map_or(c.as_str(), |i| &c[..i]);
            shorten(c.trim_end_matches([',', '-', ' ']))
        })
}

/// The first item of the invoice's table and how many more there are. Rows indented more than
/// the first item are its details ("Inkl. Garantie"), not items of their own.
fn items(text: &str) -> Option<(String, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| ITEM_HEAD.is_match(l) && ITEM_HEAD_NUM.is_match(l))?;
    let mut first: Option<(String, usize)> = None;
    let mut more = 0;
    for (i, row) in lines.iter().enumerate().skip(start + 1).take(30) {
        if ITEMS_END.is_match(row) && first.is_some() {
            break;
        }
        // A row has a price, on its line or (wrapped) the next one.
        let priced =
            PRICE.is_match(row) || lines.get(i + 1).is_some_and(|n| PRICE.is_match(n) && item_cell(n).is_none());
        let indent = row.len() - row.trim_start().len();
        let Some(cell) = item_cell(row).filter(|_| priced) else { continue };
        match &first {
            None => first = Some((cell, indent)),
            // Fees beside the item ("Vorverkaufsgebühr") are no further item.
            Some((_, at)) if indent <= *at && !FEE.is_match(&cell) => more += 1,
            _ => {}
        }
    }
    first.map(|(item, _)| (item, more))
}

/// Legal forms and regional suffixes do not belong in a shop's name: "Amazon EU S.à r.l." is Amazon.
static NAME_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:(?:^|[ \t]+)(?:GmbH(?:[ \t]*&[ \t]*Co\.?[ \t]*KG)?|gGmbH|mbH|AG|KGaA|KG|OHG|eG|e\.[ \t]?V\.|UG|Ltd\.?|Limited|Inc\.?|LLC|S\.à[ \t]?r\.l\.|S\.A\.?|B\.V\.|ApS|EU|Europe|Deutschland|Germany|Commerce|International|NL|DE))+$",
    )
});
static EMAIL: LazyLock<Regex> = LazyLock::new(|| re(r"\S@[\w-]+\.\w"));
static POSITION: LazyLock<Regex> = LazyLock::new(|| re(r"^\d{1,3}\.?\s+"));
static FEE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(gebühr|\bfee\b|\bfees\b)"));
static ROLE_MAIL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:kontakt|info|service|support|rechnung|rechnungen|billing|invoice|buchhaltung|shop|hallo|hello)@([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})",
    )
});
static WEB_SHOP: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bwww\.([a-z0-9-]{2,})\.[a-z]{2,}"));

/// The shop's short name. Marketplace orders name the platform, not the seller.
fn shop(f: &Fields, text: &str) -> Option<String> {
    if text.to_lowercase().contains("amazon.") {
        return Some("Amazon".into());
    }
    let short = |s: &str| {
        Some(NAME_TAIL.replace(s, "").trim().to_owned())
            .filter(|s| s.chars().filter(|c| c.is_alphabetic()).count() >= 2)
    };
    f.sender
        .as_deref()
        .filter(|s| !s.contains('@'))
        .and_then(short)
        .or_else(|| {
            let d = WEB_SHOP.captures(text)?[1].to_owned();
            let mut c = d.chars();
            Some(c.next()?.to_uppercase().chain(c).collect())
        })
        // The shop's own service address ("kontakt@…"), never the customer's.
        .or_else(|| ROLE_MAIL.captures(text).map(|c| c[1].to_lowercase()))
}

fn fallback(f: &Fields) -> String {
    let kind = match f.kind {
        Some(Kind::MedicalInvoice) => "Arztrechnung",
        Some(Kind::MedicalReport) => "Arzt-Unterlage",
        Some(Kind::Invoice) => "Rechnung",
        Some(Kind::Payslip) => "Lohnabrechnung",
        Some(Kind::Tax) => "Steuer",
        Some(Kind::Contract) => "Vertrag",
        Some(Kind::Insurance) => "Versicherung",
        Some(Kind::Certificate) => "Bescheinigung",
        Some(Kind::Vehicle) => "Fahrzeug",
        Some(Kind::Manual) => "Anleitung",
        _ => "Dokument",
    };
    named(kind, f)
}

/// "<what> <who> vom <date>", leaving out what is unknown.
fn named(kind: &str, f: &Fields) -> String {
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

/// A company: up to six capitalised words (or a domain like "shop1.example") ending in its legal form.
static COMPANY: LazyLock<Regex> = LazyLock::new(|| {
    let word = r"(?:\p{Lu}[\w.&'+-]+|\p{Ll}[\w-]*\.[a-z]{2,})";
    re(&format!(
        r"((?:{word}[ \t]+(?:(?:für|und|der|des|&|am|im)[ \t]+)?){{0,5}}{word})[ \t]+(GmbH(?:[ \t]*&[ \t]*Co\.?[ \t]*KG)?|gGmbH|mbH|AG|KGaA|KG|OHG|eG|e\.[ \t]?V\.|UG|Ltd\.?|Limited|Inc\.?|LLC|S\.à[ \t]?r\.l\.|S\.A\.?|B\.V\.|ApS)(?:[^\w]|$)"
    ))
});
/// Authorities, banks, insurers, practices and schools: names that stand alone, or a kind of
/// place followed by its name ("Finanzamt Musterstadt", "Praxis Dr. Muster").
static INSTITUTION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i:\b(Deutsche Rentenversicherung(?:[ \t]+[\p{Lu}][\w-]*)?|Bundeszentralamt für Steuern|Agentur für Arbeit|Industrie- und Handelskammer|Handwerkskammer|Knappschaft|Techniker Krankenkasse|Sparkasse(?:[ \t]+[\p{Lu}][\w-]*){0,2}|(?:Privat|Zahn)?ärztliche[ \t]+(?:Verrechnungsstelle|Abrechnungsstelle)(?:[ \t]+[\p{Lu}][\w-]*)?)\b)|\b((?:\p{Lu}[\w.]*-)+(?:Gymnasium|Realschule|Gesamtschule|Grundschule|Klinik|Klinikum|Krankenhaus))\b|\b((?i:Finanzamt|Volksbank|Raiffeisenbank|Krankenkasse|Jobcenter|Stadtverwaltung|Landratsamt|Zahnarztpraxis|Arztpraxis|Praxis|Klinik|Krankenhaus|Gymnasium|Berufskolleg|Realschule|Gesamtschule|Universität|Hochschule|Amtsgericht)(?:[ \t]+(?:(?:am|im|an der|zum|zur|für)[ \t]+)?(?:Dr\.[ \t]+(?:med\.[ \t]+)?)?[\p{Lu}][\w.-]*){1,3})",
    )
});
/// A shop run by a person: "Muster Büroservice - Erika Muster".
static SHOP_OF_PERSON: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(\p{Lu}[\p{L}.&'+]*(?:[ \t]+\p{L}[\p{L}.&'+]*){1,4})[ \t]+[-–][ \t]+(\p{Lu}\p{Ll}+(?:[ \t]+\p{Lu}\p{Ll}+){1,2})$",
    )
});
/// A printed mail's "Von: Name <adresse>": the name.
static MAIL_FROM_NAME: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?im)^\s*(?:von|from)\s*:\s*"?([^"<>@\n]*\p{L}[^"<>@\n]*?)"?\s*(?:<|\[|$)"#));
static NO_REPLY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(no-?reply|do-?not-?reply|mailer|notification|benachrichtigung)"));
/// Small words before a company name that are not part of it ("an Beispiel GmbH").
const NOT_A_NAME: &[&str] = &[
    "an", "am", "auf", "bei", "beim", "das", "der", "des", "die", "durch", "für", "im", "in", "mit", "oder", "und",
    "von", "vom", "zum", "zur", "über", "and", "by", "for", "from", "of", "the", "to", "via", "bitte", "sowie",
];
static MAIL_FROM: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?im)^\s*(?:from|von|absender)\s*:.*?@([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})"));
/// Lines read for the letterhead.
const SENDER_LINES: usize = 60;

/// Who sent it: a company by its legal form or an institution, from the top of the letter (two
/// lines read together, for names broken over lines); else the domain of a mail's sender. None
/// rather than a guess: a wrong sender is worse than none.
fn sender(text: &str) -> Option<String> {
    if purchase::is_mail(text)
        && let Some(name) = MAIL_FROM_NAME.captures(text).map(|c| c[1].trim().to_owned())
        && name.chars().filter(|c| c.is_alphabetic()).count() >= 2
        && !NO_REPLY.is_match(&name)
    {
        return Some(name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect());
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(SENDER_LINES).collect();
    let tidy = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect::<String>();
    // Letterheads put address parts after a separator: "Beispiel GmbH · Straße 1 · 12345 Ort".
    // Layout text puts columns a run of spaces apart: recipient left, sender right.
    let parts = |l: &str| {
        l.split("   ")
            .flat_map(|c| c.split(['·', '•', '|', '\u{2022}']))
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let find = |l: &str| {
        parts(l).iter().find_map(|part| {
            COMPANY
                .captures(part)
                .map(|c| {
                    // "RECHNUNG. Beispiel GmbH": a heading run into the name.
                    let mut name = c[1]
                        .split_whitespace()
                        .skip_while(|w| w.len() > 3 && w.ends_with(['.', ':']))
                        .collect::<Vec<_>>();
                    // A name written small ("mediserv Bank GmbH") that begins the part.
                    let before = part[..c.get(1).map_or(0, |m| m.start())].trim_end();
                    if before.chars().count() >= 3
                        && before.chars().all(|ch| ch.is_lowercase())
                        && !NOT_A_NAME.contains(&before)
                        && name.len() == c[1].split_whitespace().count()
                    {
                        name.insert(0, before);
                    }
                    tidy(&format!("{} {}", name.join(" "), &c[2]))
                })
                .or_else(|| {
                    INSTITUTION
                        .captures(part)
                        .and_then(|c| c.get(1).or(c.get(2)).or(c.get(3)))
                        .map(|m| tidy(m.as_str()))
                })
        })
    };
    for (i, line) in lines.iter().enumerate() {
        if let Some(found) = find(line) {
            return Some(found);
        }
        // Read with the next line only when that line names nobody by itself.
        if let Some(next) = lines.get(i + 1).filter(|n| find(n).is_none())
            && let Some(found) = find(&format!("{line} {next}"))
        {
            return Some(found);
        }
    }
    lines
        .iter()
        .take(15)
        .flat_map(|l| parts(l))
        .find_map(|p| SHOP_OF_PERSON.is_match(&p).then(|| tidy(&p)).filter(|_| !DOC_NOUN.is_match(&p)))
        .or_else(|| MAIL_FROM.captures(text).map(|c| c[1].to_lowercase()))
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

fn month(name: &str) -> Option<u32> {
    let n = name.to_lowercase();
    let i = ["jan", "feb", "mar", "apr", "mai", "jun", "jul", "aug", "sep", "okt", "nov", "dez"]
        .iter()
        .position(|p| n.starts_with(p))
        .or_else(|| match n.chars().take(3).collect::<String>().as_str() {
            "jän" => Some(0),
            "mär" | "mae" => Some(2),
            "may" => Some(4),
            "oct" => Some(9),
            "dec" => Some(11),
            _ => None,
        })?;
    Some(i as u32 + 1)
}

fn iso(c: &regex::Captures) -> Option<String> {
    let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let (d, m, mut y) = if let Some(d) = num(1) {
        (d, num(2)?, num(3)?)
    } else if let Some(y) = num(4) {
        (num(6)?, num(5)?, y)
    } else if let (Some(a), Some(b)) = (num(7), num(8)) {
        // Day first as in Europe; month first (US) only when the day-first reading is impossible.
        if b <= 12 { (a, b, num(9)?) } else { (b, a, num(9)?) }
    } else if let Some(d) = num(10) {
        (d, month(c.get(11)?.as_str())?, num(12)?)
    } else {
        (num(14)?, month(c.get(13)?.as_str())?, num(15)?)
    };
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

/// Valid dates as (line, byte offset in the line, ISO), in reading order. Leaves out dates of
/// birth: labelled just before on the same line, or captioned on the line above or below.
fn dates(text: &str) -> Vec<(usize, usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    // A caption without a date of its own, on the nearest line with text above or below.
    let caption = |l: Option<&&str>| l.is_some_and(|l| l.len() < 120 && BIRTH.is_match(l) && !DATE.is_match(l));
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut found = DATE.captures_iter(line).peekable();
        // Looked for only on lines with a date: long blank stretches would make it quadratic.
        if found.peek().is_none() {
            continue;
        }
        let above = lines[..i].iter().rev().find(|l| !l.trim().is_empty());
        let below = lines[i + 1..].iter().find(|l| !l.trim().is_empty());
        for c in found {
            let m = c.get(0).expect("whole match");
            // The 30 characters before the date, not counting the gap in a form.
            let before = line[..m.start()].trim_end();
            let mut from = before.len().saturating_sub(30);
            while !before.is_char_boundary(from) {
                from -= 1;
            }
            if BIRTH.is_match(&before[from..]) || caption(above) || caption(below) {
                continue;
            }
            if let Some(d) = iso(&c) {
                out.push((i, m.start(), d));
            }
        }
    }
    out
}

/// A date on the same line after the label, or on the next line.
fn labelled_date(text: &str, found: &[(usize, usize, String)], label: &Regex) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    lines.iter().enumerate().find_map(|(i, line)| {
        let end = label.find(line)?.end();
        // A short caption without its own date, like "Ort, Datum" under the signature line, names the line above.
        let caption = line.trim().len() < 30 && !found.iter().any(|d| d.0 == i);
        let above = lines[..i].iter().rposition(|l| !l.trim().is_empty());
        found
            .iter()
            .find(|(l, at, _)| (*l == i && *at >= end) || *l == i + 1)
            .or_else(|| found.iter().find(|d| caption && Some(d.0) == above))
            .map(|d| d.2.clone())
    })
}

fn cents(c: &regex::Captures) -> Option<i64> {
    // Euros and cents sit in the first pair of groups that matched.
    let (euros, ct) = (1..c.len()).step_by(2).find_map(|i| Some((c.get(i)?.as_str(), c.get(i + 1)?.as_str())))?;
    let euros: i64 = euros.replace('.', "").parse().ok()?;
    euros.checked_mul(100)?.checked_add(ct.parse().ok()?)
}

/// The first amount on a total line (the largest such line wins); otherwise the largest amount
/// in the text. Net, tax and nothing-left-to-pay lines do not count.
fn total(text: &str) -> Option<i64> {
    let labelled = text
        .lines()
        .filter(|l| TOTAL_LABEL.is_match(l) && !NOT_TOTAL.is_match(l))
        .filter_map(|l| {
            let first = AMOUNT.captures(l).and_then(|c| cents(&c));
            first.or_else(|| CURRENCY.is_match(l).then(|| BARE_AMOUNT.captures(l).and_then(|c| cents(&c))).flatten())
        })
        .filter(|c| *c > 0)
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
        assert_eq!(f.title.as_deref(), Some("Privatrechnung nach GOÄ"));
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
        assert_eq!(
            kind(
                "Kontakt\nMuster Technology CO., LTD\nBedienungsanleitung\nVielen Dank für Ihren Kauf. Um das Radio richtig zu verwenden, lesen Sie diese Bedienungsanleitung."
            ),
            Kind::Manual
        );
        // A bill for a thing that comes with its manual stays a bill.
        assert_eq!(
            kind(
                "Beispiel GmbH\nRechnung\nRechnungsnummer 4711\nAutoradio mit Bedienungsanleitung\nGesamtbetrag 99,00 EUR inkl. MwSt"
            ),
            Kind::Invoice
        );
        assert_eq!(kind("Meldebescheinigung zur Sozialversicherung gemäß § 25 DEÜV"), Kind::Certificate);
        assert_eq!(kind("Einwilligungserklärung\nZahnarzt Beispiel\nSehr geehrte/r Patient/in"), Kind::MedicalReport);
        // OCR without umlaut dots still counts.
        assert_eq!(kind("Einverstandniserklarung\nzur Datenweitergabe"), Kind::Contract);
        assert_eq!(kind("Ihr Zugang zu Arbeitnehmer online\nErstpasswort: abc"), Kind::Other);
        assert_eq!(recognize("Abrechnung der Brutto/Netto-Bezüge\nDr. Chef GmbH").doctor, None);
    }

    #[test]
    fn reads_dates_in_many_spellings_but_not_birthdays() {
        let date = |t: &str| recognize(t).date;
        assert_eq!(date("Rechnungsdatum: 17 april 2023").as_deref(), Some("2023-04-17"));
        assert_eq!(date("Firma\n10. Sep 2025").as_deref(), Some("2025-09-10"));
        assert_eq!(date("Firma\n31. Jan. 2026").as_deref(), Some("2026-01-31"));
        assert_eq!(date("Willich, den 2. Juli 2021").as_deref(), Some("2021-07-02"));
        assert_eq!(date("Printed On January 29, 2026").as_deref(), Some("2026-01-29"));
        assert_eq!(date("Datum 3. März 2026").as_deref(), Some("2026-03-03"));
        assert_eq!(date("Report\n11/13/2025").as_deref(), Some("2025-11-13"));
        assert_eq!(date("Willich 11/12/2025").as_deref(), Some("2025-12-11"));
        assert_eq!(date("Created 2026-02-01").as_deref(), Some("2026-02-01"));
        assert_eq!(date("Geburtsdatum: 10.05.2005\nKrefeld, 28.06.2023").as_deref(), Some("2023-06-28"));
    }

    #[test]
    fn finds_the_sender_by_legal_form_or_institution() {
        let sender = |t: &str| recognize(t).sender;
        assert_eq!(sender("Beispiel GmbH · Musterweg 2 · 12345 Musterstadt").as_deref(), Some("Beispiel GmbH"));
        assert_eq!(sender("Ihre Bestellung\nMuster Handel AG\nRechnung").as_deref(), Some("Muster Handel AG"));
        assert_eq!(sender("Max Muster\nFinanzamt Musterstadt\nBescheid").as_deref(), Some("Finanzamt Musterstadt"));
        assert_eq!(
            sender("Ihre Versicherungsnummer\nDeutsche\nRentenversicherung\nBund").as_deref(),
            Some("Deutsche Rentenversicherung")
        );
        assert_eq!(
            sender("Betreff: Auszahlung\nFrom: no-reply@payouts.example.com").as_deref(),
            Some("payouts.example.com")
        );
        assert_eq!(sender("Jahreszeugnis\nNoten"), None);
        // A name written small, but not a small word in front of the name.
        assert_eq!(sender("musterpay Bank GmbH, 12345 Musterstadt\nRechnung").as_deref(), Some("musterpay Bank GmbH"));
        assert_eq!(sender("Bitte zahlen an\nan Beispiel GmbH").as_deref(), Some("Beispiel GmbH"));
        // A shop run by a person, next to the recipient column.
        assert_eq!(
            sender("Rechnung\nRechnungsnummer 1234-5678\nMuster Büroservice - Erika Muster      Rechnungsempfänger\nMax Muster")
                .as_deref(),
            Some("Muster Büroservice - Erika Muster")
        );
        // A printed mail: the name in "Von:", not the address.
        let mail = "Betreff: Ihre Rechnung\nVon: \"Beispiel Shop\" <rechnung@example.com>\nGesendet: 03.11.2026\nAn: erika@example.org\nMuster Handel AG";
        assert_eq!(sender(mail).as_deref(), Some("Beispiel Shop"));
        let robot = "Betreff: Ihre Rechnung\nVon: no-reply <no-reply@shop.example.com>\nGesendet: 03.11.2026\nAn: erika@example.org\nMuster Handel AG";
        assert_eq!(sender(robot).as_deref(), Some("Muster Handel AG"));
        assert_eq!(
            sender("Privatärztliche Verrechnungsstelle Musterland\nRechnung").as_deref(),
            Some("Privatärztliche Verrechnungsstelle Musterland")
        );
    }

    #[test]
    fn contract_number_on_a_bill_is_no_contract() {
        let f = recognize("Stadtwerke Musterstadt\nAbschlag Strom Januar 2027\nZählernummer 1234 Vertragskonto 5678");
        assert_ne!(f.kind, Some(Kind::Contract));
    }

    #[test]
    fn finds_the_gross_total() {
        let total = |t: &str| recognize(&format!("Rechnung\n{t}")).total_cents;
        assert_eq!(
            total("Gesamt EUR ohne MwSt. 548,74\nMwSt.-Betrag 19 % 104,26\nTotal EUR inkl. MwSt. 653,00"),
            Some(65_300)
        );
        assert_eq!(
            total("Rechnungsbetrag: 39,26 Euro\nenthaltene MwSt (7%) bezogen auf 39,26 Euro: 2,57 Euro"),
            Some(3926)
        );
        assert_eq!(total("Gesamtpreis brutto 53,35 €\noffener Betrag 0,00 €"), Some(5335));
        assert_eq!(total("Betrag (brutto) 5,99 € (darin 19 % USt. 0,96 €)"), Some(599));
        assert_eq!(total("Your payout: EUR 45.15"), Some(4515));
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

    #[test]
    fn titles_from_the_content() {
        // The subject line, without its label.
        let t = recognize("Muster GmbH\nBetreff: Kündigung Ihres Mobilfunkvertrags\nSehr geehrte Damen und Herren,");
        assert_eq!(t.title.as_deref(), Some("Kündigung Ihres Mobilfunkvertrags"));
        // Columns: the left one is the letter, the right one does not join the heading.
        let t =
            subject("Ausdruck der elektronischen Lohnsteuerbescheinigung für 2024        1. Bescheinigungszeitraum");
        assert_eq!(t.as_deref(), Some("Ausdruck der elektronischen Lohnsteuerbescheinigung für 2024"));
        // Addresses, reference codes, a label tail and a heading that breaks off are not taken.
        assert_eq!(heading("Musterstr. 12"), None);
        assert_eq!(heading("Verifizierungscode BCU5-7K2Q"), None);
        assert_eq!(
            heading("Meldebescheinigung zur Sozialversicherung Datum: 15.12.2022").as_deref(),
            Some("Meldebescheinigung zur Sozialversicherung")
        );
        assert_eq!(subject("Bescheinigung über die\n\nSehr geehrte Frau Muster,"), None);
        // A subject of kind words only gets sender and date.
        let f = Fields { sender: Some("Muster AG".into()), date: Some("2026-01-11".into()), ..Default::default() };
        assert_eq!(
            title(&f, "Auftragsbestätigung / Rechnung\n"),
            "Auftragsbestätigung / Rechnung Muster AG vom 11.01.2026"
        );
    }
    #[test]
    fn invoices_are_named_by_shop_and_item() {
        let amazon = "Rechnung\nVerkauft von Erika Muster\nwww.amazon.de/contact-us\nRechnungsdatum 30.07.2026\n\n Beschreibung      Menge   Stückpreis   Zwischensumme\n              (ohne USt.)   (inkl. USt.)\n\n Muster B-7 In-Ear Monitor-System mit Lade-Case + Ohrhörer    1    142,77 €   169,90 €\n Lichterkette, 2 Stück\n ASIN: B000000000\n\n Versandkosten    0,00 €   0,00 €\n Gesamtpreis    169,90 €";
        assert_eq!(recognize(amazon).title.as_deref(), Some("Amazon: Muster B-7 In-Ear Monitor-System"));
        let shop = "Beispiel Optik GmbH\nRechnung\nRechnungsnummer 2026-118\n\nArt.-Nr.   Bezeichnung                    Menge   Preis\n402033-001   Kamera Adapter,4K Typ D   1   36,89 €\n  Inkl. Garantie   1   9,60 €\nSD1-200321   Speicherkarte 32 GB    1    4,62 €\nDHL Warenpost    1    3,95 €\nGesamtbetrag    51,16 €";
        assert_eq!(recognize(shop).title.as_deref(), Some("Beispiel Optik: Kamera Adapter + 1 weitere"));
        // Recipient and sender side by side: the sender is the right column; a fee is no item.
        let ticket = "Max Muster      Beispiel Events GmbH\nRechnung\nPos Beschreibung      Anzahl   Preis Brutto\n1 Konzert Muster Live   1   35,00 Euro\n2 Vorverkaufsgebühr   3,98 Euro\nGesamtbetrag   38,98 Euro";
        let f = recognize(ticket);
        assert_eq!(f.sender.as_deref(), Some("Beispiel Events GmbH"));
        assert_eq!(f.title.as_deref(), Some("Beispiel Events: Konzert Muster Live"));
        // A label row is no item; without a company the shop's service address names it.
        let post = "Rechnung\nkontakt@shop.example     max@example.org\nArtikel     Menge    Summe\n  Inhaber Muster   1   49,90 €\n  Postfach - Jahresmiete   1   49,90 €\n  Summe   49,90 €";
        assert_eq!(recognize(post).title.as_deref(), Some("shop.example: Postfach - Jahresmiete"));
    }
}
