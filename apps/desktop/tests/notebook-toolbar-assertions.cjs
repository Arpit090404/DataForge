const assert = require('node:assert/strict');

async function verifyNotebookToolbar({ evaluate, press, frames, waitFor, toolbarOnly = false }) {
  const row = 'document.querySelector(".notebook-toolbar-actions")';
  const button = name => 'Array.from(' + row + '.querySelectorAll("button")).find(node => (node.getAttribute("aria-label") || node.textContent.trim()) === ' + JSON.stringify(name) + ')';
  const item = name => 'Array.from(document.querySelectorAll("[role=menuitem]")).find(node => node.textContent.trim() === ' + JSON.stringify(name) + ')';
  const runAll = button('Run all code cells');
  const runOptions = button('More run options');
  const add = button('Add cell');
  const summary = button('Summary');
  const overflow = button('More notebook options');
  const assertLayout = () => evaluate(`(() => {
    const row = ${row};
    const controls = Array.from(row.querySelectorAll('button')).filter(node => !node.closest('.notebook-kernel-actions'));
    const visible = controls.filter(node => node.getBoundingClientRect().width > 0);
    const within = visible.every(node => {
      const box = node.getBoundingClientRect();
      const bounds = row.getBoundingClientRect();
      return box.left >= bounds.left - 1 && box.right <= bounds.right + 1;
    });
    return {
      within,
      metrics: visible.map(node => ({
        label: node.getAttribute('aria-label') || node.textContent.trim(),
        height: getComputedStyle(node).height,
        size: getComputedStyle(node).fontSize,
        icons: Array.from(node.querySelectorAll('svg'), icon => getComputedStyle(icon).width),
      })),
    };
  })()`);
  await waitFor(() => evaluate(`!!(${runAll}) && !!(${runOptions}) && !!(${add}) && !!(${summary}) && !!(${overflow})`), 'Required Notebook toolbar controls are missing');
  const layout = await assertLayout();
  assert.ok(layout.within, 'Toolbar actions overflow the available workspace');
  for (const control of layout.metrics) {
    assert.equal(control.height, '28px', control.label + ' toolbar height');
    assert.equal(control.size, '12px', control.label + ' toolbar label size');
    assert.ok(control.icons.every(width => width === '16px'), control.label + ' icon size');
  }
  assert.equal(await evaluate(`(${runAll}).closest('[data-slot=button-group],.button-group')?.contains(${runOptions})`), true, 'Run all and More run options should share a split button');
  assert.equal(await evaluate(`!!(${add}).closest('[data-slot=button-group],.button-group') || !!(${overflow}).closest('[data-slot=button-group],.button-group')`), false, 'Add cell and overflow must remain independent');
  assert.equal(await evaluate(`(${row}).querySelector('button[aria-label^="Configure audit"]').textContent.trim()`), 'Audit');
  assert.equal(await evaluate(`Array.from((${row}).querySelectorAll('button')).some(node => ['Audit history','Save','Saved'].includes(node.textContent.trim()))`), false, 'Secondary commands should live in overflow');

  async function openMenu(trigger, firstItem) {
    await evaluate('(' + trigger + ').focus()');
    await press('Enter', 13, 0, '\r');
    await waitFor(() => evaluate('!!(' + item(firstItem) + ')'), 'Menu did not open with Enter using ' + firstItem);
    await press('ArrowDown', 40);
    assert.equal(await evaluate('document.activeElement?.getAttribute("role")'), 'menuitem', 'ArrowDown should focus a menu item');
  }
  async function closeMenu(trigger) {
    await press('Escape', 27);
    await waitFor(() => evaluate('document.activeElement === (' + trigger + ') && !document.querySelector("[role=menu]")'), 'Escape did not close the menu and restore the trigger focus');
  }

  await openMenu(runOptions, 'Run selected cell');
  for (const caption of ['Run selected and below', 'Run selected and above']) {
    assert.ok(await evaluate('!!(' + item(caption) + ')'), 'Missing ' + caption);
  }
  await closeMenu(runOptions);
  await openMenu(add, 'Add Code cell');
  assert.ok(await evaluate('!!(' + item('Add Text cell') + ')'));
  await closeMenu(add);
  await openMenu(overflow, 'Audit history');
  assert.ok(await evaluate('!!(' + item('Save notebook') + ')'), 'Manual save should be in overflow');
  await closeMenu(overflow);
  await openMenu(overflow, 'Notebook shortcuts and settings');
  await evaluate('(' + item('Notebook shortcuts and settings') + ').click()');
  await waitFor(() => evaluate('!!document.querySelector(".notebook-shortcuts") && !document.querySelector("[role=menu]")'), 'Overflow could not open the existing shortcuts and settings popover');
  assert.ok(await evaluate('!!document.querySelector(' + JSON.stringify('.notebook-shortcuts select[aria-label="Python environment override"]') + ')'));
  await press('Escape', 27);
  await waitFor(() => evaluate('!document.querySelector(".notebook-shortcuts") && document.activeElement === (' + overflow + ')'), 'Notebook settings did not dismiss on Escape and restore the overflow trigger focus');
  await evaluate('(' + summary + ').focus()');
  await press('Enter', 13, 0, '\r');
  await waitFor(() => evaluate('!!document.querySelector(".notebook-summary-popover")'), 'Summary popover did not open from the toolbar');
  await press('Escape', 27);
  await waitFor(() => evaluate('document.activeElement === (' + summary + ') && !document.querySelector(".notebook-summary-popover")'), 'Summary did not restore focus on Escape');
  if (toolbarOnly) return;

  await evaluate(`document.documentElement.style.setProperty('--color-surface-elevated', '#39304b')`);
  const menu = await (async () => {
    await openMenu(overflow, 'Audit history');
    return evaluate('getComputedStyle(document.querySelector("[role=menu]")).backgroundColor');
  })();
  assert.equal(menu, 'rgb(57, 48, 75)', 'Toolbar menu should track the semantic elevated surface');
  await closeMenu(overflow);
  await evaluate(`document.documentElement.style.removeProperty('--color-surface-elevated')`);
  await frames();
}

module.exports = { verifyNotebookToolbar };

