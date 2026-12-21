import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {runInNewContext} from './webview-context.mjs';

const source = readFileSync(new URL('../desktop/src/webview/toolbox_utilities.js', import.meta.url), 'utf8');
const {toolboxRegexTask, toolboxTimestamp, toolboxUuids} = runInNewContext(
  source + '\n({toolboxRegexTask, toolboxTimestamp, toolboxUuids})', {networkId: randomUUID},
);

test('converts seconds, milliseconds and ISO dates and validates calendar input', () => {
  assert.match(toolboxTimestamp('seconds', '-0.125'), /1969-12-31T23:59:59\.875Z/);
  assert.match(toolboxTimestamp('milliseconds', '1700000000123'), /2023-11-14T22:13:20\.123Z/);
  assert.match(toolboxTimestamp('date', '2024-02-29T13:50:00+08:00'), /2024-02-29T05:50:00\.000Z/);
  assert.throws(() => toolboxTimestamp('date', '2023-02-29'), /日期无效/);
  assert.throws(() => toolboxTimestamp('seconds', 'Infinity'), /有效的时间戳/);
});

test('generates distinct UUID v4 values with configurable case and hyphens', () => {
  const values = toolboxUuids(3, true, false).split('\n');
  assert.equal(new Set(values).size, 3);
  for (const uuid of values) assert.match(uuid, /^[0-9A-F]{12}4[0-9A-F]{3}[89AB][0-9A-F]{15}$/);
  assert.throws(() => toolboxUuids(1001, false, true), /1000/);
});

test('matches groups and supports flags and capture substitutions', () => {
  const operation = {pattern: '^(GET|POST) (.*)$', flags: 'gim', input: 'GET /a\nPost /b'};
  assert.equal(toolboxRegexTask(operation), '1. [0] ["GET /a","GET","/a"]\n2. [7] ["Post /b","Post","/b"]');
  assert.equal(toolboxRegexTask({...operation, substitute: true, replacement: '$2'}), '/a\n/b');
  assert.throws(() => toolboxRegexTask({pattern: 'a', flags: 'g', input: 'a'.repeat(2001),
    substitute: true, replacement: 'b'}), /匹配结果太多/);
});
