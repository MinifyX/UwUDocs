import { describe, expect, it } from "vitest";
import { decodeText, enhancedText, viewKind } from "./kind";

const k = (content_type: string, filename = "x.bin") => viewKind({ content_type, filename });

describe("viewKind", () => {
  it("reads the type first, then the name", () => {
    expect(k("application/pdf")).toBe("pdf");
    expect(k("image/jpeg")).toBe("image");
    expect(k("message/rfc822")).toBe("mail");
    expect(k("application/octet-stream", "Brief.EML")).toBe("mail");
    expect(k("application/vnd.openxmlformats-officedocument.wordprocessingml.document")).toBe("office");
    expect(k("application/octet-stream", "angebot.docx")).toBe("office");
    expect(k("text/csv")).toBe("office");
    expect(k("text/plain; charset=utf-8")).toBe("text");
    // What the browser cannot show itself, whatever it is, the server turns into a PDF.
    for (const [type, name] of [["image/heic", "a.heic"], ["image/tiff", "a.tif"], ["image/svg+xml", "a.svg"], ["application/zip", "a.zip"], ["text/html", "a.html"], ["", "ohne-endung"]] as const)
      expect(k(type, name)).toBe("office");
    expect(viewKind({ content_type: "application/zip", filename: "ct.zip", dicom: true })).toBe("office");
  });
});

describe("decodeText", () => {
  it("reads UTF-8, UTF-16 and what old Windows programs write", () => {
    expect(decodeText(new TextEncoder().encode("Grüße"))).toBe("Grüße");
    expect(decodeText(new Uint8Array([0x47, 0x72, 0xfc, 0xdf, 0x65, 0x20, 0x80]))).toBe("Grüße €");
    expect(decodeText(new Uint8Array([0xff, 0xfe, 0x68, 0, 0x69, 0]))).toBe("hi");
  });
});

describe("enhancedText", () => {
  it("says what was done to which page", () => {
    expect(enhancedText({ enhanced: [1, 2] })).toBe("Seiten 1, 2 aufgebessert, das Original liegt im Papierkorb.");
    expect(enhancedText({ enhanced: [3], lightened: [], streaks: [3] })).toBe("Seite 3: Scanner-Streifen entfernt, das Original liegt im Papierkorb.");
    expect(enhancedText({ enhanced: [2], lightened: [], straightened: [2], removed: [3, 5] })).toBe(
      "Seite 2 gerade gerückt; Seiten 3, 5 vom Original weggelassen, das Original liegt im Papierkorb.",
    );
    expect(enhancedText({ enhanced: [1], lightened: [1], straightened: [1], streaks: [1] })).toBe(
      "Seite 1: gerade gerückt, Scanner-Streifen entfernt und aufgebessert, das Original liegt im Papierkorb.",
    );
    expect(enhancedText({ enhanced: [1, 2, 4], lightened: [1, 2], streaks: [2, 4] })).toBe(
      "Seite 1 aufgebessert; Seite 2: Scanner-Streifen entfernt und aufgebessert; Seite 4: Scanner-Streifen entfernt, das Original liegt im Papierkorb.",
    );
  });
});
