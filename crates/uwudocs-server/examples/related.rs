//! Shows which documents would be linked, on texts that stay outside the repo:
//!   cargo run -p uwudocs-server --example related -- real.json
//! The file is a JSON list of {"name", "text"}.

use std::collections::HashMap;
use uwudocs_server::related::{compact, features, link};

fn main() {
    let path = std::env::args().nth(1).expect("real.json");
    let docs: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json");
    let items: Vec<_> = docs
        .iter()
        .map(|d| {
            let text = d["text"].as_str().unwrap_or("");
            let f = uwudocs_recognize::recognize(text);
            (d["name"].as_str().unwrap_or("").to_owned(), compact(text), features(text, &f))
        })
        .collect();
    let mut counts = HashMap::new();
    for (_, _, f) in &items {
        for (_, n) in &f.refs {
            *counts.entry(n.clone()).or_insert(0) += 1;
        }
    }
    let mut linked = 0;
    for (name, text, mine) in &items {
        let mut links: Vec<(u8, &str, String)> = items
            .iter()
            .filter(|(n, _, _)| n != name)
            .filter_map(|(n, t, f)| {
                let named = f.invoice_number.as_ref().is_some_and(|x| text.contains(x.as_str()));
                let names_me = mine.invoice_number.as_ref().is_some_and(|x| t.contains(x.as_str()));
                link(mine, f, named, names_me, &counts).map(|(s, why)| (s, n.as_str(), why))
            })
            .collect();
        links.sort_by_key(|a| std::cmp::Reverse(a.0));
        if !links.is_empty() {
            linked += 1;
            println!("{}", name);
            for (s, n, why) in links.iter().take(4) {
                println!("   {s} {n}  ({why})");
            }
        }
    }
    println!("\n{linked}/{} mit Verknüpfungen", items.len());
}
