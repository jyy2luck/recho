const toolboxUtf8Encoder = new TextEncoder();
const toolboxUtf8Decoder = new TextDecoder('utf-8', {fatal: true, ignoreBOM: true});

function encodeToolboxBase64(source) {
  return btoa(Array.from(toolboxUtf8Encoder.encode(source), byte => String.fromCharCode(byte)).join(''));
}

function decodeToolboxBase64(source) {
  const bytes = Uint8Array.from(atob(source), char => char.charCodeAt(0));
  return toolboxUtf8Decoder.decode(bytes);
}

function decodeToolboxBase64Url(source) {
  return decodeToolboxBase64(source.replace(/-/g, '+').replace(/_/g, '/'));
}

function readToolboxJwt(source) {
  const [header, payload, signature, ...extra] = source.trim().replace(/^Bearer\s+/i, '').split('.');
  if (!header || !payload || signature === undefined || extra.length ||
      ![header, payload, signature].every(segment => /^[A-Za-z0-9_-]*$/.test(segment))) {
    throw new Error(t('请输入由头部、载荷和签名组成的 JWT'));
  }
  return [
    t('头部'), formatExactJson(decodeToolboxBase64Url(header)),
    t('载荷'), formatExactJson(decodeToolboxBase64Url(payload)),
    t('签名（未验证）'), signature || t('（空）'),
  ].join('\n');
}

function escapeToolboxUnicode(source) {
  return source.split('').map(char => '\\u' + char.charCodeAt(0).toString(16).padStart(4, '0')).join('');
}

function unescapeToolboxUnicode(source) {
  return source.replace(/\\\\|\\u(?:\{([a-f\d]{1,6})\}|([a-f\d]{4}))/gi,
    (match, point, unit) => {
      if (point) return String.fromCodePoint(Number.parseInt(point, 16));
      return unit ? String.fromCharCode(Number.parseInt(unit, 16)) : match;
    });
}

function formatToolboxXml(source, pretty) {
  const doc = new DOMParser().parseFromString(source, 'application/xml');
  const invalid = [...doc.getElementsByTagName('parsererror')].find(element =>
    element.namespaceURI === 'http://www.mozilla.org/newlayout/xml/parsererror.xml' ||
    (element.namespaceURI === 'http://www.w3.org/1999/xhtml' && element.firstElementChild?.localName === 'h3' &&
      element.firstElementChild.nextElementSibling?.localName === 'div'));
  if (invalid) throw new Error(invalid.textContent.trim());
  const pending = [[doc.documentElement, '', false]];
  while (pending.length) {
    const [element, indent, inherited] = pending.pop();
    const space = element.getAttributeNS('http://www.w3.org/XML/1998/namespace', 'space');
    const preserve = space === 'preserve' || (space !== 'default' && inherited);
    const children = [...element.childNodes];
    const inner = indent + '  ';
    if (!preserve && element.childElementCount &&
        !children.some(node => node.nodeType === 4 || (node.nodeType === 3 && node.data.trim()))) {
      for (const node of children) {
        if (node.nodeType === 3) node.remove();
        else if (pretty) node.before('\n' + inner);
      }
      if (pretty) element.append('\n' + indent);
    }
    for (const child of element.children) pending.push([child, inner, preserve]);
  }
  const declaration = source.match(/^\uFEFF?(<\?xml\s+[^?]*\?>)/)?.[1];
  const serialized = new XMLSerializer().serializeToString(doc);
  return declaration ? declaration + (pretty ? '\n' : '') + serialized.replace(/^<\?xml\s+[^?]*\?>/, '') : serialized;
}

function parseToolboxHex(source) {
  const digits = source.replace(/\s/g, '');
  if (!/^(?:[a-f\d]{2})*$/i.test(digits)) throw new Error(t('Hex 需要成对的十六进制数字'));
  return Uint8Array.from(digits.match(/../g) ?? [], pair => Number.parseInt(pair, 16));
}

function formatToolboxHex(source) {
  const bytes = parseToolboxHex(source);
  const rows = [];
  for (let offset = 0; offset < bytes.length; offset += 16) {
    const row = bytes.subarray(offset, offset + 16);
    const digits = Array.from(row, byte => byte.toString(16).padStart(2, '0')).join(' ');
    const ascii = Array.from(row, byte => byte >= 32 && byte < 127 ? String.fromCharCode(byte) : '.').join('');
    rows.push(offset.toString(16).padStart(8, '0') + '  ' + digits.padEnd(47) + '  ' + ascii);
  }
  return rows.join('\n');
}

const toolboxCodecs = t.table(() => ({
  base64: ['Base64', {
    '编码': encodeToolboxBase64,
    '解码': decodeToolboxBase64,
    'Base64URL 编码': value => encodeToolboxBase64(value).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, ''),
    'Base64URL 解码': decodeToolboxBase64Url,
  }],
  url: ['URL', {'编码': encodeURIComponent, '解码': decodeURIComponent, '完整 URL 编码': encodeURI, '完整 URL 解码': decodeURI}],
  jwt: ['JWT', {'解析': readToolboxJwt}],
  json_escape: [t('JSON 转义'), {
    '转义': value => JSON.stringify(value).slice(1, -1),
    '反转义': value => JSON.parse(value.startsWith('"') ? value : '"' + value + '"'),
  }],
  unicode: ['Unicode', {'转义': escapeToolboxUnicode, '反转义': unescapeToolboxUnicode}],
  json: ['JSON', {
    '格式化': formatExactJson,
    '压缩': value => {
      JSON.parse(value);
      return value.match(exactJsonTokens).join('');
    },
  }],
  xml: ['XML', {'格式化': value => formatToolboxXml(value, true), '压缩': value => formatToolboxXml(value, false)}],
  hex: ['Hex', {
    '查看字节': formatToolboxHex,
    '文本转 Hex': value => Array.from(toolboxUtf8Encoder.encode(value), byte => byte.toString(16).padStart(2, '0')).join(' '),
    'Hex 转文本': value => toolboxUtf8Decoder.decode(parseToolboxHex(value)),
  }],
}));

function openToolboxCodec(key) {
  openToolboxTextTool(...toolboxCodecs[key]);
}
