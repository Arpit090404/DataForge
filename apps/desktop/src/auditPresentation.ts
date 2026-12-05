import { groupAuditFindings } from './notebookAudit';
import type { AdvisoryAttempt, AdvisoryFinding, AuditFinding, AuditPackage, AuditReport } from './notebookAudit';

export function auditTitle(objective: string) {
  return objective.replace(/\p{L}/u, letter => letter.toLocaleUpperCase());
}

export function presentAdvisory(attempt: AdvisoryAttempt | null) {
  const unique = new Map<string, AdvisoryFinding>();
  const normalize = (text: string) => text.trim().replace(/\s+/g, ' ').toLowerCase().replace(/[.!?]+$/, '');
  for (const finding of attempt?.publication?.advisory.findings ?? []) {
    const key = JSON.stringify([finding.statement, finding.explanation, finding.suggested_correction ?? ''].map(normalize));
    const previous = unique.get(key) ?? finding;
    unique.set(key, { ...previous, evidence_ids: [...new Set([...previous.evidence_ids, ...finding.evidence_ids])],
      limitations: [...new Set([...previous.limitations, ...finding.limitations])] });
  }
  const findings = [...unique.values()];
  const headline = `${findings.length} advisory ${findings.length === 1 ? 'finding' : 'findings'}`;
  const stale = attempt?.status === 'outdated' || (attempt?.status === 'completed' && attempt.outdated);
  const status = stale ? 'outdated' : attempt?.status ?? 'pending';
  const messages: Record<typeof status, [string, string]> = {
    pending: ['Pending', 'No AI review has been saved for this audit.'],
    running: ['Running', 'The AI review is in progress. Findings appear after it completes.'],
    cancel_requested: ['Cancelling', 'Cancellation has been requested.'],
    failed: ['Failed', 'The AI review failed before it could publish findings. The local checks remain available.'],
    cancelled: ['Cancelled', 'The AI review was cancelled before publication.'],
    interrupted: ['Interrupted', 'The AI review was interrupted before publication.'],
    completed: ['Completed', findings.length ? headline : 'The AI review recorded no advisory findings.'],
    outdated: ['Outdated', attempt?.publication ? 'These findings refer to an earlier saved scope.' :
      'The audit scope changed before the AI review could publish.'],
  };
  const [label, message] = messages[status];
  return { findings, headline, status, label, message };
}

export function resolveAdvisoryEvidence(
  publication: NonNullable<AdvisoryAttempt['publication']>, ids: string[], scope?: AuditPackage, report?: AuditReport | null,
) {
  return [...new Set(ids)].flatMap(id => {
    const reference = publication.evidence[id];
    if (!reference) return [];
    const check = reference.kind === 'check' ? report?.findings[reference.index] : undefined;
    const record = reference.kind === 'record' ? scope?.evidence.find(row => row.id === reference.evidence_id) : undefined;
    const executionId = typeof record?.execution_id === 'string' ? record.execution_id : undefined;
    const cellIds = reference.kind === 'cell' ? [reference.cell_id]
      : check?.evidence.cell_id ? [check.evidence.cell_id]
      : executionId ? scope?.cells.filter(cell => cell.execution_id === executionId).map(cell => cell.cell_id) ?? [] : [];
    return [{ id, reference, check, record, cellIds }];
  });
}

const analyticalRules = {
  missing_values: ['Missing values', 'Missing values may affect aggregations and statistical calculations. Check how the analysis handles nulls.'],
  duplicate_records: ['Duplicate records', 'Repeated records may inflate counts or totals. Check whether they represent distinct events before removing them.'],
  candidate_key: ['Candidate key issues', 'Duplicate or missing keys may affect joins and record counts. Check whether these columns are meant to identify unique rows.'],
  data_types: ['Value type mismatches', 'Unexpected types may affect comparisons or calculations. Check the declared types and any conversions.'],
  row_count: ['Row count discrepancy', 'An unexpected row count may signal filtering, duplication, or lost rows. Compare row counts at the relevant steps.'],
  output_schema: ['Output structure issues', 'Malformed rows or invalid columns may affect downstream queries. Check the output columns and row structure.'],
  pinned_source_schema: ['Source schema issues', 'An invalid or inconsistent source schema may affect how columns are interpreted. Compare the recorded schema with the expected input.'],
} as const;

const list = new Intl.ListFormat('en');

function number(value: unknown) {
  return typeof value === 'number' && Number.isFinite(value) ? value.toLocaleString() : '';
}

function count(value: unknown, singular: string, plural = `${singular}s`) {
  return typeof value === 'number' && value > 0 ? `${number(value)} ${value === 1 ? singular : plural}` : '';
}

function observation(finding: AuditFinding) {
  const value = finding.observation;
  switch (finding.rule) {
    case 'missing_values': {
      const quantity = count(value.null_values, 'null value');
      return quantity ? `${quantity} in retained output` : 'The retained output contains missing values';
    }
    case 'duplicate_records': {
      const quantity = count(value.duplicate_rows, 'duplicate row');
      return quantity ? `${quantity} in retained output` : 'The retained output contains duplicate records';
    }
    case 'candidate_key': {
      const quantity = [count(value.duplicate_keys, 'duplicate key'), count(value.null_keys, 'null key')].filter(Boolean).join(' and ');
      const columns = Array.isArray(finding.parameters.columns) ? finding.parameters.columns.join(', ') : '';
      return [quantity || 'The recorded candidate key check failed', columns].filter(Boolean).join(' · ');
    }
    case 'data_types': return count(value.mismatches, 'value type mismatch', 'value type mismatches') || 'Some values did not match their declared types';
    case 'row_count': {
      const actual = value.output_total_rows ?? value.execution_rows;
      const expected = finding.parameters.expected_rows;
      if (number(expected) && number(actual) && expected !== actual) return `${number(actual)} rows recorded, ${number(expected)} expected`;
      return 'The recorded row counts do not agree';
    }
    case 'output_schema': return [count(value.invalid_columns, 'invalid column'), count(value.malformed_rows, 'malformed row')].filter(Boolean).join(' and ') || 'The recorded output schema was invalid';
    default: return value.conflicting_schema ? 'Conflicting schemas for the same pinned source' : 'An invalid schema was recorded for a pinned source';
  }
}

export function presentAudit(findings: AuditFinding[], scopeLimits: string[] = []) {
  const outcomes = groupAuditFindings(findings);
  const byRule = new Map<keyof typeof analyticalRules, AuditFinding[]>();
  const limits = [...new Set([...findings.flatMap(finding => finding.limitations), ...scopeLimits])];
  const coverageChecks = [...outcomes.inconclusive];
  for (const finding of outcomes.failed) {
    const rule = finding.rule;
    if (Object.hasOwn(analyticalRules, rule)) {
      const key = rule as keyof typeof analyticalRules;
      const entries = byRule.get(key) ?? [];
      entries.push(finding);
      byRule.set(key, entries);
    } else coverageChecks.push(finding);
  }
  const coveredLimits = new Set<string>();
  const hasLimit = (...codes: string[]) => {
    for (const code of codes) coveredLimits.add(code);
    return codes.some(code => limits.includes(code));
  };
  const checkOutcomes = (rule: string, outcome?: AuditFinding['outcome']) =>
    coverageChecks.some(check => check.rule === rule && (!outcome || check.outcome === outcome));
  const coverage: { topic: string; text: string }[] = [];
  const partial = hasLimit('saved_output_partial', 'output_truncated_by_package_limit') || checkOutcomes('output_truncation', 'failed');
  const outputMissing = hasLimit('saved_output_missing');
  const outputUnverified = hasLimit('output_unverifiable', 'Complete typed output could not be established.');
  const outputLimits = [
    partial && 'truncated output',
    outputMissing && 'missing saved output',
    !partial && (outputUnverified || checkOutcomes('output_truncation', 'inconclusive')) && 'unverified output completeness',
  ].filter((issue): issue is string => !!issue);
  if (outputLimits.length) coverage.push({ topic: 'retained output', text: `The audit recorded ${list.format(outputLimits)}.` });

  const pythonLineage = hasLimit('python_lineage_incomplete');
  const provenanceUnverified = coverageChecks.some(check => check.rule === 'provenance' && !check.limitations.includes('python_lineage_incomplete'));
  const inputRecordsLimited = hasLimit('sources_truncated', 'execution_input_truncated',
    'execution_parameters_missing', 'execution_parameters_truncated', 'execution_parameters_unverifiable');
  if (pythonLineage || provenanceUnverified || inputRecordsLimited) coverage.push({ topic: 'input provenance', text: [
    pythonLineage && 'Python lineage is incomplete.',
    provenanceUnverified && 'The recorded inputs do not establish full provenance.',
    inputRecordsLimited && 'Some input or execution records are incomplete.',
  ].filter(Boolean).join(' ') });

  const resultMissing = hasLimit('named_result_input_missing');
  if (resultMissing || checkOutcomes('evidence_availability')) coverage.push({ topic: 'evidence availability', text: [
    resultMissing && 'A referenced result was unavailable.',
    checkOutcomes('evidence_availability', 'failed') ? 'Some evidence or its source was unavailable at confirmation.' :
      checkOutcomes('evidence_availability', 'inconclusive') && 'Some evidence could not be verified.',
  ].filter(Boolean).join(' ') });

  const sourceMissing = hasLimit('source_missing');
  const sourceStale = hasLimit('source_stale');
  if (sourceMissing || sourceStale || checkOutcomes('source_freshness')) coverage.push({ topic: 'source freshness', text:
    sourceMissing && sourceStale ? 'Some sources were missing or had changed at confirmation.' :
    sourceMissing ? 'A recorded source was missing at confirmation.' :
    sourceStale ? 'A recorded source had changed at confirmation.' :
    checkOutcomes('source_freshness', 'failed') ? 'A source was missing or had changed at confirmation.' : 'Source freshness could not be verified at confirmation.',
  });

  const revisionStale = hasLimit('execution_revision_stale');
  const executionMissing = hasLimit('execution_missing', 'execution_failed', 'execution_cancelled', 'execution_interrupted');
  if (revisionStale || executionMissing || checkOutcomes('execution_status')) coverage.push({ topic: 'execution evidence', text: [
    revisionStale && 'A recorded execution used an earlier cell revision.',
    (executionMissing || checkOutcomes('execution_status')) && 'Some cells lacked a successful, verifiable execution.',
  ].filter(Boolean).join(' ') });
  coveredLimits.add('Recorded evidence availability does not verify analytical correctness.');
  if (limits.some(limit => !coveredLimits.has(limit))) coverage.push({ topic: 'other recorded restrictions', text: 'Additional restrictions are listed in the detailed limitations.' });
  if (coverageChecks.some(check => check.outcome === 'failed' &&
    !['output_truncation', 'provenance', 'evidence_availability', 'source_freshness', 'execution_status'].includes(check.rule))) {
    coverage.push({ topic: 'other failed checks', text: 'Other failed checks are recorded in the technical report.' });
  }

  const concerns = [...byRule].map(([rule, entries]) => ({
    rule, title: analyticalRules[rule][0], guidance: analyticalRules[rule][1], entries,
    measurements: [...new Set(entries.map(observation))],
    cellIds: [...new Set(entries.flatMap(entry => entry.evidence.cell_id ? [entry.evidence.cell_id] : []))],
  }));
  const headline = !findings.length ? 'No checks were recorded'
    : concerns.length === 1 ? 'One analytical concern identified'
    : concerns.length > 1 ? `${concerns.length} analytical concerns identified`
    : outcomes.inconclusive.length === findings.length ? 'The review was inconclusive'
    : 'No analytical concerns detected';
  return { concerns, outcomes, coverage, coverageChecks, limits, headline };
}
