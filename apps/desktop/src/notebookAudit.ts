export type AuditContext = { cell_id: string; reason: string };
export type AuditCell = { cell_id: string; notebook_id: string; role: 'target' | 'context'; reason: string | null };
export type AuditRun = { id: string; investigation_id: string; objective: string; status: string; cells: AuditCell[]; freshness: string; freshness_reasons: string[] };
export type AuditBlock = { id: string; kind: 'code' | 'markdown' | 'result'; content: string };

export function toggleAuditMark(ids: string[], id: string): string[] {
  return ids.includes(id) ? ids.filter(item => item !== id) : [...ids, id];
}

export function orderedAuditTargets(blocks: AuditBlock[], ids: string[]): string[] {
  const selected = new Set(ids);
  return blocks.filter(block => selected.has(block.id)).map(block => block.id);
}
