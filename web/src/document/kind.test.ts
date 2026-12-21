import { describe, expect, it } from "vitest";
import { enhancedText, viewKind } from "./kind";

const k = (content_type: string, filename = "x.bin") => viewKind({ content_type, filename });

describe("viewKind", () => {
  it("reads the type first, then the name", () => {
    expect(k("application/pdf")).toBe("pdf");
    expect(k("image/heic")).toBe("image");
    expect(k("message/rfc822")).toBe("mail");
    expect(k("application/octet-stream", "Brief.EML")).toBe("mail");
    expect(k("application/vnd.openxmlformats-officedocument.wordprocessingml.document")).toBe("office");
    expect(k("application/octet-stream", "angebot.docx")).toBe("office");
    expect(k("text/csv")).toBe("office");
    expect(k("text/plain; charset=utf-8")).toBe("text");
    expect(k("application/zip", "a.zip")).toBe("other");
    expect(viewKind({ content_type: "application/zip", filename: "ct.zip", dicom: true })).toBe("office");
  });
});

describe("enhancedText", () => {
  it("says what was done to which page", () => {
    expect(enhancedText({ enhanced: [1, 2] })).toBe("Seiten 1, 2 aufgebessert, das Original liegt im Papierkorb.");
    expect(enhancedText({ enhanced: [3], lightened: [], streaks: [3] })).toBe("Seite 3: Scanner-Streifen entfernt, das Original liegt im Papierkorb.");
    expect(enhancedText({ enhanced: [1, 2, 4], lightened: [1, 2], streaks: [2, 4] })).toBe(
      "Seite 1 aufgebessert; Seite 2: Scanner-Streifen entfernt und aufgebessert; Seite 4: Scanner-Streifen entfernt, das Original liegt im Papierkorb.",
    );
  });
});
