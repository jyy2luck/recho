import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {runInNewContext} from 'node:vm';

const source = readFileSync(new URL('../desktop/src/webview/rule_tree.js', import.meta.url), 'utf8');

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
