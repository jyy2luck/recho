import {readFileSync} from 'node:fs';
import vm from 'node:vm';

const i18n = readFileSync(new URL('../desktop/src/webview/i18n.js', import.meta.url), 'utf8');
export function runInNewContext(source, context = {}) {
  const t = vm.runInNewContext(i18n + '\nt', {englishLabels: {}, document: {documentElement: {lang: 'zh-CN'}}});
  return vm.runInNewContext(source, {t, ...context});
}
