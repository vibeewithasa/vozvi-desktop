// @vitest-environment jsdom
import { strToU8, zipSync } from "fflate";
import { beforeAll, describe, expect, it } from "vitest";
import { ExtractError, MAX_FILE_BYTES, MAX_TEXT_BYTES, extractDocument, formatOf } from "./extract";
import { makeDocx, makePdf } from "./fixtures";

// PDF.js runs its worker code in this thread when it is already loaded.
beforeAll(async () => {
  Object.assign(globalThis, { pdfjsWorker: await import("pdfjs-dist/legacy/build/pdf.worker.mjs") });
});

const file = (name: string, bytes: Uint8Array | string) =>
  new File([typeof bytes === "string" ? bytes : (bytes as Uint8Array<ArrayBuffer>)], name);
const extract = (name: string, bytes: Uint8Array | string, signal = new AbortController().signal) =>
  extractDocument(file(name, bytes), signal);
const code = async (promise: Promise<unknown>) =>
  promise.then(() => "ok", (error: unknown) => (error instanceof ExtractError ? error.code : String(error)));

describe("document extraction", () => {
  it("reads PDF pages in order with page references", async () => {
    const result = await extract("cv.pdf", makePdf([["EXPERIENCE", "Built queues (Kafka)"], ["Education: Systems"]]));
    expect(result.format).toBe("pdf");
    expect(result.status).toBe("complete");
    expect(result.text).toContain("[Page 1]\nEXPERIENCE\nBuilt queues (Kafka)");
    expect(result.text.indexOf("Education: Systems")).toBeGreaterThan(result.text.indexOf("[Page 2]"));
  });

  it("identifies scanned, partial and corrupt PDFs", async () => {
    expect(await code(extract("scan.pdf", makePdf([[]])))).toBe("scanned");
    expect((await extract("mixed.pdf", makePdf([["Text page"], []]))).status).toBe("partial");
    expect(await code(extract("broken.pdf", "%PDF-1.7\nthis is not a document"))).toBe("corrupt");
    expect(await code(extract("fake.pdf", "plain text with a pdf name"))).toBe("unsupported");
  });

  it("reads DOCX headings, paragraphs, lists and tables", async () => {
    const result = await extract("cv.docx", makeDocx({
      heading: "Experience", item: "Led a migration", paragraphs: ["Años de práctica & <más>"],
      table: [["Skill", "Level"], ["Rust", "Advanced"]],
    }));
    expect(result.text).toBe("# Experience\nAños de práctica & <más>\n- Led a migration\nSkill | Level\nRust | Advanced");
    expect(result.status).toBe("complete");
  });

  it("rejects broken archives, foreign archives and DTDs", async () => {
    expect(await code(extract("broken.docx", new Uint8Array([0x50, 0x4b, 3, 4, 1, 2, 3])))).toBe("corrupt");
    expect(await code(extract("other.docx", zipSync({ "a.txt": strToU8("a") })))).toBe("unsupported");
    const bomb = '<!DOCTYPE x [<!ENTITY a "aaaa">]><x>&a;</x>';
    expect(await code(extract("dtd.docx", zipSync({ "word/document.xml": strToU8(bomb) })))).toBe("corrupt");
  });

  it("decodes text and Markdown, including legacy and wide encodings", async () => {
    expect((await extract("a.md", "# Título\r\n\r\n\r\n\r\n- uno")).text).toBe("# Título\n\n- uno");
    expect((await extract("a.txt", new Uint8Array([0x61, 0xf1, 0x6f]))).text).toBe("año");
    expect((await extract("a.txt", new Uint8Array([0xff, 0xfe, 0x68, 0, 0x69, 0]))).text).toBe("hi");
    expect((await extract("A.MARKDOWN", "x")).format).toBe("md");
    expect(formatOf("photo.png")).toBeNull();
  });

  it("enforces limits and reports empty, binary and cancelled input", async () => {
    expect(await code(extract("a.txt", "  \n "))).toBe("empty");
    expect(await code(extract("a.txt", new Uint8Array([1, 0, 2])))).toBe("unsupported");
    expect(await code(extract("a.png", "x"))).toBe("unsupported");
    expect(await code(extract("a.txt", new Uint8Array(MAX_FILE_BYTES + 1)))).toBe("tooLarge");
    const long = await extract("a.txt", "é".repeat(MAX_TEXT_BYTES));
    expect(long.status).toBe("partial");
    expect(new TextEncoder().encode(long.text).length).toBeLessThanOrEqual(MAX_TEXT_BYTES);
    const cancelled = new AbortController();
    cancelled.abort();
    expect(await code(extract("a.txt", "text", cancelled.signal))).toBe("cancelled");
  });
});
