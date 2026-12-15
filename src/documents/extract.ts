// Local text extraction. Files are read from the user's explicit selection and never leave the
// WebView; only the extracted text is handed to native code for encrypted storage.
import { unzipSync } from "fflate";

export const MAX_FILE_BYTES = 10 * 1024 * 1024;
export const MAX_TEXT_BYTES = 256 * 1024;
export const MAX_PAGES = 100;
export const MAX_XML_BYTES = 30 * 1024 * 1024;
const PDF_TIMEOUT_MS = 45_000;
const WORD = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

export type DocumentFormat = "pdf" | "docx" | "txt" | "md";
export type Extracted = { format: DocumentFormat; text: string; status: "complete" | "partial" };
export type ExtractCode = "unsupported" | "corrupt" | "encrypted" | "scanned" | "empty" | "tooLarge" | "timeout" | "cancelled";
export class ExtractError extends Error {
  constructor(readonly code: ExtractCode) {
    super(code);
  }
}

type Progress = (done: number, total: number) => void;
type Body = { text: string; partial: boolean };

export function formatOf(name: string): DocumentFormat | null {
  const extension = name.toLowerCase().split(".").pop();
  if (extension === "markdown") return "md";
  return extension === "pdf" || extension === "docx" || extension === "txt" || extension === "md" ? extension : null;
}

const readBytes = (file: Blob) => new Promise<Uint8Array>((resolve, reject) => {
  const reader = new FileReader();
  reader.onload = () => resolve(new Uint8Array(reader.result as ArrayBuffer));
  reader.onerror = () => reject(new ExtractError("corrupt"));
  reader.readAsArrayBuffer(file);
});

const startsWith = (bytes: Uint8Array, signature: number[]) => signature.every((value, index) => bytes[index] === value);

async function loadPdfjs() {
  const [library, worker] = await Promise.all([
    import("pdfjs-dist/legacy/build/pdf.mjs"),
    import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url"),
  ]);
  library.GlobalWorkerOptions.workerSrc = worker.default;
  return library;
}

async function pdf(bytes: Uint8Array, signal: AbortSignal, progress: Progress): Promise<Body> {
  const library = await loadPdfjs();
  const task = library.getDocument({ data: bytes, disableFontFace: true, useSystemFonts: false, verbosity: 0 });
  let expired = false;
  const stop = () => void task.destroy();
  const timer = setTimeout(() => { expired = true; stop(); }, PDF_TIMEOUT_MS);
  signal.addEventListener("abort", stop, { once: true });
  try {
    const document = await task.promise;
    const total = Math.min(document.numPages, MAX_PAGES);
    const pages: string[] = [];
    let blank = 0;
    for (let number = 1; number <= total; number += 1) {
      if (signal.aborted) throw new ExtractError("cancelled");
      const page = await document.getPage(number);
      const { items } = await page.getTextContent();
      let text = "";
      let lastY: number | null = null;
      for (const item of items) {
        if (!("str" in item)) continue;
        const y = item.transform[5] as number;
        // A vertical gap taller than a line and a half separates paragraphs.
        if (item.str.trim() && lastY !== null && lastY - y > (item.height || 10) * 1.7) text += "\n";
        text += item.str;
        if (item.hasEOL) text += "\n";
        if (item.str.trim()) lastY = y;
      }
      if (!/[\p{L}\p{N}]/u.test(text)) blank += 1;
      else pages.push(document.numPages > 1 ? `[Page ${number}]\n${text}` : text);
      progress(number, total);
    }
    // No text layer on any page: an image-only (scanned) document.
    if (!pages.length) throw new ExtractError("scanned");
    return { text: pages.join("\n\n"), partial: blank > 0 || document.numPages > total };
  } catch (error) {
    if (signal.aborted) throw new ExtractError("cancelled");
    if (expired) throw new ExtractError("timeout");
    if (error instanceof ExtractError) throw error;
    throw new ExtractError((error as Error)?.name === "PasswordException" ? "encrypted" : "corrupt");
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", stop);
    void task.destroy();
  }
}

/** Descendants with one tag name, without entering nested tables. */
function own(element: Element, name: string, found: Element[] = []) {
  for (const child of element.children) {
    if (child.localName === name) found.push(child);
    else if (child.localName !== "tbl") own(child, name, found);
  }
  return found;
}

function blocks(node: Element, lines: string[]) {
  for (const child of node.children) {
    if (child.localName === "p") paragraph(child, lines);
    else if (child.localName === "tbl") {
      for (const row of own(child, "tr")) {
        const cells = own(row, "tc").map((cell) => {
          const content: string[] = [];
          blocks(cell, content);
          return content.filter(Boolean).join(" / ");
        });
        lines.push(cells.join(" | "));
      }
      lines.push("");
    } else if (child.localName !== "Fallback") blocks(child, lines);
  }
}

function paragraph(element: Element, lines: string[]) {
  let text = "";
  const boxes: Element[] = [];
  const walk = (node: Element) => {
    for (const child of node.children) {
      const name = child.localName;
      if (name === "t") text += child.textContent ?? "";
      else if (name === "tab") text += " ";
      else if (name === "br" || name === "cr") text += "\n";
      else if (name === "txbxContent") boxes.push(child);
      // Fallback repeats the text of the preferred drawing; pPr holds tab stops, not tabs.
      else if (name !== "Fallback" && name !== "pPr") walk(child);
    }
  };
  walk(element);
  const style = element.getElementsByTagNameNS(WORD, "pStyle")[0]?.getAttributeNS(WORD, "val") ?? "";
  const heading = style.match(/^(?:heading|t[ií]?tulo|title|encabezado)\s?(\d)?/i);
  const prefix = !text.trim() ? ""
    : heading ? `${"#".repeat(Number(heading[1] ?? 1) || 1)} `
    : element.getElementsByTagNameNS(WORD, "numPr").length ? "- " : "";
  lines.push(prefix + text.trim());
  boxes.forEach((box) => blocks(box, lines));
}

function docx(bytes: Uint8Array): Body {
  let xml: Uint8Array | undefined;
  try {
    xml = unzipSync(bytes, {
      filter: (entry) => {
        if (entry.name !== "word/document.xml") return false;
        if (entry.originalSize > MAX_XML_BYTES) throw new ExtractError("tooLarge");
        return true;
      },
    })["word/document.xml"];
  } catch (error) {
    throw error instanceof ExtractError ? error : new ExtractError("corrupt");
  }
  if (!xml) throw new ExtractError("unsupported");
  const source = new TextDecoder().decode(xml);
  // Word never writes a DTD; refusing it rules out entity expansion.
  if (source.includes("<!DOCTYPE")) throw new ExtractError("corrupt");
  const parsed = new DOMParser().parseFromString(source, "application/xml");
  const body = parsed.getElementsByTagNameNS(WORD, "body")[0];
  if (!body || parsed.getElementsByTagName("parsererror").length) throw new ExtractError("corrupt");
  const lines: string[] = [];
  blocks(body, lines);
  return { text: lines.join("\n"), partial: false };
}

function plain(bytes: Uint8Array): Body {
  const wide = startsWith(bytes, [0xff, 0xfe]) ? "utf-16le" : startsWith(bytes, [0xfe, 0xff]) ? "utf-16be" : null;
  if (wide) return { text: new TextDecoder(wide).decode(bytes), partial: false };
  if (bytes.includes(0)) throw new ExtractError("unsupported");
  try {
    return { text: new TextDecoder("utf-8", { fatal: true }).decode(bytes), partial: false };
  } catch {
    return { text: new TextDecoder("windows-1252").decode(bytes), partial: false };
  }
}

export async function extractDocument(file: File, signal: AbortSignal, progress: Progress = () => {}): Promise<Extracted> {
  const format = formatOf(file.name);
  if (!format) throw new ExtractError("unsupported");
  if (file.size > MAX_FILE_BYTES) throw new ExtractError("tooLarge");
  const bytes = await readBytes(file);
  if (signal.aborted) throw new ExtractError("cancelled");
  // The content has to match the extension.
  const header = new TextDecoder("latin1").decode(bytes.subarray(0, 1024));
  if (format === "pdf" && !header.includes("%PDF-")) throw new ExtractError("unsupported");
  if (format === "docx" && !startsWith(bytes, [0x50, 0x4b])) throw new ExtractError("unsupported");
  const body = format === "pdf" ? await pdf(bytes, signal, progress) : format === "docx" ? docx(bytes) : plain(bytes);
  const clean = body.text
    .replace(/\r\n?/g, "\n")
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  if (!clean) throw new ExtractError("empty");
  const { read } = new TextEncoder().encodeInto(clean, new Uint8Array(MAX_TEXT_BYTES));
  return {
    format,
    text: clean.slice(0, read),
    status: body.partial || read < clean.length ? "partial" : "complete",
  };
}
