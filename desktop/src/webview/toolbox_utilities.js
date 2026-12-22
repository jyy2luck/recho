const toolboxCryptoWaiters = new Map();
const toolboxByteFormats = t.table(() => ({text: t('UTF-8 文本'), hex: 'Hex', base64: 'Base64'}));
const toolboxDigestFormats = {hex: 'Hex', base64: 'Base64'};
const toolboxDigestAlgorithms = {
  Md5: 'MD5', Sha1: 'SHA-1', Sha224: 'SHA-224',
  Sha256: 'SHA-256', Sha384: 'SHA-384', Sha512: 'SHA-512',
};
let nextToolboxCryptoRequest = 0;

function receiveToolboxCrypto(message) {
  toolboxCryptoWaiters.get(message.request)?.(message);
}

function runToolboxCrypto(operation) {
  const message = {type: 'toolbox_crypto', request: ++nextToolboxCryptoRequest, operation};
  if (new TextEncoder().encode(JSON.stringify(message)).length > 512 * 1024) {
    throw new Error(t('输入超过 512 KiB 的处理上限'));
  }
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      toolboxCryptoWaiters.delete(message.request);
      reject(new Error(t('处理超时，请重试')));
    }, 5000);
    toolboxCryptoWaiters.set(message.request, ({result, error}) => {
      clearTimeout(timeout);
      toolboxCryptoWaiters.delete(message.request);
      if (error) reject(new Error(error));
      else resolve(result);
    });
    send(message);
  });
}

function finishToolboxUtility(title, view, output, actionLabel, calculate) {
  output.readOnly = true;
  output.spellcheck = false;
  const status = make('p', '', 'workspace-error');
  status.setAttribute('role', 'alert');
  status.hidden = true;
  const actions = make('div', '', 'workspace-toolbar');
  const copyResult = workspaceButton(t('复制结果'), () => copyText(output.value));
  copyResult.disabled = true;
  const run = workspaceButton(actionLabel, async () => {
    run.disabled = copyResult.disabled = true;
    status.hidden = true;
    output.value = '';
    try {
      output.value = await calculate();
      copyResult.disabled = false;
    } catch (error) {
      status.textContent = error.message;
      status.hidden = false;
    } finally {
      run.disabled = false;
    }
  });
  run.classList.add('button-primary');
  actions.append(run, copyResult);
  view.append(status, actions);
  dialog(title, view);
  return run;
}

function openToolboxCrypto(tool) {
  const view = make('div', '', 'workspace-editor toolbox-dialog');
  const aes = tool === 'aes';
  const title = {hash: 'Hash', hmac: 'HMAC', aes: 'AES'}[tool];
  const mode = networkInput(view, aes ? t('模式') : t('算法'), aes ? 'cbc' : 'Sha256',
    aes ? {cbc: 'CBC（PKCS#7）', ecb: 'ECB（PKCS#7）', gcm: t('GCM（附认证标签）')} : toolboxDigestAlgorithms);
  const direction = aes ? networkInput(view, t('操作'), 'encrypt', {encrypt: t('加密'), decrypt: t('解密')}) : null;
  const key = tool === 'hash' ? null : networkInput(view, t('密钥'), '', 'password');
  const keyEncoding = key ? networkInput(view, t('密钥格式'), 'text', toolboxByteFormats) : null;
  const iv = aes ? networkInput(view, 'IV / Nonce', '') : null;
  const ivEncoding = iv ? networkInput(view, t('IV / Nonce 格式'), 'text', toolboxByteFormats) : null;
  const inputFormat = networkInput(view, t('输入格式'), 'text', toolboxByteFormats);
  const input = networkInput(view, t('输入'), [], 'lines');
  input.autofocus = true;
  input.spellcheck = false;
  const outputFormat = networkInput(view, t('输出格式'), aes ? 'base64' : 'hex',
    aes ? toolboxByteFormats : toolboxDigestFormats);
  const output = networkInput(view, t('结果'), [], 'lines');
  if (aes) {
    mode.addEventListener('change', () => {
      iv.parentElement.hidden = ivEncoding.parentElement.hidden = mode.value === 'ecb';
    });
    direction.addEventListener('change', () => {
      const decrypt = direction.value === 'decrypt';
      inputFormat.value = decrypt ? 'base64' : 'text';
      outputFormat.value = decrypt ? 'text' : 'base64';
    });
  }
  finishToolboxUtility(title, view, output, t('运行'), () => {
    const operation = {tool, text: input.value, input: inputFormat.value, output: outputFormat.value};
    if (key) Object.assign(operation, {key: key.value, key_encoding: keyEncoding.value});
    if (aes) {
      Object.assign(operation, {
        mode: mode.value, decrypt: direction.value === 'decrypt',
        iv: iv.value, iv_encoding: ivEncoding.value,
      });
    } else operation.algorithm = mode.value;
    return runToolboxCrypto(operation);
  });
}

function toolboxTimestamp(operation, input, now = Date.now()) {
  let millis = now;
  if (operation === 'date') {
    const value = input.trim().replace(' ', 'T');
    millis = Date.parse(value);
    const calendar = /^\d{4}-\d{2}-\d{2}(?=T|$)/.exec(value)?.[0];
    const day = Date.parse(calendar);
    if (calendar && (!Number.isFinite(day) || new Date(day).toISOString().slice(0, 10) !== calendar)) {
      throw new Error(t('日期无效，请输入 YYYY-MM-DD HH:mm:ss 或 ISO 8601'));
    }
  } else if (operation === 'seconds' || operation === 'milliseconds') {
    if (!/^[+-]?(?:\d+(?:\.\d+)?|\.\d+)$/.test(input.trim())) throw new Error(t('请输入有效的时间戳'));
    millis = Number(input) * (operation === 'seconds' ? 1000 : 1);
  }
  const date = new Date(millis);
  if (Number.isNaN(date.getTime())) throw new Error(t('请输入有效的日期或时间戳'));
  return [
    t('秒     ') + date.getTime() / 1000,
    t('毫秒   ') + date.getTime(),
    t('本地   ') + date.toLocaleString(),
    'UTC    ' + date.toISOString(),
  ].join('\n');
}

function openToolboxTimestamp() {
  const view = make('div', '', 'workspace-editor toolbox-dialog');
  const mode = networkInput(view, t('操作'), 'now', {
    now: t('当前时间'), seconds: t('秒时间戳 → 日期'), milliseconds: t('毫秒时间戳 → 日期'), date: t('日期 → 时间戳'),
  });
  mode.autofocus = true;
  const input = networkInput(view, t('输入'), '');
  const output = networkInput(view, t('结果'), [], 'lines');
  const update = () => {
    input.parentElement.hidden = mode.value === 'now';
    input.placeholder = mode.value === 'date' ? 'YYYY-MM-DD HH:mm:ss' : t('Unix 时间戳');
  };
  mode.addEventListener('change', update);
  update();
  finishToolboxUtility(t('时间戳'), view, output, t('转换'), () => toolboxTimestamp(mode.value, input.value)).click();
}

function toolboxUuids(count, uppercase, hyphens) {
  if (!Number.isInteger(count) || count < 1 || count > 1000) throw new Error(t('请输入 1 到 1000 的整数'));
  return Array.from({length: count}, () => {
    let uuid = networkId();
    if (uppercase) uuid = uuid.toUpperCase();
    if (!hyphens) uuid = uuid.replaceAll('-', '');
    return uuid;
  }).join('\n');
}

function openToolboxUuid() {
  const view = make('div', '', 'workspace-editor toolbox-dialog');
  const count = networkInput(view, t('数量'), '1', 'number');
  count.autofocus = true;
  count.max = 1000;
  const uppercase = networkInput(view, t('使用大写'), false, 'checkbox');
  const hyphens = networkInput(view, t('显示连字符'), true, 'checkbox');
  const output = networkInput(view, 'UUID v4', [], 'lines');
  finishToolboxUtility('UUID', view, output, t('生成'),
    () => toolboxUuids(count.valueAsNumber, uppercase.checked, hyphens.checked)).click();
}

function toolboxRegexTask({pattern, flags, input, substitute, replacement, labels = {}}) {
  const regex = new RegExp(pattern, flags);
  const first = flags.includes('g') ? input.matchAll(regex) : [regex.exec(input)].filter(Boolean);
  const matches = [];
  let chars = 0;
  let longestMatch = 0;
  nextMatch: for (const match of first) {
    let line = (matches.length + 1) + '. [' + match.index + '] [';
    for (const [index, group] of match.entries()) {
      line += (index ? ',' : '') + JSON.stringify(group ?? null);
      longestMatch = Math.max(longestMatch, group?.length ?? 0);
      if (matches.length < 2000 && chars + line.length + 1 < 512 * 1024) continue;
      if (substitute) throw new Error((labels['匹配结果太多，请缩小范围后重试'] ?? '匹配结果太多，请缩小范围后重试'));
      matches.push((labels['仅显示部分匹配结果'] ?? '仅显示部分匹配结果'));
      break nextMatch;
    }
    chars += line.length + 1;
    matches.push(line + ']');
  }
  if (substitute) {
    const contextTokens = replacement.match(/\$[\x60']/g)?.length ?? 0;
    const groupTokens = replacement.match(/\$(?:&|\d{1,2}|<[^>]+>)/g)?.length ?? 0;
    const expanded = replacement.length + contextTokens * input.length + groupTokens * longestMatch;
    if (input.length + expanded * matches.length > 512 * 1024) throw new Error((labels['替换结果超过 512 KiB'] ?? '替换结果超过 512 KiB'));
    return input.replace(regex, replacement);
  }
  return matches.join('\n') || (labels['没有匹配'] ?? '没有匹配');
}

function runToolboxRegex(operation) {
  const source = 'onmessage = ({data}) => {try { postMessage({result: (' + toolboxRegexTask.toString()
    + ')(data)}); } catch (error) { postMessage({error: error.message}); }}';
  const url = URL.createObjectURL(new Blob([source], {type: 'text/javascript'}));
  return new Promise((resolve, reject) => {
    let worker;
    try {
      worker = new Worker(url);
    } finally {
      URL.revokeObjectURL(url);
    }
    const timeout = setTimeout(() => finish({error: t('匹配超时，请缩小输入范围或简化表达式')}), 1500);
    function finish({result, error}) {
      clearTimeout(timeout);
      worker.terminate();
      if (error) reject(new Error(error));
      else resolve(result);
    }
    worker.onmessage = ({data}) => finish(data);
    worker.onerror = () => finish({error: t('无法启动正则表达式工具')});
    const labels = {};
    for (const key of ['匹配结果太多，请缩小范围后重试', '仅显示部分匹配结果', '替换结果超过 512 KiB', '没有匹配']) labels[key] = t(key);
    worker.postMessage({...operation, labels});
  });
}

function openToolboxRegex() {
  const view = make('div', '', 'workspace-editor toolbox-dialog');
  const mode = networkInput(view, t('操作'), 'match', {match: t('匹配'), replace: t('替换')});
  const pattern = networkInput(view, t('表达式'), '');
  pattern.autofocus = true;
  pattern.spellcheck = false;
  const flags = networkInput(view, t('标志'), 'g');
  flags.placeholder = 'gimsu';
  flags.spellcheck = false;
  const replacement = networkInput(view, t('替换文本'), '');
  replacement.parentElement.hidden = true;
  mode.addEventListener('change', () => { replacement.parentElement.hidden = mode.value !== 'replace'; });
  const input = networkInput(view, t('测试文本'), [], 'lines');
  const output = networkInput(view, t('结果'), [], 'lines');
  finishToolboxUtility(t('正则表达式'), view, output, t('运行'), () => {
    if (!/^[gimsu]*$/.test(flags.value)) throw new Error(t('标志支持 g、i、m、s、u'));
    if (input.value.length > 512 * 1024 || pattern.value.length > 4096 || replacement.value.length > 4096) {
      throw new Error(t('测试文本最多 512 KiB，表达式和替换文本各最多 4096 字符'));
    }
    return runToolboxRegex({
      pattern: pattern.value, flags: flags.value, input: input.value,
      substitute: mode.value === 'replace', replacement: replacement.value,
    });
  });
}

function openToolboxUtility(key) {
  if (key === 'timestamp') return openToolboxTimestamp();
  if (key === 'uuid') return openToolboxUuid();
  if (key === 'regex') return openToolboxRegex();
  if (key === 'hash' || key === 'hmac' || key === 'aes') return openToolboxCrypto(key);
}
