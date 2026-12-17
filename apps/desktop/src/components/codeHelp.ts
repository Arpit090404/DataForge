import { closeCompletion, completionStatus, type CompletionSource } from '@codemirror/autocomplete';
import { Prec, StateEffect, StateField } from '@codemirror/state';
import { closeHoverTooltips, EditorView, hasHoverTooltips, hoverTooltip, keymap, showTooltip, ViewPlugin, type Tooltip, type ViewUpdate } from '@codemirror/view';
import { activeParameter, findCallContext, findHelpSymbol, localSymbolHelp, selectSignature, type SymbolHelp } from '../languageHelp';

type Language = 'sql' | 'python';
export type ReadSymbolHelp = (name: string, target: string | null) => Promise<SymbolHelp | undefined>;
type SymbolName = { name: string; target: string | null };
type Call = NonNullable<ReturnType<typeof findCallContext>>;
type Mode = 'auto' | 'signature' | 'inspect';

const panelEffect = StateEffect.define<Tooltip | null>();
const panelState = StateField.define<Tooltip | null>({
  create: () => null,
  update(panel, transaction) {
    for (const effect of transaction.effects) if (effect.is(panelEffect)) return effect.value;
    return transaction.docChanged || transaction.selection ? null : panel;
  },
  provide: field => showTooltip.from(field),
});
const maxSourceLength = 20_000;
const runtimeWaitMs = 200;

function readHelp(language: Language, symbol: SymbolName, runtime?: ReadSymbolHelp) {
  const fallback = localSymbolHelp(language, symbol.name, symbol.target);
  if (language !== 'python' || !runtime) return fallback;
  return new Promise<SymbolHelp | undefined>(resolve => {
    const timeout = setTimeout(() => resolve(fallback), runtimeWaitMs);
    void runtime(symbol.name, symbol.target).then(result => {
      clearTimeout(timeout);
      resolve(result ?? fallback);
    }, () => {
      clearTimeout(timeout);
      resolve(fallback);
    });
  });
}

function helpDom(doc: Document, help: SymbolHelp, call?: Call) {
  const dom = doc.createElement('div');
  dom.className = call ? 'code-signature-help' : 'code-symbol-help';
  const heading = doc.createElement('div');
  heading.className = 'code-help-signature';
  const signature = call ? selectSignature(help, call.argumentIndex, call.keyword) : help.signatures[0];
  const active = signature && call ? activeParameter(signature, call.argumentIndex, call.keyword) : -1;
  heading.append(call?.target ? call.target + '.' + help.name : help.name);
  if (signature) {
    heading.append('(');
    signature.parameters.forEach((parameter, index) => {
      if (index) heading.append(', ');
      const label = doc.createElement('span');
      label.textContent = parameter.label;
      if (index === active) label.setAttribute('aria-current', 'true');
      heading.append(label);
    });
    heading.append(')');
  }
  dom.append(heading);
  if (help.description && !call) {
    const text = doc.createElement('p');
    text.className = 'code-help-description';
    text.textContent = help.description;
    dom.append(text);
  }
  return dom;
}

function panel(position: number, help: SymbolHelp, call?: Call, end?: number): Tooltip {
  return {
    pos: position, end, above: true,
    create(view) { return { dom: helpDom(view.dom.ownerDocument, help, call) }; },
  };
}

export function codeHelpExtension(language: Language, runtime?: ReadSymbolHelp) {
  const hints = ViewPlugin.fromClass(class {
    private version = 0;
    private timer: ReturnType<typeof setTimeout> | undefined;

    constructor(private readonly view: EditorView) {
      this.request('auto');
    }

    update(update: ViewUpdate) {
      if (update.docChanged || update.selectionSet || update.focusChanged || update.startState.readOnly !== update.state.readOnly) {
        this.request('auto');
      }
    }

    request(mode: Mode) {
      this.cancel();
      const { view } = this;
      const { state } = view;
      const { head, empty } = state.selection.main;
      if (!view.hasFocus || !empty || state.readOnly || state.doc.length > maxSourceLength) return false;
      const text = state.doc.toString();
      const call = mode === 'inspect' ? null : findCallContext(language, text, head);
      const symbol = call ?? (mode === 'inspect' ? findHelpSymbol(language, text, head) : null);
      if (!symbol) return false;
      if (mode !== 'auto') {
        closeCompletion(view);
        view.dispatch({ effects: [closeHoverTooltips, panelEffect.of(null)] });
      }

      const version = this.version;
      const finish = (help: SymbolHelp | undefined) => {
        if (this.version !== version || view.state.doc !== state.doc || view.state.selection.main.head !== head || !view.hasFocus) return;
        if (!help || (!help.signatures.length && (mode === 'auto' || !help.description))) return;
        view.dispatch({ effects: panelEffect.of(panel(head, help, call && help.signatures.length ? call : undefined)) });
      };
      if (language === 'python' && runtime) {
        this.timer = setTimeout(() => void Promise.resolve(readHelp(language, symbol, runtime)).then(finish), mode === 'auto' ? 45 : 0);
      } else {
        queueMicrotask(() => finish(localSymbolHelp(language, symbol.name, symbol.target)));
      }
      return true;
    }

    cancel() {
      this.version++;
      clearTimeout(this.timer);
    }

    destroy() {
      this.cancel();
    }
  });

  const hover = hoverTooltip(async (view, pos) => {
    const { state } = view;
    if (state.readOnly || state.doc.length > maxSourceLength || state.field(panelState, false) || completionStatus(state)) return null;
    const symbol = findHelpSymbol(language, state.doc.toString(), pos);
    if (!symbol) return null;
    const help = await readHelp(language, symbol, runtime);
    if (!help || (!help.signatures.length && !help.description) || view.state.doc !== state.doc || view.state.selection !== state.selection ||
        !view.state.field(hover.active, false) || view.state.field(panelState, false) || completionStatus(view.state)) return null;
    return panel(symbol.from, help, undefined, symbol.to);
  }, { hideOnChange: true, hoverTime: 450 });

  return [
    panelState,
    hints,
    hover,
    EditorView.updateListener.of(update => {
      if (update.focusChanged && !update.view.hasFocus && update.state.field(panelState, false)) {
        queueMicrotask(() => {
          if (!update.view.hasFocus && update.view.state.field(panelState, false)) {
            update.view.dispatch({ effects: panelEffect.of(null) });
          }
        });
      }
    }),
    Prec.highest(keymap.of([
      { key: 'Ctrl-Shift-Space', run: view => view.plugin(hints)?.request('signature') ?? false },
      { key: 'Alt-i', run: view => view.plugin(hints)?.request('inspect') ?? false },
      { key: 'Escape', run: view => {
        if (completionStatus(view.state) === 'active') return false;
        view.plugin(hints)?.cancel();
        if (!view.state.field(panelState, false) && !hasHoverTooltips(view.state)) return false;
        closeCompletion(view);
        view.dispatch({ effects: [panelEffect.of(null), closeHoverTooltips] });
        return true;
      } },
    ])),
  ];
}

export function closeCodeHelp(view: EditorView) {
  view.dispatch({ effects: [panelEffect.of(null), closeHoverTooltips] });
}

export function withCompletionDocs(source: CompletionSource, language: Language, runtime?: ReadSymbolHelp): CompletionSource {
  return context => {
    const decorate = (result: Awaited<ReturnType<CompletionSource>>) => {
      if (!result || context.aborted || !context.view) return result;
      const view = context.view;
      const target = findHelpSymbol(language, context.state.doc.toString(), context.pos)?.target ??
        (language === 'python'
          ? context.state.sliceDoc(0, result.from).match(/(?:^|[^.\p{ID_Continue}])([_\p{ID_Start}][\p{ID_Continue}]*)\s*\.\s*$/u)?.[1] ?? null
          : null);
      return { ...result, options: result.options.map(option => {
        if (option.info) return option;
        const local = localSymbolHelp(language, option.label, target);
        const canInspect = language === 'python' && runtime && ['function', 'method', 'module'].includes(option.type ?? '');
        if (!local && !canInspect) return option;
        return { ...option, info: async () => {
          const state = view.state;
          const help = await readHelp(language, { name: option.label, target }, canInspect ? runtime : undefined);
          if (!help || (!help.signatures.length && !help.description) || context.aborted ||
              view.state.doc !== state.doc || view.state.selection !== state.selection) return null;
          return helpDom(view.dom.ownerDocument, help);
        } };
      }) };
    };
    const result = source(context);
    return result instanceof Promise ? result.then(decorate) : decorate(result);
  };
}
