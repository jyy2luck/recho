import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {Script} from 'node:vm';

test('workbench scripts parse together in WebView load order', () => {
  const root = new URL('../desktop/src/', import.meta.url);
  const html = readFileSync(new URL('webview.html', root), 'utf8');
  const parts = [...html.matchAll(/\{(\w+)_js\}/g)];
  assert.ok(parts.some(([, name]) => name === 'script_templates'));
  const source = parts.map(([, name]) => readFileSync(new URL(`webview/${name}.js`, root), 'utf8'));
  new Script('"use strict";\n' + source.join('\n'));
});

test('updates report progress and only install after a separate click', () => {
  const source = readFileSync(new URL('../desktop/src/webview/settings.js', import.meta.url), 'utf8');
  const make = () => ({classList: {toggle() {}}});
  const status = make();
  const summary = make();
  const notes = {querySelector: () => summary};
  const action = make();
  let indicator;
  const elements = {
    'settings-update-action': action,
    'settings-update-status': status,
    'settings-update-notes': notes,
    'status-tools': {prepend(button) { indicator = button; }},
  };
  const initialize = new Script(source + '\ninitializeUpdateSettings').runInNewContext({
    make,
    t: (key, value) => typeof key === 'string' ? key : key[0] + value + key[1],
  });
  const sent = [];
  const update = initialize({
    element: id => elements[id],
    send: message => sent.push(message.type),
    installUpdate: () => sent.push('install'),
  });
  assert.equal(indicator.hidden, true);
  action.onclick();
  assert.deepEqual(sent, ['check_update']);
  assert.equal(action.disabled, true);
  update.receive({state: 'available', version: '0.1.0', notes: 'Release notes'});
  assert.equal(indicator.hidden, false);
  assert.equal(summary.textContent, 'Release notes');
  assert.equal(action.textContent, '下载更新');
  action.onclick();
  update.receive({state: 'downloading', received: 50, total: 100});
  assert.match(status.textContent, /50%/);
  update.receive({state: 'ready'});
  assert.match(status.textContent, /0\.1\.0/);
  assert.deepEqual(sent, ['check_update', 'download_update']);
  action.onclick();
  assert.deepEqual(sent, ['check_update', 'download_update', 'install']);
});
