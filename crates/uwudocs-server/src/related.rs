//! Documents that belong together: a reminder naming the invoice's number, letters with the same
//! customer, contract or order number, or the same sender writing nearly the same text.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(kunden-?\s?(?:nr|nummer)|kundennr|customer (?:no|number|id)|vertrags-?\s?(?:nr|nummer)|vertragskonto|policen-?\s?(?:nr|nummer)|versicherungsschein-?\s?(?:nr|nummer)|bestell-?\s?(?:nr|nummer)|order (?:no|number|id)|auftrags-?\s?(?:nr|nummer)|aktenzeichen|rechnungs-?\s?(?:nr|nummer)|invoice (?:no|number))\.?\s*:?\s*([A-Z0-9][A-Z0-9/.\-]{3,30})",
    )
    .expect("valid pattern")
});

/// What one document offers for linking; small, so all of a user's documents fit in memory.
pub struct Features {
    /// (label, normalised number)
    pub refs: Vec<(&'static str, String)>,
    pub sender: Option<String>,
    pub words: HashSet<String>,
    pub invoice_number: Option<String>,
    /// Document date and total: monthly bills look alike, a copy has the same of both.
    pub date: Option<String>,
    pub total: Option<i64>,
}

fn label(raw: &str) -> &'static str {
    let l = raw.to_lowercase();
    if l.starts_with("kunde") || l.starts_with("customer") {
        "Kundennummer"
    } else if l.starts_with("vertrag") || l.starts_with("police") || l.starts_with("versicherung") {
        "Vertragsnummer"
    } else if l.starts_with("bestell") || l.starts_with("order") || l.starts_with("auftrag") {
        "Bestellnummer"
    } else if l.starts_with("akten") {
        "Aktenzeichen"
    } else {
        "Rechnungsnummer"
    }
}

/// Upper case without spaces and trailing punctuation; None unless it has at least 3 digits.
pub fn number(s: &str) -> Option<String> {
    let n: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    let n = n.trim_end_matches(['.', '-', '/']).to_owned();
    (n.chars().filter(char::is_ascii_digit).count() >= 3).then_some(n)
}

/// Whether `upper` (a text in upper case) names the number `n` as a whole, not as part of a longer
/// number, an IBAN or a phone number.
pub fn names(upper: &str, n: &str) -> bool {
    upper.match_indices(n).any(|(at, _)| {
        let before = upper[..at].chars().next_back();
        let after = upper[at + n.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

pub fn features(text: &str, f: &uwudocs_recognize::Fields) -> Features {
    let mut refs: Vec<(&'static str, String)> = Vec::new();
    for c in REFERENCE.captures_iter(text) {
        if let Some(n) = number(&c[2])
            && !refs.iter().any(|(_, x)| *x == n)
        {
            refs.push((label(&c[1]), n));
        }
    }
    Features {
        refs,
        sender: f.sender.as_deref().map(crate::areas::fold).filter(|s| !s.trim().is_empty()),
        words: crate::areas::words(text),
        invoice_number: f.invoice_number.as_deref().and_then(number).filter(|n| n.len() >= 5),
        date: f.date.clone(),
        total: f.total_cents,
    }
}

/// A number in more documents than this is the person's own (tax number, a customer number
/// shared by years of bills) and links nothing.
const MAX_SHARED: usize = 10;
/// Share of common words for "nearly the same letter" from the same sender, and for "the same
/// document twice".
const SIMILAR: f64 = 0.5;
const SAME: f64 = 0.95;

/// How strongly `other` belongs to `target` (higher is stronger) and why, in words for the person.
/// `mentions` says whether either text names the other's invoice number.
pub fn link(
    target: &Features,
    other: &Features,
    target_names_other: bool,
    other_names_target: bool,
    counts: &HashMap<String, usize>,
) -> Option<(u8, String)> {
    if other_names_target && let Some(n) = &target.invoice_number {
        return Some((3, format!("nennt die Rechnungsnummer {n}")));
    }
    if target_names_other && let Some(n) = &other.invoice_number {
        return Some((3, format!("Rechnungsnummer {n} wird hier genannt")));
    }
    if let Some((l, n)) = target
        .refs
        .iter()
        .find(|(_, n)| other.refs.iter().any(|(_, x)| x == n) && counts.get(n).is_some_and(|c| *c <= MAX_SHARED))
    {
        return Some((2, format!("gleiche {l} {n}")));
    }
    if target.sender.is_some() && target.sender == other.sender && !target.words.is_empty() {
        let common = target.words.intersection(&other.words).count() as f64;
        let share = common / target.words.union(&other.words).count() as f64;
        if share >= SAME && target.date.is_some() && target.date == other.date && target.total == other.total {
            return Some((2, "vermutlich doppelt abgelegt".into()));
        }
        if share >= SIMILAR {
            return Some((1, "ähnliches Schreiben vom selben Absender".into()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(sender: Option<&str>, invoice: Option<&str>) -> uwudocs_recognize::Fields {
        uwudocs_recognize::Fields {
            sender: sender.map(Into::into),
            invoice_number: invoice.map(Into::into),
            ..Default::default()
        }
    }

    fn counts(docs: &[&Features]) -> HashMap<String, usize> {
        let mut c = HashMap::new();
        for d in docs {
            for (_, n) in &d.refs {
                *c.entry(n.clone()).or_default() += 1;
            }
        }
        c
    }

    #[test]
    fn links_reminders_shared_numbers_and_similar_letters() {
        let invoice = features(
            "Beispiel GmbH\nRechnung Nr. RE-2026-0815\nKundennummer: 471100",
            &fields(Some("Beispiel GmbH"), Some("RE-2026-0815")),
        );
        let reminder = features(
            "Beispiel GmbH\nZahlungserinnerung zur Rechnung RE-2026-0815",
            &fields(Some("Beispiel GmbH"), None),
        );
        let order = features("Auftragsbestätigung\nKunden-Nr. 471100", &fields(None, None));
        let other = features("Ganz anderer Brief", &fields(Some("Andere AG"), None));
        let c = counts(&[&invoice, &reminder, &order, &other]);
        let named = names("ZAHLUNGSERINNERUNG ZUR RECHNUNG RE-2026-0815", "RE-2026-0815");
        assert_eq!(link(&invoice, &reminder, false, named, &c).unwrap().0, 3);
        assert_eq!(link(&invoice, &order, false, false, &c).unwrap().1, "gleiche Kundennummer 471100");
        assert!(link(&invoice, &other, false, false, &c).is_none());
        // A number on too many documents links nothing.
        let many = HashMap::from([("471100".to_owned(), MAX_SHARED + 1)]);
        assert!(link(&invoice, &order, false, false, &many).is_none());
    }

    #[test]
    fn invoice_numbers_match_only_whole() {
        assert!(names("RECHNUNG NR. 20481.", "20481"));
        assert!(!names("IBAN DE02 1204 8100 0000 1234 56", "20481"));
        assert!(!names("TEL. 0221 1204810", "20481"));
        assert!(!names("RE-2026-08151", "RE-2026-0815"));
    }

    #[test]
    fn numbers_need_digits() {
        assert_eq!(number("ab 12"), None);
        assert_eq!(number("de 123 456."), Some("DE123456".into()));
    }
}
