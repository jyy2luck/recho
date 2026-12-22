import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {runInNewContext} from './webview-context.mjs';

const source = readFileSync(new URL('../desktop/src/webview/rule_tree.js', import.meta.url), 'utf8');

test('quit only prompts for added or edited drafts in this session', () => {
  const saved = {part: 'files', entry: {name: 'sample', text: 'old'}};
  const {changedRuleDrafts, cacheRuleDraft} = runInNewContext(
    source + '\n({changedRuleDrafts, cacheRuleDraft})',
    {startupRuleWorkspace: {drafts: {old: saved}}, ruleViews: [], send() {}});
  assert.equal(changedRuleDrafts().length, 0);
  cacheRuleDraft('new', saved);
  cacheRuleDraft('old', {...saved, entry: {...saved.entry, text: 'edit'}});
  assert.equal(changedRuleDrafts().length, 2);
  cacheRuleDraft('old', saved);
  assert.equal(changedRuleDrafts()[0][0], 'new');
  cacheRuleDraft('new', null);
  assert.equal(changedRuleDrafts().length, 0);
});

test('discarding a rule draft removes persisted edits and restores the saved entry', () => {
  const sent = [];
  const {ruleTextKey, cacheRuleDraft, discardRuleDraft, ruleTreeEntries} = runInNewContext(
    source + '\n({ruleTextKey, cacheRuleDraft, discardRuleDraft, ruleTreeEntries})',
    {startupRuleWorkspace: {}, ruleViews: [], drawWorkbenchTabs() {}, send: msg => sent.push(msg)});
  for (const part of ['files', 'values']) {
    const entry = {name: 'sample', id: '1', text: 'saved'};
    const view = {part, data: {[part]: [entry]}};
    const key = ruleTextKey(part, entry);
    cacheRuleDraft(key, {part, previous: entry, entry: {...entry, text: 'edited'}});
    assert.equal(ruleTreeEntries(view).get(key).entry.text, 'edited');
    discardRuleDraft(view, key);
    assert.equal(ruleTreeEntries(view).get(key).entry.text, 'saved');
    assert.equal(sent.at(-1).key, key);
    assert.equal(sent.at(-1).draft, null);
  }
});

test('editor preserves MCP rule text and highlights operations and Value references', () => {
  const rules = readFileSync(new URL('../desktop/src/webview/rules.js', import.meta.url), 'utf8');
  const {highlightRuleLine, ruleOperations} = runInNewContext(`${rules}\n({highlightRuleLine, ruleOperations})`, {
    document: {getElementById: () => ({addEventListener() {}})},
    make: (_, text, style) => ({text, style}),
  });
  for (const op of ['resBody', 'reqScript', 'resScript', 'afterReqScript', 'afterResScript']) {
    const line = `api.example.test/path ${op}://{MCP data} includeFilter://m:POST`;
    const parts = [];
    highlightRuleLine(line, null, {append: (...tokens) => parts.push(...tokens)}, ruleOperations);
    assert.equal(parts.map(p => p.text ?? p).join(''), line);
    assert.deepEqual(parts.filter(p => p.style).map(p => p.style),
      ['rule-pattern', 'rule-operation', 'rule-operand', 'rule-operation', 'rule-operand']);
  }
});

test('editor find handles literals, case, Unicode word boundaries and regular expressions', () => {
  const rules = readFileSync(new URL('../desktop/src/webview/rules.js', import.meta.url), 'utf8');
  const find = runInNewContext(rules + '\neditorPattern', {
    RegExp,
    document: {getElementById: () => ({addEventListener() {}})},
  });
  assert.deepEqual('A.b axb a.b'.match(find('a.b')), ['A.b', 'a.b']);
  assert.deepEqual('A.b a.b'.match(find('a.b', true)), ['a.b']);
  assert.deepEqual('游戏 游戏中心'.match(find('游戏', false, true)), ['游戏']);
  assert.deepEqual('a1 a2'.match(find('a[12]', false, false, true)), ['a1', 'a2']);
  assert.throws(() => find('[', false, false, true), {name: 'SyntaxError'});
});

test('refreshing selected rules and Values never builds a second editor in navigation', () => {
  const {selectRuleText, ruleTextKey} = runInNewContext(`${source}\n({selectRuleText, ruleTextKey})`, {
    startupRuleWorkspace: {}, make: () => assert.fail('sidebar built editor content'),
  });
  for (const [part, navigation] of [['files', 'rules'], ['values', 'values']]) {
    const entry = {name: 'MCP', id: '1', text: '* resBody://{data}'};
    const key = ruleTextKey(part, entry);
    const view = {part, navigation, data: {[part]: [entry]}, selected: key,
      items: {querySelectorAll: () => []}, editor: {replaceChildren() {}}};
    selectRuleText(view, key);
    assert.equal(view.selected, key);
    selectRuleText(view, null);
    assert.equal(view.selected, null);
  }
});

function treeFixture() {
  const requests = [];
  const functions = runInNewContext(`${source}\n({paintRuleTreeSelection, selectRuleTreeRow, ruleFolderKey, ruleTextKey, moveRuleTreeNodes, deleteRuleTreeNodes, sortedRuleTreeOrder});`, {
    startupRuleWorkspace: {folders: {values: ['Source', 'Destination']}},
    ruleData: (_view, action) => requests.push(JSON.parse(JSON.stringify(action))),
  });
  const values = [
    {id: 'a', name: 'First', group: 'Source'},
    {id: 'b', name: 'Second', group: 'Source'},
    {id: 'c', name: 'Third'},
    {id: 'd', name: 'Fourth', group: 'Destination'},
  ];
  const keys = values.map(value => functions.ruleTextKey('values', value));
  const view = {part: 'values', data: {values, treeRevision: 'revision'}, editor: {querySelector: () => null}};
  return {...functions, view, keys, requests};
}

test('does not toggle batch selection markers on first paint', () => {
  const {view, keys, paintRuleTreeSelection} = treeFixture();
  const markers = new Map();
  const controls = keys.map(ruleSelect => ({dataset: {ruleSelect},
    toggleAttribute: (_, force) => markers.set(ruleSelect, force), setAttribute() {}, removeAttribute() {}}));
  view.items = {querySelectorAll: () => controls};
  paintRuleTreeSelection(view);
  assert.deepEqual([...markers.values()], [false, false, false, false]);
  view.selected = keys[0];
  view.ruleSelection = new Set(keys.slice(0, 2));
  paintRuleTreeSelection(view);
  assert.deepEqual([...markers.values()], [true, true, false, false]);
});

test('selects visible ranges and toggles individual rows', () => {
  const {view, keys, selectRuleTreeRow} = treeFixture();
  const controls = keys.map(ruleSelect => ({dataset: {ruleSelect}, closest: () => null,
    toggleAttribute() {}, setAttribute() {}, removeAttribute() {}}));
  view.items = {querySelectorAll: () => controls};
  view.selected = keys[0];
  selectRuleTreeRow(view, keys[2], {shiftKey: true});
  assert.deepEqual([...view.ruleSelection], keys.slice(0, 3));
  selectRuleTreeRow(view, keys[1], {ctrlKey: true});
  selectRuleTreeRow(view, keys[3], {metaKey: true});
  assert.deepEqual([...view.ruleSelection], [keys[0], keys[2], keys[3]]);
  assert.equal(view.selected, keys[0]);
});

test('moves selected entries together and deletes a selected folder with its contents once', () => {
  const {view, keys, requests, ruleFolderKey, moveRuleTreeNodes, deleteRuleTreeNodes} = treeFixture();
  moveRuleTreeNodes(view, [keys[1], keys[0]], 'Destination');
  assert.deepEqual(requests.shift(), {part: 'values', type: 'reorder_tree', expected: 'revision',
    order: [[2, null], [3, null], [0, 'Destination'], [1, 'Destination']]});
  deleteRuleTreeNodes(view, [ruleFolderKey('Source'), keys[0], keys[2]]);
  assert.deepEqual(requests.shift(), {part: 'values', type: 'delete_tree', expected: 'revision', positions: [0, 1, 2]});
});

test('sorts sibling folders first and keeps undated entries after dated entries', () => {
  const {view, keys, ruleFolderKey, sortedRuleTreeOrder} = treeFixture();
  view.data.modified = {a: '2026-01-02T12:00:00.000Z', d: '2026-01-03T12:00:00.000Z'};
  const first = ruleFolderKey('Source');
  const second = ruleFolderKey('Destination');
  assert.deepEqual([...sortedRuleTreeOrder(view, 'name-asc')], [second, keys[3], first, keys[0], keys[1], keys[2]]);
  assert.deepEqual([...sortedRuleTreeOrder(view, 'name-desc')], [first, keys[1], keys[0], second, keys[3], keys[2]]);
  assert.deepEqual([...sortedRuleTreeOrder(view, 'modified-asc')], [first, keys[0], keys[1], second, keys[3], keys[2]]);
  assert.deepEqual([...sortedRuleTreeOrder(view, 'modified-desc')], [second, keys[3], first, keys[0], keys[1], keys[2]]);
});

test('marks each side at its own line numbers after insertions and deletions', () => {
  const diffLines = runInNewContext(`${source}\nruleDiffLines;`, {startupRuleWorkspace: {}});
  const memberships = ([left, right]) => [left, right].map(side => [1, 2, 3, 4].filter(side.includes));
  assert.deepEqual(Array.from(memberships(diffLines('  start\n- gone\n  same\n+ new\n+ next\n'))), [[2], [3, 4]]);
  assert.deepEqual(Array.from(memberships(diffLines(null, 'start\nold\nend', 'start\nnew\nother\nend'))), [[2], [2, 3]]);
});

test('external saves update open rules and values while preserving a conflicted draft', () => {
  const rules = readFileSync(new URL('../desktop/src/webview/rules.js', import.meta.url), 'utf8');
  const requests = [];
  const {ruleViews, ruleDrafts, ruleTextKey, receiveRules, ruleRequest} = runInNewContext(`${source}\n${rules}
    drawRules = view => showRuleDraftConflict(view);
    refreshRuleTree = (view, key) => { view.displayed = ruleTreeEntries(view).get(key).entry.text; };
    ({ruleViews, ruleDrafts, ruleTextKey, receiveRules, ruleRequest});`, {
    startupRuleWorkspace: {},
    document: {getElementById: () => ({addEventListener() {}})},
    navigationDocuments: new Map(),
    drawWorkbenchTabs() {},
    workspaceButton() {},
    TextEncoder,
    send: message => requests.push(message),
  });
  function open(part, entry) {
    const view = {part, data: {[part]: [entry], treeRevision: 'before'}, selected: ruleTextKey(part, entry),
      target: {isConnected: true}, editor: {querySelector: () => true}, displayed: entry.text,
      conflict: {append(message) { this.firstChild = message; }, replaceChildren() { this.firstChild = null; }}};
    ruleViews.add(view);
    return view;
  }
  const file = {name: 'Rule', text: '# original'};
  const value = {id: 'resource', name: 'Resource', text: 'original'};
  const rule = open('files', file);
  const resource = open('values', value);
  resource.displayed = 'my draft';
  ruleDrafts.set(resource.selected, {part: 'values', previous: value, entry: {...value, text: resource.displayed}});

  ruleRequest({type: 'load', part: 'files'}, () => {});
  receiveRules({type: 'rule_workspace_changed'});
  assert.equal(requests.length, 1);
  receiveRules({type: 'rule_workspace', request: requests.shift().request});
  const sync = requests.shift();
  assert.equal(sync.action.type, 'sync');
  receiveRules({type: 'rule_workspace', request: sync.request, data: {
    files: {files: [{...file, text: '# external', enabled: false}], treeRevision: 'after'},
    values: {values: [{...value, text: 'external'}], treeRevision: 'after'},
  }});
  assert.equal(rule.displayed, '# external');
  assert.equal(rule.data.files[0].enabled, false);
  assert.equal(resource.data.values[0].text, 'external');
  assert.equal(resource.displayed, 'my draft');
  assert.equal(ruleDrafts.get(resource.selected).previous, value);
  assert.match(resource.conflict.firstChild, /当前草稿已保留/);
});

test('resource links resolve script bindings, absolute paths and ambiguous names', () => {
  const {referencedRuleValue: find, ruleValueChoices} = runInNewContext(source + '\n({referencedRuleValue,ruleValueChoices})', {startupRuleWorkspace: {}});
  const values = [
    {id: '1', kind: 'python', group: 'a', name: 'same'},
    {id: '2', kind: 'javascript', group: 'b', name: 'same'},
    {id: '3', kind: 'text', group: '', name: 'same'},
  ];
  assert.equal(find(values, {}, 'same', true), null);
  assert.equal(find(values, {}, 'same', false).id, '3');
  assert.equal(find(values, {}, '/b/same', true).id, '2');
  assert.equal(find(values, {old: '1'}, 'old', true).id, '1');
  for (const operation of ['afterReqScript', 'afterResScript']) {
    assert.deepEqual([...ruleValueChoices(values, {operation, prefix: ''})], ['{a.same}', '{b.same}']);
  }
});
