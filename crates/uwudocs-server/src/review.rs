//! After documents were read: which are the same document twice, which goes on from another
//! (pages of one letter scanned as two documents), and which papers belong to one purchase (bill,
//! payment receipt, order confirmation, printed mail). All only as notes on the document; the
//! person deletes the copy or puts the two together with one click, or says the note is wrong.

use std::collections::HashSet;
use std::sync::Arc;

use uwudocs_recognize::purchase::{self, Paper};

use crate::documents::{Extracted, Meta, extracted_aad, job_again, meta_of, sealed_extracted, start_job};
use crate::same::{Facts, Print, same_paper};
use crate::{AppState, Session};

/// Share of common words for "the same document scanned twice".
const SAME_TEXT: f64 = 0.9;
/// How far apart two scans of one letter may have been filed.
const SAME_SCAN_SECONDS: i64 = 15 * 60;
const SAME_LETTER_SECONDS: i64 = 30 * 86_400;

struct Doc {
    id: String,
    created_at: i64,
    pdf: bool,
    sha: String,
    /// Text of the pages that have any.
    pages: Vec<String>,
    print: Print,
    words: HashSet<String>,
    sender: Option<String>,
    date: Option<String>,
    total: Option<i64>,
    first_page: String,
    last_page: String,
    /// Worse is higher: notes on the scan's quality.
    badness: usize,
    not_duplicate: Vec<String>,
    not_together: Vec<String>,
    paper: Paper,
}

fn doc(id: String, created_at: i64, ex: &Extracted, meta: &Meta) -> Doc {
    let pages: Vec<&str> = ex.text.split('\x0c').collect();
    let cut = |t: &str| t.chars().take(3000).collect::<String>();
    let paper = paper(&id, ex, created_at);
    Doc {
        id,
        created_at,
        pdf: meta.content_type.eq_ignore_ascii_case("application/pdf")
            || meta.filename.to_lowercase().ends_with(".pdf"),
        sha: ex.sha256.clone(),
        print: Print::new(&written(&pages)),
        pages: written(&pages).into_iter().map(str::to_owned).collect(),
        words: crate::areas::words(&ex.text),
        sender: ex.fields.sender.as_deref().map(crate::areas::fold),
        date: ex.fields.date.clone(),
        total: ex.fields.total_cents,
        first_page: cut(pages.first().copied().unwrap_or_default()),
        last_page: cut(pages.last().copied().unwrap_or_default()),
        badness: ex.quality.len(),
        not_duplicate: ex.not_duplicate.clone(),
        not_together: ex.not_together.clone(),
        paper,
    }
}

/// A blank back is no page: the other scan may have left it out.
fn written<'a>(pages: &[&'a str]) -> Vec<&'a str> {
    pages.iter().copied().filter(|p| p.chars().filter(|c| c.is_alphanumeric()).count() >= 10).collect()
}

fn paper(id: &str, ex: &Extracted, created_at: i64) -> Paper {
    let mut p = Paper::new(id, &ex.text, &ex.fields);
    p.badness = ex.quality.len();
    p.created_at = created_at;
    p.not_purchase = ex.not_purchase.clone();
    p
}

/// For each document, the main paper of its purchase and whether it is paid. Copies take no part.
fn purchases(docs: &[Doc], copies: &[Option<String>]) -> (Vec<Option<String>>, Vec<bool>) {
    let at: Vec<usize> = (0..docs.len()).filter(|&i| copies[i].is_none()).collect();
    let papers: Vec<Paper> = at.iter().map(|&i| docs[i].paper.clone()).collect();
    let (main, paid) = purchase::group(&papers);
    let mut same = vec![None; docs.len()];
    let mut out_paid = vec![false; docs.len()];
    for (k, &i) in at.iter().enumerate() {
        same[i] = main[k].map(|m| docs[at[m]].id.clone());
        out_paid[i] = paid[k];
    }
    (same, out_paid)
}

/// SHA-256 of an empty file.
const EMPTY_SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn same_document(a: &Doc, b: &Doc) -> bool {
    // Two empty files are equal, but no copies of one paper.
    if !a.sha.is_empty() && a.sha == b.sha && a.sha != EMPTY_SHA {
        return true;
    }
    // Bills each with its own number are never one, however alike.
    if purchase::other_bill(&a.paper, &b.paper) {
        return false;
    }
    let common = a.words.intersection(&b.words).count() as f64;
    let alike = common / a.words.union(&b.words).count().max(1) as f64;
    if a.words.len() >= 20 && b.words.len() >= 20 && a.date == b.date && a.total == b.total && alike >= SAME_TEXT {
        return true;
    }
    // Nothing alike: the closer look is not worth it. A copy with fewer pages has fewer words.
    if common < 0.4 * a.words.len().min(b.words.len()) as f64 {
        return false;
    }
    let facts = |d: &'_ Doc| (d.date.clone(), d.total);
    let ((da, ta), (db, tb)) = (facts(a), facts(b));
    let (fa, fb) = (Facts { date: da.as_deref(), total: ta }, Facts { date: db.as_deref(), total: tb });
    if a.pages.len() == b.pages.len() {
        return same_paper(&a.print, &fa, &b.print, &fb);
    }
    // One scan without the back: the same as the first pages of the other.
    let n = a.pages.len().min(b.pages.len());
    let first = |d: &Doc| Print::new(&d.pages.iter().take(n).map(String::as_str).collect::<Vec<_>>());
    n > 0 && same_paper(&first(a), &fa, &first(b), &fb)
}

/// For each document, the copy it is of (`None` for originals): of two copies the one with fewer
/// pages, the worse scan or the later one is the copy.
fn duplicates(docs: &[Doc]) -> Vec<Option<String>> {
    let mut out = vec![None; docs.len()];
    for i in 0..docs.len() {
        for j in i + 1..docs.len() {
            let (a, b) = (&docs[i], &docs[j]);
            if a.not_duplicate.contains(&b.id) || b.not_duplicate.contains(&a.id) || !same_document(a, b) {
                continue;
            }
            let rank = |d: &Doc| (std::cmp::Reverse(d.pages.len().max(1)), d.badness, d.created_at, d.id.clone());
            let a_is_copy = rank(a) > rank(b);
            let (copy, original) = if a_is_copy { (i, j) } else { (j, i) };
            if out[original].is_none() && out[copy].is_none() {
                out[copy] = Some(docs[original].id.clone());
            }
        }
    }
    out
}

/// For each document, the one it likely goes on from: the next page by its page numbers, or a
/// page without letterhead scanned right after.
fn continuations(docs: &[Doc], copies: &[Option<String>]) -> Vec<Option<String>> {
    let mut order: Vec<usize> = (0..docs.len()).collect();
    order.sort_by_key(|&i| (docs[i].created_at, docs[i].id.clone()));
    let mut out = vec![None; docs.len()];
    for w in order.windows(2) {
        let (a, b) = (&docs[w[0]], &docs[w[1]]);
        if !a.pdf || !b.pdf || copies[w[0]].is_some() || copies[w[1]].is_some() || b.not_together.contains(&a.id) {
            continue;
        }
        let apart = b.created_at - a.created_at;
        let senders_agree = a.sender.is_none() || b.sender.is_none() || a.sender == b.sender;
        let ok = match uwudocs_recognize::pages::continues(&a.last_page, &b.first_page) {
            2 => apart <= SAME_LETTER_SECONDS && senders_agree,
            1 => apart <= SAME_SCAN_SECONDS,
            _ => false,
        };
        if ok {
            out[w[1]] = Some(a.id.clone());
        }
    }
    out
}

/// Runs the check in the background; one run per owner at a time.
pub fn start(st: &AppState, s: &Arc<Session>) {
    let key = ("review", s.user_id);
    if !start_job(st, key) {
        return;
    }
    let (st, s) = (st.clone(), s.clone());
    tokio::task::spawn_blocking(move || {
        run(&st, &s);
        while job_again(&st, key) {
            run(&st, &s);
        }
    });
}

// shortcut: compares every pair; fine for thousands of documents.
fn run(st: &AppState, s: &Session) {
    let rows: Vec<(String, i64)> = {
        let db = st.db.lock().expect("db lock");
        let Ok(mut q) = db.prepare(
            "SELECT id, created_at FROM documents WHERE owner = ?1 AND trashed_at IS NULL AND status != 'pending'",
        ) else {
            return;
        };
        q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|r| r.filter_map(Result::ok).collect())
            .unwrap_or_default()
    };
    let mut docs = Vec::new();
    for (id, created_at) in rows {
        let Some((_, ex)) = sealed_extracted(st, s, &id) else { continue };
        let Some(meta) = meta_of(st, s, &id) else { continue };
        docs.push(doc(id, created_at, &ex, &meta));
    }
    let copies = duplicates(&docs);
    let goes_on = continuations(&docs, &copies);
    let (same, paid) = purchases(&docs, &copies);
    for (i, d) in docs.iter().enumerate() {
        let Some((old, mut ex)) = sealed_extracted(st, s, &d.id) else { continue };
        if ex.duplicate_of == copies[i]
            && ex.merge_with == goes_on[i]
            && ex.same_purchase == same[i]
            && ex.paid == paid[i]
        {
            continue;
        }
        ex.duplicate_of = copies[i].clone();
        ex.merge_with = goes_on[i].clone();
        ex.same_purchase = same[i].clone();
        ex.paid = paid[i];
        let Ok(json) = serde_json::to_vec(&ex) else { continue };
        let sealed = s.data_key.seal(&extracted_aad(&d.id), &json);
        // Only if nobody changed it meanwhile.
        let res = st.db.lock().expect("db lock").execute(
            "UPDATE documents SET extracted = ?1 WHERE id = ?2 AND extracted = ?3",
            rusqlite::params![sealed, d.id, old],
        );
        match res {
            // Changed meanwhile (e.g. by area sorting): look once more on the fresh value.
            Ok(0) => _ = start_job(st, ("review", s.user_id)),
            Ok(_) => {}
            Err(e) => return tracing::error!("noting copies and continuations: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(id: &str, at: i64, text: &str, sha: &str) -> Doc {
        let pages: Vec<&str> = text.split('\x0c').collect();
        Doc {
            id: id.into(),
            created_at: at,
            pdf: true,
            sha: sha.into(),
            print: Print::new(&written(&pages)),
            pages: written(&pages).into_iter().map(str::to_owned).collect(),
            words: crate::areas::words(text),
            sender: None,
            date: None,
            total: None,
            first_page: pages[0].into(),
            last_page: pages[pages.len() - 1].into(),
            badness: 0,
            not_duplicate: vec![],
            not_together: vec![],
            paper: Paper::new(id, text, &uwudocs_recognize::recognize(text)),
        }
    }

    #[test]
    fn empty_files_are_no_copies() {
        assert_eq!(crate::documents::sha256_hex(b""), EMPTY_SHA);
        assert_eq!(duplicates(&[d("a", 1, "", EMPTY_SHA), d("b", 2, "", EMPTY_SHA)]), [None, None]);
        assert_eq!(duplicates(&[d("a", 1, "", "x"), d("b", 2, "", "x")]), [None, Some("a".into())]);
    }

    #[test]
    fn a_scan_without_the_back_is_the_copy() {
        let front = "Beispiel Prüfstelle Bescheinigung Hauptuntersuchung Fahrzeug Kennzeichen Hersteller Erstzulassung \
                     Untersuchungsergebnis ohne festgestellte Mängel Prüfplakette wurde zugeteilt Scheinwerfer links \
                     Einstellung behoben Hinweise stellen Zeitpunkt Bauteile Verkehrssicherheit besondere Aufmerksamkeit \
                     nächsten Untersuchung erneut begrüßen Unterschrift Stempel 14.05.2024 184.306 118,07 140,50 47/123456";
        let back = "Allgemeine Geschäftsbedingungen Haftung Gerichtsstand Datenschutz Widerspruch Fristen Zahlung";
        let both = format!("{front}\x0c{back}");
        let docs = [d("short", 1, &front.replace("Stempel", "Stempei"), "1"), d("long", 2, &both, "2")];
        assert_eq!(duplicates(&docs), [Some("long".to_owned()), None]);
        // A blank back does not count, then the earlier scan stays.
        let docs = [d("a", 1, front, "1"), d("b", 2, &format!("{front}\x0c \n"), "2")];
        assert_eq!(duplicates(&docs), [None, Some("a".to_owned())]);
    }

    #[test]
    fn copies_and_continuations() {
        let letter = "Beispiel GmbH Rechnung Datum Sehr geehrte Damen und Herren anbei erhalten Sie unsere Rechnung \
                      über Lieferung Montage Material Arbeitszeit Fahrtkosten Entsorgung Prüfung Wartung Reinigung \
                      Ersatzteile Zubehör Beratung Planung Dokumentation Abnahme\nSeite 1 von 2";
        let mut docs = vec![d("a", 100, letter, "x1"), d("b", 200, letter, "x2"), d("c", 300, "anders", "x1")];
        docs[0].badness = 1;
        let copies = duplicates(&docs);
        // a and b read the same, a is the worse scan: a is the copy. c is the same file as a, but a
        // is already a copy.
        assert_eq!(copies, [Some("b".to_owned()), None, None]);
        // "No copy of b": then it is still the same file as c.
        docs[0].not_duplicate.push("b".into());
        assert_eq!(duplicates(&docs)[0].as_deref(), Some("c"));
        docs[0].not_duplicate.push("c".into());
        assert_eq!(duplicates(&docs)[0], None);

        let p1 = d("p1", 1000, "Beispiel GmbH\nSehr geehrte Frau Muster,\nText\nSeite 1 von 2", "1");
        let p2 = d("p2", 1100, "weiter im Text\nSeite 2 von 2", "2");
        let other = d("o", 1200, "Andere AG\nRechnung\nDatum: 03.11.2026\nSeite 1 von 1", "3");
        let docs = [p1, p2, other];
        let goes_on = continuations(&docs, &[None, None, None]);
        assert_eq!(goes_on, [None, Some("p1".to_owned()), None]);
    }

    #[test]
    fn purchases_leave_copies_out() {
        let bill =
            "Beispiel Software GmbH\nRechnung\nRechnungsnummer: AB12CD-0007\nDatum: 03.11.2026\nGesamtbetrag 12,00 €";
        let receipt =
            "Beispiel Software GmbH\nZahlungsbeleg\nRechnungsnummer AB12CD-0007\nBezahlt am 03.11.2026\nBetrag 12,00 €";
        let docs = [d("r", 100, receipt, "1"), d("b", 200, bill, "2"), d("c", 300, bill, "2")];
        let copies = duplicates(&docs);
        assert_eq!(copies, [None, None, Some("b".to_owned())]);
        let (same, paid) = purchases(&docs, &copies);
        assert_eq!(same, [Some("b".to_owned()), None, None]);
        assert_eq!(paid, [false, true, false]);
    }
}
