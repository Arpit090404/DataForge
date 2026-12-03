export type AuditContext = { cell_id: string; reason: string };
export type AuditCell = { cell_id: string; notebook_id: string; role: 'target' | 'context'; reason: string | null };
export type AuditStatus = 'draft' | 'ready' | 'running' | 'cancel_requested' | 'completed' | 'failed' | 'cancelled' | 'interrupted';
export type AuditRun = {
  id: string; investigation_id: string; objective: string; status: AuditStatus;
  created_at: string; confirmed_at: string | null; cells: AuditCell[];
  freshness: string; freshness_reasons: string[];
};
export type AuditOutcome = 'failed' | 'inconclusive' | 'passed';
export type AuditFinding = {
  rule: string; rule_version: number; outcome: AuditOutcome;
  parameters: Record<string, unknown>; observation: Record<string, unknown>;
  evidence: Record<string, unknown> & { cell_id?: string };
  limitations: string[];
};
export type AuditReport = {
  version: number; audit_id: string; package_version: number; package_hash: string;
  finished_at: string; findings: AuditFinding[];
};
export type AuditPackage = {
  version: number; cells: (AuditCell & {
    kind: string; language: string | null; content_hash: string | null; saved_revision: string | null;
    execution_id: string | null; execution: Record<string, unknown> | null;
    sources: Record<string, unknown>[]; limitations: string[];
  })[];
  excluded_cell_ids: string[]; evidence: Record<string, unknown>[];
};

export function groupAuditFindings(findings: AuditFinding[]): Record<AuditOutcome, AuditFinding[]> {
  const groups: Record<AuditOutcome, AuditFinding[]> = { failed: [], inconclusive: [], passed: [] };
  for (const finding of findings) groups[finding.outcome].push(finding);
  return groups;
}
export type AuditBlock = { id: string; kind: 'code' | 'markdown' | 'result'; content: string };

export function toggleAuditMark(ids: string[], id: string): string[] {
  return ids.includes(id) ? ids.filter(item => item !== id) : [...ids, id];
}

export function orderedAuditTargets(blocks: AuditBlock[], ids: string[]): string[] {
  const selected = new Set(ids);
  return blocks.filter(block => selected.has(block.id)).map(block => block.id);
}
