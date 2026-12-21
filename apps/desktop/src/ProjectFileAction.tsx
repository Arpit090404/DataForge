import { invoke } from '@tauri-apps/api/core';
import { ArrowUp, Folder } from 'lucide-react';
import { useEffect, useRef, useState, type RefObject } from 'react';
import { Button } from './components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './components/ui/dialog';
import { Input } from './components/ui/input';
import { ScrollArea } from './components/ui/scroll-area';
import { fileFailure, pathStartsWith, type EntryRef, type FileMutation, type Page, type useProjectFiles } from './useProjectFiles';

export type FileAction =
  | { type: 'create_file' | 'create_directory'; parent: EntryRef }
  | { type: 'rename'; source: EntryRef; parent: EntryRef }
  | { type: 'move'; source: EntryRef };

export const displayFilePath = (path: string[]) => path.length ? path.join(' / ') : 'Project root';

type Model = ReturnType<typeof useProjectFiles>;

export function ProjectFileAction({ action, model, treeRef, onClose, onSuccess }: {
  action: FileAction; model: Model; treeRef: RefObject<HTMLDivElement | null>;
  onClose: () => void; onSuccess: (message: string) => void;
}) {
  const move = action.type === 'move';
  const rename = action.type === 'rename';
  const [parents, setParents] = useState<EntryRef[]>(() => model.root ? [model.root] : []);
  const [name, setName] = useState(() => 'source' in action ? action.source.relative_path.at(-1) ?? '' : '');
  const [page, setPage] = useState<Page>();
  const [folderError, setFolderError] = useState('');
  const [folderBusy, setFolderBusy] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [listingRevision, setListingRevision] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const parent = move ? parents.at(-1) : action.parent;
  const scope = model.scope;
  const listingRequest = useRef(0);
  const currentFolder = move ? parents.at(-1) : undefined;
  const title = move ? 'Move' : rename ? 'Rename' : action.type === 'create_file' ? 'New File' : 'New Folder';

  useEffect(() => {
    if (!currentFolder || !scope) return;
    const request = ++listingRequest.current;
    setPage(undefined);
    setFolderError('');
    setFolderBusy(true);
    void invoke<Page>('files_list_v1', { scope, directory: currentFolder, cursor: null })
      .then(result => { if (listingRequest.current === request) setPage(result); })
      .catch(cause => { if (listingRequest.current === request) setFolderError(fileFailure(cause).message); })
      .finally(() => { if (listingRequest.current === request) setFolderBusy(false); });
    return () => { listingRequest.current++; };
  }, [currentFolder, scope, listingRevision]);

  async function loadMore() {
    if (!currentFolder || !scope || !page?.next || folderBusy) return;
    const request = ++listingRequest.current;
    setFolderBusy(true);
    setFolderError('');
    try {
      const result = await invoke<Page>('files_list_v1', { scope, directory: currentFolder, cursor: page.next });
      if (listingRequest.current === request) setPage({ ...result, entries: [...page.entries, ...result.entries] });
    } catch (cause) {
      if (listingRequest.current === request) setFolderError(fileFailure(cause).message);
    } finally {
      if (listingRequest.current === request) setFolderBusy(false);
    }
  }

  const sameName = rename && name === action.source.relative_path.at(-1);
  const sameParent = move && parent && parent.relative_path.length === action.source.relative_path.length - 1
    && pathStartsWith(action.source.relative_path, parent.relative_path);
  const canSubmit = !!parent && !!name && !sameParent && !sameName && !busy;
  function close() { if (!busy) onClose(); }
  async function submit() {
    if (!canSubmit || !parent || !scope) return;
    const mutation: FileMutation = 'source' in action
      ? { type: 'move', source: action.source, parent, name } : { type: action.type, parent, name };
    setBusy(true);
    setError('');
    try {
      if (await model.mutate(mutation)) {
        onSuccess(move ? 'Entry moved.' : rename ? 'Entry renamed.' : action.type === 'create_file' ? 'File created.' : 'Folder created.');
        onClose();
      }
    } catch (cause) {
      setError(fileFailure(cause).message);
    } finally { setBusy(false); }
  }

  return <Dialog open onOpenChange={open => { if (!open) close(); }}>
    <DialogContent initialFocus={move ? cancel : input} finalFocus={treeRef} className="project-files-action-dialog">
      <form onSubmit={event => { event.preventDefault(); void submit(); }}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{move ? <>Choose a destination for <strong>{name}</strong>.</>
            : parent && <>Location <strong>{displayFilePath(parent.relative_path)}</strong></>}</DialogDescription>
        </DialogHeader>
        <DialogBody>
          {move ? <div className="project-files-picker">
            <div className="project-files-picker-location">
              <Button type="button" size="small" variant="ghost" disabled={parents.length < 2 || busy}
                onClick={() => setParents(previous => previous.slice(0, -1))}><ArrowUp aria-hidden="true"/>Up one level</Button>
              <span title={displayFilePath(parent?.relative_path ?? [])}>{displayFilePath(parent?.relative_path ?? [])}</span>
            </div>
            <ScrollArea className="project-files-destinations">
              {page?.entries.filter(row => row.kind.type === 'directory' && row.entry).map(row => {
                const entry = row.entry!;
                return <Button type="button" size="small" variant="ghost" key={entry.stamp + row.name} disabled={busy || pathStartsWith(entry.relative_path, action.source.relative_path)}
                  onClick={() => setParents(previous => [...previous, entry])}><Folder aria-hidden="true"/><span>{row.name}</span></Button>;
              })}
            </ScrollArea>
            {folderBusy && <p role="status">Loading folders…</p>}
            {folderError && <>
              <p className="inline-error" role="alert">{folderError}</p>
              <Button type="button" size="small" variant="ghost" disabled={busy} onClick={() => setListingRevision(value => value + 1)}>Reload folders</Button>
            </>}
            {page?.limit_reached && <p role="status">This folder exceeds the listing limit.</p>}
            {!folderBusy && page && !page.limit_reached && !page.entries.some(row => row.kind.type === 'directory') && <p>No subfolders.</p>}
            {page?.next && !folderBusy && !folderError && <Button type="button" size="small" variant="ghost" disabled={busy} onClick={() => void loadMore()}>Load more folders</Button>}
          </div> : <label className="project-files-name-input">Name<Input ref={input} value={name} disabled={busy}
            maxLength={255} onChange={event => setName(event.target.value)} /></label>}
          {error && <p className="inline-error" role="alert">{error}</p>}
        </DialogBody>
        <DialogFooter>
          <Button type="button" size="small" ref={cancel} disabled={busy} onClick={close}>Cancel</Button>
          <Button size="small" type="submit" variant="primary" disabled={!canSubmit} loading={busy}>{move || rename ? title : 'Create'}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>;
}
