import { expect, test } from "vitest";
import { euroInput, isoToDe, parseEuro } from "./format";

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
