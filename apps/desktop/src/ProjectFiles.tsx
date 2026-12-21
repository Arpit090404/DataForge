import { ChevronRight, ChevronsUp, CircleCheck, Database, File, FileCode2, FileImage, FilePlus2, FileSpreadsheet, FileText, Folder, FolderInput, FolderOpen, FolderPlus, Link2Off, Pencil, RefreshCw, Trash2 } from 'lucide-react';
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from 'react';
import { Button, IconButton } from './components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger } from './components/ui/context-menu';
import { ConfirmationDialog } from './components/ui/dialog';
import { ScrollArea } from './components/ui/scroll-area';
import { Spinner } from './components/ui/spinner';
import { Tooltip, TooltipContent, TooltipTrigger } from './components/ui/tooltip';
import { ProjectFileAction, displayFilePath, type FileAction } from './ProjectFileAction';
import { entryKey, fileFailure, rootKey, type DeleteReview, type EntryRef, type FileEntry, type useProjectFiles } from './useProjectFiles';

type Model = ReturnType<typeof useProjectFiles>;
type SourceActions = {
  registered: ReadonlyMap<string, string>;
  busy: boolean;
  error: string | null;
  onRegister: (entry: EntryRef) => void;
  onView: (id: string) => void;
};
type Tree = { model: Model; active: boolean; focused?: string; focus: (id: string) => void; sources: SourceActions;
  actionBusy: boolean; protectedPaths: ReadonlySet<string>; edit: (action: FileAction) => void;
  prepareDelete: (entry: EntryRef) => void };
const reasonLabels: Record<string, string> = {
  access_denied: 'Access denied',
  hard_link: 'Hard link unavailable',
  invalid_path: 'Unsupported filename or path depth',
  nested_project: 'Open this project separately',
  project_marker_unverified: 'Project marker could not be verified',
  reparse_point: 'Link or junction unavailable',
  stale_entry: 'Entry changed. Refresh the folder.',
};

function fileIcon(name: string) {
  const extension = name.split('.').at(-1)?.toLowerCase();
  if (extension && ['csv', 'tsv', 'parquet', 'xlsx'].includes(extension)) return FileSpreadsheet;
  if (extension && ['sql', 'py', 'ipynb', 'json', 'js', 'ts', 'r'].includes(extension)) return FileCode2;
  if (extension && ['txt', 'md', 'log'].includes(extension)) return FileText;
  if (extension && ['png', 'jpg', 'jpeg', 'svg', 'webp'].includes(extension)) return FileImage;
  return File;
}

function indent(level: number): CSSProperties {
  return { '--files-level': Math.min(level - 1, 8) } as CSSProperties;
}

function TreeAction({ tree, level, children, onClick }: { tree: Tree; level: number; children: ReactNode; onClick: () => void }) {
  const id = useId();
  return <div role="treeitem" id={id} aria-level={level} data-files-focused={id === tree.focused ? '' : undefined}>
    <Button size="small" variant="ghost" className="project-files-action" tabIndex={-1} data-files-row
      style={indent(level)} onMouseDown={event => event.preventDefault()}
      onClick={event => {
        const previous = event.currentTarget.parentElement?.previousElementSibling;
        tree.focus(previous instanceof HTMLElement && previous.id ? previous.id : id);
        onClick();
      }}>{children}</Button>
  </div>;
}

function DirectoryRows({ tree, reference, directoryKey, level }: {
  tree: Tree; reference: EntryRef; directoryKey: string; level: number;
}) {
  const { active, model } = tree;
  const state = model.directories.get(directoryKey);
  const { load } = model;
  useEffect(() => {
    if (active && !state) load(directoryKey, reference);
  }, [active, state, load, directoryKey, reference]);
  return <>
    {state?.page?.entries.map((entry, index) => <FileRow
      key={entry.entry ? entryKey(entry.entry) : JSON.stringify([directoryKey, entry.name, index])}
      entry={entry} parent={reference} tree={tree} level={level}
    />)}
    {(!state || state.loading) && <div role="presentation" className="project-files-status" style={indent(level)}>
      <Spinner aria-hidden="true" className="motion-reduce:animate-none"/><span role="status">{state?.page ? 'Loading more files…' : 'Loading files…'}</span>
    </div>}
    {state?.error && <>
      <div role="presentation" className="project-files-status" style={indent(level)}><span role="status">{state.error.message}</span></div>
      <TreeAction tree={tree} level={level} onClick={() => {
        if (['root_changed', 'stale_entry', 'project_closed'].includes(state.error?.code ?? '')) model.refresh();
        else load(directoryKey, reference, state.error?.code === 'stale_listing' ? undefined : state.page);
      }}>{state.error.code === 'stale_listing' ? 'Reload folder' : 'Retry'}</TreeAction>
    </>}
    {state?.page && !state.loading && !state.error && (
      state.page.limit_reached ? <div role="presentation" className="project-files-status" style={indent(level)}><span role="status">This folder exceeds the 5,000-entry limit.</span></div>
        : state.page.next ? <TreeAction tree={tree} level={level} onClick={() => load(directoryKey, reference, state.page)}>Load more</TreeAction>
          : !state.page.entries.length ? <div role="presentation" className="project-files-status" style={indent(level)}><span role="status">This folder is empty.</span></div> : null
    )}
  </>;
}

function FileRow({ tree, entry, parent, level }: { tree: Tree; entry: FileEntry; parent: EntryRef; level: number }) {
  const id = useId();
  const reference = entry.entry;
  const kind = entry.kind.type;
  const key = reference ? entryKey(reference) : undefined;
  const selected = key !== undefined && tree.model.selected === key;
  const folder = kind === 'directory' && reference && key;
  const expanded = !!folder && tree.model.expanded.has(folder);
  const reason = entry.kind.type === 'unavailable' ? reasonLabels[entry.kind.reason] ?? 'Entry unavailable' : undefined;
  const Icon = folder ? (expanded ? FolderOpen : Folder) : reason ? Link2Off : fileIcon(entry.name);
  const eligible = reference && kind === 'file' && /\.csv$/i.test(entry.name);
  const registered = eligible ? tree.sources.registered.get(JSON.stringify(reference.relative_path)) : undefined;
  const protectedEntry = reference && (tree.protectedPaths.has(JSON.stringify(reference.relative_path))
    || (reference.relative_path.length === 1 && entry.name.toLowerCase() === 'notebook_files'));
  const row = <Button size="small" variant="ghost" tabIndex={-1} data-files-row
    className="project-files-row" style={indent(level)} onMouseDown={event => event.preventDefault()}
    onClick={() => { tree.focus(id); if (reference) tree.model.select(reference, kind === 'directory'); }}>
    <ChevronRight aria-hidden="true" className={folder ? 'project-files-chevron' : 'invisible'}/>
    <Icon aria-hidden="true"/><span className="project-files-name">{entry.name}</span>
    {registered && <span data-files-registered className="project-files-registered">
      <CircleCheck aria-hidden="true"/><span id={id + '-registered'} className="sr-only">Registered source</span>
    </span>}
  </Button>;
  const tooltip = (trigger: typeof row) => <Tooltip>
    <TooltipTrigger render={trigger}/><TooltipContent>{reason ? <>{entry.name} · {reason}</>
      : registered ? <>{entry.name} · Registered source</> : entry.name}</TooltipContent>
  </Tooltip>;
  const rowMenu = (trigger: typeof row) => !reference ? tooltip(trigger) : <ContextMenu>
    {tooltip(<ContextMenuTrigger render={trigger} data-files-menu onContextMenu={event => {
      event.stopPropagation();
      tree.focus(id);
    }}/>)}
    <ContextMenuContent>
      {folder && <>
        <ContextMenuItem disabled={tree.actionBusy} onClick={() => tree.edit({ type: 'create_file', parent: reference })}><FilePlus2 aria-hidden="true"/>New File</ContextMenuItem>
        <ContextMenuItem disabled={tree.actionBusy} onClick={() => tree.edit({ type: 'create_directory', parent: reference })}><FolderPlus aria-hidden="true"/>New Folder</ContextMenuItem>
        <ContextMenuSeparator/>
      </>}
      {eligible && <>
        {registered ? <ContextMenuItem onClick={() => tree.sources.onView(registered)}><Database aria-hidden="true"/>View registered source</ContextMenuItem>
          : <ContextMenuItem disabled={tree.actionBusy} onClick={() => tree.sources.onRegister(reference)}><FilePlus2 aria-hidden="true"/>Register as source</ContextMenuItem>}
        <ContextMenuSeparator/>
      </>}
      <ContextMenuItem disabled={tree.actionBusy || !!protectedEntry} onClick={() => tree.edit({ type: 'rename', source: reference, parent })}><Pencil aria-hidden="true"/>Rename</ContextMenuItem>
      <ContextMenuItem disabled={tree.actionBusy || !!protectedEntry} onClick={() => tree.edit({ type: 'move', source: reference })}><FolderInput aria-hidden="true"/>Move</ContextMenuItem>
      <ContextMenuItem destructive disabled={tree.actionBusy || !!protectedEntry} onClick={() => tree.prepareDelete(reference)}><Trash2 aria-hidden="true"/>Delete</ContextMenuItem>
    </ContextMenuContent>
  </ContextMenu>;
  const item = {
    id, role: 'treeitem', 'aria-label': reason ? entry.name + ', ' + reason : entry.name, 'aria-level': level,
    'aria-selected': reference ? selected : undefined, 'aria-disabled': reason ? true : undefined,
    'aria-describedby': registered ? id + '-registered' : undefined,
    'data-files-focused': id === tree.focused ? '' : undefined,
  } as const;
  if (folder && reference) {
    return <Collapsible {...item} aria-expanded={expanded} open={expanded}
      onOpenChange={open => tree.model.setExpanded(folder, open)}>
      {rowMenu(<CollapsibleTrigger render={row}/>)}
      <CollapsibleContent role="group">
        {expanded && <DirectoryRows tree={tree} directoryKey={folder} reference={reference} level={level + 1}/>}
      </CollapsibleContent>
    </Collapsible>;
  }
  return <div {...item}>{rowMenu(row)}</div>;
}

export function ProjectFiles({ model, projectName, active, sources }: { model: Model; projectName?: string; active: boolean; sources: SourceActions }) {
  const treeRef = useRef<HTMLDivElement>(null);
  const [focused, setFocused] = useState<string>();
  const [action, setAction] = useState<FileAction>();
  const [review, setReview] = useState<DeleteReview>();
  const [deleting, setDeleting] = useState(false);
  const [notice, setNotice] = useState('');
  const [mutationError, setMutationError] = useState('');
  const protectedPaths = useMemo(() => {
    const paths = new Set<string>();
    for (const relativePath of sources.registered.keys()) {
      const parts: string[] = JSON.parse(relativePath);
      for (let length = 1; length <= parts.length; length++) paths.add(JSON.stringify(parts.slice(0, length)));
    }
    return paths;
  }, [sources.registered]);
  const focus = (id: string) => { setFocused(id); treeRef.current?.focus({ preventScroll: true }); };
  const actionBusy = sources.busy || !!action || !!review || deleting;
  function edit(next: FileAction) {
    setNotice('');
    setMutationError('');
    setAction(next);
  }
  async function prepareDelete(reference: EntryRef) {
    setNotice('');
    setMutationError('');
    setDeleting(true);
    try { setReview(await model.prepareDelete(reference)); }
    catch (cause) { setMutationError(fileFailure(cause).message); }
    finally { setDeleting(false); }
  }
  async function deleteReviewed() {
    if (!review) return;
    setDeleting(true);
    try {
      if (await model.mutate({ type: 'delete', review: review.review }, review.entry)) setNotice('Entry deleted.');
    } catch (cause) { setMutationError(fileFailure(cause).message); }
    finally { setReview(undefined); setDeleting(false); }
  }
  const selectedPath = model.selectedEntry?.relative_path;
  const creationParent = (selectedPath && (model.directoryAt(selectedPath) ?? model.directoryAt(selectedPath.slice(0, -1)))) ?? model.root;
  const tree = { model, active, focused, focus, sources, actionBusy, protectedPaths, edit, prepareDelete: (reference: EntryRef) => void prepareDelete(reference) };

  useLayoutEffect(() => {
    const root = treeRef.current;
    if (!active || !root) return;
    const current = focused ? document.getElementById(focused) : null;
    if (current && root.contains(current)) return;
    const first = root.querySelector<HTMLElement>('[aria-selected="true"]') ?? root.querySelector<HTMLElement>('[role="treeitem"]');
    setFocused(first?.id);
  });

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      const trigger = focused && document.getElementById(focused)?.querySelector<HTMLElement>(':scope > [data-files-menu]');
      if (trigger) {
        event.preventDefault();
        event.stopPropagation();
        const bounds = trigger.getBoundingClientRect();
        trigger.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true,
          button: 2, clientX: bounds.left + bounds.width / 2, clientY: bounds.bottom }));
      }
      return;
    }
    if (event.altKey || event.ctrlKey || event.metaKey || !['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'Enter', ' '].includes(event.key)) return;
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="treeitem"]')];
    if (!items.length) return;
    const index = Math.max(0, items.findIndex(item => item.id === focused));
    const item = items[index];
    const click = () => item.querySelector<HTMLButtonElement>(':scope > [data-files-row]')?.click();
    const expanded = item.getAttribute('aria-expanded');
    let target: HTMLElement | undefined;
    event.preventDefault();
    event.stopPropagation();
    switch (event.key) {
      case 'ArrowDown': target = items[index + 1]; break;
      case 'ArrowUp': target = items[index - 1]; break;
      case 'Home': target = items[0]; break;
      case 'End': target = items.at(-1); break;
      case 'ArrowRight':
        if (expanded === 'false') click();
        else if (expanded === 'true') target = item.querySelector<HTMLElement>(':scope > [role="group"] > [role="treeitem"]') ?? undefined;
        break;
      case 'ArrowLeft':
        if (expanded === 'true') click();
        else target = item.parentElement?.closest<HTMLElement>('[role="treeitem"]') ?? undefined;
        break;
      default: click();
    }
    if (target?.id) {
      setFocused(target.id);
      target.querySelector(':scope > [data-files-row]')?.scrollIntoView({ block: 'nearest' });
    }
  }

  return <div className="project-files">
    <div className="project-files-header">
      <FolderOpen aria-hidden="true"/>
      <h3 className="project-files-name" title={projectName}>{projectName ?? 'Project Files'}</h3>
      <IconButton label="New File" disabled={!creationParent || actionBusy} onClick={() => creationParent && edit({ type: 'create_file', parent: creationParent })}><FilePlus2 aria-hidden="true"/></IconButton>
      <IconButton label="New Folder" disabled={!creationParent || actionBusy} onClick={() => creationParent && edit({ type: 'create_directory', parent: creationParent })}><FolderPlus aria-hidden="true"/></IconButton>
      <IconButton label="Refresh files" disabled={!projectName} onClick={model.refresh}><RefreshCw aria-hidden="true"/></IconButton>
      <IconButton label="Collapse all folders" disabled={!model.expanded.size} onClick={model.collapseAll}><ChevronsUp aria-hidden="true"/></IconButton>
    </div>
    {sources.error && <p className="project-files-status inline-error" role="alert">{sources.error}</p>}
    {mutationError && <p className="project-files-status inline-error" role="alert">{mutationError}</p>}
    {notice && <p className="project-files-status" role="status">{notice}</p>}
    <ScrollArea className="project-files-scroll">
      {projectName && model.root ?
        <div role="tree" aria-label="Project files" tabIndex={0} aria-activedescendant={focused}
          className="project-files-tree" ref={treeRef} onKeyDown={navigate}>
          <DirectoryRows tree={tree} directoryKey={rootKey} reference={model.root} level={1}/>
        </div> :
        <div className="project-files-status" role="status">
          {!projectName ? 'Open a project to browse its files.' : model.error ? model.error.message
            : <><Spinner aria-hidden="true" className="motion-reduce:animate-none"/>Loading files…</>}
        </div>}
    </ScrollArea>
    {action && <ProjectFileAction action={action} model={model} treeRef={treeRef} onClose={() => setAction(undefined)} onSuccess={setNotice}/>}
    <ConfirmationDialog open={!!review} title="Delete entry?" confirmLabel="Delete" destructive busy={deleting} finalFocus={treeRef}
      description={review ? 'Permanently delete “' + review.entry.relative_path.at(-1)
        + '” from ' + displayFilePath(review.entry.relative_path.slice(0, -1)) + '?' : ''}
      onCancel={() => setReview(undefined)} onConfirm={() => void deleteReviewed()}/>
  </div>;
}
