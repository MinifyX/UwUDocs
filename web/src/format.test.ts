import { expect, test } from "vitest";
import { euroInput, isoToDe, keepTouched, pairingCode, parseEuro } from "./format";

test("parseEuro reads German and plain amounts", () => {
  expect(parseEuro("1.234,56 €")).toBe(123456);
  expect(parseEuro("12,5")).toBe(1250);
  expect(parseEuro("12")).toBe(1200);
  expect(parseEuro("12.34")).toBe(1234);
  expect(parseEuro(" ")).toBeNull();
  expect(parseEuro("12,345")).toBeUndefined();
  expect(parseEuro("abc")).toBeUndefined();
  expect(parseEuro(euroInput(98765))).toBe(98765);
});

test("isoToDe", () => {
  expect(isoToDe("2026-12-14")).toBe("14.12.2026");
});

test("keepTouched keeps what the person changed", () => {
  const empty = {
    kind: null,
    title: null,
    sender: null,
    doctor: null,
    date: null,
    due: null,
    total_cents: null,
    iban: null,
    invoice_number: null,
  };
  const server = { ...empty, title: "Rechnung", sender: "Praxis" };
  expect(keepTouched(server, null, new Set())).toBe(server);
  const mine = { ...empty, title: "Meine" };
  expect(keepTouched(server, mine, new Set(["title"] as const))).toEqual({ ...server, title: "Meine" });
});

test("pairingCode is uwudocs1: + base64url JSON without padding", () => {
  const c = { url: "https://docs.example.com", key: "ab".repeat(32), token: "t~ö?>", intake: "cd".repeat(32) };
  const code = pairingCode(c);
  expect(code.startsWith("uwudocs1:")).toBe(true);
  const body = code.slice("uwudocs1:".length);
  expect(body).toMatch(/^[A-Za-z0-9_-]+$/);
  const bytes = Uint8Array.from(atob(body.replaceAll("-", "+").replaceAll("_", "/")), (ch) => ch.charCodeAt(0));
  expect(JSON.parse(new TextDecoder().decode(bytes))).toEqual(c);
});
