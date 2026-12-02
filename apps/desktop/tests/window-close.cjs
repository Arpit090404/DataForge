const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const desktop = path.resolve(__dirname, '..');
const app = fs.readFileSync(path.join(desktop, 'src/App.tsx'), 'utf8');
const windowApi = fs.readFileSync(require.resolve('@tauri-apps/api/window'), 'utf8');
const capability = JSON.parse(fs.readFileSync(path.join(desktop, 'src-tauri/capabilities/default.json'), 'utf8'));

assert.match(app, /\.onCloseRequested\(/, 'The app must intercept close requests to protect unsaved edits');
assert.match(windowApi, /async onCloseRequested\(handler\)[\s\S]*?await this\.destroy\(\)/, 'The installed Tauri close listener must destroy an allowed window');
assert.ok(capability.permissions.includes('core:window:allow-destroy'), 'The close listener needs core:window:allow-destroy to finish closing');
console.log('Window close permission chain passed.');
