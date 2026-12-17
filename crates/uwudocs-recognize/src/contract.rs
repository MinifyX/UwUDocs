//! Contracts: the last day a notice of termination must arrive ("kündbar bis"), from the end of
//! the term and the notice period. Important papers (certificates, passports, wills) that belong
//! in a safe place.

use std::sync::LazyLock;

use regex::Regex;

use super::{dates, days_in_month, labelled_date, re};

/// "ein", "drei", "12": numbers as contracts write them.
const NUMBER: &str = r"(\d{1,3}|eine[mn]?|ein|eins|zwei|drei|vier|fünf|sechs|sieben|acht|neun|zehn|elf|zwölf)";

/// "Laufzeit bis 31.12.2027", "Vertragsende: …", "endet am …".
static END: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)((?:mindest|vertrags)?laufzeit\s+bis|vertragsende|vertragsablauf|ende\s+der\s+(?:mindest|vertrags)?laufzeit|endet\s+am|läuft\s+bis|befristet\s+bis)",
    )
});
/// "Kündigungsfrist: 3 Monate", "mit einer Frist von drei Monaten", "spätestens 6 Wochen vor".
static NOTICE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)(?:kündigungsfrist\W{{0,3}}(?:beträgt\s+|von\s+|:\s*)?|frist\s+von\s+|spätestens\s+){NUMBER}\s+(monat|woche|tag)"
    ))
});
/// "verlängert sich (automatisch) um (jeweils) 12 Monate / ein Jahr".
static RENEWAL: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(r"(?i)verlängert\s+sich\s+(?:\w+\s+){{0,3}}?um\s+(?:jeweils\s+|weitere\s+)*{NUMBER}\s+(monat|jahr)"))
});
static YEAR_END: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)zum\s+(?:ende\s+(?:des|eines)\s+(?:kalender|versicherungs)?jahres|jahresende)"));

fn number(s: &str) -> Option<u32> {
    let words = ["ein", "zwei", "drei", "vier", "fünf", "sechs", "sieben", "acht", "neun", "zehn", "elf", "zwölf"];
    let s = s.to_lowercase();
    s.parse().ok().or_else(|| {
        let s = if s.starts_with("ein") { "ein" } else { s.as_str() };
        words.iter().position(|w| *w == s).map(|i| i as u32 + 1)
    })
}

/// Days since 1970-01-01 (proleptic Gregorian) and back.
fn to_days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

type Date = (i64, i64, i64);

fn parse(iso: &str) -> Option<Date> {
    let mut p = iso.split('-').map(|x| x.parse::<i64>().ok());
    Some((p.next()??, p.next()??, p.next()??))
}

fn month_len(y: i64, m: i64) -> i64 {
    i64::from(days_in_month(u32::try_from(y).unwrap_or(0), u32::try_from(m).unwrap_or(1)))
}

/// Months added (negative: taken away). A date on the last day of its month stays on the last
/// day ("zum Monatsende"); otherwise the day is kept where the month has it.
fn add_months((y, m, d): Date, n: i64) -> Date {
    let i = y * 12 + (m - 1) + n;
    let (ny, nm) = (i.div_euclid(12), i.rem_euclid(12) + 1);
    let last = d >= month_len(y, m);
    (ny, nm, if last { month_len(ny, nm) } else { d.min(month_len(ny, nm)) })
}

fn add_days((y, m, d): Date, n: i64) -> Date {
    from_days(to_days(y, m, d) + n)
}

fn iso((y, m, d): Date) -> Option<String> {
    (1990..=2200).contains(&y).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// The last day a notice must arrive: the end of the term less the notice period. A contract
/// that renews itself is rolled on past the document's date (`written`); one too late already
/// at writing and not renewing gets none. None without a notice period or an end.
pub(super) fn cancel_by(text: &str, written: Option<&str>) -> Option<String> {
    let lower = text.to_lowercase();
    if !lower.contains("kündig") && !lower.contains("kündbar") {
        return None;
    }
    let notice = NOTICE.captures(text)?;
    let n = i64::from(number(&notice[1])?);
    let unit = notice[2].to_lowercase();
    // More than ten years' notice is a misreading, not a contract.
    let limit = match unit.as_str() {
        "monat" => 120,
        "woche" => 520,
        _ => 3660,
    };
    if n == 0 || n > limit {
        return None;
    }
    let before = |end: Date| match unit.as_str() {
        "monat" => add_months(end, -n),
        "woche" => add_days(end, -7 * n),
        _ => add_days(end, -n),
    };
    let written = written.and_then(parse);
    let year_end = YEAR_END.is_match(text);
    let (mut end, renew) = match labelled_date(text, &dates(text), &END).and_then(|d| parse(&d)) {
        Some(end) => {
            let renew = RENEWAL.captures(text).and_then(|c| {
                let n = i64::from(number(&c[1])?);
                let months = if c[2].to_lowercase().starts_with("jahr") { n.checked_mul(12)? } else { n };
                (1..=120).contains(&months).then_some(months)
            });
            (end, renew)
        }
        // "zum Ende des Kalenderjahres" without an end date: the year the document was written.
        None if year_end => ((written?.0, 12, 31), Some(12)),
        None => return None,
    };
    let mut by = before(end);
    if let (Some(w), Some(step)) = (written, renew) {
        for _ in 0..200 {
            if by >= w {
                break;
            }
            end = add_months(end, step);
            by = before(end);
        }
    }
    if written.is_some_and(|w| by < w) {
        return None;
    }
    iso(by)
}

/// Papers to keep safe: certificates of birth, marriage and death, school and work references,
/// passports and ID cards, pension notices, wills and powers of attorney. Read from the top of
/// the document, where its heading is.
static IMPORTANT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(\w*urkunde\b|\b(?:arbeits|zwischen|schul|abschluss|abitur|prüfungs|ausbildungs|hochschul|führungs)?zeugnis(?:se)?\b|personalausweis|reisepass|aufenthalts(?:titel|erlaubnis)|führerschein|rentenbescheid|bescheid\s+über\s+ihre\s+rente|\btestament\b|\b(?:vorsorge|general|betreuungs)?vollmacht\b|patientenverfügung|betreuungsverfügung)",
    )
});

pub fn important(text: &str) -> bool {
    let head: String = text.chars().take(2000).collect();
    IMPORTANT.is_match(&head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_less_notice() {
        let t = "Kündigungsfrist 3 Monate zum Vertragsende.\nLaufzeit bis 31.12.2027";
        assert_eq!(cancel_by(t, Some("2026-01-10")).as_deref(), Some("2027-09-30"));
        // Weeks and days.
        let t = "Laufzeit bis 15.03.2027. Kündigungsfrist: 6 Wochen.";
        assert_eq!(cancel_by(t, None).as_deref(), Some("2027-02-01"));
        let t = "Vertragsende: 10.01.2027\nkündbar mit einer Frist von 30 Tagen";
        assert_eq!(cancel_by(t, None).as_deref(), Some("2026-12-11"));
    }

    #[test]
    fn month_ends_and_leap_years() {
        let t = |end: &str| format!("Laufzeit bis {end}. Die Kündigungsfrist beträgt drei Monate.");
        assert_eq!(cancel_by(&t("31.05.2028"), None).as_deref(), Some("2028-02-29"));
        assert_eq!(cancel_by(&t("31.05.2027"), None).as_deref(), Some("2027-02-28"));
        assert_eq!(cancel_by(&t("29.02.2028"), None).as_deref(), Some("2027-11-30"));
        assert_eq!(cancel_by(&t("15.03.2028"), None).as_deref(), Some("2027-12-15"));
        let t = "Laufzeit bis 31.03.2028, Kündigungsfrist ein Monat.";
        assert_eq!(cancel_by(t, None).as_deref(), Some("2028-02-29"));
    }

    #[test]
    fn year_end_and_renewal() {
        let t = "Der Vertrag kann mit einer Frist von 3 Monaten zum Ende des Kalenderjahres gekündigt werden.";
        assert_eq!(cancel_by(t, Some("2026-04-01")).as_deref(), Some("2026-09-30"));
        // Written after this year's last day: next year's.
        assert_eq!(cancel_by(t, Some("2026-11-02")).as_deref(), Some("2027-09-30"));
        assert_eq!(cancel_by(t, None), None, "no year to go by");
        let t = "Mindestlaufzeit bis 30.06.2026. Er verlängert sich automatisch um jeweils 12 Monate, \
                 wenn er nicht 3 Monate vor Ablauf gekündigt wird. Kündigungsfrist 3 Monate.";
        assert_eq!(cancel_by(t, Some("2026-05-01")).as_deref(), Some("2027-03-31"));
        assert_eq!(cancel_by(t, Some("2026-03-01")).as_deref(), Some("2026-03-31"));
        let t = "Laufzeit bis 30.06.2026, verlängert sich um ein Jahr. Kündigungsfrist 1 Monat.";
        assert_eq!(cancel_by(t, Some("2027-06-01")).as_deref(), Some("2028-05-31"));
    }

    #[test]
    fn nothing_without_notice_or_end() {
        assert_eq!(cancel_by("Laufzeit bis 31.12.2027. Bitte kündigen Sie schriftlich.", None), None);
        assert_eq!(cancel_by("Kündigungsfrist 3 Monate.", Some("2026-01-01")), None);
        assert_eq!(cancel_by("Laufzeit bis 31.12.2027, Frist von 3 Monaten", None), None, "no termination");
        // Too late already when written, and it does not renew (a confirmation of termination).
        let t = "Ihr Vertrag endet am 31.01.2027. Kündigungsfrist 3 Monate.";
        assert_eq!(cancel_by(t, Some("2026-12-01")), None);
        assert_eq!(cancel_by("Laufzeit bis 31.12.2027. Kündigungsfrist 999 Monate.", None), None);
        assert_eq!(cancel_by("Laufzeit bis 31.12.2027. Kündigungsfrist 0 Tage.", None), None);
    }

    #[test]
    fn never_panics() {
        let samples = [
            "kündig Kündigungsfrist 999999999999999999999 Monate Laufzeit bis 31.12.2027",
            "Kündigungsfrist ä€ 3 Monate zum Jahresende",
            "Kündigungsfrist 120 Monate. Laufzeit bis 01.01.1990. verlängert sich um 120 Jahre",
            "Kündigungsfrist 3 Tage. Laufzeit bis 31.12.2100. verlängert sich um 1 Monat",
            "",
            "ü",
        ];
        for s in samples {
            let _ = cancel_by(s, Some("2026-01-01"));
            let _ = cancel_by(s, Some("2100-12-31"));
            let _ = cancel_by(s, Some("x"));
            let _ = important(s);
        }
        let long = "Kündigungsfrist 3 Monate zum Jahresende ".repeat(2000);
        assert_eq!(cancel_by(&long, Some("2026-01-01")).as_deref(), Some("2026-09-30"));
    }

    #[test]
    fn important_papers() {
        assert!(important("Standesamt Musterstadt\nGeburtsurkunde\nName: Erika Musterfrau"));
        assert!(important("Arbeitszeugnis\nFrau Muster war bei uns beschäftigt"));
        assert!(!important("Lieferschein\nErzeugnis: Gartenstuhl"));
        assert!(important("Deutsche Rentenversicherung\nRentenbescheid"));
        assert!(important("Vorsorgevollmacht\nHiermit bevollmächtige ich"));
        assert!(important("Mein Testament"));
        assert!(!important("Rechnung Nr. 123\nGesamtbetrag 40,00 €"));
        assert!(
            !important("SEPA-Lastschriftvollmacht für die Beispiel GmbH"),
            "a direct debit is no power of attorney"
        );
        let late = format!("{}Geburtsurkunde", "x".repeat(3000));
        assert!(!important(&late), "only the top of the document");
    }
}
