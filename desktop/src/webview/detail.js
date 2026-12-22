function jsonTokens(value) {
  const pattern = /"|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)|true|false|null/g;
  const keySuffix = /\s*:/y;
  const tokens = [];
  // shortcut: Color the first 32,768 tokens of a loaded body, virtualize if larger bodies need full highlighting.
  for (let match; tokens.length < 32768 && (match = pattern.exec(value));) {
    let kind = match[1] ? 'number' : 'literal';
    if (match[0] === '"') {
      let quote = value.indexOf('"', pattern.lastIndex);
      while (quote !== -1) {
        let escape = quote;
        while (value[escape - 1] === '\\') escape--;
        if ((quote - escape) % 2 === 0) break;
        quote = value.indexOf('"', quote + 1);
      }
      pattern.lastIndex = quote + 1;
      keySuffix.lastIndex = pattern.lastIndex;
      kind = keySuffix.test(value) ? 'key' : 'string';
    }
    tokens.push({start: match.index, end: pattern.lastIndex, className: `detail-json-${kind}`});
  }
  return tokens;
}

function renderMatchSource(node, pattern, matches) {
  const value = node.matchSource;
  const tokens = node.matchTokens ?? [];
  const fragment = document.createDocumentFragment();
  let tokenIndex = 0;
  function append(parent, start, end) {
    while (start < end && tokenIndex < tokens.length) {
      const token = tokens[tokenIndex];
      if (token.start >= end) break;
      if (start < token.start) parent.append(value.slice(start, token.start));
      const span = document.createElement('span');
      span.textContent = value.slice(Math.max(start, token.start), Math.min(end, token.end));
      span.className = token.className;
      parent.append(span);
      if (end < token.end) return;
      tokenIndex++;
      start = token.end;
    }
    if (start < end) parent.append(value.slice(start, end));
  }

  let start = 0;
  if (pattern) for (const match of value.matchAll(pattern)) {
    if (matches.length >= 10000) break;
    append(fragment, start, match.index);
    const mark = document.createElement('mark');
    start = match.index + match[0].length;
    append(mark, match.index, start);
    fragment.append(mark);
    matches.push(mark);
  }
  append(fragment, start, value.length);
  node.replaceChildren(fragment);
}

function prepareJsonHighlight(node, value) {
  node.classList.add('detail-json');
  node.matchSource = value;
  node.matchTokens = jsonTokens(value);
}

function detailPairs(parts, separator) {
  return parts.map(part => {
    const index = part.indexOf(separator, separator === ':' ? 1 : 0);
    return index < 0 ? [part.trim(), ''] : [part.slice(0, index).trim(), part.slice(index + 1).trim()];
  });
}

function detailHeaderFields(headers) {
  return detailPairs(headers.split(/\r?\n/).filter(Boolean), ':');
}

function detailQuery(value) {
  const path = value.split('#', 1)[0];
  const start = path.indexOf('?');
  return new URLSearchParams(start < 0 ? '' : path.slice(start + 1));
}

function detailElapsed(start, end) {
  const duration = Date.parse(end) - Date.parse(start);
  return duration >= 0 ? `${duration} ms` : '—';
}

function initializeDetailDock({getElement = id => document.getElementById(id), resizeWith, isVisible, close, fitColumns, onPositionChange}) {
  const splitPane = getElement('capture-split');
  const positions = getElement('detail-position').querySelectorAll('[data-dock]');
  const divider = getElement('detail-divider').querySelector('.pane-resize');
  const detail = getElement('detail');
  const messageDivider = getElement('message-divider');
  const axis = () => splitPane.dataset.detailPosition === 'bottom' ? 'y' : 'x';
  function setPosition(position) {
    splitPane.dataset.detailPosition = position;
    for (const button of positions) button.setAttribute('aria-pressed', button.dataset.dock === position);
    const bottom = position === 'bottom';
    divider.setAttribute('aria-orientation', bottom ? 'horizontal' : 'vertical');
    divider.setAttribute('aria-label', bottom ? t('调整详情面板高度') : t('调整详情面板宽度'));
    messageDivider.setAttribute('aria-orientation', bottom ? 'vertical' : 'horizontal');
    messageDivider.setAttribute('aria-label', bottom ? t('调整请求和响应宽度') : t('调整请求和响应高度'));
    messageDivider.setAttribute('aria-valuenow', messageDivider.dataset[bottom ? 'width' : 'height'] ?? '48');
  }

  resizeWith(divider, () => axis() === 'y' ? detail.clientHeight : detail.clientWidth, size => {
    if (!isVisible()) return;
    if (size <= 72) {
      close();
      return;
    }
    const vertical = axis() === 'y';
    const available = vertical ? splitPane.clientHeight : splitPane.clientWidth;
    if (!available) return;
    splitPane.style.setProperty(vertical ? '--detail-height' : '--detail-width',
      `${Math.min(70, Math.max(28, size / available * 100))}%`);
  }, -1, axis);
  divider.addEventListener('dblclick', fitColumns);
  for (const button of positions) button.addEventListener('click', () => onPositionChange(button.dataset.dock));
  setPosition(splitPane.dataset.detailPosition ?? 'right');
  return {setPosition};
}

let detailRequestNumber = 0;
const expandedBodies = new Map();

function initializeDetail({getElement = id => document.getElementById(id), send, getRow, copyText, onRuleSource}) {
  const detail = getElement("detail");
  const placeholder = getElement("detail-placeholder");
  const selection = getElement("detail-selection");
  const url = getElement("detail-url");
  const protocol = getElement("detail-protocol");
  const status = getElement("detail-status");
  const statusRule = getElement('detail-status-rule');
  const responseTime = getElement('detail-response-time');
  const responseSize = getElement('detail-response-size');
  let selected = null;
  let visible = false;
  let reloadOnShow = false;
  let displayedUrl = '';
  let messageRequest;
  let protocolResult;
  let messageOffset = 0;
  const treeStates = new WeakMap();

  const panels = Array.from(detail.querySelectorAll("[data-phase]"), (section) => ({
    phase: section.dataset.phase,
    tablist: section.querySelector('[role="tablist"]'),
    tabs: Array.from(section.querySelectorAll('[role="tab"]')),
    active: section.querySelector('[aria-selected="true"]'),
    content: section.querySelector('.detail-content'),
    toolbar: section.dataset.phase === 'response' ? getElement('detail-response-toolbar') : null,
    bodyFormat: null,
    expanded: false,
    offsets: [0],
    query: '',
    searchOpen: false,
    pending: null,
    result: null,
  }));

  function text(tag, value) {
    const element = document.createElement(tag);
    element.textContent = value;
    return element;
  }

  function table(fields, title) {
    const element = document.createElement("table");
    if (title) element.createCaption().textContent = title;
    const body = element.createTBody();
    for (const [key, value] of fields) {
      const row = body.insertRow();
      const name = text("th", key);
      name.scope = "row";
      row.append(name, text("td", value));
    }
    return element;
  }

  function certificateRejected(row) {
    return !row.status && /invalid peer certificate/i.test(row.error);
  }

  function certificateReason(message) {
    if (/not valid for name|NotValidForName/i.test(message)) return t('证书域名不匹配');
    if (/expired/i.test(message)) return t('证书已过期');
    if (/not yet valid|NotValidYet/i.test(message)) return t('证书尚未生效');
    if (/UnknownIssuer/i.test(message)) return t('证书颁发机构不受信任');
    if (/revoked/i.test(message)) return t('证书已被吊销');
    return t('服务器证书验证失败');
  }

  function overview(row, target, result, original) {
    const rejected = certificateRejected(row);
    const message = rejected ? row.error : row.certificate_warning;
    if (message) {
      const details = document.createElement('details');
      details.className = rejected ? 'certificate-error' : 'certificate-warning';
      const action = rejected ? t('已拒绝连接') : t('已忽略服务器证书错误');
      details.append(text('summary', action + '：' + certificateReason(message)), text('p', message));
      target.append(details);
    }
    if (row.error && !rejected) {
      const error = text("p", row.error);
      error.setAttribute("role", "alert");
      target.append(error);
    }
    const show = value => value === '' || value == null ? '—' : value;
    const size = value => value == null ? '—' : formatCaptureSize(value);
    const address = (host, port) => !host || port == null ? show(host) : `${host.includes(':') ? `[${host}]` : host}:${port}`;
    target.append(table([
      [t("方法"), original?.start_line?.split(' ', 1)[0] || row.method],
      [row.client_protocol && row.server_ip && row.method !== 'CONNECT' && !row.websocket ? t("代理 → 上游协议") : t("协议"), row.protocol || "—"],
      ...(row.client_protocol ? [[t("客户端 → 代理协议"), row.client_protocol]] : []),
      [t("应用程序"), row.application_inferred ? t`${row.application}（根据 User-Agent 推断）` : row.application || "—"],
      [t("状态"), row.status || "—"],
      [t("客户端"), address(row.client_ip, row.client_port)],
      [t("服务器"), address(row.server_ip, row.server_port)],
      [t("连接 ID"), show(row.connection_id)],
      [t("流 ID"), show(row.stream_id)],
      [t("代理"), show(row.proxy)],
      [t("来源"), show(row.source)],
      [t("请求体大小"), size(row.request_bytes)],
      [t("响应体大小"), size(row.response_wire_bytes)],
      [t("总大小"), size(row.total_bytes)],
    ]), table([
      [t("请求开始"), show(row.started_at)],
      [t("请求结束"), show(row.request_finished_at)],
      [t("响应开始"), show(row.response_started_at)],
      [t("响应结束"), show(row.response_finished_at)],
      [t("请求阶段"), detailElapsed(row.started_at, row.request_finished_at)],
      [t("等待响应"), detailElapsed(row.request_finished_at, row.response_started_at)],
      [t("接收响应"), detailElapsed(row.response_started_at, row.response_finished_at)],
      [t("总耗时"), row.duration_ms == null ? '—' : `${row.duration_ms} ms`],
    ], t('时间')));
    if (row.interceptors?.length || row.notes) target.append(table([
      ...(row.interceptors?.length ? [[t('拦截器'), row.interceptors.join('、')]] : []),
      ...(row.notes ? [[t('备注'), row.notes]] : []),
    ], t('会话信息')));
    if (result?.rule_sources?.length) {
      target.append(text('strong', t('命中的规则')));
      for (const source of result.rule_sources) {
        const entry = text('div', '');
        entry.className = 'detail-rule-source';
        const path = source.group ? `${source.group}/${source.file}` : source.file;
        entry.append(action(t`${path} · 第 ${source.line} 行`, () => onRuleSource(source)), text('pre', source.text));
        target.append(entry);
      }
    }
  }

  function requestUrl(row, original) {
    return original?.start_line?.slice(original.start_line.indexOf(' ') + 1) || row.url;
  }

  function showUrl(value) {
    if (value === displayedUrl) return;
    url.title = displayedUrl = value;
    const [, scheme, host, path, query, fragment] = value.match(/^([^/:?#]+:\/\/)?([^/?#]*)([^?#]*)(\?[^#]*)?(#.*)?$/s) ?? [];
    url.replaceChildren();
    if (host === undefined) {
      url.textContent = value;
      return;
    }
    const append = (part, color) => {
      if (!part) return;
      const span = text('span', part);
      span.className = `detail-url-${color}`;
      url.append(span);
    };
    if (scheme) {
      append(scheme.slice(0, -3), 'scheme');
      url.append('://');
    }
    append(host, 'host');
    append(path, 'path');
    if (query) {
      url.append('?');
      query.slice(1).split('&').forEach((parameter, index) => {
        if (index) url.append('&');
        const equals = parameter.indexOf('=');
        append(equals < 0 ? parameter : parameter.slice(0, equals), 'key');
        if (equals >= 0) {
          url.append('=');
          append(parameter.slice(equals + 1), 'value');
        }
      });
    }
    if (fragment) {
      url.append('#');
      append(fragment.slice(1), 'fragment');
    }
  }

  function action(label, callback) {
    const element = text('button', label);
    element.type = 'button';
    element.addEventListener('click', callback);
    return element;
  }

  function cookieValues(panel, headers) {
    const name = panel.phase === 'request' ? 'cookie' : 'set-cookie';
    return detailHeaderFields(headers)
      .filter(([key, value]) => key.toLowerCase() === name && value)
      .map(([, value]) => value);
  }

  function cookieFields(panel, headers, target) {
    const cookies = cookieValues(panel, headers)
      .map(value => detailPairs(value.split(';').filter(part => part.trim()), '='))
      .filter(parts => parts.length);
    if (!cookies.length) {
      target.append(text('p', panel.phase === 'request' ? t('无 Cookie') : t('无 Set-Cookie')));
      return;
    }
    if (panel.phase === 'request') target.append(table(cookies.flat()));
    else for (const [cookie, ...attributes] of cookies) {
      target.append(table([[t('值'), cookie[1]], ...attributes], cookie[0] || 'Set-Cookie'));
    }
  }

  function hexDump(bytes) {
    const result = [];
    for (let index = 0; index < bytes.length; index += 16) {
      const line = [...bytes.subarray(index, index + 16)];
      const hex = line.map(byte => byte.toString(16).padStart(2, '0')).join(' ');
      const ascii = line.map(byte => byte >= 32 && byte < 127 ? String.fromCharCode(byte) : '.').join('');
      result.push(`${index.toString(16).padStart(8, '0')}  ${hex.padEnd(47)}  ${ascii}`);
    }
    return result.join('\n');
  }

  function createTree(panel, content, json, result) {
    const scroller = panel.content;
    const list = text('div', '');
    const rowHeight = 20;
    // Keep the physical scroll range below the browser's layout limit.
    const maxListHeight = 16_000_000;
    const source = {root: json};
    const isBranch = value => value !== null && typeof value === 'object' && !(value instanceof JsonNumber);
    const state = treeStates.get(result);
    const changed = new Map();
    let defaultOpen = state?.defaultOpen ?? false;
    for (const path of state?.paths ?? (isBranch(json) ? [[]] : [])) {
      changed.set(path.reduce((value, key) => value[key], json), path);
    }
    const isOpen = row => defaultOpen !== changed.has(row.value);
    let rows = [];
    let rowCount = 0;
    let activeIndex = state?.activeIndex ?? 0;
    let first = -1;
    let last = -1;
    let hits = [];
    let hitsByOwner = new Map();
    let activeHit;

    function walk(owner, key, parent, visit) {
      const value = owner[key];
      const depth = parent ? parent.depth + 1 : 0;
      const branch = depth < 24 && isBranch(value);
      const array = Array.isArray(value);
      const keys = branch && !array ? Object.keys(value) : null;
      const size = branch ? keys?.length ?? value.length : 0;
      const row = {owner, key, parent, value, depth, branch, array, size};
      if (!visit(row) || !branch) return;
      for (let index = 0; index < size; index++) walk(value, keys?.[index] ?? index, row, visit);
    }

    function label(row) {
      const prefix = row.parent ? `${row.key}: ` : '';
      const value = row.value instanceof JsonNumber ? row.value.source
        : row.branch ? row.array ? `[${row.size}]` : `{${row.size}}`
        : isBranch(row.value) ? row.array ? '[…]' : '{…}' : JSON.stringify(row.value);
      return prefix + value;
    }

    const toggle = workspaceIconButton('', '', () => {
      defaultOpen = canExpand();
      changed.clear();
      activeIndex = 0;
      rebuild();
    });
    const canExpand = () => rows.some(row => row.branch && !isOpen(row));
    toggle.classList.add('detail-tree-toggle');
    toggle.hidden = !isBranch(json);
    content.className = 'detail-tree';
    list.className = 'detail-tree-rows';
    list.tabIndex = 0;
    list.setAttribute('role', 'tree');
    list.setAttribute('aria-label', t('JSON 树'));
    list.style.setProperty('--tree-row-height', `${rowHeight}px`);
    content.append(toggle, list);

    function listTop() {
      return list.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop;
    }

    function scrollMetrics() {
      const logicalHeight = rowCount * rowHeight;
      const height = Math.min(logicalHeight, maxListHeight);
      const viewHeight = scroller.clientHeight;
      const scale = logicalHeight === height ? 1 : (logicalHeight - viewHeight) / (height - viewHeight);
      const offset = listTop();
      const top = scroller.scrollTop - offset;
      return {height, offset, top, logicalTop: top > 0 ? top * scale : top, viewHeight, scale};
    }

    function rowAt(index) {
      let start = 0;
      let end = rows.length;
      while (end - start > 1) {
        const middle = Math.floor((start + end) / 2);
        if (rows[middle].index <= index) start = middle;
        else end = middle;
      }
      const row = rows[start];
      if (row.index === index) return row;
      // A long scalar array stores its children as a single run after its branch row.
      const key = index - row.index - 1;
      return {owner: row.value, key, parent: row, value: row.value[key], depth: row.depth + 1};
    }

    function paint(force = false) {
      const virtual = rowCount > 100;
      let start = 0;
      let end = rowCount;
      let before = 0;
      let after = 0;
      if (virtual) {
        const {height, top, logicalTop, viewHeight} = scrollMetrics();
        start = Math.min(rowCount - 1, Math.max(0, Math.floor(logicalTop / rowHeight) - 6));
        end = Math.min(rowCount, Math.max(start + 1, Math.ceil((logicalTop + viewHeight) / rowHeight) + 6));
        const mountedHeight = (end - start) * rowHeight;
        before = Math.max(0, Math.min(height - mountedHeight, start * rowHeight + top - logicalTop));
        after = height - before - mountedHeight;
      }
      list.style.paddingBlock = before + 'px ' + after + 'px';
      if (!force && start === first && end === last) return;
      first = start;
      last = end;
      list.toggleAttribute('data-virtual', virtual);
      const fragment = document.createDocumentFragment();
      for (let index = start; index < end; index++) {
        const row = rowAt(index);
        const item = text('div', '');
        item.id = `${detail.id}-${panel.phase}-tree-${index}`;
        item.dataset.treeIndex = index;
        item.setAttribute('role', 'treeitem');
        item.setAttribute('aria-level', row.depth + 1);
        if (row.branch) item.setAttribute('aria-expanded', isOpen(row));
        item.style.paddingInlineStart = `${row.depth * 14 + 14}px`;
        item.toggleAttribute('data-active', index === activeIndex);
        const value = label(row);
        let offset = 0;
        for (const hit of hitsByOwner.get(row.owner)?.get(row.key) ?? []) {
          item.append(value.slice(offset, hit.start));
          const mark = text('mark', value.slice(hit.start, hit.end));
          mark.classList.toggle('active', hit === activeHit);
          item.append(mark);
          offset = hit.end;
        }
        item.append(value.slice(offset));
        fragment.append(item);
      }
      list.replaceChildren(fragment);
      const active = list.querySelector('[data-active]');
      if (active) list.setAttribute('aria-activedescendant', active.id);
      else list.removeAttribute('aria-activedescendant');
    }

    function rebuild() {
      rows = [];
      rowCount = 0;
      walk(source, 'root', null, row => {
        row.index = rowCount++;
        rows.push(row);
        if (!isOpen(row)) return false;
        if (row.array && row.size > 100 && row.value.every(value => !isBranch(value))) {
          row.scalarChildren = true;
          rowCount += row.size;
          return false;
        }
        return true;
      });
      activeIndex = Math.min(activeIndex, rowCount - 1);
      const expand = canExpand();
      toggle.title = expand ? t('展开全部节点') : t('收起全部节点');
      toggle.setAttribute('aria-label', toggle.title);
      toggle.firstElementChild.textContent = expand ? '\ue5d7' : '\ue5d6';
      paint(true);
    }

    function reveal(index, match = false) {
      activeIndex = Math.max(0, Math.min(rowCount - 1, index));
      if (rowCount > 100) {
        const {offset, logicalTop, viewHeight, scale} = scrollMetrics();
        const rowTop = activeIndex * rowHeight;
        if (rowTop < logicalTop) scroller.scrollTop = offset + rowTop / scale;
        else if (rowTop + rowHeight > logicalTop + viewHeight)
          scroller.scrollTop = offset + Math.ceil((rowTop + rowHeight - viewHeight) / scale);
      }
      paint(true);
      const active = list.querySelector(match ? 'mark.active' : '[data-active]');
      active?.scrollIntoView({block: 'nearest', inline: 'nearest'});
    }

    function changeBranch(row) {
      if (changed.delete(row.value)) return;
      const path = [];
      for (let step = row; step.parent; step = step.parent) path.push(step.key);
      changed.set(row.value, path.reverse());
    }

    function toggleBranch(row) {
      changeBranch(row);
      rebuild();
    }

    list.addEventListener('click', event => {
      const item = event.target.closest('[data-tree-index]');
      if (!item) return;
      activeIndex = Number(item.dataset.treeIndex);
      list.focus({preventScroll: true});
      const row = rowAt(activeIndex);
      if (row.branch) toggleBranch(row);
      else {
        list.querySelector('[data-active]')?.removeAttribute('data-active');
        item.setAttribute('data-active', '');
        list.setAttribute('aria-activedescendant', item.id);
      }
    });
    list.addEventListener('keydown', event => {
      const row = rowAt(activeIndex);
      let next = activeIndex;
      switch (event.key) {
        case 'ArrowUp': next--; break;
        case 'ArrowDown': next++; break;
        case 'Home': next = 0; break;
        case 'End': next = rowCount - 1; break;
        case 'ArrowLeft':
          if (row.branch && isOpen(row)) toggleBranch(row);
          else if (row.parent) next = row.parent.index;
          break;
        case 'ArrowRight':
          if (row.branch && !isOpen(row)) toggleBranch(row);
          else if (row.size) next++;
          break;
        case ' ':
        case 'Enter': if (row.branch) toggleBranch(row); break;
        default: return;
      }
      event.preventDefault();
      reveal(next);
    });

    const onResizeOrScroll = () => paint();
    const observer = new ResizeObserver(onResizeOrScroll);
    return {
      mount() {
        rebuild();
        observer.observe(scroller);
        scroller.addEventListener('scroll', onResizeOrScroll, {passive: true});
        panel.disposeTree = () => {
          observer.disconnect();
          scroller.removeEventListener('scroll', onResizeOrScroll);
          treeStates.set(result, {defaultOpen, activeIndex, paths: [...changed.values()]});
        };
      },
      paint: onResizeOrScroll,
      find(pattern) {
        hits = [];
        hitsByOwner = new Map();
        activeHit = null;
        if (pattern) walk(source, 'root', null, row => {
          if (hits.length >= 10000) return false;
          const rowHits = [];
          for (const match of label(row).matchAll(pattern)) {
            if (hits.length >= 10000) break;
            const hit = {row, start: match.index, end: match.index + match[0].length};
            hits.push(hit);
            rowHits.push(hit);
          }
          if (rowHits.length) {
            if (!hitsByOwner.has(row.owner)) hitsByOwner.set(row.owner, new Map());
            hitsByOwner.get(row.owner).set(row.key, rowHits);
          }
          return hits.length < 10000;
        });
        return hits.length;
      },
      select(index, show) {
        activeHit = show ? hits[index] : null;
        if (!activeHit) { paint(true); return; }
        const row = activeHit.row;
        let opened = false;
        for (let parent = row.parent; parent; parent = parent.parent) {
          if (isOpen(parent)) continue;
          changeBranch(parent);
          opened = true;
        }
        if (opened) rebuild();
        const shown = rows.find(item => (item.owner === row.owner && item.key === row.key)
          || (item.scalarChildren && item.value === row.owner));
        if (shown) {
          const index = shown.owner === row.owner ? shown.index : shown.index + row.key + 1;
          reveal(index, true);
        }
      },
    };
  }

  function findInBody(panel, target, tree) {
    const search = text('div', '');
    search.className = 'detail-search';
    const input = text('input', '');
    input.type = 'search';
    input.placeholder = t('搜索正文');
    input.setAttribute('aria-label', t('搜索正文'));
    input.value = panel.query;
    const count = text('span', '');
    count.setAttribute('aria-live', 'polite');
    let matches = [];
    let total = 0;
    let current = 0;
    function select(step, reveal = true) {
      matches[current]?.classList.remove('active');
      current = total ? (current + step + total) % total : 0;
      count.textContent = total ? `${current + 1} / ${total}` : panel.query ? t('无匹配') : '';
      if (tree) { tree.select(current, reveal); return; }
      const match = matches[current];
      if (!match || !reveal) return;
      match.classList.add('active');
      match.scrollIntoView({block: 'nearest', inline: 'nearest'});
    }
    function update(reveal) {
      panel.query = input.value;
      const pattern = panel.query && new RegExp(panel.query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'giu');
      matches = [];
      current = 0;
      if (tree) total = tree.find(pattern);
      else {
        for (const node of target.querySelectorAll('[data-match-source]')) renderMatchSource(node, pattern, matches);
        total = matches.length;
      }
      select(0, reveal);
    }
    input.addEventListener('input', () => update(true));
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        select(event.shiftKey ? -1 : 1);
      }
    });
    search.append(input, count, action(t('上一处'), () => select(-1)), action(t('下一处'), () => select(1)));
    search.hidden = !panel.searchOpen;
    if (input.value || target.querySelector('.detail-json')) update(false);
    return {search, input};
  }

  function transact(panel, name, raw = false, original = false, encoded = false) {
    const row = getRow(selected);
    if (row) send({type: 'capture_body', row, phase: panel.phase, action: name, raw, original, transmitted: !!panel.active.dataset.transmitted, encoded});
  }

  function renderBody(panel, target, result, rawHead = null, encoded = false) {
    const raw = rawHead !== null;
    const original = panel.active.dataset.original === 'true';
    renderBodyView(panel, target, result, {
      rawHead,
      redraw: () => render(panel),
      copy: (_, json) => transact(panel, json ? 'copy_json' : 'copy', raw, original, encoded),
      copyLabel: encoded ? t('复制十六进制报文') : null,
      save: panel.phase === 'response' || raw ? () => transact(panel, 'save', raw, original, encoded) : null,
      canSave: !encoded || Boolean(result.body),
      saveLabel: encoded ? t('保存原始正文') : t('保存正文'),
      appendTools(toolbar) {
        if (result.limited && !panel.expanded) toolbar.append(action(t('加载更多正文'), () => {
          panel.expanded = true;
          if (!expandedBodies.has(selected)) expandedBodies.set(selected, new Set());
          expandedBodies.get(selected).add(panel.phase);
          load(panel);
        }));
        if (panel.offsets.length > 1) toolbar.append(action(t('上一段正文'), () => {
          panel.offsets.pop();
          load(panel);
        }));
        if (panel.expanded && result.byte_end < result.byte_count) toolbar.append(action(t('下一段正文'), () => {
          panel.offsets.push(result.byte_end);
          load(panel);
        }));
      },
    });
    if (encoded) target.prepend(text('p', t('重建起始行和头部，并以十六进制显示解压前的正文。')));
  }

  function renderBodyView(panel, target, result, {rawHead = null, redraw, copy, copyLabel, save, canSave = true, saveLabel = t('保存正文'), allowWrap = false, appendTools}) {
    const body = result.body || '';
    const raw = rawHead !== null;
    const binary = result.body_kind === 'hex' || result.body_kind === 'base64';
    let json;
    if (!binary && !raw && !result.limited) try { json = parseExactJson(body); } catch { /* Plain text and incomplete bodies are common. */ }
    const format = raw ? 'Raw' : binary ? 'Hex' : panel.bodyFormat ?? (panel.phase === 'response' && json !== undefined ? 'JSON' : 'Raw');
    const jsonFormat = format === 'JSON' && json !== undefined;
    const controls = panel.toolbar ?? target;
    const toolbar = text('div', '');
    toolbar.className = raw ? 'detail-formats' : 'detail-formats view-tabs';
    const availableFormats = panel.phase === 'response' ? ['JSON', 'Tree', 'Raw', 'Hex'] : ['Raw', 'JSON', 'Tree', 'Hex'];
    for (const name of raw ? [] : availableFormats) {
      const button = action(name, () => {
        panel.bodyFormat = name;
        const next = redraw() ?? controls;
        next.querySelector('.detail-formats [aria-pressed="true"]')?.focus();
      });
      button.classList.add('view-tab');
      button.classList.toggle('active', name === format);
      button.disabled = binary && name !== 'Hex';
      button.setAttribute('aria-pressed', name === format);
      toolbar.append(button);
    }
    const content = text('div', '');
    let tree;
    let output;
    if (format === 'Tree' && json !== undefined) {
      tree = createTree(panel, content, json, result);
    } else {
      output = raw ? [rawHead, body].filter(Boolean).join('\r\n\r\n')
        : jsonFormat ? formatExactJson(body)
        : result.body_kind === 'base64' ? hexDump(Uint8Array.from(atob(body), value => value.charCodeAt(0)))
        : format === 'Hex' && !binary ? hexDump(new TextEncoder().encode(body)) : body;
      const pre = text('pre', jsonFormat ? '' : output);
      if (binary || format === 'Hex') pre.className = 'detail-hex';
      else if (allowWrap && !panel.wrap) pre.classList.add('detail-no-wrap');
      pre.dataset.matchSource = '';
      if (jsonFormat) prepareJsonHighlight(pre, output);
      else pre.matchSource = output;
      content.append(pre);
    }
    const {search, input} = findInBody(panel, content, tree);
    const searchButton = workspaceIconButton(t('搜索正文（') + shortcutLabel('F') + '）', '\ue8b6', () => {
      panel.searchOpen = !panel.searchOpen;
      search.hidden = !panel.searchOpen;
      searchButton.setAttribute('aria-pressed', panel.searchOpen);
      if (panel.searchOpen) input.focus();
      else if (input.value) { input.value = ''; input.dispatchEvent(new Event('input')); }
      tree?.paint();
    });
    searchButton.dataset.bodySearch = '';
    searchButton.setAttribute('aria-keyshortcuts', isMac ? 'Meta+F' : 'Control+F');
    searchButton.setAttribute('aria-pressed', Boolean(panel.searchOpen));
    input.addEventListener('keydown', event => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      searchButton.click();
      searchButton.focus();
    });
    toolbar.append(searchButton);
    if (allowWrap && output !== undefined && format !== 'Hex') {
      const button = workspaceIconButton(t('自动换行'), '\ue25b', () => {
        panel.wrap = !panel.wrap;
        content.querySelector('pre').classList.toggle('detail-no-wrap', !panel.wrap);
        button.setAttribute('aria-pressed', panel.wrap);
      });
      button.setAttribute('aria-pressed', panel.wrap);
      toolbar.append(button);
    }
    const copyButton = workspaceIconButton(copyLabel ?? (jsonFormat ? t('复制格式化 JSON') : t('复制正文')), '\ue14d', () => copy(output ?? body, jsonFormat));
    copyButton.disabled = !body && !rawHead || format === 'JSON' && !jsonFormat;
    toolbar.append(copyButton);
    if (save) {
      const saveButton = workspaceIconButton(saveLabel, '\ue2c4', save);
      saveButton.disabled = !canSave || !body && !rawHead;
      toolbar.append(saveButton);
    }
    appendTools?.(toolbar);
    controls.append(toolbar, search);
    if (result.notice) target.append(text('p', result.notice));
    if (['JSON', 'Tree'].includes(format) && json === undefined) target.append(text('p', t('正文不是有效 JSON 或预览不完整')));
    else {
      target.append(content);
      tree?.mount();
    }
  }

  function clearContent(panel) {
    panel.disposeTree?.();
    panel.disposeTree = null;
    panel.toolbar?.replaceChildren();
    panel.content.replaceChildren();
  }

  function refreshMessages() {
    if (messageRequest || !selected) return;
    messageRequest = ++detailRequestNumber;
    send({type: 'protocol_messages', request: messageRequest, id: selected, offset: messageOffset});
  }

  function renderProtocolMessages(target, row) {
    if (!protocolResult) { target.append(text('p', t('正在读取消息…'))); return; }
    if (protocolResult.error) { target.append(text('p', protocolResult.error)); return; }
    const {offset, total, items} = protocolResult.data;
    if (!items.length) {
      target.append(text('p', row.pending ? t('等待消息…') : t('没有已捕获的消息')));
      return;
    }
    const toolbar = text('div', '');
    toolbar.className = raw ? 'detail-formats' : 'detail-formats view-tabs';
    const go = next => {
      messageOffset = next;
      messageRequest = null;
      refreshMessages();
    };
    const previous = action(t('上一页消息'), () => go(Math.max(0, offset - items.length)));
    const next = action(t('下一页消息'), () => go(offset + items.length));
    previous.disabled = offset === 0;
    next.disabled = offset + items.length >= total;
    toolbar.append(previous, next, text('span', `${offset + 1}–${offset + items.length} / ${total}`));
    target.append(toolbar);
    for (const item of items) {
      const entry = text('details', '');
      const direction = item.direction === 'request' ? t('请求') : t('响应');
      const label = [direction, item.label, item.timestamp, item.size == null ? '' : formatCaptureSize(item.size)]
        .filter(Boolean).join(' · ');
      entry.append(text('summary', label), text('pre', item.body));
      if (item.truncated) entry.append(text('p', t('载荷预览已截断')));
      target.append(entry);
    }
  }

  function render(panel) {
    const row = getRow(selected);
    const target = panel.content;
    const result = panel.result;
    clearContent(panel);
    if (!row) return;

    const tab = panel.active.dataset.tab;
    const original = panel.active.dataset.transmitted ? result?.transmitted : panel.active.dataset.original === 'true' ? result?.original : null;
    if (tab === "overview") {
      overview(row, target, result, original);
      if (result?.type === 'error') target.append(text('p', result.message));
      return;
    }
    if (panel.phase === 'response' && certificateRejected(row)) {
      target.append(text('p', t('TLS 握手失败，未收到 HTTP 响应。')));
      return;
    }
    if (tab === 'query') {
      const params = detailQuery(requestUrl(row, original));
      target.append(params.size ? table(params) : text('p', t('无查询参数')));
      return;
    }
    if (tab === 'cookies') {
      cookieFields(panel, original?.headers ?? currentHeaders(panel, row), target);
      return;
    }
    if (tab === 'messages') {
      renderProtocolMessages(target, row);
      return;
    }
    if (!result || (['raw', 'raw2', 'body'].includes(tab) && (tab === 'raw2') !== panel.resultEncoded)) {
      target.append(make("p", () => t("正在读取详情…")));
      return;
    }
    if (result.type === "error") {
      const error = text("p", result.message);
      error.setAttribute("role", "alert");
      target.append(error);
      return;
    }
    if (row.error && !certificateRejected(row)) {
      const error = text('p', row.error);
      error.setAttribute('role', 'alert');
      target.append(error);
    }
    if (tab === "headers") {
      const headers = original?.headers ?? result.headers;
      target.append(headers ? table(detailHeaderFields(headers)) : text('p', t('无头部')));
      return;
    }
    if (tab === 'trailers') {
      target.append(table(detailHeaderFields(result.trailers)));
      return;
    }
    const body = original?.preview ?? result;
    if (tab === 'raw' || tab === 'raw2') {
      renderBody(panel, target, body, original?.raw_head ?? result.raw_head, tab === 'raw2');
    } else if (body.body || panel.offsets.length > 1) renderBody(panel, target, body);
    else target.append(text("p", body.notice || (panel.phase === "request" ? t("无请求体") : t("无响应体"))));
  }

  const rawParts = ['startLine', 'headers', 'body'];
  const tabParts = {overview: ['startLine'], raw: rawParts, raw2: rawParts, query: ['startLine'], headers: ['headers'], body: ['body'], cookies: ['headers'], trailers: [], messages: []};
  const responseBox = getElement('detail-response-actions');
  const copyHeaders = getElement('detail-copy-headers');
  const copyResponse = getElement('detail-copy-response');
  function currentHeaders(panel, row) {
    return panel.result?.headers ?? row?.[`${panel.phase}_headers`] ?? '';
  }

  function updateTabs(panel) {
    const original = panel.result?.original;
    const row = getRow(selected);
    const cookies = cookieValues(panel, currentHeaders(panel, row)).length;
    const originalCookies = original?.headers != null && cookieValues(panel, original.headers).length;
    const available = {
      overview: original?.start_line != null,
      query: panel.phase === 'request' && row && original?.start_line != null
        && detailQuery(row.url).toString() !== detailQuery(requestUrl(row, original)).toString(),
      headers: original?.headers != null,
      cookies: original?.headers != null && (cookies || originalCookies),
      body: original?.preview != null,
    };
    available.raw2 = available.raw = available.overview || available.headers || available.body;
    const changes = panel.result?.rule_changes ?? [];
    for (const tab of panel.tabs) {
      const kind = tab.dataset.tab;
      if (tab.dataset.transmitted) {
        const sent = panel.result?.transmitted;
        tab.hidden = !(kind === 'body' ? sent?.preview : sent?.headers != null);
      } else if (tab.dataset.original === 'true') {
        tab.hidden = !available[kind];
      } else {
        if (kind === 'cookies') tab.hidden = !(cookies || originalCookies);
        if (kind === 'trailers') tab.hidden = !panel.result?.trailers;
        if (kind === 'messages') {
          const mime = row?.content_type ?? '';
          tab.hidden = !row?.websocket && !mime.startsWith('application/grpc') && mime !== 'text/event-stream';
          tab.dataset.label = row?.websocket ? t('WebSocket 帧') : mime === 'text/event-stream' ? t('SSE 事件') : t('gRPC 消息');
        }
        const names = [...new Set(changes.filter(change => change.parts.some(part => tabParts[kind].includes(part))).map(change => change.name))];
        tab.title = names.join('\n') || (available[kind] ? t('规则处理后的报文') : '');
        tab.textContent = t(tab.dataset.label) + (tab.title ? '*' : '');
      }
    }
    if (panel.active.hidden) panel.active = panel.tabs.find(tab => !tab.hidden && tab.dataset.tab === panel.active.dataset.tab)
      || panel.tabs.find(tab => !tab.hidden && !tab.dataset.original);
    for (const tab of panel.tabs) {
      tab.setAttribute("aria-selected", tab === panel.active);
      tab.tabIndex = tab === panel.active ? 0 : -1;
    }
    panel.content.closest('[role="tabpanel"]').setAttribute("aria-labelledby", panel.active.id);
    if (panel.phase === 'response') {
      statusRule.title = [...new Set(changes.filter(change => change.parts.includes('startLine')).map(change => change.name))].join('\n');
      statusRule.hidden = !statusRule.title || status.hidden;
      status.title = statusRule.title || t('HTTP 状态码');
      copyHeaders.disabled = !panel.result?.headers;
      copyResponse.disabled = panel.result?.body_kind !== 'text' || Boolean(panel.result?.notice && !panel.result?.limited);
    } else {
      const originalUrl = panel.active.dataset.original && ['overview', 'raw', 'raw2', 'query'].includes(panel.active.dataset.tab) ? original : null;
      if (row) showUrl(requestUrl(row, originalUrl));
    }
  }

  function activate(panel, active) {
    const encodingChanged = (panel.active.dataset.tab === 'raw2') !== (active.dataset.tab === 'raw2');
    panel.active = active;
    panel.searchOpen = false;
    panel.query = '';
    if (active.dataset.tab === 'messages') refreshMessages();
    if (panel.offsets.length > 1 || encodingChanged) {
      panel.offsets = [0];
      load(panel);
    }
    updateTabs(panel);
    render(panel);
    panel.content.scrollTop = panel.content.scrollLeft = 0;
  }

  for (const panel of panels) {
    for (const tab of panel.tabs.slice()) {
      if (['trailers', 'messages'].includes(tab.dataset.tab)) continue;
      if (['body', 'headers'].includes(tab.dataset.tab)) {
        const sent = tab.cloneNode(true);
        sent.id += '-transmitted';
        sent.dataset.transmitted = 'true';
        sent.textContent += t('（传输）');
        sent.title = t('实际传输的报文，展示脚本处理前');
        sent.hidden = true;
        tab.before(sent);
        panel.tabs.splice(panel.tabs.indexOf(tab), 0, sent);
      }
      const original = tab.cloneNode(true);
      original.id += '-original';
      original.dataset.original = 'true';
      original.title = t('规则处理前的原始报文');
      original.hidden = true;
      const before = tab.previousElementSibling?.dataset.transmitted ? tab.previousElementSibling : tab;
      before.before(original);
      panel.tabs.splice(panel.tabs.indexOf(before), 0, original);
    }
    panel.tablist.addEventListener("click", (event) => {
      const tab = event.target.closest('[role="tab"]');
      if (tab) activate(panel, tab);
    });
    panel.tablist.addEventListener("keydown", (event) => {
      const visible = panel.tabs.filter(tab => !tab.hidden);
      const index = visible.indexOf(panel.active);
      const count = visible.length;
      let next;
      switch (event.key) {
        case "ArrowLeft": next = (index + count - 1) % count; break;
        case "ArrowRight": next = (index + 1) % count; break;
        case "Home": next = 0; break;
        case "End": next = count - 1; break;
        default: return;
      }
      event.preventDefault();
      activate(panel, visible[next]);
      panel.active.focus();
    });
  }

  function load(panel) {
    const row = getRow(selected);
    if (!row) return;
    panel.pending = ++detailRequestNumber;
    panel.pendingEncoded = panel.active.dataset.tab === 'raw2';
    send({type: 'detail', row, phase: panel.phase, request: panel.pending, encoded: panel.pendingEncoded, expanded: panel.expanded, offset: panel.offsets.at(-1)});
  }

  function refresh(onlyMissing = false) {
    if (!visible) {
      reloadOnShow = true;
      return;
    }
    const row = getRow(selected);
    selection.hidden = !row;
    placeholder.hidden = Boolean(row);
    if (!row) return;

    protocol.textContent = /^HTTP\/[23](\.0)?$/.test(row.protocol) ? `h${row.protocol[5]}` : row.protocol;
    protocol.title = row.protocol;
    protocol.hidden = !row.protocol;
    status.textContent = row.status || "";
    status.hidden = !row.status;
    status.dataset.statusTone = captureStatusTone(row);
    responseTime.textContent = `${row.duration_ms} ms`;
    responseSize.textContent = `${row.response_bytes} bytes`;
    for (const panel of panels) {
      if (panel.active.dataset.tab === 'messages' && !panel.active.hidden) refreshMessages();
      if (panel.pending === null && (!onlyMissing || !panel.result)) load(panel);
      if (!panel.result) {
        updateTabs(panel);
        render(panel);
      }
    }
  }

  getElement('detail-copy-url').addEventListener('click', () => copyText(displayedUrl));
  copyHeaders.addEventListener('click', () => {
    copyText(panels[1].result?.headers);
    responseBox.open = false;
  });
  copyResponse.addEventListener('click', () => {
    transact(panels[1], 'copy_response');
    responseBox.open = false;
  });
  document.addEventListener('pointerdown', event => { if (!responseBox.contains(event.target)) responseBox.open = false; });

  const divider = getElement('message-divider');
  const request = divider.previousElementSibling;
  const response = divider.nextElementSibling;
  let drag;
  const sideBySide = () => divider.getAttribute('aria-orientation') === 'vertical';
  const measure = panel => sideBySide() ? panel.offsetWidth : panel.offsetHeight;
  const position = event => sideBySide() ? event.clientX : event.clientY;
  const resize = size => {
    const available = measure(request) + measure(response);
    if (!available) return;
    const minimum = Math.min(120, available / 2);
    const dimension = sideBySide() ? 'width' : 'height';
    const percent = 100 * Math.min(available - minimum, Math.max(minimum, size)) / available;
    selection.style.setProperty(`--request-${dimension}`, `${percent}fr`);
    selection.style.setProperty(`--response-${dimension}`, `${100 - percent}fr`);
    divider.dataset[dimension] = Math.round(percent);
    divider.setAttribute('aria-valuenow', divider.dataset[dimension]);
  };
  divider.addEventListener('pointerdown', event => {
    if (event.button !== 0) return;
    drag = {start: position(event), size: measure(request)};
    divider.setPointerCapture(event.pointerId);
  });
  divider.addEventListener('pointermove', event => {
    if (divider.hasPointerCapture(event.pointerId)) resize(drag.size + position(event) - drag.start);
  });
  divider.addEventListener('keydown', event => {
    const [before, after] = sideBySide() ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown'];
    if (event.key !== before && event.key !== after) return;
    event.preventDefault();
    resize(measure(request) + (event.key === before ? -12 : 12));
  });

  return {
    refreshLanguage() {
      for (const panel of panels) {
        for (const tab of panel.tabs) {
          if (!tab.dataset.transmitted && !tab.dataset.original) continue;
          tab.textContent = t(tab.dataset.label) + (tab.dataset.transmitted ? t('（传输）') : '');
          tab.title = tab.dataset.transmitted ? t('实际传输的报文，展示脚本处理前') : t('规则处理前的原始报文');
        }
        updateTabs(panel);
        if (selected && panel.active.dataset.tab === 'overview') {
          const scroll = panel.content.scrollTop;
          render(panel);
          panel.content.scrollTop = scroll;
        }
      }
    },
    renderBodyView,
    setVisible(next) {
      if (visible === next) return;
      visible = next;
      if (visible) {
        refresh(!reloadOnShow);
        reloadOnShow = false;
        for (const panel of panels) {
          if (panel.result) {
            updateTabs(panel);
            render(panel);
          }
          if (panel.scroll) {
            panel.content.scrollTo(...panel.scroll);
            panel.scroll = null;
          }
        }
      } else {
        responseBox.open = false;
        for (const panel of panels) {
          panel.scroll = [panel.content.scrollLeft, panel.content.scrollTop];
          clearContent(panel);
        }
      }
    },
    select(id) {
      if (selected === id) return;
      selected = id;
      messageRequest = null;
      protocolResult = null;
      messageOffset = 0;
      for (const panel of panels) {
        clearContent(panel);
        panel.pending = null;
        panel.result = null;
        panel.scroll = null;
        panel.expanded = expandedBodies.get(id)?.has(panel.phase) ?? false;
        panel.offsets = [0];
        panel.searchOpen = false;
        panel.query = '';
        panel.content.scrollTop = panel.content.scrollLeft = 0;
      }
      refresh();
    },
    refresh,
    receive(message) {
      if (message.type === 'protocol_messages') {
        if (message.request !== messageRequest) return;
        messageRequest = null;
        if (JSON.stringify(protocolResult?.data) === JSON.stringify(message.data) && protocolResult?.error === message.error) return;
        protocolResult = message;
        if (visible && panels[1].active.dataset.tab === 'messages') render(panels[1]);
        return;
      }
      if (message.request == null) return;
      const panel = panels.find((panel) => panel.pending === message.request);
      if (!panel) return;
      panel.pending = null;
      panel.result = message;
      panel.resultEncoded = panel.pendingEncoded;
      if (!visible) return;
      updateTabs(panel);
      if (panel.active.dataset.tab !== 'messages' || !panel.content.firstChild) render(panel);
    },
  };
}
