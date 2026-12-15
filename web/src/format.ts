import type { Fields } from "./api";
// Amounts and dates between the server's form (cents, YYYY-MM-DD) and what people type.

/** 123456 → "1.234,56 €". */
export const euro = (cents: number) =>
  (cents / 100).toLocaleString("de-DE", { style: "currency", currency: "EUR" });

/** "1.234,56" or "1234.56" or "12" → cents; "" → null; anything else → undefined (invalid). */
export function parseEuro(text: string): number | null | undefined {
  const t = text.replace(/\s|€|EUR/gi, "");
  if (!t) return null;
  const m = /^(\d{1,3}(?:\.\d{3})+|\d+)(?:,(\d{1,2}))?$/.exec(t) ?? /^(\d+)(?:\.(\d{1,2}))?$/.exec(t);
  if (!m) return undefined;
  return Number(m[1]!.replaceAll(".", "")) * 100 + Number((m[2] ?? "").padEnd(2, "0"));
}

/** Cents → the text the field shows. */
export const euroInput = (cents: number | null) =>
  cents === null ? "" : (cents / 100).toLocaleString("de-DE", { minimumFractionDigits: 2, useGrouping: false });

/** "2026-12-14" → "14.12.2026". */
export const isoToDe = (iso: string) => iso.split("-").reverse().join(".");

/** Fresh fields from the server, with the ones the person already changed kept. */
export function keepTouched(server: Fields, current: Fields | null, touched: Set<keyof Fields>): Fields {
  if (!current) return server;
  const out = { ...server };
  for (const k of touched) (out as Record<string, unknown>)[k] = current[k];
  return out;
}

/** The code UwUMail takes to file mails here: `uwudocs1:` + base64url (no padding) of the JSON. */
export function pairingCode(c: { url: string; key: string; token: string; intake: string }) {
  const json = new TextEncoder().encode(JSON.stringify({ url: c.url, key: c.key, token: c.token, intake: c.intake }));
  // A few hundred bytes: spreading into fromCharCode is safe at this size.
  const b64 = btoa(String.fromCharCode(...json));
  return `uwudocs1:${b64.replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "")}`;
}
