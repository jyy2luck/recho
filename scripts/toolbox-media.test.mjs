import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {runInNewContext} from './webview-context.mjs';

const source = readFileSync(new URL('../desktop/src/webview/toolbox_media.js', import.meta.url), 'utf8');
const {toolboxImageType, toolboxColorValues} = runInNewContext(
  source + '\n({toolboxImageType, toolboxColorValues})', {atob});

test('identifies image data from its content', () => {
  const base64 = data => Buffer.from(data, 'latin1').toString('base64');
  assert.equal(toolboxImageType(base64('\x89PNG\r\n\x1a\n')), 'png');
  assert.equal(toolboxImageType(base64('RIFF\0\0\0\0WEBP')), 'webp');
  assert.equal(toolboxImageType(base64('not an image')), '');
});

test('expresses RGB, HSL, and HEX using the same source color', () => {
  const {hex, rgb, hsl} = toolboxColorValues('#ff0080');
  assert.equal(hex, '#FF0080');
  assert.equal(rgb, 'rgb(255, 0, 128)');
  assert.equal(hsl, 'hsl(330, 100%, 50%)');
  assert.equal(toolboxColorValues('#000000').hsl, 'hsl(0, 0%, 0%)');
});
