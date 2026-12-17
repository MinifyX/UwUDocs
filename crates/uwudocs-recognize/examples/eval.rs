//! Checks the recognition against labelled texts (not in the repo: real documents).
//!   cargo run -p uwudocs-recognize --example eval -- labelled.json
//! The file is a JSON list of {"name", "label", "text"}; prints the confusion and every miss.

use std::collections::BTreeMap;

fn main() {
    let path = std::env::args().nth(1).expect("labelled.json");
    let docs: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json");
    let mut confusion: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut hits = 0;
    let (mut dated, mut date_ok) = (0, 0);
    let mut senders = Vec::new();
    for d in &docs {
        let f = uwudocs_recognize::recognize(d["text"].as_str().unwrap_or(""));
        let name = d["name"].as_str().unwrap_or("");
        // Names like "2025-10-22 – Finanzamt Viersen – Mitteilung.pdf" carry date and sender.
        if name.len() > 10
            && name.as_bytes()[4] == b'-'
            && name.as_bytes()[7] == b'-'
            && name[..4].parse::<u32>().is_ok_and(|y| y > 1990)
        {
            dated += 1;
            if f.date.as_deref() == Some(&name[..10]) {
                date_ok += 1;
            } else if std::env::var_os("DATES").is_some() {
                println!("DATUM {} != {:?} {}", &name[..10], f.date, name);
            }
            if let Some(sender) = name.split(['–', '-']).map(str::trim).filter(|p| !p.is_empty()).nth(3) {
                senders.push((sender.to_owned(), f.sender.clone().unwrap_or_default()));
            }
        }
        if std::env::var_os("TITLES").is_some() {
            println!(
                "TITEL {:60} | {}",
                name.chars().take(60).collect::<String>(),
                f.title.clone().unwrap_or_default()
            );
        }
        if std::env::var_os("AMOUNTS").is_some() && d["label"] == "invoice" {
            println!(
                "BETRAG {:>10} {}",
                f.total_cents.map_or("-".into(), |c| format!("{},{:02}", c / 100, c % 100)),
                name
            );
        }
        if std::env::var_os("SPLITS").is_some() {
            let text = d["text"].as_str().unwrap_or("");
            let pages: Vec<&str> = text.split('\x0c').collect();
            let cuts = uwudocs_recognize::pages::split_points(&pages);
            if !cuts.is_empty() || uwudocs_recognize::pages::garbled(text) {
                println!("SEITEN {} {cuts:?} kaputt={}", name, uwudocs_recognize::pages::garbled(text));
                for c in &cuts {
                    let p = &pages[*c];
                    println!("  {c}: {}", uwudocs_recognize::pages::explain(pages[0], pages[c - 1], p));
                }
            }
        }
        let got = serde_json::to_value(f.kind).unwrap().as_str().unwrap_or("none").to_owned();
        let want = d["label"].as_str().unwrap_or("").to_owned();
        if got == want {
            hits += 1;
        } else if std::env::var_os("QUIET").is_none() {
            println!("{want:>16} -> {got:<16} {} | {}", d["name"].as_str().unwrap_or(""), f.title.unwrap_or_default());
        }
        *confusion.entry((want, got)).or_default() += 1;
    }
    println!("\n{hits}/{} richtig", docs.len());
    println!("Datum {date_ok}/{dated}");
    if std::env::var_os("SENDERS").is_some() {
        for (want, got) in &senders {
            println!("ABSENDER {want:40} | {got}");
        }
    }
    for ((w, g), n) in confusion {
        println!("{w:>16} -> {g:<16} {n}");
    }
}
