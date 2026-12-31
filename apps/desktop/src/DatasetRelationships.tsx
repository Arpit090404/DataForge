import { useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { X } from 'lucide-react';
import { Button, IconButton } from './components/ui/button';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogBody, DialogFooter } from './components/ui/dialog';

type Endpoint = { dataset_id: string; column: string };
type Relationship = {
  relationship_id: string; source: Endpoint; target: Endpoint;
  state: string; computed_state: string; user_decision: string | null;
  evidence: null | { cardinality: string | null; shared_distinct: number; source_distinct: number; target_distinct: number;
    join_rows: number; source_nulls: number; target_nulls: number };
  join_expansion: boolean | null;
};
type Page = { relationships: Relationship[]; next_offset: number | null };

export function DatasetRelationships({ projectId, datasetId, datasets }: {
  projectId: string; datasetId: string; datasets: { id: string; name: string }[];
}) {
  const closeRef = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const [issue, setIssue] = useState('');
  const [page, setPage] = useState<Page>();
  const [offset, setOffset] = useState(0);
  const endpoint = (end: Endpoint) => (datasets.find(d => d.id === end.dataset_id)?.name ?? 'Removed source') + ' / ' + end.column;
  async function request(action: string, relationshipId?: string, start = offset) {
    setPending(true);
    setIssue('');
    try {
      const next = await invoke<Page>('dataset_relationships_v1', { projectId, datasetId, action, relationshipId, offset: start });
      setPage(next);
      setOffset(start);
    } catch (err) {
      setPage(undefined);
      setIssue((err as { message?: string })?.message ?? 'Could not load relationships.');
    } finally { setPending(false); }
  }
  return <>
    <Button size="small" variant="secondary" onClick={() => { setOpen(true); void request('list', undefined, 0); }}>Relationships</Button>
    {open && <Dialog open onOpenChange={next => { if (!pending) setOpen(next); }}>
      <DialogContent initialFocus={closeRef} className="focus-visible:no-underline!">
        <DialogHeader><DialogTitle>Dataset relationships</DialogTitle>
          <IconButton ref={closeRef} label="Close relationships" aria-disabled={pending} onClick={() => { if (!pending) setOpen(false); }}><X/></IconButton>
        </DialogHeader>
        <DialogBody>
          <div className="grid gap-4">
          <p>Discover matches by column name and type. Validate checks the actual keys. Confirm saves your decision without joining rows.</p>
          {issue && <p role="alert">{issue}</p>}
          {pending && <p role="status">Checking relationships…</p>}
          {page?.relationships.length === 0 && <p>No saved matches for this dataset.</p>}
          {page?.relationships.map(row => {
            const evidence = row.evidence;
            const stale = row.state === 'stale';
            const action = (name: string) => () => void request(name, row.relationship_id);
            return <section key={row.relationship_id} className="ai-provider-section wrap-anywhere">
              <h3>{endpoint(row.source)} → {endpoint(row.target)}</h3>
              <p className="first-letter:uppercase">{row.state.replaceAll('_', ' ')}{row.user_decision && ' · Computed ' + row.computed_state}</p>
              {evidence && <p>{stale ? 'Previous check' : 'Exact check'} · {evidence.cardinality?.replaceAll('_', ' ') ?? 'Cardinality unknown'} · {evidence.shared_distinct} shared keys
                {' '}({evidence.source_distinct} and {evidence.target_distinct} distinct) · {evidence.source_nulls} and {evidence.target_nulls} nulls
                {' '}· {evidence.join_rows} matching row pairs{row.join_expansion && '. Joining may duplicate rows.'}</p>}
              {stale ? <p>Check the sources and discover again before relying on this match.</p> :
                <div className="flex flex-wrap gap-2">
                  <Button size="small" variant="secondary" disabled={pending} onClick={action('validate')}>Validate</Button>
                  {row.computed_state !== 'rejected' && row.user_decision !== 'user_confirmed' &&
                    <Button size="small" variant="secondary" disabled={pending} onClick={action('user_confirmed')}>Confirm</Button>}
                  {row.state !== 'rejected' && <Button size="small" variant="ghost" disabled={pending} onClick={action('rejected')}>Reject</Button>}
                  {row.user_decision && <Button size="small" variant="ghost" disabled={pending} onClick={action('clear')}>Clear decision</Button>}
                </div>}
            </section>;
          })}
          </div>
        </DialogBody>
        <DialogFooter>
          {offset > 0 && <Button variant="ghost" disabled={pending} onClick={() => void request('list', undefined, 0)}>First page</Button>}
          {page?.next_offset != null && <Button variant="secondary" disabled={pending} onClick={() => void request('list', undefined, page.next_offset!)}>Next page</Button>}
          <Button disabled={pending} onClick={() => void request('discover', undefined, 0)}>Discover matches</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>}
  </>;
}
