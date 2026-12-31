import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile, readdir, writeFile, stat } from 'node:fs/promises';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import http from 'node:http';
import http2 from 'node:http2';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { deflateRawSync, gzipSync, constants as zlibConstants } from 'node:zlib';
import { startEngine, engineBinary, assertPrivateFile, httpFetch as fetch } from './test-support.mjs';

async function fixture(t) {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'recho-extensions-'));
  const token = 'extensions-isolated-test';
  let engine = await startEngine({ dataDir: directory, token });
  t.after(async () => { await engine.close(); await rm(directory, { recursive: true, force: true }); });
  async function api(route, method = 'GET', data) {
    const response = await fetch(`http://127.0.0.1:${engine.controlPort}${route}`, {
      method, headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
      body: data === undefined ? undefined : JSON.stringify(data),
    });
    return { status: response.status, value: await response.json() };
  }
  async function restart() {
    await engine.close();
    engine = await startEngine({ dataDir: directory, token });
    return engine;
  }
  return { directory, engine, api, restart };
}
async function listen(server) { server.listen(0, '127.0.0.1'); await once(server, 'listening'); return server.address().port; }

test('network conditions apply to matching proxy connections and persist', async t => {
  const { api, engine, restart } = await fixture(t);
  let received = 0;
  const payload = 'x'.repeat(90_000);
  const origin = http.createServer(async (req, res) => {
    for await (const chunk of req) received += chunk.length;
    res.end(payload);
  });
  const port = await listen(origin);
  t.after(() => origin.close());
  const configure = (config) => api('/settings', 'PATCH', { networkCondition: config });
  const send = (proxy, host) => fetch('http://127.0.0.1:' + proxy.proxyPort, {
    method: 'POST', path: 'http://' + host + '/network-condition', body: payload,
  });
  const target = '127.0.0.1:' + port;
  const offline = { enabled: true, pattern: '127.0.0.?:' + port, preset: 'offline' };
  assert.equal((await configure({ ...offline, pattern: 'https://127.0.0.1' })).status, 400);
  assert.equal((await configure({ ...offline, pattern: '127.0.0.*:0' })).status, 400);
  const differentPort = port === 1 ? 2 : port - 1;
  assert.equal((await configure({ ...offline, pattern: '127.0.0.?:' + differentPort })).status, 200);
  assert.equal(await (await send(engine, target)).text(), payload);
  assert.equal(received, payload.length);

  assert.equal((await configure(offline)).status, 200);
  const denied = await send(engine, target);
  assert.equal(denied.status, 502);
  assert.match((await denied.json()).error, /模拟离线/);
  // Exercise the encrypted tunnel path, where offline simulation rejects CONNECT itself.
  assert.equal((await api('/proxy', 'POST', {interceptTLS: false})).status, 200);
  const tunnelStatus = await new Promise((resolve, reject) => {
    const request = http.request('http://127.0.0.1:' + engine.proxyPort, {
      method: 'CONNECT', path: target, headers: { host: target }, agent: false,
    });
    request.once('connect', (response, socket) => {
      socket.destroy();
      resolve(response.statusCode);
    });
    request.once('error', reject);
    request.setTimeout(5000, () => request.destroy(new Error('CONNECT timed out')));
    request.end();
  });
  assert.equal(tunnelStatus, 502);
  assert.equal(received, payload.length);
  const session = (await api('/state')).value.sessions[0];
  assert.deepEqual(session.interceptors, ['网络环境']);
  assert.match(session.error, /模拟离线/);

  assert.equal((await configure({ ...offline, pattern: '[0:0:0:0:0:0:0:1]:' + port })).status, 200);
  const ipv6 = await send(engine, '[::1]:' + port);
  assert.equal(ipv6.status, 502);
  assert.match((await ipv6.json()).error, /模拟离线/);
  const slower = { ...offline, preset: 'slower' };
  assert.equal((await configure(slower)).status, 200);
  const restarted = await restart();
  assert.deepEqual((await api('/settings')).value.networkCondition, slower);
  const before = performance.now();
  assert.equal(await (await send(restarted, target)).text(), payload);
  assert.equal(received, 2 * payload.length);
  assert.ok(performance.now() - before >= 470, '100 ms latency plus paced upload and download');
  assert.equal((await configure({ ...offline, enabled: false })).status, 200);
  assert.equal(await (await send(restarted, target)).text(), payload);
});

test('five rewrite sample categories work through the proxy', async t => {
  const { engine, api } = await fixture(t);
  const seen = [];
  const origin = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    seen.push({ url: req.url, method: req.method, headers: req.headers, body: Buffer.concat(chunks).toString() });
    res.writeHead(200, { 'content-type': 'application/json', 'x-debug': 'origin' });
    res.end('{"message":"original","nested":{"kept":true}}');
  });
  const port = await listen(origin);
  t.after(() => origin.close());
  const sample = await readFile(new URL('./fixtures/rewrite-rules.json', import.meta.url), 'utf8');
  const rulesText = sample.replaceAll('18771', String(port));
  const preview = await api('/rules/import/preview', 'POST', { rulesText });
  assert.equal(preview.status, 200, JSON.stringify(preview.value));
  assert.deepEqual(preview.value.diagnostics, []);
  const imported = await api('/rules/import', 'POST', { rulesText, expected: preview.value.expected });
  assert.equal(imported.status, 200, JSON.stringify(imported.value));
  const { files, enabled } = (await api('/rule-files')).value;
  const activated = await api('/rule-files', 'PUT', {
    enabled: true, files: files.map(file => ({ ...file, enabled: true })), expected: { files, enabled },
  });
  assert.equal(activated.status, 200, JSON.stringify(activated.value));
  const send = (path, method = 'GET', body) => fetch('http://127.0.0.1:' + engine.proxyPort, {
    method, path: 'http://rewrite.test' + path,
    headers: { host: 'rewrite.test', 'x-debug': 'client', ...(body ? { 'content-type': 'application/json' } : {}) }, body,
  });

  const replaced = await send('/replace', 'POST', '{"message":"original request"}');
  assert.deepEqual(await replaced.json(), { message: 'replacement response' });
  assert.equal(seen[0].headers.host, 'rewrite.test');
  assert.deepEqual(JSON.parse(seen[0].body), { message: 'replacement request' });

  const forwarded = await send('/forward');
  assert.equal(forwarded.status, 200);
  assert.equal(seen[1].url, '/target?mode=forwarded');
  assert.equal(seen[1].headers.host, `127.0.0.1:${port}`);
  await forwarded.text();

  const modified = await send('/modify?name=old&unchanged=one%20two&name=older&tmp=drop', 'PUT', '{"name":"demo"}');
  assert.equal(modified.status, 201);
  assert.equal(modified.headers.get('x-rewritten'), 'active');
  assert.equal(modified.headers.get('x-debug'), null);
  assert.deepEqual(await modified.json(), { message: 'edited', nested: { kept: true, added: true } });
  assert.equal(seen[2].method, 'POST');
  assert.equal(seen[2].headers['x-rewrite'], 'active');
  assert.equal(seen[2].headers['x-debug'], undefined);
  assert.equal(seen[2].url, '/modify?name=demo&unchanged=one%20two&name=extra');
  assert.deepEqual(JSON.parse(seen[2].body), { name: 'sample', flag: '1' });
});

async function completedOriginal(api, id) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const original = (await api('/history/' + id)).value.originalResponse;
    if (original?.bodyComplete || original?.bodyNotice) return original;
    await new Promise(resolve => setTimeout(resolve, 20));
  }
  assert.fail('Original response was not published');
}

test('rule files apply atomically to real traffic and retain capture provenance', async t => {
  const { engine, api, restart } = await fixture(t);
  let upstreamHits = 0;
  const origin = http.createServer((req, res) => {
    upstreamHits++;
    res.writeHead(201, { 'x-origin-saw': req.headers['x-marker'] || 'none' });
    res.end('upstream');
  });
  const authority = '127.0.0.1:' + await listen(origin);
  t.after(() => origin.close());
  const send = (path, method = 'GET') => fetch('http://127.0.0.1:' + engine.proxyPort, {
    method, path: 'http://' + authority + path, headers: { host: authority },
  });
  const lines = [
    '# 本地开发',
    authority + '/v1/users file://{users.json} includeFilter://m:GET',
    authority + '/direct statusCode://503',
    authority + '/forward replaceStatus://503 reqHeaders://x-marker=file resHeaders://x-test=hit',
    authority + '/empty replaceStatus://204',
    authority + '/head file://{users.json}',
  ];
  const { files, enabled } = (await api('/rule-files')).value;
  const initial = { files, enabled };
  const values = [{ id: 'users', name: 'users.json', kind: 'json', text: '{"id":42}' }];
  assert.equal((await api('/rules/values', 'PUT', { values, expected: [] })).status, 200);
  const workspace = {
    enabled: true,
    files: [{ name: 'dev', group: 'local', text: lines.join('\n'), enabled: true }],
  };
  const publish = (expected, workspace) => api('/rule-files', 'PUT', { expected, ...workspace });
  const published = await publish(initial, workspace);
  assert.equal(published.status, 200);
  assert.deepEqual(published.value.files, workspace.files);
  assert.deepEqual(published.value.valueReferences['users.json'].map(ref => ref.line), [2, 6]);

  const mock = await send('/v1/users/42');
  assert.equal(mock.status, 200);
  assert.deepEqual(await mock.json(), { id: 42 });
  assert.equal(upstreamHits, 0);
  const session = (await api('/state')).value.sessions[0];
  assert.equal(session.ruleSources, undefined);
  const hit = { file: 'dev', group: 'local', line: 2, text: lines[1] };
  assert.deepEqual((await api('/history/' + session.id)).value.ruleSources, [hit]);
  assert.equal((await send('/v1/users-old')).status, 201);
  assert.equal((await send('/v1/users/42', 'POST')).status, 201);
  assert.equal(upstreamHits, 2);
  assert.equal((await send('/direct')).status, 503);
  assert.equal(upstreamHits, 2);
  const forwarded = await send('/forward');
  assert.equal(forwarded.status, 503);
  assert.equal(await forwarded.text(), 'upstream');
  assert.equal(forwarded.headers.get('x-origin-saw'), 'file');
  assert.equal(forwarded.headers.get('x-test'), 'hit');
  assert.equal(upstreamHits, 3);
  const forwardedCapture = (await api('/state')).value.sessions[0];
  const forwardedHistory = (await api('/history/' + forwardedCapture.id)).value;
  assert.match(forwardedHistory.originalRequest.headers, /host: 127\.0\.0\.1:/);
  assert.doesNotMatch(forwardedHistory.originalRequest.headers, /x-marker:/);
  assert.equal(forwardedHistory.originalResponse.startLine, '201 Created');
  assert.equal(forwardedHistory.originalResponse.bodyPreview, undefined);

  const broken = structuredClone(workspace);
  broken.files[0].text += '\n* unsupported://broken';
  const invalid = await publish(workspace, broken);
  assert.equal(invalid.status, 400);
  assert.match(invalid.value.error, /dev:7/);
  assert.equal((await publish(initial, workspace)).status, 409);
  assert.equal((await send('/direct')).status, 503);
  assert.equal(upstreamHits, 3);
  const newValues = [{ ...values[0], text: '{"id":43}' }];
  assert.equal((await api('/rules/values', 'PUT', { values: newValues, expected: values })).status, 200);
  assert.deepEqual(await (await send('/v1/users/42')).json(), { id: 43 });
  for (const [path, method, status] of [['/empty', 'GET', 204], ['/head', 'HEAD', 200]]) {
    const response = await send(path, method);
    assert.equal(response.status, status);
    assert.equal(await response.text(), '');
    const capture = (await api('/state')).value.sessions[0];
    assert.equal(capture.responseBytes, 0);
    assert.equal(capture.error, null);
    if (path === '/empty') {
      const original = await completedOriginal(api, capture.id);
      assert.equal(original.startLine, '201 Created');
      assert.equal(original.bodyPreview, 'upstream');
    }
  }
  const disabled = { ...workspace, enabled: false };
  assert.equal((await publish(workspace, disabled)).status, 200);
  assert.equal((await send('/direct')).status, 201);
  await restart();
  const reopened = (await api('/rule-files')).value;
  assert.equal(reopened.enabled, false);
  assert.deepEqual(reopened.files, disabled.files);
  assert.deepEqual(reopened.valueReferences, published.value.valueReferences);
  assert.deepEqual((await api('/history/' + session.id)).value.ruleSources, [hit]);
});

test('handwritten resBody replaces an unfinished upstream body and its stale headers', async t => {
  const { engine, api } = await fixture(t);
  let slow, abandoned;
  const origin = http.createServer((req, res) => {
    if (req.url === '/events') {
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.write('data: first\n\n');
      return;
    }
    if (req.method !== 'HEAD') res.setHeader('trailer', 'Digest');
    res.writeHead(202, {
      'content-type': 'text/plain', 'content-encoding': 'gzip', etag: '"upstream"',
    });
    if (req.method === 'HEAD') res.end();
    else if (req.url === '/complete') {
      slow = res;
      res.flushHeaders();
    } else {
      abandoned = res;
      res.write(gzipSync('original chunk'));
    }
  });
  const authority = '127.0.0.1:' + await listen(origin);
  t.after(() => { origin.closeAllConnections(); origin.close(); });
  const replacement = '修改后的正文';
  const values = [{ id: 'body', name: 'new-body', kind: 'text', text: replacement }];
  assert.equal((await api('/rules/values', 'PUT', { values, expected: [] })).status, 200);
  const text = `${authority} resBody://{new-body}\n${authority} resBody://(fallback)`;
  const files = [{ name: 'migration', text, group: '', enabled: true }];
  assert.equal((await api('/rule-files', 'PUT', {
    files, enabled: true, expected: { files: [], enabled: true },
  })).status, 200);
  const send = (method, path = '/stream') => fetch('http://127.0.0.1:' + engine.proxyPort, {
    method, path: `http://${authority}${path}`, headers: { host: authority },
  });
  const response = await send('GET');
  assert.equal(response.status, 202);
  assert.equal(response.headers.get('content-type'), 'text/plain');
  assert.equal(response.headers.get('content-length'), String(Buffer.byteLength(replacement)));
  for (const header of ['content-encoding', 'etag', 'trailer']) {
    assert.equal(response.headers.get(header), null);
  }
  assert.equal(await response.text(), replacement);
  const capture = (await api('/state')).value.sessions[0];
  const history = (await api('/history/' + capture.id)).value;
  assert.deepEqual(history.ruleSources, [{ file: 'migration', line: 1, text: text.split('\n')[0] }]);
  assert.equal(history.originalResponse.bodyComplete, false);
  const closed = once(abandoned, 'close', { signal: AbortSignal.timeout(3000) });
  assert.equal((await api('/history/' + capture.id, 'DELETE')).status, 200);
  await closed;
  // The client must get the replacement before the origin releases any bytes.
  assert.equal(await (await send('GET', '/complete')).text(), replacement);
  const completed = (await api('/state')).value.sessions[0];
  await new Promise(resolve => setTimeout(resolve, 650));
  assert.equal(slow.destroyed, false);
  slow.end(gzipSync('complete original'));
  const original = await completedOriginal(api, completed.id);
  assert.equal(original.bodyComplete, true);
  assert.equal(original.bodyPreview, 'complete original');
  assert.equal(await (await send('GET', '/events')).text(), replacement);
  const events = (await api('/state')).value.sessions[0];
  const preview = await completedOriginal(api, events.id);
  assert.equal(preview.bodyComplete, false);
  assert.match(preview.bodyNotice, /流式响应/);
  assert.match(preview.bodyPreview, /data: first/);
  const head = await send('HEAD');
  assert.equal(head.status, 202);
  assert.equal(await head.text(), '');
});

test('shared Values update rewritten and local responses without editing their rules', async t => {
  const { engine, api, restart } = await fixture(t);
  let upstreamHits = 0;
  const origin = http.createServer((req, res) => {
    upstreamHits++;
    res.end('upstream');
  });
  const port = await listen(origin);
  t.after(() => origin.close());
  const authority = '127.0.0.1:' + port;
  const base = 'http://' + authority;
  const values = [
    { id: 'shared', name: 'message.json', kind: 'json', text: '{"message":"first"}' },
    { id: 'hook', name: 'normalize.js', kind: 'javascript', text: "response.headers['x-message'] = response.body;" },
  ];
  assert.equal((await api('/rules/values', 'PUT', { values, expected: [] })).status, 200);
  const files = [{name:'rewrite',enabled:true,text:base+'/rewrite replaceStatus://403 resBody://{message.json} resScript://{normalize.js}'},
    {name:'mock',enabled:true,text:base+'/mock statusCode://202 resBody://{message.json}'}];
  assert.equal((await api('/rule-files','PUT',{files,enabled:true,expected:{files:[],enabled:true}})).status,200);
  const saved = (await api('/rule-files')).value.files;
  async function check(proxyPort, message) {
    const proxy = 'http://127.0.0.1:' + proxyPort;
    const rewrite = await fetch(proxy, { path: base + '/rewrite', headers: { host: authority } });
    assert.equal(rewrite.status, 403);
    assert.equal(rewrite.headers.get('x-message'), 'upstream');
    assert.deepEqual(await rewrite.json(), { message });
    const capture = (await api('/state')).value.sessions[0];
    const archived = (await api('/history/' + capture.id)).value;
    assert.equal(archived.originalRequest, undefined);
    assert.equal(archived.originalResponse.startLine, '200 OK');
    assert.equal(archived.originalResponse.bodyPreview, 'upstream');
    const mock = await fetch(proxy, { path: base + '/mock', headers: { host: authority } });
    assert.equal(mock.status, 202);
    assert.deepEqual(await mock.json(), { message });
    const mockCapture = (await api('/state')).value.sessions[0];
    assert.equal((await api('/history/' + mockCapture.id)).value.originalResponse, undefined);
  }
  await check(engine.proxyPort, 'first');
  const updated = [{ ...values[0], name: 'message.json', text: '{"message":"second"}' }, values[1]];
  assert.equal((await api('/rules/values', 'PUT', { values: updated, expected: values })).status, 200);
  assert.equal((await api('/rules/values', 'PUT', { values, expected: values })).status, 409);
  await check(engine.proxyPort, 'second');
  assert.equal((await api('/rules/values', 'PUT', { values: [values[1]], expected: updated })).status, 200);
  assert.equal((await api('/rule-files')).value.diagnostics.length, 2);
  const reopened = await restart();
  assert.deepEqual((await api('/rules/values')).value.values, [values[1]]);
  assert.deepEqual((await api('/rule-files')).value.files, saved);
  const missing = await fetch('http://127.0.0.1:' + reopened.proxyPort, {
    path: base + '/mock', headers: { host: authority },
  });
  assert.equal(missing.status, 200);
  assert.equal(await missing.text(), 'upstream');
  assert.equal((await api('/rules/values', 'PUT', { values: updated, expected: [values[1]] })).status, 200);
  assert.equal((await api('/rule-files')).value.diagnostics, undefined);
  await check(reopened.proxyPort, 'second');
  assert.equal(upstreamHits, 4);
});

test('MCP capture-list filters persist, preserve traffic and do not retroactively filter captures', async t => {
  const { directory, engine, api, restart } = await fixture(t);
  const origin = http.createServer(async (req, res) => {
    const chunks = []; for await (const bytes of req) chunks.push(bytes);
    res.writeHead(201, { 'content-type': 'application/octet-stream' });
    res.end(Buffer.concat(chunks));
  });
  const port = await listen(origin); t.after(() => origin.close());
  const url = `http://127.0.0.1:${port}/flowhub/v1/slots:batchGet?client_id=Xp6vsxz_7IYVw2BB`;
  const token = (await api('/mcp-access', 'POST', { name: 'Display filters' })).value.tokens[0].token;
  const client = mcpClient(t, directory, token);
  async function call(name, args = {}) {
    const response = await client('tools/call', { name, arguments: args });
    assert.equal(response.result?.isError, false, JSON.stringify(response));
    return JSON.parse(response.result.content[0].text);
  }
  async function send(body, target = url, headers = {}) {
    const response = await fetch(`http://127.0.0.1:${engine.proxyPort}`, {
      method: 'POST', path: target, headers: { host: `127.0.0.1:${port}`, ...headers }, body,
    });
    assert.equal(response.status, 201);
    assert.deepEqual(Buffer.from(await response.arrayBuffer()), Buffer.from(body));
    const record = (await api('/state')).value.sessions[0];
    assert.equal(record.url, target);
    return record;
  }
  const matching = '{"id":"Activity-Center-anzhuo"}';
  const before = await send('before');
  const filter = await call('capture_list_filter_create', { url, body: { member: 'id', equals: 'Activity-Center-anzhuo' } });
  assert.equal(filter.enabled, true);
  assert.deepEqual((await call('capture_list_filter_list')).filters, [filter]);
  assert.equal((await api('/history/' + before.id)).value.captureListMatches, undefined);
  for (const [body, target, headers, expected] of [
    [matching, url, {}, true],
    [' { "other": 1, "id": "Activity-Center-anzhuo" } ', url, {}, true],
    [JSON.stringify({ padding: 'x'.repeat(70_000), id: 'Activity-Center-anzhuo' }), url, {}, true],
    [gzipSync(matching), url, { 'content-encoding': 'gzip' }, true],
    ['{"id":"other"}', url, {}, false],
    ['', url, {}, false],
    ['not json', url, {}, false],
    ['{"id":', url, {}, false],
    ['{}', url, {}, false],
    [matching, url + 'x', {}, false],
  ]) {
    const record = await send(body, target, headers);
    assert.equal(record.captureListMatches[filter.id], expected);
    const archived = await fetch(`http://127.0.0.1:${engine.controlPort}/history/${record.id}/body?phase=request`, {
      headers: { authorization: 'Bearer extensions-isolated-test' },
    });
    assert.deepEqual(Buffer.from(await archived.arrayBuffer()), Buffer.from(body));
  }
  const saved = await readFile(path.join(directory, 'capture-list-filters.json'));
  for (const args of [{ url, body: {} }, { url: 'bad', body: { member: 'id', equals: 1 } }, { url, body: { member: 'id', equals: 1, extra: true } }]) {
    assert.equal((await client('tools/call', { name: 'capture_list_filter_create', arguments: args })).result.isError, true);
    assert.deepEqual(await readFile(path.join(directory, 'capture-list-filters.json')), saved);
  }
  await assertPrivateFile(path.join(directory, 'capture-list-filters.json'));
  const sessions = (await api('/state')).value.sessions;
  assert.equal(sessions.length, 11);
  assert.equal((await call('capture_live_filter', { query: url })).length, 11);
  await call('capture_list_filter_set_enabled', { id: filter.id, enabled: false });
  assert.equal((await call('capture_list_filter_list')).filters[0].enabled, false);
  const disabled = await send(matching);
  assert.equal(disabled.captureListMatches, undefined);
  await restart();
  const after = mcpClient(t, directory, token);
  const restartCall = async (name, args) => {
    const response = await after('tools/call', { name, arguments: args });
    assert.equal(response.result.isError, false, JSON.stringify(response));
    return JSON.parse(response.result.content[0].text);
  };
  assert.equal((await restartCall('capture_list_filter_list', {})).filters[0].enabled, false);
  const savedCapture = await restartCall('capture_live_get_by_id', { id: sessions[0].id });
  assert.equal(savedCapture.captureListMatches[filter.id], false);
  await restartCall('capture_list_filter_set_enabled', { id: filter.id, enabled: true });
  assert.equal((await restartCall('capture_list_filter_list', {})).filters[0].enabled, true);
  await restartCall('capture_list_filter_delete', { id: filter.id });
  assert.deepEqual((await restartCall('capture_list_filter_list', {})).filters, []);
  assert.equal((await restartCall('capture_live_get_by_id', { id: savedCapture.id })).id, savedCapture.id);
});

test('WebSocket negotiates deflate, reassembles fragments and preserves relayed compressed bytes', async t => {
  const { api, engine } = await fixture(t);
  function compressed(text) {
    const bytes = deflateRawSync(Buffer.from(text), { finishFlush: zlibConstants.Z_SYNC_FLUSH });
    assert.deepEqual(bytes.subarray(-4), Buffer.from([0, 0, 255, 255]));
    return bytes.subarray(0, -4);
  }
  function frame(first, bytes, mask) {
    assert.ok(bytes.length < 126);
    return mask ? Buffer.concat([Buffer.from([first, 128 | bytes.length]), mask, bytes.map((value, i) => value ^ mask[i % 4])])
      : Buffer.concat([Buffer.from([first, bytes.length]), bytes]);
  }
  const serverText = 'compressed server message 你好 '.repeat(20);
  const serverBytes = compressed(serverText), split = Math.floor(serverBytes.length / 2);
  const serverWire = Buffer.concat([frame(0x41, serverBytes.subarray(0, split)), frame(0x89, Buffer.from('ping')), frame(0x80, serverBytes.subarray(split))]);
  const clientText = 'masked compressed client message'.repeat(10);
  const clientWire = frame(0xc1, compressed(clientText), Buffer.from([1, 2, 3, 4]));
  const sockets = new Set(); let receivedByOrigin = Buffer.alloc(0);
  const origin = http.createServer();
  origin.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
  origin.on('upgrade', (req, socket, head) => {
    socket.on('end', () => socket.end());
    const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\nSec-WebSocket-Extensions: permessage-deflate; client_no_context_takeover; server_no_context_takeover\r\n\r\n`);
    receivedByOrigin = Buffer.concat([receivedByOrigin, head]);
    socket.on('data', bytes => { receivedByOrigin = Buffer.concat([receivedByOrigin, bytes]); });
    socket.write(serverWire);
  });
  const port = await listen(origin);
  t.after(() => { for (const socket of sockets) socket.destroy(); origin.close(); });
  const url = `http://127.0.0.1:${port}/compressed`;
  const request = http.request({ host: '127.0.0.1', port: engine.proxyPort, path: url, headers: {
    connection: 'Upgrade', upgrade: 'websocket', 'sec-websocket-version': '13',
    'sec-websocket-key': 'dGhlIHNhbXBsZSBub25jZQ==', 'sec-websocket-extensions': 'permessage-deflate',
  } });
  const upgraded = once(request, 'upgrade'); request.end();
  const [response, socket, head] = await upgraded; t.after(() => socket.destroy());
  assert.match(response.headers['sec-websocket-extensions'], /permessage-deflate/);
  let received = Buffer.from(head); socket.on('data', bytes => { received = Buffer.concat([received, bytes]); });
  socket.write(clientWire);
  let session;
  for (let count = 0; count < 200; count++) {
    session = (await api('/state')).value.sessions.find(value => value.url === url);
    if (session?.websocketFrames?.length >= 4 && received.length === serverWire.length && receivedByOrigin.length === clientWire.length) break;
    await new Promise(resolve => setTimeout(resolve, 10));
  }
  assert.deepEqual(received, serverWire); assert.deepEqual(receivedByOrigin, clientWire);
  const frames = session.websocketFrames;
  assert.equal(frames.find(value => value.direction === 'response' && value.messageFinal)?.messageText, serverText);
  assert.equal(frames.find(value => value.direction === 'request')?.messageText, clientText);
  assert.ok(frames.every(value => value.decodeError === undefined));
  const closed = once(socket, 'close');
  socket.end();
  await closed;
});

test('API scripts mutate actual outgoing request and return persisted tests and variables', async t => {
  const { api } = await fixture(t);
  let hits = 0;
  const origin = http.createServer(async (req, res) => {
    hits++; const data = []; for await (const chunk of req) data.push(chunk);
    res.writeHead(201, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ token: req.headers['x-token'], body: Buffer.concat(data).toString() }));
  });
  const port = await listen(origin); t.after(() => origin.close());
  const result = await api('/request', 'POST', {
    url: `http://127.0.0.1:${port}/echo`, method: 'POST', body: 'before', variables: { token: 'local-secret' },
    beforeScript: "request.headers['x-token']=environment.token; request.body='modified'; console.log('pre');",
    afterScript: "test('status',()=>assert(response.status===201)); test('body',()=>assert(JSON.parse(response.body).body==='modified')); test('failure',()=>assert(false,'intentional')); environment.next='saved'; console.log('post');",
  });
  assert.equal(result.status, 200); assert.equal(result.value.error, null);
  assert.deepEqual(JSON.parse(result.value.responseBody), { token: 'local-secret', body: 'modified' });
  assert.deepEqual(result.value.tests.map(v => v.passed), [true, true, false]);
  assert.deepEqual(result.value.scriptLogs, ['pre', 'post']); assert.equal(result.value.variables.next, 'saved');
  const history = await api('/history');
  assert.deepEqual(history.value.find(v => v.id === result.value.id).tests, result.value.tests);
  const invalid = await api('/request', 'POST', { url: `http://127.0.0.1:${port}/`, beforeScript: "throw new Error('before-failure')" });
  assert.equal(invalid.status, 400); assert.match(invalid.value.error, /before-failure/); assert.equal(hits, 1);
});

test('composer selects actual HTTP2 and keeps response rewrites', async t => {
  const { api } = await fixture(t);
  const origin = http2.createServer();
  origin.on('stream', (stream, headers) => { assert.equal(headers[':path'], '/h2'); stream.respond({ ':status': 203, 'content-type': 'text/plain' }); stream.end('original-h2'); });
  const port = await listen(origin); t.after(() => origin.close());
  const url = `http://127.0.0.1:${port}/h2`;
  assert.equal((await api('/rule-files','PUT',{files:[{name:'response',text:url+' resBody://(rewritten-h2)',enabled:true}],enabled:true,expected:{files:[],enabled:true}})).status,200);
  const result = await api('/request', 'POST', { url, protocol: 'HTTP/2' });
  assert.equal(result.value.error, null); assert.equal(result.value.status, 203);
  assert.equal(result.value.responseBody, 'rewritten-h2'); assert.equal(result.value.protocol, 'HTTP/2');
  assert.equal((await api('/request', 'POST', { url, protocol: 'HTTP/9' })).status, 400);
});

test('original Python API hooks preserve binary, share environment, replace response and archive the result', async t => {
  const { api, engine } = await fixture(t);
  let sent;
  const origin = http.createServer(async (req, res) => {
    const chunks = []; for await (const chunk of req) chunks.push(chunk);
    sent = { headers: req.headers, body: Buffer.concat(chunks) };
    res.writeHead(200, { 'content-type': 'application/octet-stream' }); res.end(Buffer.from([0, 254, 3]));
  });
  const port = await listen(origin); t.after(() => origin.close());
  const source = `from recho import *
def onRequest(context, request):
    assert request.body.isBinary
    request.body.binary(request.body.payload + b'\\x80')
    request.headers['x-token'] = context.env['token']
    context.shared = {'before': True}
    print('pre-python')
    return request
def onResponse(context, response):
    assert context.shared['before']
    assert response.body.payload == b'\\x00\\xfe\\x03'
    response.code = 202
    response.body = {'changed': True}
    response.headers['content-type'] = 'application/json'
    context.env['result'] = 'saved'
    print('post-python')
    return response
`;
  const result = await api('/request', 'POST', { url: `http://127.0.0.1:${port}/`, method: 'POST', bodyBase64: Buffer.from([0, 255, 1]).toString('base64'), pythonScript: source, variables: { token: 'python-token' } });
  assert.equal(result.status, 200); assert.equal(result.value.error, null);
  assert.deepEqual(sent.body, Buffer.from([0, 255, 1, 128])); assert.equal(sent.headers['x-token'], 'python-token');
  assert.equal(result.value.status, 202); assert.deepEqual(JSON.parse(result.value.responseBody), { changed: true });
  assert.equal(result.value.variables.result, 'saved'); assert.match(result.value.scriptLogs.join(''), /pre-python[\s\S]*post-python/);
  const history = (await api('/history')).value.find(item => item.id === result.value.id);
  assert.equal(history.status, 202); assert.deepEqual(JSON.parse(history.responseBody), { changed: true });
  const response = await fetch(`http://127.0.0.1:${engine.controlPort}/history/${result.value.id}/body?phase=response`, { headers: { authorization: 'Bearer extensions-isolated-test' } });
  assert.equal(response.status, 200); assert.deepEqual(JSON.parse(await response.text()), { changed: true });
});

test('MCP stdio authenticates through the shared endpoint and rejects stale rules', async t => {
  const { directory, engine, api } = await fixture(t);
  const descriptorPath = path.join(directory, 'control.json');
  const descriptor = JSON.parse(await readFile(descriptorPath, 'utf8'));
  assert.equal(descriptor.url, `http://127.0.0.1:${engine.controlPort}`);
  await assertPrivateFile(descriptorPath);
  const token = (await api('/mcp-access', 'POST', { name: 'Test client' })).value.tokens.at(-1).token;
  const child = spawn(engineBinary, ['--mcp', '--scope', 'all'], { env: { ...process.env, RECHO_DATA_DIR: directory, RECHO_TOKEN: token }, stdio: ['pipe', 'pipe', 'pipe'] });
  t.after(() => { if (child.exitCode === null) child.kill(); });
  let buffer = ''; let sequence = 0; const waiting = new Map();
  child.stdout.on('data', chunk => {
    buffer += chunk;
    while (buffer.includes('\n')) {
      const end = buffer.indexOf('\n'); const line = buffer.slice(0, end); buffer = buffer.slice(end + 1);
      const value = JSON.parse(line); const handler = waiting.get(value.id); waiting.delete(value.id); handler?.(value);
    }
  });
  const send = (method, params) => new Promise((resolve, reject) => {
    const id = ++sequence; const timer = setTimeout(() => reject(new Error(`MCP timed out: ${method}`)), 5000);
    waiting.set(id, value => { clearTimeout(timer); resolve(value); });
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  const call = async (name, args = {}) => (await send('tools/call', { name, arguments: args })).result;
  assert.equal((await send('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'local-test', version: '1' } })).result.serverInfo.name, 'recho');
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  const tools = (await send('tools/list', {})).result.tools.map(tool => tool.name);
  assert.ok(tools.includes('rule_files_set'));
  assert.ok(!tools.some(name => ['rule_create','rule_update','rule_delete','capture_script_create'].includes(name)));
  const native = {
    file: { name: 'MCP text rule', text: '* reqScript://{MCP source}' },
    values: [{ name: 'MCP source', kind: 'javascript', text: 'request.headers["x-test"] = "yes";' }]
  };
  const invalid = { ...native, file: { ...native.file, text: '* reqScript://{unknown}' } };
  assert.equal((await call('rule_workspace_create', invalid)).isError, true);
  assert.equal((await api('/rules/values')).value.values.length, 0);
  assert.equal((await call('rule_workspace_create', native)).isError, false);
  const workspace = (await api('/rule-workspace')).value;
  assert.equal(workspace.files.find(file => file.name === native.file.name).enabled, false);
  const files = workspace.files.map(file => ({...file, group:'Scripts'}));
  const expected = { files: workspace.files, enabled: workspace.enabled, disabledKinds: workspace.disabledKinds ?? [] };
  const change = {files,enabled:true,expected};
  assert.equal((await call('rule_files_set', change)).isError,false);
  assert.equal((await call('rule_files_set', change)).isError,true);
  const stored = JSON.parse((await call('rules_list')).content[0].text);
  assert.equal(stored.files[0].group,'Scripts');
  assert.equal((await call('rule_workspace_create',{file:{name:'local-mcp',enabled:true,text:'http://mcp.test file://(mcp-response)'}})).isError,false);
  const request = await call('http_request', { url: 'http://mcp.test/ok' });
  assert.equal(request.isError, false); assert.equal(JSON.parse(request.content[0].text).responseBody, 'mcp-response');

  assert.equal((await call('settings_update', { settings: { breakpointEnabled: false } })).isError, false);
  assert.equal((await api('/settings')).value.breakpointEnabled, false);
  assert.equal((await call('capture_rewrite_set_enabled', { enabled: false })).isError, false);
  assert.equal((await api('/settings')).value.rewriteEnabled, false);
  assert.equal((await call('capture_rewrite_set_enabled', { enabled: true })).isError, false);

  assert.equal((await call('capture_live_set_enabled', { enabled: 'yes' })).isError, true);
  const exited = once(child, 'exit'); child.stdin.end(); assert.equal((await exited)[0], 0);
});

test('MCP HTTP shares tools, remains local and uncaptured, and works while capture is paused or rebound', async t => {
  const { engine, api } = await fixture(t);
  const token = (await api('/mcp-access', 'POST', { name: 'Test client' })).value.tokens.at(-1).token;
  assert.match(token, /^[a-f0-9]{32}$/);
  let port = engine.proxyPort, sequence = 0;
  const direct = (options, body) => new Promise((resolve, reject) => {
    const request = http.request({ host: '127.0.0.1', port, path: '/mcp', method: 'POST', headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' }, ...options }, response => {
      const chunks = []; response.on('data', chunk => chunks.push(chunk));
      response.on('end', () => resolve({ status: response.statusCode, body: Buffer.concat(chunks).toString() }));
    });
    request.on('error', reject); request.end(body);
  });
  const send = async (message, options = {}) => {
    const response = await fetch(`http://127.0.0.1:${port}/mcp${options.query ?? ''}`, {
      method: options.method ?? 'POST',
      headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json', accept: 'application/json, text/event-stream', ...options.headers },
      body: options.method ? undefined : typeof message === 'string' ? message : JSON.stringify(message),
    });
    const body = await response.text();
    return { status: response.status, allow: response.headers.get('allow'), value: body ? JSON.parse(body) : null };
  };
  const rpc = (method, params = {}) => send({ jsonrpc: '2.0', id: ++sequence, method, params });
  const call = async (name, args = {}) => (await rpc('tools/call', { name, arguments: args })).value.result;
  const initialized = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'local-http-test', version: '1' } });
  assert.equal(initialized.status, 200); assert.equal(initialized.value.result.protocolVersion, '2025-06-18');
  const notification = await send({ jsonrpc: '2.0', method: 'notifications/initialized' });
  assert.equal(notification.status, 202); assert.equal(notification.value, null);
  const tools = (await rpc('tools/list')).value.result.tools;
  assert.ok(tools.some(tool => tool.name === 'rule_workspace_create'));
  assert.ok(tools.some(tool => tool.name === 'collection_folder_create'));
  assert.equal((await call('settings_update', { settings: { breakpointEnabled: false } })).isError, false);
  assert.equal((await api('/settings')).value.breakpointEnabled, false);
  assert.equal((await call('settings_get')).isError, false);
  const file = {name:'HTTP MCP',enabled:true,text:'http://http-mcp.test file://(http-mcp-response)'};
  assert.equal((await call('rule_workspace_create',{file})).isError,false);
  const response = await call('http_request', { url: 'http://http-mcp.test/{{path}}', variables: {path: 'ok'}, headers: 'X-Request-ID: {{$uuid}}' });
  assert.equal((await call('http_request', {url: 'http://http-mcp.test/{{path}}'})).isError, true);
  assert.equal(response.isError, false); assert.equal(JSON.parse(response.content[0].text).responseBody, 'http-mcp-response');
  assert.equal((await call('rule_workspace_create',{file:{...file,text:'* statusCode://204'}})).isError,true);
  assert.equal((await send({ jsonrpc: '2.0', id: 1, method: 'ping' }, { headers: { authorization: 'Bearer extensions-isolated-test' } })).status, 401);
  assert.equal((await send({}, { headers: { origin: 'https://foreign.example' } })).status, 403);
  assert.equal((await direct({ headers: { host: `foreign.example:${port}`, authorization: `Bearer ${token}`, 'content-type': 'application/json' } }, '{}')).status, 403);
  const lanAddress = Object.values(os.networkInterfaces()).flat().find(address => address.family === 'IPv4' && !address.internal)?.address;
  if (lanAddress) {
    assert.equal((await direct({ host: lanAddress, headers: { host: `127.0.0.1:${port}`, authorization: `Bearer ${token}`, 'content-type': 'application/json' } }, '{}')).status, 403);
  }
  assert.equal((await send({}, { query: '?scope=unsupported' })).status, 400);
  assert.equal((await send({}, { query: '?scope=all&scope=minimal' })).status, 400);
  assert.equal((await send({}, { headers: { 'mcp-protocol-version': '2000-01-01' } })).status, 400);
  assert.equal((await send('{')).value.error.code, -32700);
  assert.equal((await send([])).value.error.code, -32600);
  assert.equal((await rpc('missing')).value.error.code, -32601);
  assert.equal((await rpc('tools/call', { name: 'settings_update', arguments: [] })).value.error.code, -32602);
  for (const method of ['GET', 'DELETE']) {
    const result = await send(undefined, { method }); assert.equal(result.status, 405); assert.equal(result.allow, 'POST');
  }
  assert.equal((await send(' '.repeat(20 * 1024 * 1024 + 1))).status, 413);
  assert.equal((await call('capture_live_set_enabled', { enabled: false })).isError, false);
  assert.equal(JSON.parse((await call('capture_live_status')).content[0].text).running, false);
  const origin = http.createServer((_request, response) => { assert.fail('Paused capture must not forward traffic'); response.end(); });
  const originPort = await listen(origin); t.after(() => origin.close());
  const paused = await direct({ path: `http://127.0.0.1:${originPort}/paused` });
  assert.equal(paused.status, 503);
  port = (await api('/proxy', 'POST', { port: 0 })).value.proxyPort;
  assert.notEqual(port, engine.proxyPort);
  assert.equal((await rpc('ping')).status, 200);
  assert.equal(JSON.parse((await call('capture_live_status')).content[0].text).running, false);
  assert.equal((await call('capture_live_set_enabled', { enabled: true })).isError, false);
  const sessions = (await api('/state')).value.sessions;
  assert.equal(sessions.length, 1); assert.equal(sessions[0].url, 'http://http-mcp.test/ok');
});

async function scopedMcp(t) {
  const { engine, api } = await fixture(t);
  const token = (await api('/mcp-access', 'POST', { name: 'Scoped test' })).value.tokens.at(-1).token;
  const rpc = async (scope, method, params = {}) => {
    const response = await fetch(`http://127.0.0.1:${engine.proxyPort}/mcp?scope=${scope}`, {
      method: 'POST',
      headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
    });
    assert.equal(response.status, 200);
    return response.json();
  };
  return { api, rpc };
}

test('MCP prompts and skill references match the available tools and minimum scopes', async t => {
  const { rpc } = await scopedMcp(t);
  const scopes = new Map();
  for (const scope of ['test-sessions', 'minimal', 'all']) {
    const { tools } = (await rpc(scope, 'tools/list')).result;
    scopes.set(scope, new Map(tools.map(tool => [tool.name, tool.annotations.readOnlyHint])));
  }

  const read = file => readFile(new URL('../' + file, import.meta.url), 'utf8');
  const scenarios = async file => {
    const cards = (await read(file)).split(/^### /m).slice(1);
    assert.equal(cards.length, 24, file);
    return cards.map((card, index) => {
      const id = card.split(' ')[0];
      assert.equal(id, String(index + 1).padStart(2, '0'), file);
      const metadata = card.match(/^\*\*([a-z-]+) · ([^*]+)\*\*(.*)$/m);
      assert.ok(metadata, `${file} #${id} needs a scope and effect`);
      const [, scope, effect, tools] = metadata;
      const names = [...tools.matchAll(/`([^`]+)`/g)].map(match => match[1]);
      assert.ok(names.length, `${file} #${id} needs tools`);
      return { id, scope, names, readOnly: ['Read only', '只读'].includes(effect) };
    });
  };
  const prompts = await scenarios('docs/mcp-prompts.md');
  assert.deepEqual(await scenarios('docs/mcp-prompts.zh-CN.md'), prompts);
  for (const { id, scope, names, readOnly } of prompts) {
    const minimum = [...scopes.keys()].find(key => names.every(name => scopes.get(key).has(name)));
    assert.equal(scope, minimum, `MCP prompt #${id} uses ${names.join(', ')}`);
    assert.equal(names.every(name => scopes.get(scope).get(name)), readOnly, `MCP prompt #${id} read-only status`);
  }

  const skill = await read('skills/recho/SKILL.md');
  const links = [...skill.matchAll(/\]\((references\/[^)]+)\)/g)].map(match => match[1]);
  const files = await readdir(new URL('../skills/recho/references/', import.meta.url));
  assert.deepEqual(links.sort(), files.filter(file => file.endsWith('.md')).map(file => 'references/' + file).sort());
  for (const file of ['SKILL.md', ...links]) {
    const text = file === 'SKILL.md' ? skill : await read('skills/recho/' + file);
    for (const [, name] of text.matchAll(/`([a-z]+(?:_[a-z0-9]+)+)(?:\.\w+)?`/g)) {
      assert.ok(scopes.get('all').has(name), `${file} references unknown MCP tool ${name}`);
    }
  }
});

test('MCP settings categories scope reads and require checked writes', async t => {
  const { api, rpc } = await scopedMcp(t);
  const call = (scope, name, arguments_) => rpc(scope, 'tools/call', { name, arguments: arguments_ });
  const prefix = 'capture_mirror_';
  const allowed = { settings: { mirrorEnabled: true }, expected: { mirrorEnabled: false } };
  const toolNames = async scope => (await rpc(scope, 'tools/list')).result.tools.map(tool => tool.name);
  const minimal = await toolNames('minimal');
  const all = await toolNames('all');
  for (const kind of ['ssl', 'upstream_tls', 'access', 'upstream', 'gateway', 'mirror', 'reverse', 'network_condition', 'report_server']) {
    assert.ok(minimal.includes(`capture_${kind}_get_config`));
    assert.ok(!minimal.includes(`capture_${kind}_update_config`));
    assert.ok(all.includes(`capture_${kind}_update_config`));
  }
  const read = (await call('minimal', prefix + 'get_config', {})).result;
  assert.deepEqual(JSON.parse(read.content[0].text), { mirrorEnabled: false, mirrors: [] });
  assert.equal((await call('minimal', prefix + 'update_config', allowed)).error.code, -32602);
  for (const bad of [
    { ...allowed, settings: { gatewayEnabled: true }, expected: { gatewayEnabled: false } },
    { ...allowed, expected: {} },
    { ...allowed, expected: { mirrorEnabled: false, mcpRemoteEnabled: false } },
  ]) {
    assert.equal((await call('all', prefix + 'update_config', bad)).result.isError, true);
  }
  assert.equal((await call('all', prefix + 'update_config', allowed)).result.isError, false);
  const conflict = (await call('all', prefix + 'update_config', allowed)).result;
  assert.equal(conflict.isError, true);
  assert.match(conflict.content[0].text, /Setting mirrorEnabled changed/);
  const settings = (await api('/settings')).value;
  assert.equal(settings.mirrorEnabled, true);
  assert.equal(settings.gatewayEnabled, false);
  assert.equal(settings.mcpRemoteEnabled, false);
});

test('MCP token lists preserve legacy credentials and revoke only deleted clients across transports and restarts', async t => {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'recho-mcp-token-'));
  const controlToken = 'mcp-private-control', legacy = '1234567890abcdef1234567890abcdef';
  await writeFile(path.join(directory, 'mcp-token.json'), JSON.stringify({ token: legacy }));
  let engine = await startEngine({ dataDir: directory, token: controlToken });
  t.after(async () => { await engine.close(); await rm(directory, { recursive: true, force: true }); });
  const access = async (method = 'GET', body, token = controlToken, suffix = '') => {
    const response = await fetch(`http://127.0.0.1:${engine.controlPort}/mcp-access${suffix}`, {
      method, headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' }, body,
    });
    return { status: response.status, value: await response.json() };
  };
  const ping = token => fetch(`http://127.0.0.1:${engine.proxyPort}/mcp`, { method: 'POST', headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'ping' }) });
  const migrated = (await access()).value.tokens;
  assert.equal(migrated.length, 1); assert.equal(migrated[0].name, '默认令牌'); assert.equal(migrated[0].token, legacy);
  let first = migrated[0];
  let second = (await access('POST', JSON.stringify({ name: 'Cursor' }))).value.tokens[1];
  assert.notEqual(second.token, legacy);
  assert.equal(second.lastUsedAt, undefined);
  let firstClient = mcpClient(t, directory, first.token), secondClient = mcpClient(t, directory, second.token);
  assert.ok((await firstClient('initialize')).result); assert.ok((await secondClient('initialize')).result);
  [first, second] = (await access()).value.tokens;
  assert.ok(Number.isFinite(Date.parse(first.lastUsedAt)));
  assert.ok(Number.isFinite(Date.parse(second.lastUsedAt)));
  const saveRemote = await fetch(`http://127.0.0.1:${engine.controlPort}/settings`, { method: 'PATCH', headers: { authorization: `Bearer ${controlToken}`, 'content-type': 'application/json' }, body: JSON.stringify({ mcpRemoteEnabled: true }) });
  assert.equal(saveRemote.status, 200);
  await assertPrivateFile(path.join(directory, 'mcp-token.json'));
  assert.equal((await access('GET', undefined, legacy)).status, 401);
  for (const body of ['{', 'null', '[]', '{}', '{"name":" "}', '{"name":"x","token":"injected"}']) {
    assert.equal((await access('POST', body)).status, 400);
    assert.deepEqual((await access()).value.tokens, [first, second]);
  }
  assert.equal((await access('PATCH', '{"name":"Codex"}', legacy, '/' + first.id)).status, 401);
  assert.equal((await access('DELETE', '{}', controlToken, '/missing')).status, 404);
  assert.equal((await access('PATCH', '{"name":"Codex"}', controlToken, '/' + first.id)).status, 200);
  assert.equal((await access()).value.tokens[0].token, legacy);
  assert.equal((await ping(legacy)).status, 200); assert.ok((await firstClient('ping')).result);
  await engine.close(); engine = await startEngine({ dataDir: directory, token: controlToken });
  assert.equal((await access()).value.tokens[0].name, 'Codex');
  assert.equal((await access()).value.tokens[0].lastUsedAt, first.lastUsedAt);
  assert.equal((await access()).value.remoteEnabled, true);
  assert.equal((await ping(legacy)).status, 200); assert.equal((await ping(second.token)).status, 200);
  firstClient = mcpClient(t, directory, first.token); secondClient = mcpClient(t, directory, second.token);
  assert.ok((await firstClient('initialize')).result); assert.ok((await secondClient('initialize')).result);
  assert.equal((await access('DELETE', '{}', controlToken, '/' + first.id)).status, 200);
  assert.equal((await ping(legacy)).status, 401); assert.equal((await ping(second.token)).status, 200);
  assert.match((await firstClient('tools/list')).error.message, /Unauthorized/);
  assert.ok((await secondClient('tools/list')).result);
  assert.equal((await access('DELETE', '{}', controlToken, '/' + second.id)).status, 200);
  await engine.close(); engine = await startEngine({ dataDir: directory, token: controlToken });
  assert.deepEqual((await access()).value.tokens, []);
  assert.equal((await ping(second.token)).status, 401);
});

function mcpClient(t, directory, token, args = []) {
  const child = spawn(engineBinary, ['--mcp', ...args], {
    env: { ...process.env, RECHO_DATA_DIR: directory, RECHO_TOKEN: token }, stdio: ['pipe', 'pipe', 'pipe'],
  });
  t.after(() => { if (child.exitCode === null) child.kill(); });
  let buffer = '', sequence = 0;
  const waiting = new Map();
  child.stdout.on('data', chunk => {
    buffer += chunk;
    while (buffer.includes('\n')) {
      const end = buffer.indexOf('\n'), value = JSON.parse(buffer.slice(0, end)); buffer = buffer.slice(end + 1);
      waiting.get(value.id)?.(value); waiting.delete(value.id);
    }
  });
  return (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++sequence, timer = setTimeout(() => { waiting.delete(id); reject(new Error(`MCP timed out: ${method}`)); }, 5000);
    waiting.set(id, value => { clearTimeout(timer); resolve(value); });
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
}

test('MCP helper requires explicit credentials, validates options and enforces minimal/all selection', async t => {
  const { directory, api, engine } = await fixture(t);
  for (const [token, args] of [['', []], ['dummy', ['--port', '0']], ['dummy', ['--scope', 'unknown']], ['dummy', ['--host', 'http://other/']], ['dummy', ['--port']], ['dummy', ['--unknown', 'x']]]) {
    const child = spawn(engineBinary, ['--mcp', ...args], { env: { ...process.env, RECHO_DATA_DIR: directory, RECHO_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'] });
    let output = ''; child.stdout.on('data', chunk => { output += chunk; });
    const [code] = await once(child, 'exit'); assert.equal(code, 1); assert.equal(output, '');
  }
  const token = (await api('/mcp-access', 'POST', { name: 'Test client' })).value.tokens.at(-1).token;
  const invalid = mcpClient(t, directory, 'wrong-token');
  assert.match((await invalid('initialize')).error.message, /Unauthorized/);
  const minimal = mcpClient(t, directory, token);
  assert.equal((await minimal('initialize')).result.serverInfo.name, 'recho');
  const tools = (await minimal('tools/list')).result.tools;
  assert.ok(tools.length > 0);
  assert.ok(tools.some(tool => tool.name === 'capture_live_status'));
  assert.ok(tools.some(tool => tool.name === 'capture_search'));
  assert.ok(tools.some(tool => tool.name === 'history_get_by_id'));
  assert.equal(tools.some(tool => tool.name === 'capture_live_clear'), false);
  const url = `http://127.0.0.1:${engine.proxyPort}/mcp?scope=minimal&access_token=`;
  const fromUrl = (query, authorization) => fetch(url + query, {
    method: 'POST', headers: {'content-type': 'application/json', ...(authorization ? {authorization} : {})},
    body: JSON.stringify({jsonrpc: '2.0', id: 1, method: 'tools/list'}),
  });
  const urlReply = await fromUrl(token);
  assert.equal(urlReply.status, 200);
  assert.deepEqual((await urlReply.json()).result.tools, tools);
  assert.equal((await fromUrl('wrong-token')).status, 401);
  assert.equal((await fromUrl(token + '&access_token=' + token)).status, 400);
  assert.equal((await fromUrl(token, 'Bearer wrong-token')).status, 401);
  assert.equal((await minimal('tools/call', { name: 'capture_live_clear', arguments: {} })).error.code, -32602);
  const all = mcpClient(t, directory, token, ['--scope', 'all']);
  const allTools = (await all('tools/list')).result.tools;
  assert.ok(allTools.length > tools.length);
  assert.ok(allTools.some(tool => tool.name === 'collection_api_generate_curl'));
  assert.equal((await all(7)).error.code, -32600);
  assert.equal((await all('tools/call', [])).error.code, -32602);
  assert.equal((await all('tools/call', { name: 'settings_update', arguments: { settings: { mcpRemoteEnabled: true } } })).result.isError, true);
  assert.equal((await api('/settings')).value.mcpRemoteEnabled, false);
  const access = (await api('/mcp-access')).value.tokens;
  const rotated = (await api('/mcp-access', 'POST', { name: 'Replacement' })).value.tokens.at(-1).token;
  await api('/mcp-access/' + access.find(item => item.token === token).id, 'DELETE', {});
  assert.notEqual(rotated, token);
  assert.equal((await fromUrl(token)).status, 401);
  assert.match((await all('tools/list')).error.message, /Unauthorized/);
  const current = mcpClient(t, directory, rotated);
  assert.ok((await current('tools/list')).result.tools.length > 0);
});

test('MCP helper selects a non-loopback target without its private files and remote revocation is immediate', async t => {
  const host = Object.values(os.networkInterfaces()).flat().find(address => address.family === 'IPv4' && !address.internal)?.address;
  if (!host) { t.skip('No non-loopback IPv4 interface available'); return; }
  const target = await fixture(t), other = await fixture(t);
  const token = (await target.api('/mcp-access', 'POST', { name: 'Remote client' })).value.tokens.at(-1).token;
  // A different running instance in this directory must not override the explicit target.
  const client = mcpClient(t, other.directory, token, ['--host', host, '--port', String(target.engine.proxyPort), '--scope', 'all']);
  assert.match((await client('initialize')).error.message, /Remote MCP access is disabled/);
  assert.equal((await target.api('/settings', 'PATCH', { mcpRemoteEnabled: true })).status, 200);
  assert.equal((await client('initialize')).result.serverInfo.name, 'recho');
  const noFiles = mcpClient(t, path.join(other.directory, 'does-not-exist'), token, ['--host', host, '--port', String(target.engine.proxyPort)]);
  assert.equal((await noFiles('initialize')).result.serverInfo.name, 'recho');
  const state = await client('tools/call', { name: 'capture_live_status', arguments: {} });
  assert.equal(JSON.parse(state.result.content[0].text).proxyPort, target.engine.proxyPort);
  assert.equal((await client('tools/call', { name: 'settings_update', arguments: { settings: { retentionDays: 3 } } })).result.isError, false);
  assert.equal((await target.api('/settings')).value.retentionDays, 3);
  assert.equal((await other.api('/settings')).value.retentionDays, 0);
  assert.equal((await client('tools/call', { name: 'settings_update', arguments: { settings: { mcpRemoteEnabled: false } } })).result.isError, true);
  const agent = new http.Agent({ keepAlive: true });
  t.after(() => agent.destroy());
  const direct = (method, route, headers = {}, body) => new Promise((resolve, reject) => {
    const request = http.request({ host, port: target.engine.proxyPort, path: route, method, agent, headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json', ...headers } }, response => {
      response.resume(); response.on('end', () => resolve(response.statusCode));
    });
    request.on('error', reject); request.end(body);
  });
  assert.equal(await direct('POST', '/mcp', { authorization: 'Bearer wrong' }, '{}'), 401);
  assert.equal(await direct('POST', '/mcp', { origin: 'https://foreign.example' }, '{}'), 403);
  assert.equal(await direct('POST', '/mcp', { host: `foreign.example:${target.engine.proxyPort}` }, '{}'), 403);
  assert.notEqual(await direct('GET', '/mcp-access'), 200);
  assert.equal((await target.api('/settings', 'PATCH', { mcpRemoteEnabled: false })).status, 200);
  assert.match((await client('tools/list')).error.message, /Remote MCP access is disabled/);
  assert.equal(await direct('POST', '/mcp', {}, JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'ping' })), 403);
  const local = mcpClient(t, target.directory, token);
  assert.equal((await local('initialize')).result.serverInfo.name, 'recho');
});

test('MCP works through a forwarded local port without enabling remote access', async t => {
  const { directory, engine, api } = await fixture(t);
  const sockets = new Set();
  const relay = net.createServer(socket => {
    const target = net.connect(engine.proxyPort, '127.0.0.1');
    for (const connection of [socket, target]) {
      sockets.add(connection); connection.on('close', () => sockets.delete(connection));
      connection.on('error', () => { socket.destroy(); target.destroy(); });
    }
    socket.pipe(target).pipe(socket);
  });
  const port = await listen(relay);
  t.after(() => { for (const socket of sockets) socket.destroy(); relay.close(); });
  const token = (await api('/mcp-access', 'POST', { name: 'Test client' })).value.tokens.at(-1).token;
  const client = mcpClient(t, directory, token, ['--host', '127.0.0.1', '--port', String(port)]);
  assert.equal((await client('initialize')).result.serverInfo.name, 'recho');
  const response = await client('tools/call', { name: 'capture_live_status', arguments: {} });
  assert.equal(JSON.parse(response.result.content[0].text).proxyPort, engine.proxyPort);
  assert.equal((await api('/settings')).value.mcpRemoteEnabled, false);
});
