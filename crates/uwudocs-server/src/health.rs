//! Medical data files patients get, e.g. from the electronic patient record: doctor's letters as
//! CDA (HL7 XML) and FHIR (JSON or XML: vaccinations, medication, lab values). Turned into plain
//! German text for reading and search; the file itself stays as it came.

use std::collections::HashMap;

use roxmltree::Node;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What a medical file says about itself.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Health {
    /// "dicom", "cda" or "fhir".
    pub format: String,
    pub title: String,
    pub sender: Option<String>,
    /// ISO date.
    pub date: Option<String>,
    pub text: String,
    pub pages: u32,
}

/// Larger files are no letters or records.
const MAX_BYTES: usize = 20 * 1024 * 1024;
/// Deeper nesting is left out, against running out of stack.
const MAX_DEPTH: usize = 64;

/// A CDA or FHIR file as text; None for everything else.
pub fn read(bytes: &[u8]) -> Option<Health> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match bytes.iter().find(|b| !b.is_ascii_whitespace())? {
        b'{' => {
            let v: Value = serde_json::from_slice(bytes).ok()?;
            v["resourceType"].is_string().then(|| fhir(&v))
        }
        b'<' => {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_ascii_lowercase();
            let text = match std::str::from_utf8(bytes) {
                Ok(t) => t.to_owned(),
                Err(_) if head.contains("8859-1") || head.contains("windows-1252") => {
                    bytes.iter().map(|&b| char::from(b)).collect()
                }
                Err(_) => return None,
            };
            let doc = roxmltree::Document::parse(&text).ok()?;
            let root = doc.root_element();
            match (root.tag_name().namespace()?, root.tag_name().name()) {
                ("urn:hl7-org:v3", "ClinicalDocument") => Some(cda(root)),
                ("http://hl7.org/fhir", _) => Some(fhir(&resource(root, 0))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// "2026-11-03…" as "03.11.2026", "2026-11" as "11.2026"; anything else as it is.
pub fn german(iso: &str) -> String {
    let day = iso.split('T').next().unwrap_or(iso);
    let parts: Vec<&str> = day.split('-').collect();
    if parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        parts.into_iter().rev().collect::<Vec<_>>().join(".")
    } else {
        iso.to_owned()
    }
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---- CDA ----

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn path<'a, 'b>(n: Node<'a, 'b>, names: &[&str]) -> Option<Node<'a, 'b>> {
    names.iter().try_fold(n, |n, name| child(n, name))
}

fn all_text(n: Node) -> String {
    let words: Vec<&str> = n.descendants().filter(Node::is_text).filter_map(|t| t.text()).collect();
    squeeze(&words.join(" "))
}

/// "20261103…" as "2026-11-03".
fn hl7_date(n: Option<Node>) -> Option<String> {
    let d = n?.attribute("value")?.get(..8).filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?;
    Some(format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]))
}

fn cda(root: Node) -> Health {
    let title = child(root, "title")
        .map(all_text)
        .filter(|t| !t.is_empty())
        .or_else(|| child(root, "code")?.attribute("displayName").map(str::to_owned))
        .unwrap_or_else(|| "Arztdokument".into());
    let date = hl7_date(child(root, "effectiveTime"));
    let author = path(root, &["author", "assignedAuthor"]);
    let person = author.and_then(|a| path(a, &["assignedPerson", "name"])).map(all_text).unwrap_or_default();
    let place = author.and_then(|a| path(a, &["representedOrganization", "name"])).map(all_text).unwrap_or_default();
    let patient = path(root, &["recordTarget", "patientRole", "patient"]);
    let mut out = format!("{title}\n");
    for (label, v) in [
        ("Datum", date.as_deref().map(german)),
        ("Patient", patient.and_then(|p| child(p, "name")).map(all_text)),
        ("Geboren", hl7_date(patient.and_then(|p| child(p, "birthTime"))).map(|d| german(&d))),
        ("Einrichtung", Some(place.clone())),
        ("Verfasst von", Some(person.clone())),
    ] {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            out += &format!("{label}: {v}\n");
        }
    }
    if let Some(body) = path(root, &["component", "structuredBody"]) {
        for c in body.children().filter(|c| c.tag_name().name() == "component") {
            sections(c, 0, &mut out);
        }
    }
    if path(root, &["component", "nonXMLBody"]).is_some() {
        out += "\nDer Brief selbst steckt als eigene Datei (meist PDF) im Original.\n";
    }
    let sender = [place, person].into_iter().find(|s| !s.is_empty());
    Health { format: "cda".into(), title, sender, date, text: out, pages: 1 }
}

fn sections(n: Node, depth: usize, out: &mut String) {
    if depth > MAX_DEPTH {
        return;
    }
    for s in n.children().filter(|c| c.tag_name().name() == "section") {
        if let Some(t) = child(s, "title").map(all_text).filter(|t| !t.is_empty()) {
            *out += &format!("\n{t}\n");
        }
        if let Some(t) = child(s, "text") {
            let mut raw = String::new();
            narrative(t, 0, &mut raw);
            for line in raw.lines().map(squeeze) {
                let line = line.trim_end_matches([' ', '|']);
                if !line.is_empty() {
                    *out += line;
                    out.push('\n');
                }
            }
        }
        for c in s.children().filter(|c| c.tag_name().name() == "component") {
            sections(c, depth + 1, out);
        }
    }
}

/// The readable part of a section: paragraphs, lists and table rows as lines.
fn narrative(n: Node, depth: usize, out: &mut String) {
    if depth > MAX_DEPTH {
        return;
    }
    for c in n.children() {
        if c.is_text() {
            // Line breaks of the source mean nothing.
            *out += &c.text().unwrap_or_default().replace(['\n', '\r'], " ");
            continue;
        }
        let name = c.tag_name().name();
        if name == "item" {
            *out += "\n- ";
        }
        narrative(c, depth + 1, out);
        match name {
            "td" | "th" => *out += " | ",
            "br" | "paragraph" | "tr" | "caption" | "item" | "list" | "table" => out.push('\n'),
            _ => {}
        }
    }
}

// ---- FHIR ----

/// A FHIR resource in XML as its JSON; a field occurring once is no list (see `list`).
fn resource(n: Node, depth: usize) -> Value {
    let mut v = element(n, depth);
    if let Value::Object(m) = &mut v {
        m.insert("resourceType".into(), n.tag_name().name().into());
    }
    v
}

fn element(n: Node, depth: usize) -> Value {
    if n.tag_name().name() == "div" {
        return all_text(n).into();
    }
    let kids: Vec<Node> = n.children().filter(Node::is_element).collect();
    if let Some(v) = n.attribute("value").filter(|_| kids.iter().all(|k| k.tag_name().name() == "extension")) {
        return v.into();
    }
    let mut m = Map::new();
    if depth > MAX_DEPTH {
        return Value::Object(m);
    }
    for k in kids {
        let name = k.tag_name().name();
        // `resource` and `contained` hold a whole resource, named by its element.
        let inner = if matches!(name, "resource" | "contained") { k.first_element_child() } else { None };
        let v = inner.map_or_else(|| element(k, depth + 1), |r| resource(r, depth + 1));
        match m.get_mut(name) {
            Some(Value::Array(a)) => a.push(v),
            Some(old) => *old = Value::Array(vec![old.take(), v]),
            None => {
                m.insert(name.into(), v);
            }
        }
    }
    Value::Object(m)
}

/// A list, or the one value as a list; empty when missing.
fn list(v: &Value) -> &[Value] {
    match v {
        Value::Array(a) => a,
        Value::Null => &[],
        one => std::slice::from_ref(one),
    }
}

fn first(v: &Value) -> &Value {
    list(v).first().unwrap_or(&Value::Null)
}

fn scalar(v: &Value) -> Option<String> {
    match first(v) {
        Value::String(s) => Some(squeeze(s)).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "ja" } else { "nein" }.into()),
        _ => None,
    }
}

/// The first of these fields that holds a plain value.
fn any(r: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| scalar(&r[*k]))
}

/// A coded value in words: its text, else what its codes display, else a code.
fn concept(v: &Value) -> Option<String> {
    let v = first(v);
    let v = if v["concept"].is_object() { &v["concept"] } else { v };
    let codings = list(&v["coding"]);
    scalar(&v["text"])
        .or_else(|| codings.iter().find_map(|c| scalar(&c["display"])))
        .or_else(|| codings.iter().find_map(|c| scalar(&c["code"])))
}

fn quantity(v: &Value) -> Option<String> {
    let v = first(v);
    let unit = any(v, &["unit", "code"]).unwrap_or_default();
    let sign = scalar(&v["comparator"]).unwrap_or_default();
    Some(format!("{sign}{} {unit}", scalar(&v["value"])?.replace('.', ",")).trim().to_owned())
}

fn person(v: &Value) -> Option<String> {
    let n = first(v);
    scalar(&n["text"]).or_else(|| {
        let parts = [&n["prefix"], &n["given"], &n["family"]];
        let parts: Vec<String> = parts.iter().flat_map(|p| list(p)).filter_map(scalar).collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    })
}

/// The value of an observation or one of its parts, with its normal range.
fn measured(v: &Value) -> Option<String> {
    let value = quantity(&v["valueQuantity"])
        .or_else(|| concept(&v["valueCodeableConcept"]))
        .or_else(|| any(v, &["valueString", "valueInteger", "valueBoolean"]))
        .or_else(|| scalar(&v["valueDateTime"]).map(|d| german(&d)))?;
    let range = first(&v["referenceRange"]);
    let normal = scalar(&range["text"]).or_else(|| match (quantity(&range["low"]), quantity(&range["high"])) {
        (Some(l), Some(h)) => Some(format!("{l} bis {h}")),
        (Some(l), None) => Some(format!("ab {l}")),
        (None, Some(h)) => Some(format!("bis {h}")),
        _ => None,
    });
    Some(value + &normal.map(|n| format!(" (Normalbereich {n})")).unwrap_or_default())
}

/// What a resource is called in the text, in the order shown. Others (organisations, technical
/// ones) only show where they are referred to.
const KINDS: &[(&str, &str)] = &[
    ("Immunization", "Impfungen"),
    ("MedicationStatement", "Medikamente"),
    ("MedicationRequest", "Verordnungen"),
    ("MedicationDispense", "Abgegebene Medikamente"),
    ("MedicationAdministration", "Verabreichte Medikamente"),
    ("AllergyIntolerance", "Allergien und Unverträglichkeiten"),
    ("Condition", "Diagnosen"),
    ("Procedure", "Behandlungen"),
    ("DiagnosticReport", "Befunde"),
    ("Observation", "Werte"),
    ("ImagingStudy", "Bildgebung"),
    ("DocumentReference", "Dokumente"),
    ("CarePlan", "Behandlungsplan"),
    ("Appointment", "Termine"),
];

type Refs<'a> = HashMap<String, &'a Value>;

fn follow<'a>(v: &Value, refs: &Refs<'a>) -> Option<&'a Value> {
    refs.get(&scalar(&first(v)["reference"])?).copied()
}

/// Who is meant by a reference: its own words, else the name of what it points to. A role stands
/// for the person or the organisation behind it.
fn who(v: &Value, refs: &Refs) -> Option<String> {
    let named = |v: &Value| {
        scalar(&first(v)["display"]).or_else(|| {
            let r = follow(v, refs)?;
            person(&r["name"]).or_else(|| scalar(&r["name"]))
        })
    };
    named(v).or_else(|| {
        let role = follow(v, refs)?;
        named(&role["practitioner"]).or_else(|| named(&role["organization"]))
    })
}

fn iso_day(d: &str) -> Option<String> {
    let d = d.get(..10)?;
    d.bytes()
        .enumerate()
        .all(|(i, b)| if matches!(i, 4 | 7) { b == b'-' } else { b.is_ascii_digit() })
        .then(|| d.to_owned())
}

fn fhir(root: &Value) -> Health {
    let (mut all, mut refs) = (Vec::new(), Refs::new());
    collect(root, None, 0, &mut all, &mut refs);
    let of = |kind: &str| all.iter().copied().filter(|r| r["resourceType"] == kind).collect::<Vec<_>>();
    let head = of("Composition").first().copied().unwrap_or(root);
    let shown: Vec<_> = KINDS.iter().map(|(k, label)| (*k, *label, of(k))).filter(|k| !k.2.is_empty()).collect();
    let title = scalar(&head["title"]).unwrap_or_else(|| match &shown[..] {
        [] => "Gesundheitsdaten".into(),
        some => some.iter().take(3).map(|k| k.1).collect::<Vec<_>>().join(", "),
    });
    let dates = ["date", "effectiveDateTime", "occurrenceDateTime", "issued", "timestamp", "authoredOn"];
    let date = any(head, &dates).and_then(|d| iso_day(&d));
    let sender = ["custodian", "author", "performer"].iter().find_map(|k| who(&head[*k], &refs));

    let mut out = format!("{title}\n");
    let patient = of("Patient").first().copied().unwrap_or(&Value::Null);
    for (label, v) in [
        ("Datum", date.as_deref().map(german)),
        ("Patient", person(&patient["name"])),
        ("Geboren", scalar(&patient["birthDate"]).map(|d| german(&d))),
        ("Von", sender.clone()),
    ] {
        if let Some(v) = v {
            out += &format!("{label}: {v}\n");
        }
    }
    for (_, label, items) in &shown {
        out += &format!("\n{label}\n");
        items.iter().for_each(|r| item(r, &refs, &mut out));
    }
    for s in list(&head["section"]) {
        section(s, 0, &mut out);
    }
    Health { format: "fhir".into(), title, sender, date, text: out, pages: 1 }
}

/// One vaccination, medicine, value …: a line, and its details under it.
fn item(r: &Value, refs: &Refs, out: &mut String) {
    let drug = |v: &Value| {
        let m = follow(v, refs).or_else(|| follow(&first(v)["reference"], refs))?;
        concept(&m["code"]).or_else(|| concept(&first(&m["ingredient"])["itemCodeableConcept"]))
    };
    let name = ["vaccineCode", "medicationCodeableConcept", "code", "medication", "type"]
        .iter()
        .find_map(|k| concept(&r[*k]))
        .or_else(|| drug(&r["medicationReference"]))
        .or_else(|| drug(&r["medication"]))
        .or_else(|| scalar(&first(&r["medicationReference"])["display"]))
        .or_else(|| any(r, &["title", "description"]))
        .unwrap_or_else(|| "Ohne Bezeichnung".into());
    *out += &format!("- {name}");
    if let Some(v) = measured(r) {
        *out += &format!(": {v}");
    }
    const WHEN: &[&str] = &[
        "occurrenceDateTime",
        "effectiveDateTime",
        "performedDateTime",
        "authoredOn",
        "onsetDateTime",
        "recordedDate",
        "whenHandedOver",
        "issued",
        "started",
        "date",
        "start",
    ];
    if let Some(d) = any(r, WHEN).or_else(|| scalar(&r["effectivePeriod"]["start"])) {
        *out += &format!(", {}", german(&d));
    }
    out.push('\n');
    let mut detail = |label: &str, v: Option<String>| {
        if let Some(v) = v {
            *out += &format!("  {label}: {v}\n");
        }
    };
    // Withdrawn or never done: must not read like the others.
    let status = scalar(&r["status"]).unwrap_or_default();
    detail(
        "Status",
        match status.as_str() {
            "entered-in-error" => Some("irrtümlich eingetragen".into()),
            "not-done" => Some("nicht durchgeführt".into()),
            "stopped" | "cancelled" => Some("beendet oder abgesagt".into()),
            "preliminary" => Some("vorläufig".into()),
            _ => None,
        },
    );
    for part in list(&r["component"]) {
        detail(&concept(&part["code"]).unwrap_or_else(|| "Wert".into()), measured(part));
    }
    for d in ["dosage", "dosageInstruction"].iter().flat_map(|k| list(&r[*k])) {
        detail("Einnahme", any(d, &["text", "patientInstruction"]));
    }
    for p in list(&r["protocolApplied"]) {
        detail("Gegen", concept(&p["targetDisease"]));
        detail("Dosis", any(p, &["doseNumber", "doseNumberPositiveInt", "doseNumberString"]));
    }
    detail("Charge", scalar(&r["lotNumber"]));
    detail("Bewertung", concept(&r["interpretation"]));
    detail("Ergebnis", scalar(&r["conclusion"]));
    for n in list(&r["note"]) {
        detail("Hinweis", scalar(&n["text"]));
    }
    for a in list(&r["content"]).iter().map(|c| &c["attachment"]).chain(list(&r["presentedForm"])) {
        detail("Datei im Original", any(a, &["title", "contentType"]));
    }
}

/// The written text of a section, where there is one.
fn section(s: &Value, depth: usize, out: &mut String) {
    if depth > MAX_DEPTH {
        return;
    }
    if let Some(div) = scalar(&s["text"]["div"]) {
        let plain = regex::Regex::new("<[^>]*>").expect("regex").replace_all(&div, " ").into_owned();
        let plain = plain.replace("&lt;", "<").replace("&gt;", ">").replace("&#160;", " ").replace("&amp;", "&");
        *out += &format!("\n{}\n{}\n", scalar(&s["title"]).unwrap_or_default(), squeeze(&plain));
    }
    for inner in list(&s["section"]) {
        section(inner, depth + 1, out);
    }
}

/// Every resource of a bundle (or the one), and under which references it is known.
fn collect<'a>(r: &'a Value, url: Option<String>, depth: usize, all: &mut Vec<&'a Value>, refs: &mut Refs<'a>) {
    if depth > MAX_DEPTH {
        return;
    }
    if let Some(u) = url {
        refs.insert(u, r);
    }
    if let (Some(kind), Some(id)) = (scalar(&r["resourceType"]), scalar(&r["id"])) {
        refs.insert(format!("{kind}/{id}"), r);
        refs.insert(format!("#{id}"), r);
    }
    all.push(r);
    for e in list(&r["entry"]) {
        if e["resource"].is_object() {
            collect(&e["resource"], scalar(&e["fullUrl"]), depth + 1, all, refs);
        }
    }
    for c in list(&r["contained"]) {
        collect(c, None, depth + 1, all, refs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_in_cda() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ClinicalDocument xmlns="urn:hl7-org:v3"><title>Arztbrief</title><effectiveTime value="20261103101500+0100"/>
<recordTarget><patientRole><patient><name><given>Erika</given><family>Muster</family></name><birthTime value="19800102"/></patient></patientRole></recordTarget>
<author><assignedAuthor><assignedPerson><name><prefix>Dr. med.</prefix> <family>Beispiel</family></name></assignedPerson>
<representedOrganization><name>Praxis am Park</name></representedOrganization></assignedAuthor></author>
<component><structuredBody><component><section><title>Diagnosen</title><text><list><item>Husten</item><item>Schnupfen
 seit Montag</item></list></text>
<component><section><title>Labor</title><text><table><tr><th>Wert</th><th>Ergebnis</th></tr><tr><td>CRP</td><td>&lt; 5 mg/l</td></tr></table></text></section></component>
</section></component></structuredBody></component></ClinicalDocument>"#;
        let h = read(xml.as_bytes()).unwrap();
        assert_eq!((h.format.as_str(), h.title.as_str(), h.date.as_deref()), ("cda", "Arztbrief", Some("2026-11-03")));
        assert_eq!(h.sender.as_deref(), Some("Praxis am Park"));
        for want in [
            "Patient: Erika Muster\n",
            "Geboren: 02.01.1980\n",
            "Diagnosen\n- Husten\n- Schnupfen seit Montag\n",
            "Labor\nWert | Ergebnis\nCRP | < 5 mg/l\n",
        ] {
            assert!(h.text.contains(want), "{want:?} in {}", h.text);
        }
    }

    #[test]
    fn fhir_as_json_and_xml() {
        let json = r##"{"resourceType":"Bundle","type":"document","entry":[
 {"fullUrl":"urn:uuid:1","resource":{"resourceType":"Composition","title":"Impfpass","date":"2026-11-03T10:00:00+01:00","author":[{"reference":"urn:uuid:2"}]}},
 {"fullUrl":"urn:uuid:2","resource":{"resourceType":"Organization","name":"Praxis am Park"}},
 {"resource":{"resourceType":"Patient","name":[{"given":["Erika"],"family":"Muster"}],"birthDate":"1980-01-02"}},
 {"resource":{"resourceType":"Immunization","status":"completed","vaccineCode":{"coding":[{"code":"X","display":"Tetanus-Impfstoff"}]},"occurrenceDateTime":"2026-10-01","lotNumber":"A1"}},
 {"resource":{"resourceType":"Immunization","status":"not-done","vaccineCode":{"text":"Grippe"}}},
 {"resource":{"resourceType":"MedicationStatement","contained":[{"resourceType":"Medication","id":"m","code":{"text":"Beispielamol 500 mg"}}],"medicationReference":{"reference":"#m"},"dosage":[{"text":"1-0-1"}]}},
 {"resource":{"resourceType":"Observation","code":{"text":"CRP"},"valueQuantity":{"value":4.5,"unit":"mg/l"},"referenceRange":[{"high":{"value":5,"unit":"mg/l"}}]}}]}"##;
        let h = read(json.as_bytes()).unwrap();
        assert_eq!((h.title.as_str(), h.sender.as_deref()), ("Impfpass", Some("Praxis am Park")));
        for want in [
            "Impfungen\n- Tetanus-Impfstoff, 01.10.2026\n  Charge: A1\n",
            "- Grippe\n  Status: nicht durchgeführt\n",
            "- Beispielamol 500 mg\n  Einnahme: 1-0-1\n",
            "- CRP: 4,5 mg/l (Normalbereich bis 5 mg/l)\n",
        ] {
            assert!(h.text.contains(want), "{want:?} in {}", h.text);
        }
        let xml = r#"<Bundle xmlns="http://hl7.org/fhir"><entry><resource><Observation><code><text value="CRP"/></code>
<valueQuantity><value value="4.5"/><unit value="mg/l"/></valueQuantity></Observation></resource></entry></Bundle>"#;
        let h = read(xml.as_bytes()).unwrap();
        assert!(h.title == "Werte" && h.text.contains("- CRP: 4,5 mg/l\n"), "{}", h.text);
    }

    #[test]
    fn other_files_stay_what_they_are() {
        let invoice = b"<?xml version=\"1.0\"?><Invoice xmlns=\"x\"/>";
        for b in [&b"{\"a\":1}"[..], b"<html></html>", invoice, b"Hallo", b"", b"{"] {
            assert_eq!(read(b), None);
        }
        // Deep nesting ends without running out of stack.
        let deep =
            format!("<Bundle xmlns=\"http://hl7.org/fhir\">{}{}</Bundle>", "<a>".repeat(900), "</a>".repeat(900));
        let _ = read(deep.as_bytes());
    }
}
