import type { ReactNode } from 'react';

export type DatasetMention = { id: string; label: string; token: string; start: number; end: number };
type Segment = { display: string; raw: string; start: number; end: number; mention?: DatasetMention };
const tokenPattern = /@\{dataset:([0-9a-f-]{36})\|([0-9a-f]{2,510})\}/g;
const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

function hexEncode(label: string) {
  return [...new TextEncoder().encode(label)].map(byte => byte.toString(16).padStart(2, '0')).join('');
}

function hexDecode(value: string) {
  try {
    const bytes = value.match(/../g)?.map(pair => Number.parseInt(pair, 16)) ?? [];
    const label = new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array(bytes));
    return label && !/[\u0000-\u001f\u007f]/.test(label) ? label : null;
  } catch { return null; }
}

export function mentionToken(id: string, label: string) {
  if (!uuidPattern.test(id) || !label || new TextEncoder().encode(label).length > 255 || /[\u0000-\u001f\u007f]/.test(label)) {
    throw Error('Invalid dataset mention');
  }
  return `@{dataset:${id}|${hexEncode(label)}}`;
}

export function mentionSegments(canonical: string): Segment[] {
  const segments: Segment[] = [];
  let source = 0;
  let display = 0;
  for (const match of canonical.matchAll(tokenPattern)) {
    const offset = match.index ?? 0;
    const label = hexDecode(match[2]);
    if (!label) continue;
    if (offset > source) {
      const raw = canonical.slice(source, offset);
      segments.push({ raw, display: raw, start: display, end: display + raw.length });
      display += raw.length;
    }
    const raw = match[0];
    const visible = `@${label}`;
    const mention = { id: match[1], label, token: raw, start: display, end: display + visible.length };
    segments.push({ raw, display: visible, start: display, end: display + visible.length, mention });
    display += visible.length;
    source = offset + raw.length;
  }
  if (source < canonical.length) {
    const raw = canonical.slice(source);
    segments.push({ raw, display: raw, start: display, end: display + raw.length });
  }
  return segments;
}

export function visibleMentionText(canonical: string) {
  return mentionSegments(canonical).map(segment => segment.display).join('');
}

export function datasetMentions(canonical: string) {
  return mentionSegments(canonical).flatMap(segment => segment.mention ? [segment.mention] : []);
}

function replaceRange(canonical: string, start: number, end: number, inserted: string, insertedToken?: string) {
  const old = visibleMentionText(canonical);
  const next = old.slice(0, start) + inserted + old.slice(end);
  const delta = inserted.length - (end - start);
  const surviving = datasetMentions(canonical).filter(item =>
    (item.end <= start || item.start >= end) && !(start === end && item.start < start && start < item.end))
    .map(item => ({ ...item, start: item.start >= end ? item.start + delta : item.start,
      end: item.start >= end ? item.end + delta : item.end }));
  if (insertedToken) surviving.push({ id: '', label: inserted.slice(1), token: insertedToken,
    start, end: start + inserted.length });
  surviving.sort((left, right) => left.start - right.start);
  let result = '';
  let position = 0;
  for (const item of surviving) {
    result += next.slice(position, item.start) + item.token;
    position = item.end;
  }
  return result + next.slice(position);
}

export function reconcileMentionDraft(canonical: string, changedVisible: string) {
  const old = visibleMentionText(canonical);
  if (old === changedVisible) return canonical;
  let start = 0;
  while (start < old.length && start < changedVisible.length && old[start] === changedVisible[start]) start++;
  let suffix = 0;
  while (suffix < old.length - start && suffix < changedVisible.length - start &&
    old[old.length - 1 - suffix] === changedVisible[changedVisible.length - 1 - suffix]) suffix++;
  return replaceRange(canonical, start, old.length - suffix, changedVisible.slice(start, changedVisible.length - suffix));
}

export function insertDatasetMention(canonical: string, start: number, end: number, id: string, label: string) {
  const visible = `@${label}`;
  return replaceRange(canonical, start, end, visible, mentionToken(id, label));
}

export function MentionText({ text, missingIds = [] }: { text: string; missingIds?: string[] }) {
  return <>{mentionSegments(text).map((segment, index): ReactNode => segment.mention
    ? <span key={index} className="chat-inline-mention" data-resource-id={segment.mention.id}
        data-missing={missingIds.includes(segment.mention.id) || undefined} title={missingIds.includes(segment.mention.id)
          ? 'Mentioned dataset is no longer registered' : `Dataset · ${segment.mention.id}`}>
        {segment.display}</span>
    : segment.display)}</>;
}
