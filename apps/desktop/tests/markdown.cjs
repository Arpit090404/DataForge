const assert = require('node:assert/strict');
const path = require('node:path');
const Module = require('node:module');
const esbuild = require('esbuild');
const React = require('react');
const { renderToStaticMarkup } = require('react-dom/server');

const filename = path.resolve(__dirname, '../src/Markdown.tsx');
const compiled = esbuild.buildSync({
  entryPoints: [filename], bundle: true, platform: 'node', format: 'cjs',
  jsx: 'automatic', external: ['react', 'react-dom'], write: false,
}).outputFiles[0].text;
const markdownModule = new Module(filename, module);
markdownModule.filename = filename;
markdownModule.paths = Module._nodeModulePaths(path.dirname(filename));
markdownModule._compile(compiled, filename);
const render = (text, citation) => renderToStaticMarkup(React.createElement(markdownModule.exports.Markdown, { text, citation }));

const prose = render('# Heading\n\nFirst  line\nSecond line\n\n**Bold**, *italic*, ~~old~~ and [link](https://example.com).');
for (const expected of ['<h1>Heading</h1>', 'First  line\nSecond line', '<strong>Bold</strong>', '<em>italic</em>', '<del>old</del>', 'href="https://example.com"']) {
  assert.ok(prose.includes(expected), expected);
}
const unsafe = render([
  '<img src=x onerror=alert(1)>', '', '[bad](javascript:alert) [bad](data:text/html) [bad](file:///secret)',
  '![Remote image](https://example.com/track.png)', '[bad](/local) [bad](&#106;avascript:alert)',
].join('\n'));
assert.ok(unsafe.includes('&lt;img'));
assert.ok(unsafe.includes('Remote image'));
assert.doesNotMatch(unsafe, /<img|href=|<link/);
assert.ok(render('<test@example.com>').includes('href="mailto:test@example.com"'));

const code = ['Intro', '', '~~~sql', 'SELECT <name>', '  FROM table', ''].join('\n');
const incomplete = render(code);
const completed = render(code + '~~~');
assert.equal(incomplete, completed);
assert.ok(completed.includes('<code class="language-sql">SELECT &lt;name&gt;\n  FROM table\n</code>'));

const nested = render('- parent\n\n  3. child\n     - **grandchild**\n  4. sibling\n- next');
assert.match(nested, /<li>\s*<p>parent<\/p>\s*<ol start="3">\s*<li>child\s*<ul>\s*<li><strong>grandchild<\/strong>/);
const tasks = render('- [x] done');
assert.match(tasks, /type="checkbox"[^>]*disabled=""/);

const table = render('| Region | Revenue | Status |\n| --- | --- | :---: |\n| A\\|B | **$1,234.50** | ok |\n| West | ($200.00) | no |\n| East | — | ok |');
assert.ok(table.includes('aria-label="Markdown table" tabindex="0"'));
assert.match(table, /<th[^>]+style="text-align:right"[^>]*>Revenue<\/th>/);
assert.match(table, /<td[^>]+style="text-align:right"[^>]*><strong>\$1,234\.50<\/strong><\/td>/);
assert.match(table, /<th[^>]+style="text-align:center"[^>]*>Status<\/th>/);
assert.ok(table.includes('A|B'));

const cited = render('**[EV-chat-abc]** and '+String.fromCharCode(96)+'[EV-chat-abc]'+String.fromCharCode(96), id => React.createElement('b', null, id));
assert.match(cited, /<strong><span><b>EV-chat-abc<\/b><\/span><\/strong>/);
assert.ok(cited.includes('<code>[EV-chat-abc]</code>'));
console.log('Markdown rendering checks passed.');
