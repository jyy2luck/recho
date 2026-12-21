import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {runInNewContext} from './webview-context.mjs';

const read = name => readFileSync(new URL('../desktop/src/webview/' + name + '.js', import.meta.url), 'utf8');
const codecs = runInNewContext(read('json') + '\n' + read('toolbox_codecs') + '\ntoolboxCodecs', {
  TextEncoder, TextDecoder, atob, btoa, encodeURI, decodeURI, encodeURIComponent, decodeURIComponent,
});

test('round trips UTF-8 Base64, Base64URL and full URLs', () => {
  const base64 = codecs.base64[1];
  const original = '\uFEFF你好🙂';
  assert.equal(base64['解码'](base64['编码'](original)), original);
  assert.match(base64['Base64URL 编码'](original), /^[a-z\d_-]+$/i);
  assert.equal(base64['Base64URL 解码'](base64['Base64URL 编码'](original)), original);
  assert.throws(() => base64['解码']('/w=='), /UTF-8|encoding/i);
  const url = codecs.url[1];
  assert.equal(url['完整 URL 编码']('https://example.test/你好?q=a b'),
    'https://example.test/%E4%BD%A0%E5%A5%BD?q=a%20b');
});

test('reads JWT payload without changing numeric claims or implying verification', () => {
  const encode = value => Buffer.from(value).toString('base64url');
  const jwt = codecs.jwt[1]['解析'];
  const token = [encode('{"alg":"HS256"}'), encode('{"id":900719925474099317}'), 'YQ'].join('.');
  assert.match(jwt('Bearer ' + token), /"id": 900719925474099317/);
  assert.match(jwt(token), /签名（未验证）\nYQ/);
  assert.throws(() => jwt(token + '.extra'), /JWT/);
});

test('preserves exact JSON tokens and round trips escaped text and supplementary Unicode', () => {
  const source = '好 🙂 "quotes" \\\\u4f60\n';
  const json = codecs.json[1];
  const escape = codecs.json_escape[1];
  const unicode = codecs.unicode[1];
  assert.equal(escape['反转义'](escape['转义'](source)), source);
  assert.equal(unicode['反转义'](unicode['转义'](source)), source);
  assert.equal(unicode['反转义']('\\u{1f642}'), '🙂');
  assert.equal(json['压缩']('{\n "b": 900719925474099317, "t": " a b ", "n":1.20e+2\n}'),
    '{"b":900719925474099317,"t":" a b ","n":1.20e+2}');
  assert.throws(() => json['压缩']('{'));
});

test('formats bytes with offsets and rejects malformed hex', () => {
  const hex = codecs.hex[1];
  assert.equal(hex['文本转 Hex']('你好'), 'e4 bd a0 e5 a5 bd');
  assert.equal(hex['Hex 转文本']('e4 bd a0 e5 a5 bd'), '你好');
  assert.match(hex['查看字节']('48 69 00 ff'), /^00000000  48 69 00 ff +Hi\.\.$/);
  assert.match(hex['查看字节']('00'.repeat(17)), /\n00000010  00 /);
  assert.throws(() => hex['Hex 转文本']('ff f'), /成对/);
});
