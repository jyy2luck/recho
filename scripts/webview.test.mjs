import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {Script} from 'node:vm';
import {runInNewContext} from './webview-context.mjs';

test('failed port edits stay in settings and never leave a dismissible error', () => {
  const source = readFileSync(new URL('../desktop/src/webview/shell.js', import.meta.url), 'utf8');
  const receive = source.slice(source.indexOf('window.rechoReceive ='), source.indexOf('\nupdateClearTitle();', source.indexOf('window.rechoReceive =')));
  const messages = [];
  const errors = [];
  const window = {};
  const ignored = {receive() {}};
  runInNewContext(source.slice(source.indexOf('function portConflictText'), source.indexOf('function renderProxy()')) + receive, {
    window, settings: {receive: event => messages.push(event.message)}, certificates: ignored, mcp: ignored,
    history: {}, status: {}, updateActions() {}, report: message => errors.push(message),
  });
  for (const port of [9090, 8989]) {
    window.rechoReceive({type: 'error', message: 'Proxy port ' + port + ' is already in use'});
    assert.ok(messages.at(-1).includes('端口 ' + port + ' 已被占用'));
  }
  window.rechoReceive({type: 'error', message: 'disk full'});
  assert.deepEqual(errors, ['disk full']);
});

test('workbench scripts parse together in WebView load order', () => {
  const root = new URL('../desktop/src/', import.meta.url);
  const html = readFileSync(new URL('webview.html', root), 'utf8');
  const parts = [...html.matchAll(/\{(\w+)_js\}/g)];
  assert.ok(parts.some(([, name]) => name === 'script_templates'));
  const source = parts.map(([, name]) => readFileSync(new URL(`webview/${name}.js`, root), 'utf8'));
  new Script('"use strict";\n' + source.join('\n'));
});

test('updates report the actual source, progress and install only after a separate click', () => {
  const source = readFileSync(new URL('../desktop/src/webview/settings.js', import.meta.url), 'utf8');
  const make = () => ({classList: {toggle() {}}});
  const status = make();
  const summary = make();
  const notes = {querySelector: () => summary};
  const action = make();
  const select = {value: 'github'};
  let indicator;
  const elements = {
    'settings-update-action': action,
    'settings-update-source': select,
    'settings-update-status': status,
    'settings-update-notes': notes,
    'status-tools': {prepend(button) { indicator = button; }},
  };
  const initialize = new Script(source + '\ninitializeUpdateSettings').runInNewContext({
    make,
    t: (key, value) => typeof key === 'string' ? key : key[0] + value + key[1],
  });
  const sent = [];
  const preferences = [];
  const update = initialize({
    element: id => elements[id],
    send: message => sent.push(message),
    installUpdate: () => sent.push('install'),
    saveTheme: (key, value) => preferences.push([key, value]),
  });
  assert.equal(indicator.hidden, true);
  action.onclick();
  assert.equal(sent[0].type, 'check_update');
  assert.equal(sent[0].source, 'github');
  assert.equal(action.disabled, true);
  assert.equal(select.disabled, true);
  update.receive({state: 'checking', source: 'gitee'});
  assert.equal(status.textContent, '已切换至国内镜像\n正在检查更新…');
  update.receive({state: 'available', source: 'gitee', version: '0.1.0', notes: 'Release notes'});
  assert.equal(indicator.hidden, false);
  assert.equal(select.disabled, false);
  assert.equal(select.value, 'github');
  assert.equal(summary.textContent, 'Release notes');
  assert.equal(action.textContent, '下载更新');
  action.onclick();
  assert.equal(select.disabled, true);
  update.receive({state: 'downloading', source: 'gitee', received: 50, total: 100});
  assert.match(status.textContent, /50%/);
  update.receive({state: 'downloading', source: 'github', received: 0, total: 0});
  assert.equal(status.textContent, '正在下载更新…');
  update.receive({state: 'ready'});
  assert.match(status.textContent, /0\.1\.0/);
  assert.equal(sent[1].type, 'download_update');
  action.onclick();
  assert.equal(sent[2], 'install');
  select.value = 'gitee';
  select.onchange();
  assert.deepEqual(preferences, [['update_source', 'gitee']]);
  assert.equal(sent[3].type, 'check_update');
  assert.equal(sent[3].source, 'gitee');
  assert.equal(indicator.hidden, true);
  assert.equal(select.disabled, true);
  update.receive({state: 'current', source: 'gitee'});
  assert.equal(status.textContent, '已是最新版本');
  update.receive({state: 'current', source: 'github'});
  assert.equal(status.textContent, '已切换至官方源\n已是最新版本');
  update.receive({state: 'error', message: 'Gitee: timeout · GitHub: offline'});
  assert.equal(status.textContent, '更新失败 · 国内镜像: timeout · 官方源: offline');
});
