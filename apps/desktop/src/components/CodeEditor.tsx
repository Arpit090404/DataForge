import { memo, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type Ref } from 'react';
import { autocompletion, closeBrackets, closeBracketsKeymap, closeCompletion, completionStatus, selectedCompletionIndex, type Completion, type CompletionSource } from '@codemirror/autocomplete';
import { history, historyKeymap, indentLess, indentMore, standardKeymap, toggleTabFocusMode } from '@codemirror/commands';
import { pythonLanguage } from '@codemirror/lang-python';
import { PostgreSQL, SQLDialect } from '@codemirror/lang-sql';
import { bracketMatching, foldGutter, foldInside, foldKeymap, foldNodeProp, indentOnInput, indentService, indentUnit, syntaxHighlighting, syntaxTree } from '@codemirror/language';
import { Annotation, Compartment, EditorState, Transaction, type StateEffect } from '@codemirror/state';
import { EditorView, keymap, ViewPlugin, type Command, type ViewUpdate } from '@codemirror/view';
import { highlightTree, tagHighlighter, tags } from '@lezer/highlight';
import { closeCodeHelp, codeHelpExtension, withCompletionDocs, type ReadSymbolHelp } from './codeHelp';

export type CodeLanguage = 'python' | 'sql';
export type CodeSelection = [anchor: number, head: number];

export interface CodeEditorHandle {
  focus(selection?: CodeSelection): void;
  getSelection(): CodeSelection;
  hasCompletion(): boolean;
}

interface CodeEditorProps {
  source: string;
  language: CodeLanguage;
  label: string;
  className?: string;
  readOnly?: boolean;
  onChange: (source: string) => void;
  onSelectionChange?: (selection: CodeSelection) => void;
  completionSource?: CompletionSource;
  helpEnabled?: boolean;
  readSymbolHelp?: ReadSymbolHelp;
  ref?: Ref<CodeEditorHandle>;
}

const sqlLanguage = SQLDialect.define({
  ...PostgreSQL.spec,
  keywords: `${PostgreSQL.spec.keywords} qualify pivot unpivot asof`,
  types: `${PostgreSQL.spec.types} blob hugeint uhugeint ubigint uinteger usmallint utinyint tinyint struct map union`,
  builtin: 'abs avg ceil coalesce count date_part date_trunc floor greatest lag lead least length list list_agg lower max median min nullif quantile_cont regexp_matches round row_number sum upper',
}).configureLanguage({
  props: [foldNodeProp.add({ Parens: foldInside, Brackets: foldInside, Braces: foldInside })],
}).language;

// CASE is a flat keyword in the SQL grammar. Preserve indentation after it.
const sqlCaseIndent = indentService.of((context, position) => {
  if (context.simulatedBreak !== position) return undefined;
  const before = context.lineAt(position, -1);
  const prefix = before.text.trimEnd();
  if (!/\bcase$/i.test(prefix)) return undefined;
  const token = syntaxTree(context.state).resolveInner(before.from + prefix.length, -1);
  return token.name === 'Keyword' ? context.lineIndent(position, -1) + context.unit : undefined;
});

const languages = { python: pythonLanguage, sql: sqlLanguage };
const languageExtensions = { python: pythonLanguage, sql: [sqlLanguage, sqlCaseIndent] };
const highlighter = tagHighlighter([
  { tag: tags.keyword, class: 'code-syntax-keyword' },
  { tag: tags.string, class: 'code-syntax-string' },
  { tag: [tags.number, tags.bool, tags.null], class: 'code-syntax-literal' },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName), tags.standard(tags.name)], class: 'code-syntax-function' },
  { tag: [tags.typeName, tags.annotation], class: 'code-syntax-type' },
  { tag: [tags.operator, tags.escape], class: 'code-syntax-operator' },
  { tag: tags.comment, class: 'code-syntax-comment' },
]);

const indent = '  ';
const languageMode = new Compartment();
const inputMode = new Compartment();
const completionMode = new Compartment();
const externalSource = Annotation.define<boolean>();
const maxPreviewHighlightLength = 32_768;

const indentAtCursor: Command = ({ state, dispatch }) => {
  if (state.readOnly) return false;
  if (state.selection.ranges.some(range => !range.empty)) return indentMore({ state, dispatch });
  dispatch(state.replaceSelection(indent), { scrollIntoView: true, userEvent: 'input' });
  return true;
};

const editingKeys = standardKeymap.map(binding => binding.key === 'Enter' ? { ...binding, shift: undefined } : binding);

const editorTheme = EditorView.theme({
  '&': {
    color: 'var(--color-text)',
    backgroundColor: 'var(--color-code-editor-background)',
    fontSize: 'var(--font-size-code)',
  },
  '&.cm-focused': {
    outline: 'var(--focus-width) solid var(--color-focus-ring)',
    outlineOffset: 'calc(-1 * var(--focus-width))',
  },
  '.cm-scroller': {
    fontFamily: 'var(--font-family-code)',
    lineHeight: '1.6',
  },
  '.cm-content': {
    caretColor: 'var(--color-code-cursor)',
    minHeight: 'calc(4.8em + 2 * var(--space-panel))',
    paddingBlock: 'var(--space-panel) calc(var(--space-panel) + 1.6em)',
    paddingInlineEnd: 'var(--space-control-x)',
  },
  '.cm-line': { padding: '0' },
  '::selection': {
    color: 'var(--color-code-selection-text)',
    backgroundColor: 'var(--color-code-selection)',
  },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: 'var(--color-code-cursor)' },
  '.cm-selectionBackground, &.cm-focused .cm-selectionBackground': { backgroundColor: 'var(--color-code-selection)' },
  '.cm-matchingBracket': { color: 'var(--color-code-bracket)', outline: '1px solid var(--color-code-bracket)' },
  '.cm-nonmatchingBracket': { color: 'var(--color-error)', outline: '1px solid var(--color-error)' },
  '.cm-gutters': {
    backgroundColor: 'var(--color-code-editor-background)',
    color: 'var(--color-code-gutter)',
    border: '0',
  },
  '.cm-foldGutter': { width: 'var(--space-control-x)' },
  '.cm-foldGutter .cm-gutterElement': {
    display: 'grid',
    placeItems: 'center',
    padding: '0',
  },
  '.cm-foldPlaceholder': {
    backgroundColor: 'var(--color-surface-elevated)',
    color: 'var(--color-code-gutter)',
    borderColor: 'var(--color-border)',
    borderRadius: 'var(--radius-small)',
  },
  '.cm-tooltip': {
    backgroundColor: 'var(--color-surface-elevated)',
    color: 'var(--color-text)',
    borderColor: 'var(--color-border)',
    borderRadius: 'var(--radius-default)',
    boxShadow: '0 6px 18px var(--color-shadow)',
    fontFamily: 'var(--font-family-ui)',
    fontSize: 'var(--font-size-body)',
  },
  '.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'var(--color-code-selection)',
    color: 'var(--color-code-selection-text)',
  },
  '.cm-tooltip-autocomplete > ul': {
    maxWidth: 'min(48ch, calc(100vw - 2 * var(--space-panel)))',
  },
  '.cm-tooltip-autocomplete > ul > li': {
    display: 'flex',
    alignItems: 'center',
    gap: 'var(--space-2)',
    minHeight: 'var(--control-height-xs)',
    padding: '0 var(--space-2)',
  },
  '.cm-completionLabel': {
    overflow: 'hidden',
    textOverflow: 'ellipsis',
    fontFamily: 'var(--font-family-code)',
  },
  '.cm-tooltip-autocomplete .cm-completionDetail': {
    color: 'var(--color-text-secondary)',
    fontStyle: 'normal',
    marginInlineStart: 'auto',
    overflow: 'hidden',
    textOverflow: 'ellipsis',
    fontSize: 'var(--font-size-secondary)',
    maxWidth: '45%',
  },
  '.cm-tooltip-autocomplete li[aria-selected] .cm-completionDetail': { color: 'inherit' },
  '.cm-lintRange-error': { backgroundImage: 'none', textDecoration: 'underline wavy var(--color-error)' },
  '.cm-lintRange-warning': { backgroundImage: 'none', textDecoration: 'underline wavy var(--color-warning)' },
  '.cm-lintRange-info': { backgroundImage: 'none', textDecoration: 'underline dotted var(--color-accent)' },
  '.cm-diagnostic-error': { borderLeftColor: 'var(--color-error)' },
  '.cm-diagnostic-warning': { borderLeftColor: 'var(--color-warning)' },
  '.cm-diagnostic-info': { borderLeftColor: 'var(--color-accent)' },
  '.cm-diagnostic-hint': { borderLeftColor: 'var(--color-code-gutter)' },
  '.cm-lintRange-hint': { backgroundImage: 'none', textDecoration: 'underline dotted var(--color-code-gutter)' },
});

const completionGlyphs = new Map([
  ['table', 'M4 4h16v16H4zM4 9h16M10 9v11'],
  ['view', 'M2 12s4-6 10-6 10 6 10 6-4 6-10 6S2 12 2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z'],
  ['column', 'M3 5h18v14H3zM9 5v14M15 5v14'],
  ['type', 'M5 18 12 5l7 13M8 13h8'],
  ['keyword', 'm9 6-6 6 6 6m6-12 6 6-6 6'],
  ['function', 'M15 5c-3-2-5 0-6 4l-2 8c-.5 2-2 3-4 2M6 11h8m2 2 5 5m0-5-5 5'],
  ['method', 'M4 5h16v14H4zM8 9l3 3-3 3m6 0h3'],
  ['property', 'm12 4 8 8-8 8-8-8Zm0 8h.01'],
  ['variable', 'm8 8 8 8m0-8-8 8M4 5H2v14h2m16-14h2v14h-2'],
  ['module', 'm12 3 8 4.5v9L12 21l-8-4.5v-9ZM4 7.5l8 4.5 8-4.5M12 12v9'],
  ['builtin', 'M4 5h16v14H4zM8 12h8m-4-4v8'],
]);

function completionIcon(option: Completion, _state: EditorState, editor: EditorView) {
  const shape = completionGlyphs.get(option.type ?? '');
  if (!shape) return null;
  const namespace = 'http://www.w3.org/2000/svg';
  const doc = editor.dom.ownerDocument;
  const icon = doc.createElementNS(namespace, 'svg');
  icon.setAttribute('viewBox', '0 0 24 24');
  icon.setAttribute('class', 'code-completion-icon');
  icon.setAttribute('aria-hidden', 'true');
  const path = doc.createElementNS(namespace, 'path');
  path.setAttribute('d', shape);
  icon.append(path);
  return icon;
}

const completionIdleMs = 5_000;
const completionIdle = ViewPlugin.fromClass(class {
  private timer: ReturnType<typeof setTimeout> | undefined;

  update(update: ViewUpdate) {
    const status = completionStatus(update.state);
    if (status !== 'active' || !update.view.hasFocus) {
      clearTimeout(this.timer);
      this.timer = undefined;
      return;
    }
    if (this.timer === undefined || update.docChanged ||
        selectedCompletionIndex(update.startState) !== selectedCompletionIndex(update.state)) {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => {
        this.timer = undefined;
        closeCompletion(update.view);
      }, completionIdleMs);
    }
  }

  destroy() {
    clearTimeout(this.timer);
  }
});

function completionExtension(source: CompletionSource | undefined) {
  return source ? [autocompletion({
    override: [source],
    selectOnOpen: false,
    icons: false,
    maxRenderedOptions: 32,
    addToOptions: [{ render: completionIcon, position: 20 }],
  }), completionIdle] : [];
}

function foldMarker(open: boolean) {
  const marker = document.createElement('span');
  marker.className = 'code-fold-chevron';
  marker.dataset.foldOpen = String(open);
  marker.title = open ? 'Fold line' : 'Unfold line';
  marker.setAttribute('aria-hidden', 'true');
  return marker;
}

function inputExtensions(label: string, readOnly: boolean) {
  return [
    EditorState.readOnly.of(readOnly),
    EditorView.editable.of(!readOnly),
    EditorView.contentAttributes.of({
      'aria-label': label,
      'aria-readonly': String(readOnly),
      tabindex: '0',
      spellcheck: 'false',
    }),
  ];
}

function readSelection(editor: EditorView): CodeSelection {
  const { anchor, head } = editor.state.selection.main;
  return [anchor, head];
}

export function CodeEditor(props: CodeEditorProps) {
  const { source, language, className, label, readOnly = false, helpEnabled = true, completionSource, readSymbolHelp, ref } = props;
  const completion = useMemo(() => {
    if (readOnly) return [];
    const documented = helpEnabled && completionSource
      ? withCompletionDocs(completionSource, language, readSymbolHelp) : completionSource;
    return [
      helpEnabled ? codeHelpExtension(language, readSymbolHelp) : [],
      completionExtension(documented),
    ];
  }, [completionSource, helpEnabled, language, readOnly, readSymbolHelp]);
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const latestProps = useRef(props);
  const latestCompletion = useRef(completion);

  useLayoutEffect(() => {
    latestProps.current = props;
    latestCompletion.current = completion;
  });

  useLayoutEffect(() => {
    if (!host.current) return;
    const initial = latestProps.current;
    const editor = new EditorView({
      parent: host.current,
      doc: initial.source,
      extensions: [
        languageMode.of(languageExtensions[initial.language]),
        inputMode.of(inputExtensions(initial.label, initial.readOnly ?? false)),
        completionMode.of(latestCompletion.current),
        editorTheme,
        EditorView.lineWrapping,
        EditorState.tabSize.of(indent.length),
        indentUnit.of(indent),
        indentOnInput(),
        bracketMatching(),
        closeBrackets(),
        foldGutter({ markerDOM: foldMarker }),
        history(),
        syntaxHighlighting(highlighter),
        keymap.of([
          ...closeBracketsKeymap,
          ...historyKeymap,
          ...foldKeymap,
          { key: 'Tab', run: indentAtCursor, shift: indentLess },
          { key: 'Ctrl-m', mac: 'Shift-Alt-m', run: toggleTabFocusMode },
          ...editingKeys,
        ]),
        EditorView.updateListener.of(update => {
          if (update.docChanged && !update.transactions.some(transaction => transaction.annotation(externalSource))) {
            latestProps.current.onChange(update.state.doc.toString());
          }
          if (update.selectionSet || update.docChanged) {
            latestProps.current.onSelectionChange?.(readSelection(update.view));
          }
        }),
      ],
    });
    view.current = editor;
    return () => {
      view.current = null;
      editor.destroy();
    };
  }, []);

  useLayoutEffect(() => {
    const editor = view.current;
    if (!editor) return;
    const effects: StateEffect<unknown>[] = [];
    if (completionMode.get(editor.state) !== completion) {
      closeCompletion(editor);
      closeCodeHelp(editor);
      effects.push(completionMode.reconfigure(completion));
    }
    if (languageMode.get(editor.state) !== languageExtensions[language]) {
      effects.push(languageMode.reconfigure(languageExtensions[language]));
    }
    if (editor.contentDOM.getAttribute('aria-label') !== label || editor.state.readOnly !== readOnly) {
      effects.push(inputMode.reconfigure(inputExtensions(label, readOnly)));
    }

    const next = editor.state.toText(source);
    const changed = !editor.state.doc.eq(next);
    if (changed || effects.length) {
      editor.dispatch({
        changes: changed ? { from: 0, to: editor.state.doc.length, insert: next } : undefined,
        effects,
        annotations: [externalSource.of(true), Transaction.addToHistory.of(false)],
      });
    }
  }, [source, language, label, readOnly, completion]);

  useImperativeHandle(ref, () => ({
    focus(selection) {
      const editor = view.current;
      if (!editor) return;
      if (selection) {
        const [anchor, head] = selection;
        const end = editor.state.doc.length;
        editor.dispatch({
          selection: { anchor: Math.max(0, Math.min(anchor, end)), head: Math.max(0, Math.min(head, end)) },
          scrollIntoView: true,
        });
      }
      editor.focus();
    },
    getSelection: () => view.current ? readSelection(view.current) : [0, 0],
    hasCompletion: () => !!view.current && completionStatus(view.current.state) !== null,
  }), []);

  return <div className={className} data-code-editor="" ref={host}/>;
}

function highlightedSource(source: string, language: CodeLanguage): ReactNode {
  if (!source || source.length > maxPreviewHighlightLength) return source;
  const spans: ReactNode[] = [];
  let offset = 0;
  highlightTree(languages[language].parser.parse(source), highlighter, (from, to, className) => {
    if (offset < from) spans.push(source.slice(offset, from));
    spans.push(<span key={from} className={className}>{source.slice(from, to)}</span>);
    offset = to;
  });
  if (offset < source.length) spans.push(source.slice(offset));
  return spans;
}

const previewObservers = new WeakMap<Document, {
  observer: IntersectionObserver;
  listeners: WeakMap<Element, (visible: boolean) => void>;
}>();

function observePreview(node: HTMLElement, onVisibility: (visible: boolean) => void) {
  const owner = node.ownerDocument;
  const Observer = owner.defaultView?.IntersectionObserver;
  if (!Observer) return;

  let visibility = previewObservers.get(owner);
  if (!visibility) {
    const listeners = new WeakMap<Element, (visible: boolean) => void>();
    const margins = { rootMargin: '160px 0px', scrollMargin: '160px 0px' };
    const observer = new Observer(entries => {
      for (const { target, isIntersecting } of entries) listeners.get(target)?.(isIntersecting);
    }, margins);
    visibility = { observer, listeners };
    previewObservers.set(owner, visibility);
  }

  const { observer, listeners } = visibility;
  let pending: boolean;

  function applyVisibility() {
    const selection = owner.getSelection();
    if (selection && !selection.isCollapsed && selection.containsNode(node, true)) {
      owner.addEventListener('selectionchange', applyVisibility);
    } else {
      owner.removeEventListener('selectionchange', applyVisibility);
      onVisibility(pending);
    }
  }

  listeners.set(node, visible => {
    pending = visible;
    applyVisibility();
  });
  observer.observe(node);
  return () => {
    observer.unobserve(node);
    listeners.delete(node);
    owner.removeEventListener('selectionchange', applyVisibility);
  };
}

export const CodePreview = memo(function CodePreview({ source, language, className, placeholder, deferHighlight = false }: {
  source: string;
  language: CodeLanguage;
  className?: string;
  placeholder?: string;
  deferHighlight?: boolean;
}) {
  const element = useRef<HTMLPreElement>(null);
  const [nearViewport, setNearViewport] = useState(false);

  useEffect(() => {
    if (!deferHighlight || !element.current) return;
    return observePreview(element.current, setNearViewport);
  }, [deferHighlight]);

  const showHighlight = !deferHighlight || nearViewport;
  const highlighted = useMemo(
    () => showHighlight ? highlightedSource(source, language) : source,
    [showHighlight, source, language],
  );
  return <pre ref={element} className={className ? `code-preview ${className}` : 'code-preview'}>{source ? highlighted : placeholder}</pre>;
});
