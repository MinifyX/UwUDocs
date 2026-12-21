//! The search field's language: plain words, "phrases", filters such as `art:rechnung` or
//! `betrag:>50`, and building blocks such as `{Zahl}` (as in UwUNotes) that turn a term into a
//! pattern. A term that is not a known filter with a valid value stays plain text, so nobody has
//! to escape anything. The web interface reads the same text for its chips (web/src/search.ts):
//! keep both in step.

use regex::{Regex, RegexBuilder};
use uwudocs_recognize::{Fields, Kind};

use crate::areas::fold;

const TERMS_MAX: usize = 32;
const TERM_MAX: usize = 200;

/// Names of each kind, as people type them; a value matches the start of one.
const KINDS: &[(&[&str], Kind)] = &[
    (&["arztrechnung", "medical_invoice"], Kind::MedicalInvoice),
    (&["arztbericht", "arzt-unterlagen", "arztunterlagen", "befund", "medical_report"], Kind::MedicalReport),
    (&["rechnung", "invoice"], Kind::Invoice),
    (&["lohnabrechnung", "gehaltsabrechnung", "lohn", "gehalt", "payslip"], Kind::Payslip),
    (&["steuer", "tax"], Kind::Tax),
    (&["vertrag", "vollmacht", "contract"], Kind::Contract),
    (&["versicherung", "insurance"], Kind::Insurance),
    (&["bescheinigung", "zeugnis", "urkunde", "certificate"], Kind::Certificate),
    (&["fahrzeug", "auto", "kfz", "vehicle"], Kind::Vehicle),
    (&["anleitung", "bedienungsanleitung", "handbuch", "manual"], Kind::Manual),
    (&["sonstiges", "other"], Kind::Other),
];

const KEYS: &[&str] = &[
    "art", "typ", "kind", "bereich", "area", "von", "absender", "from", "ab", "seit", "nach", "after", "bis", "vor",
    "before", "jahr", "year", "betrag", "summe", "amount",
];

#[derive(Debug, Default)]
pub struct Query {
    /// Folded words and phrases that must all occur.
    words: Vec<String>,
    /// Folded words that must not occur (`-wort`).
    not: Vec<String>,
    /// Terms with building blocks, matched against the text as read.
    patterns: Vec<Regex>,
    kinds: Vec<Kind>,
    /// Folded area names (start of the name); "" stands for "no area".
    areas: Vec<String>,
    senders: Vec<String>,
    /// ISO dates, inclusive.
    from: Option<String>,
    to: Option<String>,
    min_cents: Option<i64>,
    max_cents: Option<i64>,
}

/// What a document offers to the search.
pub struct Candidate<'a> {
    pub filename: &'a str,
    pub text: &'a str,
    pub fields: &'a Fields,
    /// Names of the document's areas.
    pub areas: &'a [&'a str],
    pub created_at: i64,
}

fn terms(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut term = String::new();
        let mut quoted = false;
        let mut braces = 0usize;
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() && !quoted && braces == 0 {
                break;
            }
            match c {
                '"' => quoted = !quoted,
                '{' => braces += 1,
                '}' => braces = braces.saturating_sub(1),
                _ => {}
            }
            term.push(c);
            chars.next();
        }
        out.push(term.chars().take(TERM_MAX).collect());
    }
    out.truncate(TERMS_MAX);
    out
}

fn unquote(s: &str) -> String {
    s.replace('"', "")
}

/// `2025`, `2025-03`, `03.2025`, `2025-03-14`, `14.3.2025` as the first (`end` false) or last day.
fn day(v: &str, end: bool) -> Option<String> {
    let n: Vec<&str> = v.split(['-', '.', '/']).collect();
    let num = |s: &str| s.parse::<u32>().ok();
    let (y, m, d) = match n.as_slice() {
        [y] if y.len() == 4 => (num(y)?, None, None),
        [y, m] if y.len() == 4 => (num(y)?, Some(num(m)?), None),
        [m, y] if y.len() == 4 => (num(y)?, Some(num(m)?), None),
        [y, m, d] if y.len() == 4 => (num(y)?, Some(num(m)?), Some(num(d)?)),
        [d, m, y] if y.len() == 4 => (num(y)?, Some(num(m)?), Some(num(d)?)),
        _ => return None,
    };
    let m = m.unwrap_or(if end { 12 } else { 1 });
    let d = d.unwrap_or(if end { 31 } else { 1 });
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

fn cents(v: &str) -> Option<i64> {
    let v = v.trim_end_matches(['€', 'e', 'E']).trim();
    let v = if v.contains(',') { v.replace('.', "").replace(',', ".") } else { v.to_owned() };
    let f: f64 = v.parse().ok()?;
    (f.is_finite() && (0.0..1e12).contains(&f)).then(|| (f * 100.0).round() as i64)
}

/// `>50`, `<50`, `50-100`, `50`: the range in cents.
fn amount(v: &str) -> Option<(Option<i64>, Option<i64>)> {
    if let Some(r) = v.strip_prefix(">=").or(v.strip_prefix('>')) {
        return Some((Some(cents(r)?), None));
    }
    if let Some(r) = v.strip_prefix("<=").or(v.strip_prefix('<')) {
        return Some((None, Some(cents(r)?)));
    }
    if let Some((a, b)) = v.split_once('-').filter(|(a, _)| !a.is_empty()) {
        return Some((Some(cents(a)?), Some(cents(b)?)));
    }
    let c = cents(v)?;
    Some((Some(c), Some(c)))
}

fn block(name: &str, arg: &str) -> Option<String> {
    Some(match fold(name.trim()).as_str() {
        "zahl" | "number" => match arg.trim().split_once('-') {
            _ if arg.trim().is_empty() => r"\d+".to_owned(),
            Some((a, b)) => format!(r"\d{{{},{}}}", a.trim().parse::<u8>().ok()?, b.trim().parse::<u8>().ok()?),
            None => format!(r"\d{{{}}}", arg.trim().parse::<u8>().ok()?),
        },
        "wort" | "word" => r"[\p{L}\p{N}_-]+".to_owned(),
        "irgendwas" | "anything" => r".{0,80}?".to_owned(),
        "datum" | "date" => r"(?:\d{4}-\d{1,2}-\d{1,2}|\d{1,2}\.\s?\d{1,2}\.\s?(?:\d{4}|\d{2}))".to_owned(),
        "betrag" | "amount" => r"\d{1,3}(?:[.\s]?\d{3})*[.,]\d{2}\s?(?:€|eur(?:o)?)?".to_owned(),
        "iban" => r"[a-z]{2}\d{2}(?:\s?[a-z0-9]{2,4}){3,8}".to_owned(),
        "e-mail" | "email" | "mail" => r"[\p{L}\p{N}._%+-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+".to_owned(),
        "eins von" | "einsvon" | "oder" => {
            let mut list: Vec<&str> = arg.split('|').map(str::trim).filter(|c| !c.is_empty()).collect();
            if list.is_empty() {
                return None;
            }
            list.sort_by_key(|c| std::cmp::Reverse(c.len()));
            format!("(?:{})", list.iter().map(|c| regex::escape(c)).collect::<Vec<_>>().join("|"))
        }
        _ => return None,
    })
}

/// A term with at least one known block as a pattern; None when it has none.
fn pattern(term: &str) -> Option<Regex> {
    let block_re = Regex::new(r"\{([^{}:]+)(?::([^{}]*))?\}").expect("block pattern");
    let mut src = String::new();
    let mut at = 0;
    let mut any = false;
    // A space in a phrase stands for line breaks, runs of spaces and the punctuation labels
    // carry: "Rechnungsnummer {Wort}" finds "Rechnungsnummer: RE-0815" too.
    let space = Regex::new(r"\s+").expect("space pattern");
    let literal = |s: &str| space.split(s).map(regex::escape).collect::<Vec<_>>().join(r"[\s:;,.#]+");
    for c in block_re.captures_iter(term) {
        let whole = c.get(0).expect("match");
        let Some(b) = block(&c[1], c.get(2).map_or("", |m| m.as_str())) else { continue };
        src += &literal(&term[at..whole.start()]);
        src += &b;
        at = whole.end();
        any = true;
    }
    if !any {
        return None;
    }
    src += &literal(&term[at..]);
    RegexBuilder::new(&src).case_insensitive(true).size_limit(1 << 20).build().ok()
}

pub fn parse(input: &str) -> Query {
    let mut q = Query::default();
    for term in terms(input) {
        // A filter still being typed (`ab:`) must not hide everything meanwhile.
        if term.strip_suffix(':').is_some_and(|k| KEYS.contains(&fold(k).as_str())) {
            continue;
        }
        if let Some((key, value)) = term.split_once(':').filter(|(k, v)| !k.contains(['"', '{']) && !v.is_empty()) {
            let value = unquote(value);
            let v = fold(value.trim());
            let known = match fold(key).as_str() {
                "art" | "typ" | "kind" => {
                    let found: Vec<Kind> = KINDS
                        .iter()
                        .filter(|(names, _)| names.iter().any(|n| n.starts_with(&v)))
                        .map(|k| k.1)
                        .collect();
                    q.kinds.extend(&found);
                    !found.is_empty()
                }
                "bereich" | "area" => {
                    q.areas.push(if matches!(v.as_str(), "keiner" | "kein" | "ohne" | "none") {
                        String::new()
                    } else {
                        v
                    });
                    true
                }
                "von" | "absender" | "from" => {
                    q.senders.push(v);
                    true
                }
                "ab" | "seit" | "nach" | "after" => day(&v, false).map(|d| q.from = Some(d)).is_some(),
                "bis" | "vor" | "before" => day(&v, true).map(|d| q.to = Some(d)).is_some(),
                "jahr" | "year" => {
                    day(&v, false).zip(day(&v, true)).map(|(a, b)| (q.from, q.to) = (Some(a), Some(b))).is_some()
                }
                "betrag" | "summe" | "amount" => {
                    amount(&v.replace(' ', "")).map(|(a, b)| (q.min_cents, q.max_cents) = (a, b)).is_some()
                }
                _ => false,
            };
            if known {
                continue;
            }
        }
        if let Some(re) = pattern(&unquote(&term)) {
            q.patterns.push(re);
        } else if let Some(w) = term.strip_prefix('-').filter(|w| !w.is_empty()) {
            q.not.push(squash(&fold(&unquote(w))));
        } else {
            let w = squash(&fold(&unquote(&term)));
            if !w.is_empty() {
                q.words.push(w);
            }
        }
    }
    q
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Days since 1970-01-01 as an ISO date (proleptic Gregorian).
fn iso(unix: i64) -> String {
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
            && self.not.is_empty()
            && self.patterns.is_empty()
            && self.kinds.is_empty()
            && self.areas.is_empty()
            && self.senders.is_empty()
            && self.from.is_none()
            && self.to.is_none()
            && self.min_cents.is_none()
            && self.max_cents.is_none()
    }

    /// None when the document does not match; otherwise the first text a pattern found.
    pub fn test(&self, c: &Candidate) -> Option<Option<String>> {
        let f = c.fields;
        if !self.kinds.is_empty() && !f.kind.is_some_and(|k| self.kinds.contains(&k)) {
            return None;
        }
        if !self.areas.is_empty() {
            let mine: Vec<String> = c.areas.iter().map(|a| fold(a)).collect();
            let hit = |a: &String| {
                if a.is_empty() { mine.is_empty() } else { mine.iter().any(|m| m.starts_with(a.as_str())) }
            };
            if !self.areas.iter().any(hit) {
                return None;
            }
        }
        if !self.senders.is_empty() {
            let who = fold(&format!("{} {}", f.sender.as_deref().unwrap_or(""), f.doctor.as_deref().unwrap_or("")));
            if !self.senders.iter().any(|s| who.contains(s.as_str())) {
                return None;
            }
        }
        if self.from.is_some() || self.to.is_some() {
            let date = f.date.clone().unwrap_or_else(|| iso(c.created_at));
            if self.from.as_ref().is_some_and(|d| date < *d) || self.to.as_ref().is_some_and(|d| date > *d) {
                return None;
            }
        }
        if self.min_cents.is_some() || self.max_cents.is_some() {
            let t = f.total_cents?;
            if self.min_cents.is_some_and(|m| t < m) || self.max_cents.is_some_and(|m| t > m) {
                return None;
            }
        }
        if !self.words.is_empty() || !self.not.is_empty() {
            let hay = squash(&fold(&format!(
                "{} {} {} {}",
                c.filename,
                f.title.as_deref().unwrap_or(""),
                f.sender.as_deref().unwrap_or(""),
                c.text
            )));
            if !self.words.iter().all(|w| hay.contains(w.as_str())) || self.not.iter().any(|w| hay.contains(w.as_str()))
            {
                return None;
            }
        }
        let mut shown = None;
        for p in &self.patterns {
            let m = p.find(c.text).or_else(|| p.find(c.filename))?;
            shown.get_or_insert_with(|| squash(m.as_str()).chars().take(80).collect());
        }
        Some(shown)
    }

    /// The first page (from 1) whose text holds a word, phrase or pattern of the search; None
    /// when only filters, the name or the title matched.
    pub fn page<'a>(&self, mut pages: impl Iterator<Item = &'a str>) -> Option<u32> {
        if self.words.is_empty() && self.patterns.is_empty() {
            return None;
        }
        let n = pages.position(|p| {
            let hay = squash(&fold(p));
            self.words.iter().any(|w| hay.contains(w.as_str())) || self.patterns.iter().any(|r| r.is_match(p))
        })?;
        u32::try_from(n + 1).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str, fields: Fields) -> (String, Fields) {
        (text.to_owned(), fields)
    }

    fn hit(q: &str, (text, fields): &(String, Fields)) -> Option<Option<String>> {
        parse(q).test(&Candidate { filename: "scan.pdf", text, fields, areas: &["Privat", "Twitch"], created_at: 0 })
    }

    #[test]
    fn first_page_with_a_hit() {
        let pages = ["Deckblatt", "Rechnung\nKundennummer 4711", "Kundennummer 4711"];
        assert_eq!(parse("kundennummer").page(pages.into_iter()), Some(2));
        assert_eq!(parse("\"Kundennummer {Zahl}\"").page(pages.into_iter()), Some(2));
        assert_eq!(parse("art:rechnung").page(pages.into_iter()), None, "filters name no page");
        assert_eq!(parse("fehlt").page(pages.into_iter()), None);
    }

    #[test]
    fn words_phrases_and_blocks() {
        let d = doc(
            "Stadtwerke Musterstadt GmbH\nKundennummer:\n 4711 0815\nGesamtbetrag 1.234,56 €",
            Fields { kind: Some(Kind::Invoice), total_cents: Some(123_456), ..Default::default() },
        );
        assert!(hit("stadtwerke", &d).is_some());
        assert!(hit("STADTWERKE -gmbh", &d).is_none());
        assert!(hit("\"musterstadt gmbh kundennummer\"", &d).is_some(), "a phrase spans line breaks");
        assert_eq!(hit("\"Kundennummer: {Zahl} {Zahl}\"", &d), Some(Some("Kundennummer: 4711 0815".into())));
        assert_eq!(hit("\"Kundennummer {Zahl}\"", &d), Some(Some("Kundennummer: 4711".into())));
        assert_eq!(hit("{Betrag}", &d), Some(Some("1.234,56 €".into())));
        assert!(hit("{Zahl:5}", &d).is_none());
        assert!(hit("{Eins von:Strom|Gas|Stadtwerke}", &d).is_some());
        assert!(hit("{unbekannt}", &d).is_none(), "an unknown block is plain text");
    }

    #[test]
    fn filters() {
        let d = doc(
            "",
            Fields {
                kind: Some(Kind::Invoice),
                sender: Some("Telekom Deutschland GmbH".into()),
                date: Some("2025-03-14".into()),
                total_cents: Some(5_000),
                ..Default::default()
            },
        );
        for yes in [
            "art:rech",
            "art:Rechnung von:telekom",
            "bereich:priv",
            "bereich:twitch",
            "ab:2025",
            "bis:03.2025",
            "jahr:2025",
            "betrag:>49",
            "betrag:50",
            "betrag:40-60,5",
        ] {
            assert!(hit(yes, &d).is_some(), "{yes}");
        }
        for no in [
            "art:vertrag",
            "von:vodafone",
            "bereich:jjk",
            "bereich:keiner",
            "ab:2025-03-15",
            "bis:2024",
            "betrag:<49,99",
        ] {
            assert!(hit(no, &d).is_none(), "{no}");
        }
        assert!(hit("art:xyz", &d).is_none(), "an unknown value is searched as text");
        assert!(hit("http://x", &d).is_none());
        assert!(parse("ab:gestern").words == ["ab:gestern"]);
        assert!(parse("strom ab:").words == ["strom"], "a filter being typed is left out");
    }

    #[test]
    fn dates_from_unix() {
        assert_eq!(iso(0), "1970-01-01");
        assert_eq!(iso(1_765_756_800), "2025-12-15");
        assert_eq!(day("2024-02", true).as_deref(), Some("2024-02-31"));
    }
}
