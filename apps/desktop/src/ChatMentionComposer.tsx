import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { CornerDownLeft, Table2 } from 'lucide-react';
import { Button } from './components/ui/button';
import { InputGroupTextarea } from './components/ui/prompt-input/input-group';
import { conversationError } from './conversations';
import { datasetMentions, insertDatasetMention, MentionText, reconcileMentionDraft, visibleMentionText } from './chatMentions';

type Option = { selection: { kind: string; id: string }; label: string; detail: string | null };
type Query = { text: string; start: number; end: number };

function syncMirrorScroll(input: HTMLTextAreaElement, mirror: HTMLDivElement) {
  mirror.scrollTop = input.scrollTop;
  mirror.scrollLeft = input.scrollLeft;
}

export function ChatMentionComposer({ projectId, id, value, onChange, disabled, placeholder, maxLength, inputRef, onSubmit, onSave, missingIds = [] }: {
  projectId: string; id: string; value: string; onChange: (text: string) => void; disabled: boolean;
  placeholder: string; maxLength: number; inputRef: RefObject<HTMLTextAreaElement | null>;
  onSubmit: () => void; onSave: () => void; missingIds?: string[];
}) {
  const [query, setQuery] = useState<Query | null>(null);
  const [options, setOptions] = useState<Option[]>([]);
  const [activeIndex, setActiveIndex] = useState(0);
  const [failure, setFailure] = useState('');
  const [loading, setLoading] = useState(false);
  const dismissed = useRef<Query | null>(null);
  const mirror = useRef<HTMLDivElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const visible = visibleMentionText(value);
  const open = !!query && !disabled && visible.slice(query.start, query.end) === `@${query.text}`;

  useLayoutEffect(() => {
    setQuery(null); setOptions([]); setFailure(''); dismissed.current = null; setActiveIndex(0);
  }, [projectId, id]);

  useLayoutEffect(() => {
    const input = inputRef.current;
    const layer = mirror.current;
    if (!input || !layer) return;
    const observer = new ResizeObserver(([entry]) => {
      // The textarea's content box excludes its scrollbar and retains fractional widths.
      layer.style.inlineSize = `${entry.contentRect.width}px`;
      syncMirrorScroll(input, layer);
    });
    observer.observe(input);
    return () => observer.disconnect();
  }, [inputRef]);

  useLayoutEffect(() => {
    if (inputRef.current && mirror.current) syncMirrorScroll(inputRef.current, mirror.current);
  }, [inputRef, visible]);

  function inspectCursor(input: HTMLTextAreaElement, canonical = value) {
    if (disabled || input.selectionStart !== input.selectionEnd || input.selectionStart === 0) { setQuery(null); return; }
    const cursor = input.selectionStart;
    if (datasetMentions(canonical).some(item => item.start < cursor && cursor <= item.end)) { setQuery(null); return; }
    const start = visibleMentionText(canonical).lastIndexOf('@', cursor - 1);
    const display = visibleMentionText(canonical);
    if (datasetMentions(canonical).some(item => item.start === start)) { setQuery(null); return; }
    if (start < 0 || start > 0 && /[\p{L}\p{N}_]/u.test(display[start - 1])) { setQuery(null); return; }
    const search = display.slice(start + 1, cursor);
    if (search.length > 64 || /[\r\n@]/.test(search)) { setQuery(null); return; }
    const next = { text: search, start, end: cursor };
    if (dismissed.current?.start === start && dismissed.current.text === search) { setQuery(null); return; }
    setQuery(previous => previous?.start === next.start && previous.text === next.text ? previous : next);
  }

  useEffect(() => {
    if (!open || !query) return;
    let current = true;
    setOptions([]); setFailure(''); setActiveIndex(0); setLoading(true);
    invoke<{ items: Option[] }>('list_conversation_context_options_v1', { projectId, id, query: query.text })
      .then(result => { if (current) { setOptions(result.items.filter(item => item.selection.kind === 'dataset')); setLoading(false); } },
        cause => { if (current) { setFailure(conversationError(cause)); setLoading(false); } });
    return () => { current = false; };
  }, [projectId, id, open, query]);

  useEffect(() => {
    const list = menu.current;
    const row = list?.children[activeIndex] as HTMLElement | undefined;
    if (!list || !row) return;
    const top = row.offsetTop - list.offsetTop;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + row.offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = top + row.offsetHeight - list.clientHeight;
  }, [activeIndex]);

  function choose(option: Option) {
    if (!query || option.selection.kind !== 'dataset') return;
    const changed = insertDatasetMention(value, query.start, query.end, option.selection.id, option.label);
    const display = visibleMentionText(changed);
    const caret = query.start + option.label.length + 1;
    const spaced = reconcileMentionDraft(changed, display.slice(0, caret) + ' ' + display.slice(caret));
    onChange(spaced);
    setQuery(null);
    requestAnimationFrame(() => { inputRef.current?.focus(); inputRef.current?.setSelectionRange(caret + 1, caret + 1); });
  }

  function keyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.nativeEvent.isComposing) return;
    if (open) {
      if (options.length && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
        event.preventDefault();
        const direction = event.key === 'ArrowDown' ? 1 : -1;
        setActiveIndex(index => (index + direction + options.length) % options.length);
        return;
      }
      if ((event.key === 'Enter' || event.key === 'Tab') && options[activeIndex]) {
        event.preventDefault(); choose(options[activeIndex]); return;
      }
      if (event.key === 'Escape') { event.preventDefault(); dismissed.current = query; setQuery(null); return; }
      if (event.key === 'Enter' && !event.shiftKey && !event.ctrlKey && !event.metaKey) { event.preventDefault(); return; }
    }
    if (event.key !== 'Enter' || event.shiftKey) return;
    event.preventDefault();
    if (event.ctrlKey || event.metaKey) onSave(); else onSubmit();
  }

  return <div className="chat-mention-editor">
    <div ref={mirror} className="chat-mention-mirror" aria-hidden="true"><MentionText text={value} missingIds={missingIds}/>{visible.endsWith('\n') && '\u200b'}</div>
    <InputGroupTextarea ref={inputRef} aria-label="Message" role="combobox" aria-autocomplete="list"
      aria-expanded={open} aria-controls={open ? 'chat-mention-options' : undefined}
      aria-activedescendant={open && options[activeIndex] ? `chat-mention-option-${activeIndex}` : undefined}
      className="chat-mention-textarea" maxLength={maxLength} value={visible} readOnly={disabled}
      placeholder={placeholder} onChange={event => {
        dismissed.current = null;
        const canonical = reconcileMentionDraft(value, event.target.value);
        onChange(canonical);
        inspectCursor(event.target, canonical);
      }} onKeyDown={keyDown} onClick={event => inspectCursor(event.currentTarget)} onBlur={() => setQuery(null)}
      onKeyUp={event => { if (['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) inspectCursor(event.currentTarget); }}
      onScroll={event => { if (mirror.current) syncMirrorScroll(event.currentTarget, mirror.current); }}/>
    {open && <div className="chat-mention-menu">
        <div className="chat-mention-heading">Sources</div>
        {failure && <p className="inline-error" role="alert">{failure}</p>}
        <div ref={menu} id="chat-mention-options" role="listbox" aria-label="Dataset suggestions">
          {options.map((option, index) => {
            const duplicate = options.some(other => other !== option && other.label === option.label);
            const detail = /\.csv$/i.test(option.label) ? 'CSV dataset' : 'Registered dataset';
            return <Button key={option.selection.id} id={`chat-mention-option-${index}`} tabIndex={-1}
              type="button" variant="ghost" role="option" aria-selected={index === activeIndex} className="chat-mention-option"
              onMouseDown={event => event.preventDefault()} onClick={() => choose(option)}>
              <Table2 aria-hidden="true"/><span><strong>{option.label}</strong><small>{detail}{duplicate ? ` · ${option.selection.id.slice(0, 8)}` : ''}</small></span>
              {index === activeIndex && <CornerDownLeft className="chat-mention-enter" aria-hidden="true"/>}
            </Button>;
          })}
        </div>
        {!options.length && !failure && <p className="chat-mention-empty" role="status">{loading ? 'Searching…' : 'No matching sources'}</p>}
        <div className="chat-mention-shortcuts">↑ ↓ Navigate · Enter Select · Esc Dismiss</div>
    </div>}
  </div>;
}
