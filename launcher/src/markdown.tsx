// A mod's README, drawn in the launcher: the Markdown the website renders on the mod's page (headings, paragraphs,
// lists, quotes, code, tables, emphasis and links), turned into Preact elements. Nothing is ever set as HTML: a raw
// tag shows as the text around it, an image as its alt text, and only an http(s) link becomes a link, opened through
// the host (the system browser), never in the launcher's window.

import type { ComponentChildren } from "preact";

export type Align = "left" | "center" | "right" | null;

export type Block =
  | { t: "heading"; level: number; text: string }
  | { t: "paragraph"; text: string }
  | { t: "code"; lang: string; text: string }
  | { t: "quote"; blocks: Block[] }
  | { t: "list"; ordered: boolean; start: number; items: Block[][] }
  | { t: "table"; align: Align[]; head: string[]; rows: string[][] }
  | { t: "rule" };

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([\w+-]*)/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const QUOTE = /^ {0,3}>\s?/;
const ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])\s+(.*)$/;
const DELIM = /^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?\s*$/;

function cells(line: string): string[] {
  let s = line.trim();
  if (s.startsWith("|")) s = s.slice(1);
  if (s.endsWith("|") && !s.endsWith("\\|")) s = s.slice(0, -1);
  return s.split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, "|"));
}

const starts = (line: string, next: string | undefined) =>
  FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line) || (line.includes("|") && next !== undefined && DELIM.test(next));

/** The README's blocks, in order. */
export function parseMarkdown(src: string): Block[] {
  return blocks(src.replace(/\r\n?/g, "\n").replace(/\t/g, "    ").split("\n"));
}

function blocks(lines: string[]): Block[] {
  const out: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i++;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      const close = new RegExp(`^ {0,3}${fence[1][0]}{${fence[1].length},}\\s*$`);
      const body: string[] = [];
      for (i++; i < lines.length && !close.test(lines[i]); i++) body.push(lines[i]);
      i++;
      out.push({ t: "code", lang: fence[2], text: body.join("\n") });
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      out.push({ t: "heading", level: heading[1].length, text: heading[2] });
      i++;
      continue;
    }
    if (RULE.test(line)) {
      out.push({ t: "rule" });
      i++;
      continue;
    }
    if (QUOTE.test(line)) {
      const body: string[] = [];
      for (; i < lines.length && lines[i].trim() && (QUOTE.test(lines[i]) || !starts(lines[i], lines[i + 1])); i++) body.push(lines[i].replace(QUOTE, ""));
      out.push({ t: "quote", blocks: blocks(body) });
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && DELIM.test(lines[i + 1])) {
      const head = cells(line);
      const align = cells(lines[i + 1]).map((c): Align => (c.startsWith(":") && c.endsWith(":") ? "center" : c.endsWith(":") ? "right" : c.startsWith(":") ? "left" : null));
      const rows: string[][] = [];
      for (i += 2; i < lines.length && lines[i].trim() && lines[i].includes("|"); i++) rows.push(cells(lines[i]));
      out.push({ t: "table", align, head, rows: rows.map((r) => head.map((_, k) => r[k] ?? "")) });
      continue;
    }
    const item = ITEM.exec(line);
    if (item) {
      const ordered = /\d/.test(item[2]);
      const items: Block[][] = [];
      while (i < lines.length) {
        const m = ITEM.exec(lines[i]);
        if (!m || /\d/.test(m[2]) !== ordered) break;
        const indent = m[1].length + m[2].length + 1;
        const body = [m[3]];
        // The item goes on while its lines are indented, or are a lazy continuation of its paragraph.
        for (i++; i < lines.length; i++) {
          const l = lines[i];
          if (!l.trim()) {
            if (i + 1 < lines.length && /^\s{2,}\S/.test(lines[i + 1])) body.push("");
            else break;
          } else if (/^\s{2,}/.test(l)) body.push(l.slice(Math.min(indent, l.length - l.trimStart().length)));
          else if (!starts(l, lines[i + 1]) && body[body.length - 1] !== "") body.push(l);
          else break;
        }
        items.push(blocks(body));
        if (i < lines.length && !lines[i].trim()) i++;
      }
      out.push({ t: "list", ordered, start: ordered ? parseInt(item[2], 10) : 1, items });
      continue;
    }
    const para: string[] = [];
    for (; i < lines.length && lines[i].trim() && (para.length === 0 || !starts(lines[i], lines[i + 1])); i++) para.push(lines[i].trim());
    out.push({ t: "paragraph", text: para.join("\n") });
  }
  return out;
}

const SAFE_URL = /^https?:\/\/[^\s<>"']+$/i;
/** A link the README may open: an absolute http(s) address, nothing else (no `javascript:`, no file, no relative path). */
export const safeUrl = (href: string): string | null => (SAFE_URL.test(href.trim()) ? href.trim() : null);

// One inline pattern per kind, tried together; the first that starts earliest wins.
const INLINE =
  /(`+)([\s\S]*?[^`])\1(?!`)|!\[([^\]]*)\]\(\s*<?([^)\s>]*)>?(?:\s+"[^"]*")?\s*\)|\[((?:[^\]\\]|\\.)+)\]\(\s*<?([^)\s>]*)>?(?:\s+"[^"]*")?\s*\)|<(https?:\/\/[^>\s]+)>|(https?:\/\/[^\s<]*[^\s<.,;:!?'")\]])|\*\*(?=\S)([\s\S]*?\S)\*\*|(?<![\w])__(?=\S)([\s\S]*?\S)__(?![\w])|~~(?=\S)([\s\S]*?\S)~~|\*(?=[^\s*])([\s\S]*?[^\s*])\*|(?<![\w])_(?=[^\s_])([\s\S]*?[^\s_])_(?![\w])|<\/?[a-zA-Z][^>]*>|(\\[\\`*_{}[\]()#+\-.!|~<>])|( {2,}|\\)\n/g;

export interface MarkdownOptions {
  /** Opens a link the README holds (checked by `safeUrl`). */
  onOpenUrl: (url: string) => void;
}

/** One paragraph's or cell's text, with its emphasis, code and links. */
export function inline(text: string, o: MarkdownOptions): ComponentChildren[] {
  const out: ComponentChildren[] = [];
  let last = 0;
  const re = new RegExp(INLINE.source, "g");
  for (let m = re.exec(text); m; m = re.exec(text)) {
    if (m.index > last) out.push(text.slice(last, m.index));
    last = m.index + m[0].length;
    const k = out.length;
    if (m[2] !== undefined) out.push(<code key={k}>{m[2].replace(/^ (.*) $/, "$1")}</code>);
    else if (m[4] !== undefined) {
      const url = safeUrl(m[4]);
      if (m[3]) out.push(url ? link(url, [m[3]], o, k) : m[3]);
    } else if (m[6] !== undefined) {
      const url = safeUrl(m[6]);
      const label = inline(m[5], o);
      out.push(url ? link(url, label, o, k) : <span key={k}>{label}</span>);
    } else if (m[7] !== undefined) out.push(link(m[7], [m[7]], o, k));
    else if (m[8] !== undefined) out.push(link(m[8], [m[8]], o, k));
    else if (m[9] !== undefined || m[10] !== undefined) out.push(<strong key={k}>{inline(m[9] ?? m[10], o)}</strong>);
    else if (m[11] !== undefined) out.push(<del key={k}>{inline(m[11], o)}</del>);
    else if (m[12] !== undefined || m[13] !== undefined) out.push(<em key={k}>{inline(m[12] ?? m[13], o)}</em>);
    else if (m[14] !== undefined) out.push(m[14].slice(1));
    else if (m[15] !== undefined) out.push(<br key={k} />);
    // A raw HTML tag: left out, its text stays.
  }
  if (last < text.length) out.push(text.slice(last));
  return out.map((c) => (typeof c === "string" ? c.replace(/\n/g, " ") : c));
}

function link(url: string, children: ComponentChildren, o: MarkdownOptions, key: number) {
  return (
    <a
      key={key}
      href={url}
      title={url}
      onClick={(e) => {
        e.preventDefault();
        o.onOpenUrl(url);
      }}
    >
      {children}
    </a>
  );
}

function Blocks({ list, o }: { list: Block[]; o: MarkdownOptions }) {
  return (
    <>
      {list.map((b, k) => {
        switch (b.t) {
          case "heading": {
            const H = `h${Math.min(b.level + 1, 6)}` as "h2";
            return <H key={k}>{inline(b.text, o)}</H>;
          }
          case "paragraph":
            return <p key={k}>{inline(b.text, o)}</p>;
          case "code":
            return (
              <pre key={k} data-lang={b.lang || undefined}>
                <code>{b.text}</code>
              </pre>
            );
          case "quote":
            return (
              <blockquote key={k}>
                <Blocks list={b.blocks} o={o} />
              </blockquote>
            );
          case "list": {
            const items = b.items.map((item, n) => (
              <li key={n}>
                {item.length === 1 && item[0].t === "paragraph" ? inline(item[0].text, o) : <Blocks list={item} o={o} />}
              </li>
            ));
            return b.ordered ? (
              <ol key={k} start={b.start !== 1 ? b.start : undefined}>
                {items}
              </ol>
            ) : (
              <ul key={k}>{items}</ul>
            );
          }
          case "table":
            return (
              <div key={k} className="readme-table">
                <table>
                  <thead>
                    <tr>
                      {b.head.map((c, n) => (
                        <th key={n} style={b.align[n] ? { textAlign: b.align[n]! } : undefined}>
                          {inline(c, o)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {b.rows.map((r, n) => (
                      <tr key={n}>
                        {r.map((c, j) => (
                          <td key={j} style={b.align[j] ? { textAlign: b.align[j]! } : undefined}>
                            {inline(c, o)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "rule":
            return <hr key={k} />;
        }
      })}
    </>
  );
}

/** The README as the page shows it. A first heading that only repeats the mod's name is left out: the page's header
 *  already says it. */
export function Markdown({ source, title, onOpenUrl, lang }: { source: string; title?: string; onOpenUrl: (url: string) => void; lang?: string }) {
  let list = parseMarkdown(source);
  const first = list[0];
  if (title && first?.t === "heading" && first.level === 1 && first.text.trim().toLowerCase() === title.trim().toLowerCase()) list = list.slice(1);
  return (
    <div className="readme" lang={lang} data-readme data-selectable>
      <Blocks list={list} o={{ onOpenUrl }} />
    </div>
  );
}
