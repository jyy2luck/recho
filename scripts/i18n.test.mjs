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
      englishLabels: english, document: {documentElement: {lang: translations === english ? 'en-US' : 'zh-CN'}},
    });
    const value = '请求{1}$&';
    assert.equal(t`删除「${value}」？`, translations === english ? 'Delete “请求{1}$&”?' : '删除「请求{1}$&」？');
    assert.equal(t('missing'), 'missing');
    assert.equal(t('constructor'), 'constructor');
  }
});

test('switch languages in place without translating user data or stale labels', () => {
  const element = {toggleAttribute() {}, value: '设置'};
  const document = {documentElement: {lang: 'zh-CN'}, querySelectorAll: () => [element]};
  const {bindMarkup, bindLabel, changeLanguage, t} = runInNewContext(
    read('i18n.js') + '\n({bindMarkup, bindLabel, changeLanguage, t})',
    {document, englishLabels: english, systemLocale: 'en-US'},
  );
  const label = {nodeValue: ' 设置 '};
  const dynamic = {};
  const title = {nodeValue: '请求头'};
  const names = t.table(() => ({settings: t('设置')}));
  bindMarkup(element, label);
  bindMarkup(element, title);
  bindLabel(element, dynamic, () => t('请求头'));
  title.nodeValue = '设置';
  for (const [preference, locale] of [['system', 'en-US'], ['zh-CN', 'zh-CN'], ['en-US', 'en-US']]) {
    assert.equal(changeLanguage(preference), true);
    assert.equal(document.documentElement.lang, locale);
    assert.equal(changeLanguage(locale), false);
    const expected = locale === 'en-US' ? english : {};
    assert.equal(names.settings, expected['设置'] ?? '设置');
    assert.equal(label.nodeValue, ' ' + names.settings + ' ');
    assert.equal(dynamic.nodeValue, expected['请求头'] ?? '请求头');
    assert.equal(element.value, '设置');
    assert.equal(title.nodeValue, '设置');
  }
});

test('MCP instructions and feedback have English translations for every client', () => {
  const translate = runInNewContext(read('i18n.js') + '\n' + read('settings.js') + '\nmcpMessage', {
    englishLabels: english, document: {documentElement: {lang: 'en-US'}},
  });
  const source = read('../mcp_ui.rs').split('#[cfg(test)]')[0];
  const messages = [...source.matchAll(/"([^"\n]*\p{Script=Han}[^"\n]*)"/gu)];
  assert.ok(messages.length);
  for (const [, message] of messages) {
    const example = message.replace('{}', 'Cursor').replace('{error}', 'disk full');
    assert.doesNotMatch(translate(example), /\p{Script=Han}/u, message);
  }
  assert.equal(translate('无法读取 Codex 配置：路径 $&'), 'Cannot read the Codex configuration: 路径 $&');
});

test('built-in scripts follow language changes without rewriting previous copies', () => {
  const {templates, starter, changeLanguage} = runInNewContext(
    read('i18n.js') + '\n' + read('script_templates.js') +
    '\n({templates: builtInScriptTemplates, starter: pythonScriptStarter, changeLanguage})', {
      englishLabels: english, startupRuleWorkspace: {},
      document: {documentElement: {lang: 'zh-CN'}, querySelectorAll: () => []},
    });
  const original = templates.map(entry => entry.content);
  assert.match(starter.request, /打印请求/);
  changeLanguage('en-US');
  assert.doesNotMatch(JSON.stringify(templates), /\p{Script=Han}/u);
  assert.match(starter.request, /Print the request URL/);
  assert.match(original[0].text, /打印请求/);
  changeLanguage('zh-CN');
  assert.deepEqual(templates.map(entry => entry.content), original);
});
