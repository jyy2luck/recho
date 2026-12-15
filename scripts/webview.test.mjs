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
