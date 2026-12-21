/**
 * Reads the search field the way the server does (crates/uwudocs-server/src/search.rs), to show
 * each filter and building block as a chip. The text stays the truth: chips are read from it, and
 * removing a chip removes its term. Keep both in step.
 */

export type Term = { text: string; from: number; to: number };
export type Chip = { term: Term; label: string };

const TERMS_MAX = 32;

/** Splits like the server: whitespace ends a term unless inside "quotes" or {a block}. */
export function terms(input: string): Term[] {
  const out: Term[] = [];
  let i = 0;
  while (i < input.length && out.length < TERMS_MAX) {
    if (/\s/.test(input[i]!)) {
      i++;
      continue;
    }
    const from = i;
    let quoted = false;
    let braces = 0;
    while (i < input.length && (!/\s/.test(input[i]!) || quoted || braces > 0)) {
      const c = input[i]!;
      if (c === '"') quoted = !quoted;
      else if (c === "{") braces++;
      else if (c === "}") braces = Math.max(0, braces - 1);
      i++;
    }
    out.push({ text: input.slice(from, i), from, to: i });
  }
  return out;
}

export const BLOCKS: { name: string; hint: string; insert: string }[] = [
  { name: "Zahl", hint: "Eine oder mehrere Ziffern", insert: "{Zahl}" },
  { name: "Betrag", hint: "z. B. 1.234,56 €", insert: "{Betrag}" },
  { name: "Datum", hint: "14.03.2025 oder 2025-03-14", insert: "{Datum}" },
  { name: "IBAN", hint: "DE.. mit oder ohne Leerzeichen", insert: "{IBAN}" },
  { name: "E-Mail", hint: "Eine E-Mail-Adresse", insert: "{E-Mail}" },
  { name: "Wort", hint: "Ein einzelnes Wort", insert: "{Wort}" },
  { name: "Irgendwas", hint: "Beliebiger Text dazwischen", insert: "{Irgendwas}" },
  { name: "Eins von", hint: "z. B. Strom, Gas oder Wasser", insert: "{Eins von:Strom|Gas|Wasser}" },
];

const BLOCK_NAMES = new Map<string, string>([
  ["zahl", "Zahl"],
  ["number", "Zahl"],
  ["betrag", "Betrag"],
  ["amount", "Betrag"],
  ["datum", "Datum"],
  ["date", "Datum"],
  ["iban", "IBAN"],
  ["e-mail", "E-Mail"],
  ["email", "E-Mail"],
  ["mail", "E-Mail"],
  ["wort", "Wort"],
  ["word", "Wort"],
  ["irgendwas", "Irgendwas"],
  ["anything", "Irgendwas"],
  ["eins von", "Eins von"],
  ["einsvon", "Eins von"],
  ["oder", "Eins von"],
]);

const KINDS: [string[], string][] = [
  [["arztrechnung", "medical_invoice"], "Arztrechnung"],
  [["arztbericht", "arzt-unterlagen", "arztunterlagen", "befund", "medical_report"], "Arzt-Unterlagen"],
  [["rechnung", "invoice"], "Rechnung"],
  [["lohnabrechnung", "gehaltsabrechnung", "lohn", "gehalt", "payslip"], "Lohnabrechnung"],
  [["steuer", "tax"], "Steuer"],
  [["vertrag", "vollmacht", "contract"], "Vertrag & Vollmacht"],
  [["versicherung", "insurance"], "Versicherung"],
  [["bescheinigung", "zeugnis", "urkunde", "certificate"], "Bescheinigung"],
  [["fahrzeug", "auto", "kfz", "vehicle"], "Fahrzeug"],
  [["anleitung", "bedienungsanleitung", "handbuch", "manual"], "Anleitung"],
  [["sonstiges", "other"], "Sonstiges"],
];

const fold = (s: string) =>
  s.toLowerCase().replaceAll("ä", "ae").replaceAll("ö", "oe").replaceAll("ü", "ue").replaceAll("ß", "ss");

function day(v: string, end: boolean): string | null {
  const n = v.split(/[-./]/);
  const four = (s: string | undefined) => s !== undefined && /^\d{4}$/.test(s);
  let y: string, m: string | undefined, d: string | undefined;
  if (n.length === 1 && four(n[0])) [y] = n as [string];
  else if (n.length === 2 && four(n[0])) [y, m] = n as [string, string];
  else if (n.length === 2 && four(n[1])) [m, y] = n as [string, string];
  else if (n.length === 3 && four(n[0])) [y, m, d] = n as [string, string, string];
  else if (n.length === 3 && four(n[2])) [d, m, y] = n as [string, string, string];
  else return null;
  if ([m, d].some((x) => x !== undefined && !/^\d{1,2}$/.test(x))) return null;
  const mm = Number(m ?? (end ? 12 : 1));
  const dd = Number(d ?? (end ? 31 : 1));
  if (mm < 1 || mm > 12 || dd < 1 || dd > 31) return null;
  // Shown as people say it: "März 2025", "14.03.2025", "2025".
  if (d !== undefined) return `${String(dd).padStart(2, "0")}.${String(mm).padStart(2, "0")}.${y}`;
  if (m !== undefined) return `${MONTHS[mm - 1]} ${y}`;
  return y;
}

const MONTHS = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];

function money(v: string): string | null {
  const t = v.replace(/[€eE]+$/, "").trim();
  const n = Number(t.includes(",") ? t.replaceAll(".", "").replace(",", ".") : t);
  if (!Number.isFinite(n) || n < 0 || t === "") return null;
  return n.toLocaleString("de-DE", { style: "currency", currency: "EUR", maximumFractionDigits: n % 1 ? 2 : 0 });
}

function amount(v: string): string | null {
  const range = /^(>=|>|<=|<)?(.+)$/.exec(v.replaceAll(" ", ""))!;
  const [, op, rest] = range as unknown as [string, string | undefined, string];
  if (op) {
    const m = money(rest);
    return m && `Betrag ${op.startsWith(">") ? "ab" : "bis"} ${m}`;
  }
  const dash = rest.indexOf("-");
  if (dash > 0) {
    const a = money(rest.slice(0, dash));
    const b = money(rest.slice(dash + 1));
    return a && b && `Betrag ${a} bis ${b}`;
  }
  const m = money(rest);
  return m && `Betrag ${m}`;
}

function filterLabel(key: string, value: string, areas: { name: string }[]): string | null {
  const v = fold(value.trim());
  switch (fold(key)) {
    case "art":
    case "typ":
    case "kind": {
      const names = KINDS.filter(([n]) => n.some((x) => x.startsWith(v))).map(([, label]) => label);
      return names.length ? `Art: ${names.join(" oder ")}` : null;
    }
    case "bereich":
    case "area": {
      if (["keiner", "kein", "ohne", "none"].includes(v)) return "Ohne Bereich";
      const a = areas.find((x) => fold(x.name).startsWith(v));
      return `Bereich: ${a?.name ?? value}`;
    }
    case "von":
    case "absender":
    case "from":
      return `Von: ${value}`;
    case "ab":
    case "seit":
    case "nach":
    case "after": {
      const d = day(v, false);
      return d && `Ab ${d}`;
    }
    case "bis":
    case "vor":
    case "before": {
      const d = day(v, true);
      return d && `Bis ${d}`;
    }
    case "jahr":
    case "year": {
      const d = day(v, false);
      return d && `Im Jahr ${d}`;
    }
    case "betrag":
    case "summe":
    case "amount":
      return amount(v);
    default:
      return null;
  }
}

/** A term with known blocks, read aloud: „Kundennummer“ + Zahl. */
function patternLabel(text: string): string | null {
  const parts: string[] = [];
  let at = 0;
  let any = false;
  for (const m of text.matchAll(/\{([^{}:]+)(?::([^{}]*))?\}/g)) {
    const name = BLOCK_NAMES.get(fold(m[1]!.trim()));
    if (!name) continue;
    const before = text.slice(at, m.index).trim();
    if (before) parts.push(`„${before}“`);
    const arg = (m[2] ?? "").trim();
    parts.push(name === "Eins von" && arg ? arg.split("|").join(" oder ") : arg && name === "Zahl" ? `Zahl (${arg} Stellen)` : name);
    at = m.index + m[0].length;
    any = true;
  }
  if (!any) return null;
  const rest = text.slice(at).trim();
  if (rest) parts.push(`„${rest}“`);
  return parts.join(" + ");
}

/** The filters and patterns in the search text, as chips. Plain words are not chips. */
export function chips(input: string, areas: { name: string }[]): Chip[] {
  const out: Chip[] = [];
  for (const term of terms(input)) {
    const colon = term.text.indexOf(":");
    const key = term.text.slice(0, colon);
    const value = term.text.slice(colon + 1).replaceAll('"', "");
    if (colon > 0 && value && !/["{]/.test(key)) {
      const label = filterLabel(key, value, areas);
      if (label) {
        out.push({ term, label });
        continue;
      }
    }
    const pattern = patternLabel(term.text.replaceAll('"', ""));
    if (pattern) out.push({ term, label: `Muster: ${pattern}` });
    else if (term.text.length > 1 && term.text.startsWith("-")) out.push({ term, label: `Ohne „${term.text.slice(1)}“` });
  }
  return out;
}

/** The text without one term. */
export function without(input: string, term: Term): string {
  return (input.slice(0, term.from) + input.slice(term.to)).replace(/\s{2,}/g, " ").trim();
}

/** Adds a term at the end, with a space if needed. */
export function append(input: string, term: string): string {
  return input.trim() ? `${input.trimEnd()} ${term}` : term;
}

/**
 * Adds a block so it joins the words before it: `Kundennummer` + Zahl becomes
 * `"Kundennummer {Zahl}"`, and inside a phrase it goes before the closing quote.
 */
export function addBlock(input: string, block: string): string {
  const all = terms(input);
  const last = all[all.length - 1];
  if (!last || last.text.includes(":") || last.text.startsWith("-")) return append(input, block);
  const inner = last.text.replace(/^"|"$/g, "");
  return `${input.slice(0, last.from)}"${inner} ${block}"`;
}

/** The German word for a kind in the search text: medical_invoice → arztrechnung. */
export const kindWord = (kind: string) => KINDS.find(([names]) => names.includes(kind))?.[0][0] ?? kind;
