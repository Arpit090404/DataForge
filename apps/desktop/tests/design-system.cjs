const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '../src');
const css = fs.readFileSync(path.join(root, 'styles.css'), 'utf8');
const entry = fs.readFileSync(path.join(root, 'main.tsx'), 'utf8');
const tailwind = fs.readFileSync(path.join(root, 'tailwind.css'), 'utf8');
const button = fs.readFileSync(path.join(root, 'components/ui/button.tsx'), 'utf8');
const tokens = css.slice(0, css.indexOf('}') + 1);
const rules = css.slice(tokens.length);
assert.match(entry, /import '@fontsource-variable\/inter'/, 'Inter Variable must be bundled for offline desktop use');
assert.match(tokens, /--font-family-ui:"Inter Variable",Inter,"Segoe UI",Arial,sans-serif/, 'UI font stack must use the bundled Inter Variable font');
for (const selector of ['.titlebar-brand', '.left-sidebar .source-name', '.session-results-trigger', '.session-result-name']) {
  assert.match(rules, new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\{[^}]*font-size:var\\(--font-size-component\\)`), `${selector} must use the sidebar primary text role`);
}
for (const selector of ['.left-sidebar .source-meta', '.session-result-meta']) {
  assert.match(rules, new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\{[^}]*font-size:var\\(--font-size-secondary\\)`), `${selector} must use the sidebar supporting text role`);
}
for (const token of ['app-bg', 'sidebar', 'surface', 'surface-secondary', 'surface-elevated', 'hover', 'selected', 'text', 'text-secondary', 'text-muted', 'border', 'input-border', 'focus-ring', 'action', 'destructive', 'success', 'warning', 'error']) {
  assert.match(tokens, new RegExp(`--color-${token}:`), `Missing semantic color ${token}`);
}
assert.doesNotMatch(rules, /^\.ui-(?:input|select|textarea)(?:\s*,|\s*\{)/m, 'Legacy shared form styles must not compete with Tailwind');
assert.match(tailwind, /@import "tailwindcss\/utilities\.css"/, 'Tailwind utilities are missing');
assert.doesNotMatch(tailwind, /preflight\.css|@import "tailwindcss"/, 'Preflight must stay disabled during the pilot');
assert.match(tailwind, /--color-primary: var\(--color-action\)/, 'Tailwind must use the existing action token');
assert.match(button, /@base-ui\/react\/button/, 'Button must use the selected Base UI foundation');
assert.doesNotMatch(rules, /(?:^|[{},])\s*button\s*(?:,[^{]*)?\{[^}]*font:inherit/, 'Unlayered button font reset overrides shared Button typography');
for (const variant of ['primary', 'secondary', 'ghost', 'destructive', 'icon']) {
  assert.match(button, new RegExp(`\\b${variant}:`), `Missing Button variant ${variant}`);
}
assert.doesNotMatch(rules, /^\.ui-button(?:--[\w-]+)?\s*\{/m, 'Legacy Button styling must not compete with Tailwind');
assert.doesNotMatch(rules, /\.(?:primary|secondary|icon|text)-button\s*\{/, 'Legacy button styling must use the shared Button rules');
const notebook = fs.readFileSync(path.join(root, 'Notebook.tsx'), 'utf8');
assert.match(notebook, /className="notebook-home-actions"/);
assert.match(rules, /\.notebook-home-row>\.notebook-home-actions\{grid-column:4;/);
assert.match(rules, /\.notebook-home-row>\.notebook-home-actions\{grid-column:2;grid-row:1\/3/);
assert.doesNotMatch(rules, /\.notebook-home-row>\.ui-button\b/, 'The open button must stay in the name column at every width');
for (const [name, source] of [['styles.css', rules], ...['App.tsx', 'Notebook.tsx'].map(name => [name, fs.readFileSync(path.join(root, name), 'utf8')])]) {
  assert.doesNotMatch(source, /#[\da-f]{3,8}\b|\brgba?\s*\(/i, `${name} has a color outside the token palette`);
  if (name.endsWith('.tsx')) for (const match of source.matchAll(/\bsize=\{(\d+)\}/g)) {
    assert.ok([14, 16, 20, 28].includes(Number(match[1])), `${name} uses an undocumented icon size ${match[1]}`);
  }
}
function luminance(hex) {
  const channels = hex.match(/[\da-f]{2}/gi).map(channel => parseInt(channel, 16) / 255);
  const [red, green, blue] = channels.map(value => value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4);
  return red * 0.2126 + green * 0.7152 + blue * 0.0722;
}
function color(name) {
  const value = tokens.match(new RegExp(`--color-${name}:(#[\\da-f]{6})`, 'i'))?.[1];
  assert.ok(value, `Missing six-digit color ${name}`);
  return luminance(value.slice(1));
}
for (const name of ['text', 'text-secondary', 'text-muted']) {
  assert.ok((color(name) + 0.05) / (color('hover') + 0.05) >= 4.5, `${name} must remain readable on the lightest surface`);
}
assert.ok((color('text-secondary') + 0.05) / (color('selected') + 0.05) >= 4.5,
  'Secondary controls must remain readable on the selected surface');
assert.ok((color('text-subtle') + 0.05) / (color('hover') + 0.05) < 3,
  'The subtle tier is reserved for nonessential decoration');
const contentRules = rules.replaceAll('.notebook-path-divider{color:var(--color-text-subtle)}', '')
  .replaceAll('.breadcrumb-separator{color:var(--color-text-subtle);', '.breadcrumb-separator{');
assert.doesNotMatch(contentRules, /(?:^|[;{])color:var\(--color-text-subtle\)/,
  'The decorative subtle tier must not color application text');
const foregrounds = ['text', 'text-secondary', 'text-muted', 'text-subtle'].map(color);
assert.ok(foregrounds.every((value, index) => index === 0 || foregrounds[index - 1] > value),
  'Foreground roles must have distinct descending brightness');
assert.match(tokens, /--font-weight-semibold:600;/, 'Interface labels must use semibold 600');
console.log('Design token checks passed.');
