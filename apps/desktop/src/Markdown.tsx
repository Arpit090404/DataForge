import type { Element, ElementContent, Root } from 'hast';
import { createContext, useContext, type ReactNode } from 'react';
import ReactMarkdown, { type Components } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from './components/ui/table';

function elements(node: Element, tag: string): Element[] {
  return node.children.filter((child): child is Element => child.type === 'element' && child.tagName === tag);
}

function textContent(node: ElementContent): string {
  if (node.type === 'text') return node.value;
  return node.type === 'element' ? node.children.map(textContent).join('') : '';
}

const numericValue = /^[+\-−]?\p{Sc}?\s*(?:(?:\d{1,3}(?:[,\u00a0\u202f]\d{3})+|\d+)(?:\.\d+)?|\.\d+)(?:[eE][+\-]?\d+)?\s*[%‰]?$/u;

function numericColumn(values: string[]) {
  const present = values.filter(value => !/^(?:|[-–—]|n\/?a|null)$/i.test(value));
  return present.length > 0 && present.every(value => {
    const number = value.startsWith('(') && value.endsWith(')') ? value.slice(1, -1) : value;
    return numericValue.test(number);
  });
}

function formatTable(table: Element) {
  const rows = elements(table, 'tbody').flatMap(section => elements(section, 'tr').map(row => elements(row, 'td')));
  for (const header of elements(table, 'thead').flatMap(section => elements(section, 'tr'))) {
    elements(header, 'th').forEach((cell, index) => {
      if (cell.properties.align || !numericColumn(rows.map(row => row[index] ? textContent(row[index]).trim() : ''))) return;
      cell.properties.align = 'right';
      for (const row of rows) {
        if (row[index]) row[index].properties.align = 'right';
      }
    });
  }
}

function citeText(value: string): ElementContent[] {
  const parts: ElementContent[] = [];
  let end = 0;
  for (const match of value.matchAll(/\[(EV-chat-[^\]\s]{1,80})\]/g)) {
    if (match.index > end) parts.push({ type: 'text', value: value.slice(end, match.index) });
    parts.push({
      type: 'element', tagName: 'span', properties: { dataChatCitation: match[1] },
      children: [{ type: 'text', value: match[0] }],
    });
    end = match.index + match[0].length;
  }
  if (end < value.length) parts.push({ type: 'text', value: value.slice(end) });
  return parts;
}

function formatMarkdown({ withCitations }: { withCitations: boolean }) {
  return (tree: Root) => {
    function visit(parent: Root | Element) {
      for (const node of parent.children) {
        if (node.type !== 'element' || ['a', 'code', 'pre'].includes(node.tagName)) continue;
        if (node.tagName === 'table') formatTable(node);
        if (node.tagName === 'li') {
          // The HTML renderer adds its own newlines around nested lists.
          node.children = node.children.filter(child =>
            child.type !== 'text' || child.value !== '\n' || child.position);
        }
        visit(node);
      }
      if (withCitations && parent.type === 'element') {
        parent.children = parent.children.flatMap(child => child.type === 'text' ? citeText(child.value) : [child]);
      }
    }
    visit(tree);
  };
}

const Citation = createContext<((id: string) => ReactNode) | undefined>(undefined);

const markdownComponents: Components = {
  a: ({ href, children }) => href
    ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a>
    : <>{children}</>,
  // Model-authored images must not fetch remote or local resources on render.
  img: ({ alt }) => alt ? <span>{alt}</span> : null,
  pre: ({ children }) => <pre tabIndex={0} aria-label="Code block">{children}</pre>,
  table: ({ children }) => <div className="markdown-table-scroll" role="region" aria-label="Markdown table" tabIndex={0}>
    <Table>{children}</Table>
  </div>,
  thead: ({ children }) => <TableHeader>{children}</TableHeader>,
  tbody: ({ children }) => <TableBody>{children}</TableBody>,
  tr: ({ children }) => <TableRow>{children}</TableRow>,
  th: ({ style, children }) => <TableHead scope="col" style={style} data-numeric={style?.textAlign === 'right' || undefined}>{children}</TableHead>,
  td: ({ style, children }) => <TableCell style={style} data-numeric={style?.textAlign === 'right' || undefined}>{children}</TableCell>,
  span: function CitationSpan({ node, children }) {
    const citation = useContext(Citation);
    const id = node?.properties.dataChatCitation;
    return <span>{citation && typeof id === 'string' ? citation(id) : children}</span>;
  },
};

export function Markdown({ text, citation }: { text: string; citation?: (id: string) => ReactNode }) {
  return <Citation.Provider value={citation}><div className="notebook-markdown">
    {text.trim() ? <ReactMarkdown
      remarkPlugins={[remarkGfm]}
      rehypePlugins={[[formatMarkdown, { withCitations: Boolean(citation) }]]}
      components={markdownComponents}
      urlTransform={url => /^(https?:\/\/|mailto:)/i.test(url) ? url : undefined}
    >{text}</ReactMarkdown> : <p className="notebook-muted">Empty Markdown block</p>}
  </div></Citation.Provider>;
}
