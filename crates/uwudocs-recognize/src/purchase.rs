//! Papers of one purchase: the bill, its payment receipt, the order confirmation and the printed
//! mail that brought them, each with the same amount. Only the main paper counts in sums. Monthly
//! bills of a subscription look alike too, but are never one purchase.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use super::{Fields, fold, re, total};

/// What a paper is to its purchase; the main paper is the first in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Invoice,
    Receipt,
    Order,
    Mail,
    Other,
}

/// Numbers named as what they are: bill, order, receipt, transaction. Layout text puts the value
/// far right or on the next line.
static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(rechnungs?-?\s?(?:nr|nummer|no)|re-?nr|invoice\s*(?:no|number|nr|#)|receipt\s*(?:no|number|#)|beleg-?\s?(?:nr|nummer)|bestell-?\s?(?:nr|nummer)|order\s*(?:no|number|#|id)|auftrags-?\s?(?:nr|nummer)|quittungs-?\s?(?:nr|nummer)|transaktions-?\s?(?:nr|nummer|id)|vorgangs-?\s?(?:nr|nummer))\.?[\s:#.]{0,80}?([A-Za-z0-9][A-Za-z0-9/_.-]{3,40})",
    )
});
static INVOICE_LABEL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(rechnung|re-?nr|invoice)"));
static NOT_A_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^(?:\d{1,2}[./-]\d{1,2}[./-]\d{2,4}|\d{4}-\d{2}-\d{2}|\d{1,3}(?:\.\d{3})*,\d{2}|\d+[.,]\d{2})$")
});
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\.(?:pdf|png|jpe?g|html?|zip)$"));
static PREFIX: LazyLock<Regex> = LazyLock::new(|| re(r"^\p{L}+[-_]"));
static MAIL_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^\s*(betreff|subject|von|from|gesendet|sent|an|to|cc|datum|date|anhänge|anhang|attachments)\s*:")
});
static RECEIPT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(zahlungsbeleg|zahlungsbestätigung|quittung|kassenbon|kaufbeleg|receipt|payment confirmation)")
});
static ORDER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(bestellbestätigung|auftragsbestätigung|ihre bestellung|order confirmation|your order|bestellübersicht)")
});
/// A bill's heading: "Rechnung", "Rechnung Nr. 12", "Auftragsbestätigung / Rechnung", not
/// "Invoice number" or "Die Rechnung erhalten Sie separat".
static INVOICE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:rechnung|invoice|honorarrechnung|liquidation)\b"));
static NOT_HEADING: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\W*(?:number|no\b|date|datum|adresse|address|betrag|amount|erhalten|folgt|separat)"));
static PAID: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(zahlungsbeleg|bezahlt am|betrag dankend erhalten|dankend erhalten|bereits beglichen|zahlung erhalten|paid on|amount paid|payment received|vollständig bezahlt|ist bezahlt)",
    )
});
/// "Sollten Sie bereits beglichen haben …": a reminder, not a receipt.
static IF: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(sollten|falls|wenn|if you|bitte)\b"));

/// Lines read for a paper's heading and a mail's header.
const HEAD_LINES: usize = 25;
/// Papers of one purchase come within days; a month apart is the next bill of a subscription.
const MAX_DAYS: i64 = 20;
const NEAR_DAYS: i64 = 3;
const SIMILAR: f64 = 0.3;

/// Reference-like numbers: 6+ letters and digits, 3+ of them digits, without separators. A file
/// name ("Invoice-1234-5678.pdf") counts with and without its word in front.
fn number_forms(raw: &str) -> Vec<String> {
    forms(raw, 3)
}

fn forms(raw: &str, digits: usize) -> Vec<String> {
    let t = raw.trim_matches(|c: char| !c.is_alphanumeric());
    if NOT_A_NUMBER.is_match(t) {
        return Vec::new();
    }
    let t = EXTENSION.replace(t, "");
    let norm = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_uppercase();
    let ok = |s: &String| s.len() >= 6 && s.chars().filter(char::is_ascii_digit).count() >= digits;
    let mut out: Vec<String> = [norm(&t), norm(&PREFIX.replace(&t, ""))].into_iter().filter(ok).collect();
    out.dedup();
    out
}

fn head_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).take(HEAD_LINES)
}

/// A printed mail: three or more header lines (Betreff, Von, An, Gesendet, Anhänge) at the top.
pub fn is_mail(text: &str) -> bool {
    head_lines(text).filter_map(|l| MAIL_HEADER.captures(l).map(|c| fold(&c[1]))).collect::<HashSet<_>>().len() >= 3
}

pub fn role(text: &str, f: &Fields) -> Role {
    if is_mail(text) {
        return Role::Mail;
    }
    let heads: Vec<&str> = head_lines(text).filter(|l| l.chars().count() <= 60).collect();
    if heads.iter().any(|l| RECEIPT.is_match(l)) {
        return Role::Receipt;
    }
    if heads.iter().any(|l| INVOICE.find(l).is_some_and(|m| !NOT_HEADING.is_match(&l[m.end()..]))) {
        return Role::Invoice;
    }
    if heads.iter().any(|l| ORDER.is_match(l)) {
        return Role::Order;
    }
    match f.kind {
        Some(super::Kind::Invoice | super::Kind::MedicalInvoice) => Role::Invoice,
        _ => Role::Other,
    }
}

/// The paper says it is paid ("Zahlungsbeleg", "Betrag dankend erhalten").
pub fn says_paid(text: &str) -> bool {
    text.lines().any(|l| PAID.is_match(l) && !IF.is_match(l))
}

/// One document as far as purchases go.
#[derive(Debug, Clone)]
pub struct Paper {
    pub id: String,
    pub role: Role,
    pub paid: bool,
    /// Numbers named as bill numbers, and numbers named as anything (bill, order, receipt).
    invoice_numbers: HashSet<String>,
    refs: HashSet<String>,
    /// All reference-like numbers in the text.
    numbers: HashSet<String>,
    words: HashSet<String>,
    sender: Option<String>,
    date: Option<String>,
    total: Option<i64>,
    /// Worse scans and later ones lose the tie for the main paper.
    pub badness: usize,
    pub created_at: i64,
    /// Ids the person said are not of this purchase.
    pub not_purchase: Vec<String>,
}

/// Numbers named as bill numbers in a text.
pub(crate) fn bill_numbers(text: &str) -> HashSet<String> {
    LABELLED.captures_iter(text).filter(|c| INVOICE_LABEL.is_match(&c[1])).flat_map(|c| number_forms(&c[2])).collect()
}

impl Paper {
    pub fn new(id: &str, text: &str, f: &Fields) -> Paper {
        let head: String = text.chars().take(64 * 1024).collect();
        let mut invoice_numbers = HashSet::new();
        let mut refs = HashSet::new();
        for c in LABELLED.captures_iter(&head) {
            if INVOICE_LABEL.is_match(&c[1]) {
                // Named as one, so mostly letters will do ("DE73ABCDEFGHI").
                invoice_numbers.extend(forms(&c[2], 2));
            }
            refs.extend(number_forms(&c[2]));
        }
        let numbers =
            head.split(|c: char| c.is_whitespace() || ",;:()<>[]\"'|".contains(c)).flat_map(number_forms).collect();
        Paper {
            id: id.to_owned(),
            role: role(text, f),
            paid: says_paid(&head),
            invoice_numbers,
            refs,
            numbers,
            words: fold(&head.chars().take(4000).collect::<String>())
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| w.chars().count() >= 4 && !w.chars().all(|c| c.is_ascii_digit()))
                .map(str::to_owned)
                .collect(),
            sender: f.sender.as_deref().map(fold),
            date: f.date.clone(),
            total: f.total_cents.or_else(|| total(&head)),
            badness: 0,
            created_at: 0,
            not_purchase: Vec::new(),
        }
    }

    fn rank(&self) -> (Role, usize, i64, &str) {
        (self.role, self.badness, self.created_at, &self.id)
    }
}

/// Days from `a` to `b` (months counted as 31 days, close enough within weeks).
pub(crate) fn days_between(a: &str, b: &str) -> Option<i64> {
    let day = |d: &str| -> Option<i64> {
        let mut it = d.split('-').map(|x| x.parse::<i64>().ok());
        Some(it.next()?? * 372 + it.next()?? * 31 + it.next()??)
    };
    Some(day(b)? - day(a)?)
}

fn senders_agree(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.contains(b.as_str()) || b.contains(a.as_str()),
        _ => true,
    }
}

fn apart(a: &Paper, b: &Paper) -> Option<i64> {
    a.date.as_deref().zip(b.date.as_deref()).and_then(|(x, y)| days_between(x, y)).map(i64::abs)
}

/// Two bills, each with its own number. Letters and digits OCR takes for each other are one.
pub fn other_bill(a: &Paper, b: &Paper) -> bool {
    let read = |p: &Paper| -> HashSet<String> {
        let one = |c| match c {
            'O' | 'Q' | 'D' => '0',
            'I' | 'L' => '1',
            'Z' => '2',
            'S' => '5',
            'G' => '6',
            'B' => '8',
            c => c,
        };
        p.invoice_numbers.iter().map(|n| n.chars().map(one).collect()).collect()
    };
    let (a, b) = (read(a), read(b));
    !a.is_empty() && !b.is_empty() && a.is_disjoint(&b)
}

/// Two bills over different amounts that share no bill number: one order sent in parts (or by several
/// sellers) comes with a bill for each part, and every one of them counts.
fn other_part(a: &Paper, b: &Paper) -> bool {
    a.role == Role::Invoice
        && b.role == Role::Invoice
        && a.total.zip(b.total).is_some_and(|(x, y)| x != y)
        && a.invoice_numbers.is_disjoint(&b.invoice_numbers)
}

/// Whether nothing rules out that two papers are one purchase: the person did not say no, and
/// they are no two bills of a subscription (a month apart, or each with its own number) or of one
/// order.
fn may_be_one(a: &Paper, b: &Paper) -> bool {
    !(a.not_purchase.contains(&b.id)
        || b.not_purchase.contains(&a.id)
        || apart(a, b).is_some_and(|d| d >= MAX_DAYS)
        || other_bill(a, b)
        || other_part(a, b))
}

/// Whether two papers belong to one purchase.
pub fn same_purchase(a: &Paper, b: &Paper) -> bool {
    if !may_be_one(a, b) {
        return false;
    }
    let apart = apart(a, b);
    if !a.refs.is_disjoint(&b.numbers) || !b.refs.is_disjoint(&a.numbers) {
        return true;
    }
    let similar = || {
        let common = a.words.intersection(&b.words).count() as f64;
        common / (a.words.union(&b.words).count().max(1) as f64) >= SIMILAR
    };
    a.total.is_some()
        && a.total == b.total
        && apart.is_some_and(|d| d <= NEAR_DAYS)
        && senders_agree(&a.sender, &b.sender)
        && (!a.numbers.is_disjoint(&b.numbers) || similar())
}

/// For each paper, the main paper of its purchase (`None` for main papers and papers on their
/// own), and whether it is paid: it says so, or a payment receipt of its purchase does. Each paper
/// points to the best paper it belongs with, and on along that one's pointer.
pub fn group(papers: &[Paper]) -> (Vec<Option<usize>>, Vec<bool>) {
    let n = papers.len();
    let mut best: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in i + 1..n {
            if same_purchase(&papers[i], &papers[j]) {
                for (x, y) in [(i, j), (j, i)] {
                    if papers[y].rank() < papers[best[x]].rank() {
                        best[x] = y;
                    }
                }
            }
        }
    }
    // `best` always points to a better paper, so going from the best paper down, the main paper
    // of `best[i]` is known. A chain only joins what may be one purchase: never two monthly bills
    // through a paper between them, nor a paper the person said does not belong there.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| papers[x].rank().cmp(&papers[y].rank()));
    let mut main: Vec<usize> = (0..n).collect();
    for i in order {
        let m = main[best[i]];
        if best[i] != i && may_be_one(&papers[i], &papers[m]) {
            main[i] = m;
        }
    }
    let mut paid: Vec<bool> = papers.iter().map(|p| p.paid).collect();
    for i in 0..n {
        let m = main[i];
        // A part or down payment names the bill too, but leaves the rest open.
        let whole = papers[i].total.is_none() || papers[i].total == papers[m].total;
        if m != i && whole && (papers[i].paid || papers[i].role == Role::Receipt) {
            paid[m] = true;
        }
    }
    let side: Vec<Option<usize>> = (0..n).map(|i| (main[i] != i).then_some(main[i])).collect();
    for i in 0..n {
        if side[i].is_some() {
            paid[i] = false;
        }
    }
    (side, paid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(id: &str, text: &str) -> Paper {
        Paper::new(id, text, &crate::recognize(text))
    }

    #[test]
    fn two_bills_of_one_order() {
        let bill = |number: &str, what: &str, total: &str| {
            format!(
                "Rechnung\nZahlungsreferenznummer ZREF47110815ABCD\nRechnungsdatum 06.02.2026\n{number}\nZahlbetrag {total} €\n\
                 Bestellnummer 300-1111111-2222222\n{what}\nGesamtpreis {total} €"
            )
        };
        let a = paper("a", &bill("Rechnungsnummer DE481ABCDEFGH", "Antenne", "21,50"));
        let b = paper("b", &bill("Rechnungsnummer DE73ABCDEFGHI", "Router", "287,90"));
        assert!(!same_purchase(&a, &b), "each with its own number");
        // The same price twice is told apart by the number, a lost number by the price.
        let c = paper("c", &bill("Rechnungsnummer DE73ABCDEFGHI", "Router", "21,50"));
        assert!(!same_purchase(&a, &c));
        let d = paper("d", &bill("", "Router", "287,90"));
        assert!(!same_purchase(&a, &d));
        let misread = paper("m", &bill("Rechnungsnummer DE481A8CDEFGH", "Antenne", "21,50"));
        assert!(!other_bill(&a, &misread), "8 for B");
        // The order confirmation belongs to one of them and does not tie the two together.
        let order = paper(
            "o",
            "Bestellbestätigung\nBestellnummer 300-1111111-2222222\nDatum: 05.02.2026\nGesamtbetrag 309,40 €",
        );
        let (main, _) = group(&[a, b, order]);
        assert_eq!((main[0], main[1]), (None, None));
        assert!(main[2].is_some());
    }

    const INVOICE: &str = "Beispiel Software GmbH\nRechnung\nRechnungsnummer: AB12CD-0007\nRechnungsdatum: 03.11.2026\nPro-Abo November\nGesamtbetrag 12,00 €\nZahlbar bis 17.11.2026";
    const RECEIPT: &str = "Beispiel Software GmbH\nZahlungsbeleg\nBelegnummer 2291-4410\nRechnungsnummer AB12CD-0007\nBezahlt am 04.11.2026\nBetrag 12,00 €";
    const MAIL: &str = "Betreff: Ihre Rechnung von Beispiel Software GmbH\nVon: Beispiel Software <rechnung@example.com>\nGesendet: 04.11.2026\nAn: erika@example.org\nAnhänge: Invoice-AB12CD-0007.pdf\nVielen Dank für Ihre Zahlung von 12,00 €.";

    #[test]
    fn bill_receipt_and_mail_are_one_purchase() {
        let ps = [paper("m", MAIL), paper("r", RECEIPT), paper("i", INVOICE)];
        assert_eq!(ps.iter().map(|p| p.role).collect::<Vec<_>>(), [Role::Mail, Role::Receipt, Role::Invoice]);
        let (side, paid) = group(&ps);
        assert_eq!(side, [Some(2), Some(2), None]);
        assert_eq!(paid, [false, false, true]);
    }

    #[test]
    fn order_confirmation_and_bill_by_amount_and_date() {
        let order = paper(
            "o",
            "Muster Handel AG\nBestellbestätigung\nVielen Dank für Ihre Bestellung 302-1234567\nDatum: 05.06.2026\nWasserkocher\nSumme 39,99 €",
        );
        let bill = paper(
            "b",
            "Muster Handel AG\nRechnung\nDatum: 06.06.2026\nBestellung 302-1234567\nWasserkocher\nGesamtbetrag 39,99 €",
        );
        let (side, paid) = group(&[order, bill]);
        assert_eq!(side, [Some(1), None]);
        assert_eq!(paid, [false, false]);
    }

    #[test]
    fn monthly_bills_never() {
        let month = |n: u32, d: &str| {
            paper(
                &n.to_string(),
                &format!(
                    "Beispiel Hosting GmbH\nRechnung\nRechnungsnummer: RE-2026-{n:04}\nKundennummer 4711-0815\nDatum: {d}\nGesamtbetrag 9,99 €"
                ),
            )
        };
        let ps = [month(1, "01.03.2026"), month(2, "01.04.2026"), month(3, "01.05.2026")];
        assert_eq!(group(&ps).0, [None, None, None]);
        // Same day, other bill number: two purchases too.
        let ps = [month(1, "01.03.2026"), month(2, "01.03.2026")];
        assert_eq!(group(&ps).0, [None, None]);
    }

    #[test]
    fn the_person_said_no() {
        let mut r = paper("r", RECEIPT);
        r.not_purchase.push("i".into());
        assert_eq!(group(&[r, paper("i", INVOICE)]).0, [None, None]);
    }

    #[test]
    fn no_chain_between_monthly_bills() {
        let bill = |n: u32, d: &str| {
            format!(
                "Beispiel Hosting GmbH\nRechnung\nRechnungsnummer: RE-2026-{n:04}\nAuftragsnummer A-77123\nDatum: {d}\nGesamtbetrag 9,99 €"
            )
        };
        // No bill number read on the paper between them (an OCR miss), same order number.
        let x = "Beispiel Hosting GmbH\nRechnung\nAuftragsnummer A-77123\nDatum: 15.03.2026\nGesamtbetrag 9,99 €";
        let mut ps = [paper("b1", &bill(1, "01.03.2026")), paper("x", x), paper("b2", &bill(2, "31.03.2026"))];
        for (i, p) in ps.iter_mut().enumerate() {
            p.created_at = i as i64;
        }
        assert!(same_purchase(&ps[1], &ps[2]) && same_purchase(&ps[1], &ps[0]));
        let (side, _) = group(&ps);
        assert_eq!(side[2], None, "the second monthly bill is no side paper of the first");
    }

    #[test]
    fn no_sticks_through_a_chain() {
        let mail = "Von: Beispiel Software <rechnung@example.com>\nBetreff: Ihr Beleg\nGesendet: 04.11.2026\nAn: erika@example.org\nAnhänge: Beleg-2291-4410.pdf";
        let ps = || [paper("m", mail), paper("r", RECEIPT), paper("i", INVOICE)];
        assert!(!same_purchase(&paper("m", mail), &paper("i", INVOICE)), "only through the receipt");
        assert_eq!(group(&ps()).0, [Some(2), Some(2), None]);
        let mut said_no = ps();
        said_no[0].not_purchase.push("i".into());
        assert_eq!(group(&said_no).0, [None, Some(2), None]);
    }

    #[test]
    fn a_part_payment_leaves_the_bill_open() {
        let part = RECEIPT.replace("Betrag 12,00 €", "Betrag 5,00 €");
        let (side, paid) = group(&[paper("r", &part), paper("i", INVOICE)]);
        assert_eq!(side, [Some(1), None]);
        assert_eq!(paid, [false, false]);
    }

    #[test]
    fn never_panics() {
        let odd = [
            "",
            "ü",
            "Rechnungsnummer",
            "Rechnungsnummer: ä€ü-999999999999999999999999",
            "Von: \"\" <>\nBetreff:\nAn:",
            "\x0c\x0c",
        ];
        let ps: Vec<Paper> = odd.iter().enumerate().map(|(i, t)| paper(&i.to_string(), t)).collect();
        let _ = group(&ps);
        assert_eq!(days_between("x", "2026-01-01"), None);
        let _ = crate::pages::cuts_why(&odd);
    }

    #[test]
    fn paid_but_not_a_reminder() {
        assert!(says_paid("Der Betrag wurde bereits beglichen."));
        assert!(!says_paid("Sollten Sie den Betrag bereits beglichen haben, ist dieses Schreiben gegenstandslos."));
        assert!(number_forms("01.02.2026").is_empty());
        assert!(number_forms("1.234,56").is_empty());
        assert_eq!(number_forms("Invoice-AB12-3456.pdf"), ["INVOICEAB123456", "AB123456"]);
    }
}
