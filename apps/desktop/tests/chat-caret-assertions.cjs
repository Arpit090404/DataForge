const assert = require('node:assert/strict');

const editor = 'document.querySelector(".chat-mention-textarea")';
const highlight = 'document.querySelector(".chat-mention-mirror")';

async function verifyChatCaret(call) {
  async function evaluate(expression) {
    const result = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  }
  const frames = () => evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
  const value = () => evaluate(editor + '.value');
  const selection = () => evaluate('[' + editor + '.selectionStart, ' + editor + '.selectionEnd]');
  const setSelection = (start, end = start) => evaluate(editor + '.setSelectionRange(' + start + ',' + end + ')');
  const insert = text => call('Input.insertText', { text });
  async function press(key, windowsVirtualKeyCode, modifiers = 0) {
    for (const type of ['keyDown', 'keyUp']) await call('Input.dispatchKeyEvent', { type, key, windowsVirtualKeyCode, modifiers });
    await frames();
  }
  async function pointAt(index, requireVisible = true) {
    return evaluate(`(() => {
      const surface = ${highlight};
      const input = ${editor};
      const text = document.createTreeWalker(surface, NodeFilter.SHOW_TEXT);
      let offset = ${index};
      while (text.nextNode()) {
        const node = text.currentNode;
        if (offset >= node.length) { offset -= node.length; continue; }
        const range = document.createRange();
        range.setStart(node, offset);
        range.setEnd(node, offset + 1);
        const box = range.getBoundingClientRect();
        const x = box.left + box.width * 0.23;
        const y = box.top + box.height / 2;
        if (${requireVisible} && document.elementFromPoint(x, y) !== input) throw Error("Test character is outside the editable surface: " + ${index});
        return { x, y };
      }
      throw Error("Cannot locate displayed composer character: " + ${index});
    })()`);
  }
  async function mouse(type, point, buttons) {
    await call('Input.dispatchMouseEvent', { type, ...point, button: 'left', buttons, clickCount: 1 });
  }
  async function verifyHit(index, scenario) {
    const point = await pointAt(index);
    await mouse('mousePressed', point, 1);
    await mouse('mouseReleased', point, 0);
    await frames();
    assert.deepEqual(await selection(), [index, index], scenario + ' hit test at displayed character ' + index);
  }

  await evaluate('document.fonts.ready.then(() => true)');
  const initial = await value();
  assert.equal(await evaluate(highlight + '.querySelectorAll(".chat-inline-mention").length'), 2);
  await evaluate(editor + '.focus()');
  await setSelection(initial.length);
  await insert('NOW');
  await frames();
  for (const [width, height, deviceScaleFactor] of [[1440, 900, 1], [900, 600, 1.25], [1100, 720, 1.5]]) {
    await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false });
    await frames();
    const line = await value();
    await verifyHit(3, 'Plain prefix at ' + width + '/' + deviceScaleFactor);
    await verifyHit(line.indexOf(' and ') + 2, 'Between mentions at ' + width + '/' + deviceScaleFactor);
    await verifyHit(line.indexOf('NOW') + 1, 'After mentions at ' + width + '/' + deviceScaleFactor);
  }

  const before = await value();
  const insertion = before.indexOf(' and ') + 2;
  await verifyHit(insertion, 'Mid-sentence edit');
  await insert('MIDTERM');
  await frames();
  assert.equal(await value(), before.slice(0, insertion) + 'MIDTERM' + before.slice(insertion));
  await verifyHit(insertion + 1, 'Deletion');
  await press('Backspace', 8);
  assert.equal(await value(), before.slice(0, insertion) + 'IDTERM' + before.slice(insertion));
  const start = await pointAt(insertion);
  const end = await pointAt(insertion + 6);
  await mouse('mousePressed', start, 1);
  await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...end, button: 'left', buttons: 1 });
  await mouse('mouseReleased', end, 0);
  await frames();
  assert.deepEqual(await selection(), [insertion, insertion + 6], 'Drag selection matches the visible text');
  await evaluate(`(() => {
    const input = ${editor};
    input.addEventListener('copy', event => {
      event.preventDefault();
      input.dataset.caretTestCopied = input.value.slice(input.selectionStart, input.selectionEnd);
    }, { once: true });
  })()`);
  await press('c', 67, 2);
  assert.equal(await evaluate(editor + '.dataset.caretTestCopied'), 'IDTERM', 'Native copy targets the displayed selection');
  await insert('SELECTED');
  await frames();
  const edited = await value();
  assert.equal(edited, before.slice(0, insertion) + 'SELECTED' + before.slice(insertion));
  assert.equal(await evaluate(highlight + '.querySelectorAll(".chat-inline-mention").length'), 2);

  // Repeated explicit line breaks and soft-wrapped prose force native scrolling.
  await setSelection(edited.length);
  await insert('\n' + ('Words for soft wrapping in the composer. '.repeat(6) + '\n').repeat(7) +
    'Last paragraph starts here ' + 'Words for soft wrapping in the composer. '.repeat(6) + 'Visible tail of the scrolled draft END');
  await frames();
  const long = await value();
  assert.ok(await evaluate(editor + '.scrollHeight > ' + editor + '.clientHeight'), 'Long draft should use a native scrollbar');
  await evaluate(editor + '.scrollTop = ' + editor + '.scrollHeight');
  await frames();
  assert.ok((await pointAt(long.indexOf('scrolled'), false)).y > (await pointAt(long.indexOf('Last paragraph'), false)).y,
    'Scrolled target lies on a soft-wrapped continuation line');
  await verifyHit(long.indexOf('scrolled') + 1, 'Scrolled multiline draft');
  await verifyHit(long.length - 2, 'Last line of the scrolled draft');
  await setSelection(0, long.length);
  await insert('Ordinary typing after replacing the selection');
  await frames();
  const plain = await value();
  await verifyHit(plain.indexOf('after') + 1, 'Plain draft after removing mentions');
  process.stdout.write('Chat caret geometry, editing, selection, wrapping, and scrolling: passed at 100%, 125%, and 150% device scale\n');
}

module.exports = { verifyChatCaret };
