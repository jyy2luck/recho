import assert from 'node:assert/strict';
import {readFileSync, readdirSync} from 'node:fs';
import test from 'node:test';
import {runInNewContext} from 'node:vm';

const root = new URL('../desktop/src/webview/', import.meta.url);
const read = name => readFileSync(new URL(name, root), 'utf8');
const english = JSON.parse(read('en-US.json'));

test('English covers static labels and keeps substitution parameters', () => {
  const parameters = text => (text.match(/\{\d+\}/g) ?? []).sort();
  for (const [key, value] of Object.entries(english)) {
    assert.ok(value.trim(), key);
    assert.deepEqual(parameters(value), parameters(key), key);
    assert.doesNotMatch(value, /<\/script/i);
  }
  for (const file of ['../webview.html', ...readdirSync(root)]) {
    if (!/\.(html|js)$/.test(file)) continue;
    const pattern = file.endsWith('.js') ? /\bt\((['"])([^'"\n]+)\1\)/g
      : /(?:>|(?:title|aria-label|placeholder|alt)=("))([^<>"]+)(?:<|")/g;
    for (const [, , text] of read(file).matchAll(pattern)) {
      const key = file.endsWith('.js') ? text : text.trim();
      if (/\p{Script=Han}/u.test(key) && key !== '简体中文') assert.ok(Object.hasOwn(english, key), key);
    }
  }
});

test('format messages without translating or reinterpreting user values', () => {
  for (const translations of [{}, english]) {
    const t = runInNewContext(read('i18n.js') + '\nt', {
      translations, document: {documentElement: {lang: 'zh-CN'}},
    });
    const value = '请求{1}$&';
    assert.equal(t`删除「${value}」？`, translations === english ? 'Delete “请求{1}$&”?' : '删除「请求{1}$&」？');
    assert.equal(t('missing'), 'missing');
    assert.equal(t('constructor'), 'constructor');
  }
});
