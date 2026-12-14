import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Database } from 'lucide-react';
import { InputGroupTextarea } from './components/ui/prompt-input/input-group';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from './components/ui/popover';
import { conversationError } from './conversations';
import { datasetMentions, insertDatasetMention, MentionText, reconcileMentionDraft, visibleMentionText } from './chatMentions';

type Option = { selection: { kind: string; id: string }; label: string; detail: string | null };
type Query = { text: string; start: number; end: number };

export function ChatMentionComposer({ projectId, id, value, onChange, disabled, placeholder, maxLength, inputRef, onSubmit, onSave, missingIds = [] }: {
  projectId: string; id: string; value: string; onChange: (text: string) => void; disabled: boolean;
  placeholder: string; maxLength: number; inputRef: RefObject<HTMLTextAreaElement | null>;
  onSubmit: () => void; onSave: () => void; missingIds?: string[];
}) {
  const [query, setQuery] = useState<Query | null>(null);
  const [options, setOptions] = useState<Option[]>([]);
  const [activeIndex, setActiveIndex] = useState(0);
  const [failure, setFailure] = useState('');
  const [dismissed, setDismissed] = useState(false);
  const mirror = useRef<HTMLDivElement>(null);
  const visible = visibleMentionText(value);

  useLayoutEffect(() => {
    setQuery(null); setOptions([]); setFailure(''); setDismissed(false); setActiveIndex(0);
  }, [projectId, id]);

  function inspectCursor(input: HTMLTextAreaElement, canonical = value) {
    if (input.selectionStart !== input.selectionEnd) { setQuery(null); return; }
    const cursor = input.selectionStart;
    if (datasetMentions(canonical).some(item => item.start < cursor && cursor <= item.end)) { setQuery(null); return; }
    const start = visibleMentionText(canonical).lastIndexOf('@', cursor - 1);
    const display = visibleMentionText(canonical);
    if (datasetMentions(canonical).some(item => item.start === start)) { setQuery(null); return; }
    if (start < 0 || start > 0 && /[\p{L}\p{N}_]/u.test(display[start - 1])) { setQuery(null); return; }
    const search = display.slice(start + 1, cursor);
    if (search.length > 64 || /[\r\n@]/.test(search)) { setQuery(null); return; }
    const next = { text: search, start, end: cursor };
    setQuery(previous => previous?.start === next.start && previous.text === next.text ? previous : next);
    setDismissed(false);
  }

  useEffect(() => {
    if (!query || dismissed) return;
    let current = true;
    setOptions([]); setFailure(''); setActiveIndex(0);
    invoke<{ items: Option[] }>('list_conversation_context_options_v1', { projectId, id, query: query.text })
      .then(result => { if (current) setOptions(result.items.filter(item => item.selection.kind === 'dataset')); },
        cause => { if (current) setFailure(conversationError(cause)); });
    return () => { current = false; };
  }, [projectId, id, query?.text, query?.start, dismissed]);

  function choose(option: Option) {
    if (!query || option.selection.kind !== 'dataset') return;
    const changed = insertDatasetMention(value, query.start, query.end, option.selection.id, option.label);
    const display = visibleMentionText(changed);
    const caret = query.start + option.label.length + 1;
    const spaced = reconcileMentionDraft(changed, display.slice(0, caret) + ' ' + display.slice(caret));
    onChange(spaced);
    setQuery(null); setDismissed(true);
    requestAnimationFrame(() => { inputRef.current?.focus(); inputRef.current?.setSelectionRange(caret + 1, caret + 1); });
  }

  function keyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.nativeEvent.isComposing) return;
    if (query && !dismissed) {
      if (event.key === 'ArrowDown') { event.preventDefault(); setActiveIndex(index => Math.min(index + 1, Math.max(0, options.length - 1))); return; }
      if (event.key === 'ArrowUp') { event.preventDefault(); setActiveIndex(index => Math.max(index - 1, 0)); return; }
      if ((event.key === 'Enter' || event.key === 'Tab') && options[activeIndex]) {
        event.preventDefault(); choose(options[activeIndex]); return;
      }
      if (event.key === 'Escape') { event.preventDefault(); setDismissed(true); setQuery(null); return; }
    }
    if (event.key !== 'Enter' || event.shiftKey) return;
    event.preventDefault();
    if (event.ctrlKey || event.metaKey) onSave(); else onSubmit();
  }

  return <div className="chat-mention-editor">
    <div ref={mirror} className="chat-mention-mirror" aria-hidden="true"><MentionText text={value} missingIds={missingIds}/>{visible.endsWith('\n') && '\u200b'}</div>
    <InputGroupTextarea ref={inputRef} aria-label="Message" role="combobox" aria-autocomplete="list"
      aria-expanded={!!query && !dismissed} aria-controls={query && !dismissed ? 'chat-mention-options' : undefined}
      aria-activedescendant={query && !dismissed && options[activeIndex] ? `chat-mention-option-${activeIndex}` : undefined}
      className="chat-mention-textarea p-3" maxLength={maxLength} value={visible} readOnly={disabled}
      placeholder={placeholder} onChange={event => {
        const canonical = reconcileMentionDraft(value, event.target.value);
        onChange(canonical);
        inspectCursor(event.target, canonical);
      }} onKeyDown={keyDown} onClick={event => inspectCursor(event.currentTarget)}
      onKeyUp={event => { if (['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) inspectCursor(event.currentTarget); }}
      onScroll={event => { if (mirror.current) mirror.current.scrollTop = event.currentTarget.scrollTop; }}/>
    <Popover open={!!query && !dismissed} onOpenChange={open => { if (!open) { setQuery(null); setDismissed(true); } }}>
      <PopoverTrigger render={<button type="button" tabIndex={-1} aria-hidden="true" className="chat-mention-anchor"/>}/>
      <PopoverContent side="top" align="start" className="chat-mention-popover">
        <PopoverTitle>Registered datasets</PopoverTitle>
        {failure && <p className="inline-error" role="alert">{failure}</p>}
        <div id="chat-mention-options" role="listbox" aria-label="Dataset suggestions">
          {options.length ? options.map((option, index) => <button key={option.selection.id} id={`chat-mention-option-${index}`}
            type="button" role="option" aria-selected={index === activeIndex} className="chat-mention-option"
            onMouseDown={event => event.preventDefault()} onClick={() => choose(option)}>
            <Database aria-hidden="true"/><span>{option.label}<small>Dataset · {option.selection.id.slice(0, 8)}</small></span>
          </button>) : !failure && <p className="chat-mention-empty">No matching registered datasets</p>}
        </div>
      </PopoverContent>
    </Popover>
  </div>;
}
