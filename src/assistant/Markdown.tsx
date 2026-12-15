import { Fragment, type ReactNode } from "react";

/**
 * Renders the small Markdown subset that answers use: paragraphs, bullet and numbered lists,
 * headings, fenced code, `code`, **bold** and *italic*. Everything is built as React elements, so
 * text is always escaped; links, images and HTML are shown as plain text and never become active.
 */
const INLINE = /(`[^`\n]+`)|(\*\*[^*\n]+\*\*)|(\*[^*\s][^*\n]*\*)/gu;

function inline(text: string): ReactNode[] {
  const nodes: ReactNode[] = [];
  let last = 0;
  for (const match of text.matchAll(INLINE)) {
    if (match.index > last) nodes.push(text.slice(last, match.index));
    const [token] = match;
    if (match[1]) nodes.push(<code key={match.index}>{token.slice(1, -1)}</code>);
    else if (match[2]) nodes.push(<strong key={match.index}>{token.slice(2, -2)}</strong>);
    else nodes.push(<em key={match.index}>{token.slice(1, -1)}</em>);
    last = match.index + token.length;
  }
  if (last < text.length) nodes.push(text.slice(last));
  return nodes;
}

type Block =
  | { kind: "code"; lines: string[] }
  | { kind: "list"; ordered: boolean; items: string[] }
  | { kind: "heading"; text: string }
  | { kind: "text"; lines: string[] };

const BULLET = /^\s*[-*•]\s+(.+)$/u;
const NUMBERED = /^\s*\d+[.)]\s+(.+)$/u;

export function parseBlocks(source: string): Block[] {
  const blocks: Block[] = [];
  let code: string[] | null = null;
  for (const line of source.split("\n")) {
    if (/^\s*```/u.test(line)) {
      if (code) { blocks.push({ kind: "code", lines: code }); code = null; }
      else code = [];
      continue;
    }
    if (code) { code.push(line); continue; }
    const last = blocks[blocks.length - 1];
    const bullet = BULLET.exec(line);
    const numbered = NUMBERED.exec(line);
    const heading = /^#{1,4}\s+(.+)$/u.exec(line);
    if (heading) blocks.push({ kind: "heading", text: heading[1] });
    else if (bullet || numbered) {
      const ordered = Boolean(numbered);
      const item = (bullet ?? numbered)![1];
      if (last?.kind === "list" && last.ordered === ordered) last.items.push(item);
      else blocks.push({ kind: "list", ordered, items: [item] });
    } else if (!line.trim()) {
      if (last?.kind === "text" && last.lines.length) blocks.push({ kind: "text", lines: [] });
    } else if (last?.kind === "text") last.lines.push(line);
    else blocks.push({ kind: "text", lines: [line] });
  }
  // A fence that is still open (the answer is streaming) shows what has arrived so far.
  if (code) blocks.push({ kind: "code", lines: code });
  return blocks.filter((block) => block.kind !== "text" || block.lines.length);
}

export function Markdown({ text }: { text: string }) {
  return (
    <div className="answer-content">
      {parseBlocks(text).map((block, index) => {
        switch (block.kind) {
          case "code":
            return <pre key={index} tabIndex={0}><code>{block.lines.join("\n")}</code></pre>;
          case "heading":
            return <p key={index} className="answer-heading">{inline(block.text)}</p>;
          case "list": {
            const List = block.ordered ? "ol" : "ul";
            return <List key={index}>{block.items.map((item, at) => <li key={at}>{inline(item)}</li>)}</List>;
          }
          default:
            return (
              <p className="answer-text" key={index}>
                {block.lines.map((line, at) => <Fragment key={at}>{at > 0 && "\n"}{inline(line)}</Fragment>)}
              </p>
            );
        }
      })}
    </div>
  );
}
