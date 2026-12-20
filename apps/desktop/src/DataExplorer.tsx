import { ExternalLink, FilePlus2, FileSpreadsheet, MoreHorizontal, RefreshCw, Trash2 } from 'lucide-react';
import type { ReactNode } from 'react';
import { Button, IconButton } from './components/ui/button';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './components/ui/dropdown-menu';
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle } from './components/ui/empty';
import { InputGroupInput, SearchInputGroup } from './components/ui/input-group';
import { Item, ItemGroup } from './components/ui/item';
import { ScrollArea } from './components/ui/scroll-area';
import { Spinner } from './components/ui/spinner';
import { Tooltip, TooltipContent, TooltipTrigger } from './components/ui/tooltip';

export type ExplorerSource = {
  id: string;
  name: string;
  path: string;
  status: 'ready' | 'missing' | 'changed';
  project_relative_path?: string[] | null;
};

export function DataExplorer<S extends ExplorerSource>({ projectOpen, sources, selected, busy, error, search, onSearch,
  onAdd, onRefresh, onSelect, onPreview, onRemove, children }: {
  projectOpen: boolean; sources: S[]; selected: S | null; busy: string | null; error: string | null; search: string;
  onSearch: (value: string) => void; onAdd: () => void; onRefresh: () => void;
  onSelect: (source: S) => void; onPreview: (source: S) => void; onRemove: (source: S) => void;
  children: ReactNode;
}) {
  const term = search.trim().toLowerCase();
  const visible = sources.filter(source => source.name.toLowerCase().includes(term)
    || source.path.toLowerCase().includes(term));
  return <div className="data-explorer-content">
    <section className="data-explorer-sources" aria-label="Registered sources">
      <div className="data-explorer-source-heading">
        <h3>Registered sources</h3>
        <IconButton label="Add CSV source" disabled={!projectOpen || !!busy} onClick={onAdd}><FilePlus2 aria-hidden="true"/></IconButton>
        <IconButton label="Refresh source status" disabled={!projectOpen || !!busy} onClick={onRefresh}><RefreshCw aria-hidden="true"/></IconButton>
      </div>
      {projectOpen && <SearchInputGroup>
        <InputGroupInput type="search" aria-label="Search sources" placeholder="Search sources" value={search}
          onChange={event => onSearch(event.target.value)} onKeyDown={event => {
            if (event.key === 'Escape' && search) { event.stopPropagation(); onSearch(''); }
          }}/>
      </SearchInputGroup>}
      {busy && <p className="data-explorer-feedback" role="status"><Spinner aria-hidden="true" className="motion-reduce:animate-none"/>{busy}…</p>}
      {error && <p className="data-explorer-feedback inline-error" role="alert">{error}</p>}
      {visible.length > 0 ? <ScrollArea className="data-explorer-source-scroll">
        <ItemGroup aria-label="Sources" className="data-explorer-source-list">
          {visible.map(source => <Item key={source.id} role="listitem" size="xs" className="data-explorer-source-row"
            data-selected={selected?.id === source.id ? '' : undefined}>
            <Tooltip>
              <TooltipTrigger render={<Button variant="ghost" className="data-explorer-source-select"
                aria-label={source.name} aria-pressed={selected?.id === source.id}
                aria-describedby={'source-meta-' + source.id}
                disabled={!!busy && busy !== 'Reading CSV'}
                onClick={() => onSelect(source)}/>}>
                <FileSpreadsheet aria-hidden="true"/>
                <span className="data-explorer-source-copy">
                  <span className="data-explorer-source-name">{source.name}</span>
                  <span className="data-explorer-source-meta" id={'source-meta-' + source.id}>
                    {source.project_relative_path ? 'Project-local' : 'External'}
                    {source.status !== 'ready' && <span data-status={source.status}> · {source.status === 'missing' ? 'Missing' : 'Changed'}</span>}
                  </span>
                </span>
              </TooltipTrigger>
              <TooltipContent>{source.path}</TooltipContent>
            </Tooltip>
            <DropdownMenu>
              <DropdownMenuTrigger render={<Button variant="icon" aria-label={'Actions for ' + source.name} title={'Actions for ' + source.name}/>}>
                <MoreHorizontal aria-hidden="true"/>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem disabled={!!busy || source.status !== 'ready'} onClick={() => onPreview(source)}><ExternalLink aria-hidden="true"/>Open preview</DropdownMenuItem>
                <DropdownMenuItem disabled={!!busy} onClick={onRefresh}><RefreshCw aria-hidden="true"/>Refresh source status</DropdownMenuItem>
                <DropdownMenuItem destructive disabled={!!busy} onClick={() => onRemove(source)}><Trash2 aria-hidden="true"/>Remove source</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </Item>)}
        </ItemGroup>
      </ScrollArea> : <Empty className="data-explorer-empty">
        <EmptyHeader>
          <EmptyTitle>{!projectOpen ? 'No project open' : term ? 'No matching sources' : 'No registered sources'}</EmptyTitle>
          <EmptyDescription>{!projectOpen ? 'Open a project to view its sources.' : term
            ? 'Try another name or path.' : 'Add a CSV here or register one from Files.'}</EmptyDescription>
        </EmptyHeader>
      </Empty>}
      {selected && <div className="data-explorer-source-actions">
        {selected.status === 'ready'
          ? <Button variant="ghost" size="small" disabled={!!busy} onClick={() => onPreview(selected)}><ExternalLink aria-hidden="true"/>Open preview</Button>
          : <p className="data-explorer-feedback" role="status">{selected.status === 'missing'
            ? 'The registered file is missing. Restore it at its original path, then refresh.'
            : 'The registered file changed. Existing results still refer to the recorded revision.'}</p>}
      </div>}
    </section>
    {children}
  </div>;
}
