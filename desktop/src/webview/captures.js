function formatCaptureSize(bytes) {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  if (bytes >= 1e3) return `${(bytes / 1e3).toFixed(1)} KB`;
  return `${bytes} B`;
}

function captureIcon(record) {
  if (record.tls_decrypted === false) return {glyph: '\ue897', label: t('SSL 流量未解密')};
  if (record.error) return {glyph: '\ue000', label: t('请求失败')};
  if (record.pending && !record.status && !record.content_type) return {glyph: '\ue8b5', label: t('请求进行中')};
  if (record.websocket) return {glyph: '\ue8d4', label: 'WebSocket'};

  const mime = record.content_type ?? '';
  if (mime === 'text/event-stream') return {glyph: '\ue0e5', label: 'SSE'};
  if (/^application\/(?:x-x509-[\w-]+|pkix-cert|pkcs7-mime|x-pem-file)$/.test(mime)) {
    return {glyph: '\ue8e8', label: t('证书')};
  }
  if (mime.startsWith('application/grpc') || /[/+.](?:x-)?protobuf$/.test(mime)) {
    return {glyph: '\ue30d', label: 'Protobuf / gRPC'};
  }
  if (mime.endsWith('mpegurl') || mime === 'application/dash+xml') return {glyph: '\ue639', label: t('流媒体')};
  if (mime.startsWith('image/')) return {glyph: '\ue3f4', label: t('图片')};
  if (mime.startsWith('audio/')) return {glyph: '\ue405', label: t('音频')};
  if (mime.startsWith('video/')) return {glyph: '\ue038', label: t('视频')};
  if (/[/+]json$/.test(mime)) return {glyph: '\uead3', label: 'JSON'};
  if (mime === 'text/html' || mime === 'application/xhtml+xml') return {glyph: '\ueb7e', label: 'HTML'};
  if (/[/+]xml$/.test(mime)) return {glyph: '\ue86f', label: 'XML'};
  if (mime.includes('javascript') || mime.includes('ecmascript')) return {glyph: '\ueb7c', label: 'JavaScript'};
  if (mime === 'text/css') return {glyph: '\ueb93', label: 'CSS'};
  if (mime.startsWith('text/')) return {glyph: '\ue873', label: t('文本')};
  if (/^application\/(?:zip|gzip|zstd|vnd\.rar|java-archive|x-(?:zip-compressed|gzip|rar-compressed|7z-compressed|tar|bzip2|xz))$/.test(mime)) {
    return {glyph: '\ue149', label: t('压缩包')};
  }
  if (mime === 'application/octet-stream') return {glyph: '\ue322', label: t('二进制数据')};
  return record.response_bytes > 0 || record.binary
    ? {glyph: '\ue24d', label: t('普通响应')}
    : {glyph: '\ue835', label: t('空响应')};
}

const applicationGlyphs = new Map([
  ['android', '\ue859'], ['harmonyos', '\ue32b'], ['ios', '\ue32c'], ['ipados', '\ue32f'],
  ['windows', '\ue30c'], ['macos', '\ue30a'], ['linux', '\ue30a'],
  ['chrome', '\ue894'], ['google chrome', '\ue894'], ['chromium', '\ue894'],
  ['edge', '\ue894'], ['msedge', '\ue894'], ['firefox', '\ue894'],
  ['brave', '\ue894'], ['opera', '\ue894'], ['safari', '\ue894'],
  [t('uc 浏览器'), '\ue894'], [t('三星浏览器'), '\ue894'],
  [t('微信'), '\ue0b7'], ['qq', '\ue0b7'], [t('企业微信'), '\ue0b7'], [t('钉钉'), '\ue0b7'], [t('微博'), '\ue0b7'],
  [t('淘宝'), '\ue8cc'], [t('天猫'), '\ue8cc'], [t('京东'), '\ue8cc'], [t('拼多多'), '\ue8cc'],
  [t('支付宝'), '\ue8a1'], [t('中金财富'), '\ue8a1'], [t('高德地图'), '\ue55b'], [t('百度'), '\ue8b6'],
  ['cfnetwork', '\ue157'], ['okhttp', '\ue157'], ['cronet', '\ue157'],
  ['curl', '\ue86f'], ['postman', '\ue86f'], ['python', '\ue86f'],
]);

function decodeCaptureUrl(value) {
  try { return decodeURIComponent(value); } catch { return value; }
}

function capturePath(value) {
  try { return new URL(value).pathname; } catch { return ''; }
}

function captureStatusTone({status, error}) {
  if (error || status >= 400) return 'error';
  if (status >= 300) return 'redirect';
  return status >= 200 ? 'success' : 'neutral';
}

function captureRowState(record) {
  if (record.error || record.status >= 400) return 'failed';
  return record.pending ? 'pending' : 'completed';
}

function initializeCaptures({
  getElement = id => document.getElementById(id),
  onSelect, onCount = () => {}, onActivate = () => {}, onDeactivate = () => false,
  onAction, copyText, preferences, savePreferences = () => {},
}) {
  const grid = getElement("capture-grid");
  const table = grid.parentElement;
  const header = getElement("capture-columns");
  const rowWindow = getElement("capture-row-window");
  const rowGroup = getElement("capture-rows");
  const empty = getElement("capture-empty");
  const emptyMessage = getElement("capture-empty-message");
  const shortcuts = empty.querySelector('.capture-shortcuts');
  shortcuts.querySelector('[data-action="capture"] kbd').textContent = shortcutLabel('G');
  shortcuts.querySelector('[data-action="new-request"] kbd').textContent = shortcutLabel('T');
  const menu = getElement("capture-context-menu");
  const columnMenu = getElement('capture-column-options');
  const columnToggle = getElement('capture-column-toggle');
  const columnPicker = getElement('capture-column-picker');
  const headerPicker = getElement('capture-header-picker');
  const headerForm = getElement('capture-add-header');
  const headerError = getElement('capture-header-error');
  const rowHeight = Number.parseFloat(getComputedStyle(table).getPropertyValue("--capture-row-height"));
  const columns = [
    {title: "ID", field: "live_id", width: 60, min: 44, align: 'center'},
    {get title() { return t("图标"); }, field: "icon", width: 60, min: 48, align: 'center', value: record => captureIcon(record).label},
    {get title() { return t("方法"); }, field: "method", width: 80, min: 52},
    {title: "URL", field: "url", width: 64, min: 64},
    {get title() { return t("应用程序"); }, field: "application", width: 108, min: 74},
    {get title() { return t("状态码"); }, field: "status", width: 65, min: 64, align: 'center'},
    {get title() { return t("服务器 IP"); }, field: "server_ip", width: 112, min: 78},
    {get title() { return t("时长"); }, field: "duration_ms", width: 75, min: 54, align: 'right'},
    {get title() { return t("大小"); }, field: "total_bytes", width: 75, min: 54, align: 'right'},
    {get title() { return t("名称"); }, field: "name", width: 140, value: record => decodeCaptureUrl(capturePath(record.url).split('/').at(-1))},
    {get title() { return t("路径"); }, field: "path", width: 220, value: record => decodeCaptureUrl(capturePath(record.url))},
    {get title() { return t("协议"); }, field: "protocol", width: 86},
    {get title() { return t("域名"); }, field: "host", width: 150},
    {get title() { return t("流 ID"); }, field: "stream_id", width: 72, align: 'right'},
    {get title() { return t("连接 ID"); }, field: "connection_id", width: 84, align: 'right'},
    {get title() { return t("来源"); }, field: "source", width: 98},
    {get title() { return t("代理"); }, field: "proxy", width: 78},
    {get title() { return t("拦截器"); }, field: "interceptors", width: 120, value: record => record.interceptors?.join('、')},
    {get title() { return t("设备"); }, field: "device", width: 110, value: record => record.device || record.client_ip},
    {get title() { return t("应用 ID"); }, field: "application_id", width: 152},
    {get title() { return t("备注"); }, field: "notes", width: 170},
    {get title() { return t("服务器端口"); }, field: "server_port", width: 92, align: 'right', get group() { return t('地址'); }},
    {get title() { return t("本机 IP"); }, field: "client_ip", width: 112, get group() { return t('地址'); }},
    {get title() { return t("本机端口"); }, field: "client_port", width: 92, align: 'right', get group() { return t('地址'); }},
    {get title() { return t("请求开始"); }, field: "started_at", width: 190, get group() { return t('时间'); }},
    {get title() { return t("请求结束"); }, field: "request_finished_at", width: 190, get group() { return t('时间'); }},
    {get title() { return t("响应开始"); }, field: "response_started_at", width: 190, get group() { return t('时间'); }},
    {get title() { return t("响应结束"); }, field: "response_finished_at", width: 190, get group() { return t('时间'); }},
    {get title() { return t("请求体大小"); }, field: "request_bytes", width: 92, align: 'right', get group() { return t('大小'); }},
    {get title() { return t("响应体大小"); }, field: "response_wire_bytes", width: 92, align: 'right', get group() { return t('大小'); }},
  ];
  const defaultColumns = columns.slice(0, 9);
  const idColumn = columns[0];
  const headerName = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;
  const commonHeaders = {
    request: ['Content-Type', 'Accept', 'User-Agent', 'Referer'],
    response: ['Content-Type', 'Content-Length', 'Content-Encoding', 'Location'],
  };
  const interceptorGlyphs = {
    '镜像': '\ue1e0', '重写': '\ue3c9', '断点': '\ue047', '脚本': '\ue86f',
    '规则文件': '\ue873', '网关': '\ue8d4',
  };
  const parsedHeaders = new WeakMap();
  const headerColumns = Object.entries(commonHeaders).flatMap(([side, names]) => names.map(name => makeHeaderColumn(side, name)));
  let customHeaders = [];
  let visibleColumns;
  let widths;
  const rows = new Map();
  const selection = new Set();
  let ids = [];
  let predicate = null;
  let current = null;
  let anchor = null;
  let doubleClickOnCurrent = null;
  let contextId = null;
  let menuAnchor;
  let sortColumn = idColumn;
  let ascending = true;
  let sortHistory = false;
  let paintPending = false;
  let paintedRows = new Map();
  let marked = new Set();
  let highlight = '';
  let history = false;
  let allDates = false;
  let running = false;
  let columnMenuReturn;
  let columnMenuTop;

  function makeHeaderColumn(side, name) {
    const lowerName = name.toLowerCase();
    return {
      field: `${side}:${lowerName}`, get title() { return (side === 'request' ? t('请求头') : t('响应头')) + ' · ' + name; }, side, name, width: 160,
      value: record => headerValues(record, side).get(lowerName),
    };
  }

  function headerValues(record, side) {
    if (!parsedHeaders.has(record)) parsedHeaders.set(record, {});
    const entry = parsedHeaders.get(record);
    if (entry[side]) return entry[side];
    const values = new Map();
    for (const line of (record[`${side}_headers`] ?? '').split('\n')) {
      const separator = line.indexOf(':');
      if (separator < 1) continue;
      const name = line.slice(0, separator).trim().toLowerCase();
      const value = line.slice(separator + 1).trim();
      values.set(name, values.has(name) ? `${values.get(name)}, ${value}` : value);
    }
    return entry[side] = values;
  }

  function columnFromField(field) {
    return [...columns, ...headerColumns, ...customHeaders].find(column => column.field === field);
  }

  function loadPreferences() {
    for (const header of preferences?.headers ?? []) {
      if (!Object.hasOwn(commonHeaders, header.side) || !headerName.test(header.name)) continue;
      const column = makeHeaderColumn(header.side, header.name);
      if (!columnFromField(column.field)) customHeaders.push(column);
    }
    visibleColumns = [...new Set((preferences?.visible ?? []).map(columnFromField).filter(Boolean))];
    if (!visibleColumns.length) visibleColumns = [...defaultColumns];
    widths = new Map(Object.entries(preferences?.widths ?? {}).filter(([field, width]) =>
      (columnFromField(field) || field === 'date_id') && Number.isInteger(width) && width >= 40 && width <= 1600));
  }

  function persistColumns() {
    savePreferences({
      visible: visibleColumns.map(column => column.field),
      headers: customHeaders.map(({side, name}) => ({side, name})),
      widths: Object.fromEntries(widths),
    });
  }

  function widthKey(column) {
    return column === idColumn && allDates ? 'date_id' : column.field;
  }

  function columnWidth(column) {
    return widths.get(widthKey(column)) ?? (widthKey(column) === 'date_id' ? 132 : column.width);
  }

  function layoutColumns() {
    const tracks = visibleColumns.map(column => {
      const width = columnWidth(column);
      return column.field === 'url' && !widths.has('url') ? `minmax(${width}px, 1fr)` : `${width}px`;
    });
    table.style.setProperty("--capture-columns", tracks.join(" "));
    table.style.setProperty("--capture-min-width", `${visibleColumns.reduce((sum, column) => sum + columnWidth(column), 0)}px`);
  }

  function selectionChanged(id) {
    if (current !== id) {
      current = id;
      onSelect(id, true);
    }
    onCount(ids.length, rows.size, selection.size, predicate ? ids : [], selection);
    paintSelection();
  }

  function paintSelection() {
    let activeDescendant = null;
    for (const row of rowGroup.children) {
      const active = row.dataset.id === current;
      row.classList.toggle("active", active);
      const selected = String(selection.has(row.dataset.id));
      if (row.getAttribute("aria-selected") !== selected) row.setAttribute("aria-selected", selected);
      if (active) activeDescendant = row.id;
    }
    if (grid.getAttribute("aria-activedescendant") !== activeDescendant) {
      if (activeDescendant === null) grid.removeAttribute("aria-activedescendant");
      else grid.setAttribute("aria-activedescendant", activeDescendant);
    }
  }

  function clearSelection() {
    selection.clear();
    anchor = null;
    selectionChanged(null);
  }

  function choose(id, event = {}) {
    const additive = event.ctrlKey || event.metaKey;
    const start = event.shiftKey ? ids.indexOf(anchor) : -1;
    if (!additive) selection.clear();
    if (start !== -1) {
      const end = ids.indexOf(id);
      for (const match of ids.slice(Math.min(start, end), Math.max(start, end) + 1)) selection.add(match);
    } else {
      anchor = id;
      if (!additive || event.shiftKey || !selection.delete(id)) selection.add(id);
    }
    selectionChanged(selection.has(id) ? id : selection.values().next().value ?? null);
  }

  function getRows() {
    return Array.from(rows.values());
  }

  function getSelected() {
    return Array.from(selection, id => rows.get(id));
  }

  function updateResults() {
    let records = getRows();
    if (predicate) records = records.filter(record => predicate(record));
    if (!history || sortHistory) {
      const values = new Map(records.map(record => [record, columnValue(record, sortColumn)]));
      records.sort((first, second) => {
        const a = values.get(first);
        const b = values.get(second);
        if (a == null || a === '') return b == null || b === '' ? 0 : 1;
        if (b == null || b === '') return -1;
        const order = a < b ? -1 : a > b ? 1 : (first.live_id ?? 0) - (second.live_id ?? 0);
        return ascending ? order : -order;
      });
    }
    ids = records.map(record => record.id);
    rowWindow.style.height = `${ids.length * rowHeight}px`;
    grid.setAttribute("aria-rowcount", ids.length + 1);
    empty.hidden = ids.length > 0;
    renderEmpty();
    for (const id of selection) {
      if (!rows.has(id)) selection.delete(id);
    }
    if (!rows.has(anchor)) anchor = null;
    selectionChanged(selection.has(current) ? current : selection.values().next().value ?? null);
    if (contextId !== null && (!rows.has(contextId) || !menuAnchor && !ids.includes(contextId))) closeMenu();
    schedulePaint();
  }

  function renderEmpty() {
    const noCaptures = !rows.size && !history;
    emptyMessage.hidden = noCaptures;
    shortcuts.hidden = !noCaptures;
    if (noCaptures) shortcuts.querySelector('span').textContent = running ? t('停止调试') : t('启动调试');
    else emptyMessage.textContent = history ? t('没有匹配的历史记录') : t('没有符合当前筛选条件的请求');
  }

  function setSort(column) {
    ascending = sortColumn !== column || (history && !sortHistory) || !ascending;
    sortColumn = column;
    sortHistory = history;
    for (const heading of header.children) updateSortHeading(heading);
    grid.scrollTop = 0;
    updateResults();
  }

  function updateSortHeading(heading) {
    if (heading.dataset.field === sortColumn.field && (!history || sortHistory)) {
      heading.setAttribute('aria-sort', ascending ? 'ascending' : 'descending');
    } else {
      heading.removeAttribute('aria-sort');
    }
  }

  function columnTitle(column) {
    return column === idColumn && allDates ? t('日期 / ID') : column.title;
  }

  function addHeading(column) {
    const heading = document.createElement("div");
    heading.className = "capture-heading";
    heading.dataset.field = column.field;
    if (column.align) heading.dataset.align = column.align;
    heading.setAttribute("role", "columnheader");
    const button = document.createElement("button");
    button.className = "capture-sort";
    button.type = "button";
    button.textContent = columnTitle(column);
    let originX;
    let dropTarget;
    let ghost;
    let suppressClick = false;
    const headingAt = x => {
      const {top, height} = heading.getBoundingClientRect();
      const target = document.elementFromPoint(x, top + height / 2)?.closest('.capture-heading');
      return header.contains(target) ? target : null;
    };
    button.addEventListener('pointerdown', event => {
      if (!event.isPrimary || event.button !== 0) return;
      originX = event.clientX;
      suppressClick = false;
      button.setPointerCapture(event.pointerId);
    });
    button.addEventListener('pointermove', event => {
      if (!button.hasPointerCapture(event.pointerId)) return;
      if (!ghost) {
        if (Math.abs(event.clientX - originX) < 5) return;
        suppressClick = true;
        ghost = document.createElement('span');
        ghost.className = 'capture-heading-ghost';
        ghost.textContent = button.textContent;
        ghost.setAttribute('aria-hidden', 'true');
        heading.append(ghost);
      }
      ghost.style.transform = `translate(${event.clientX + 10}px, ${event.clientY + 12}px)`;
      dropTarget?.removeAttribute('data-drop-target');
      dropTarget = headingAt(event.clientX);
      if (dropTarget && dropTarget !== heading) dropTarget.dataset.dropTarget = '';
    });
    button.addEventListener('lostpointercapture', () => {
      dropTarget?.removeAttribute('data-drop-target');
      dropTarget = undefined;
      ghost?.remove();
      ghost = undefined;
    });
    button.addEventListener('pointerup', event => {
      if (!button.hasPointerCapture(event.pointerId) || !suppressClick) return;
      const target = [...header.children].indexOf(headingAt(event.clientX));
      if (moveColumn(column, target)) header.children[target].firstElementChild.focus({preventScroll: true});
    });
    button.addEventListener('click', event => {
      if (!suppressClick || event.detail === 0) setSort(column);
      suppressClick = false;
    });
    button.addEventListener('keydown', event => {
      if (!event.altKey || !['ArrowLeft', 'ArrowRight'].includes(event.key)) return;
      event.preventDefault();
      const target = visibleColumns.indexOf(column) + (event.key === 'ArrowLeft' ? -1 : 1);
      if (moveColumn(column, target)) header.children[target].firstElementChild.focus();
    });
    const resize = document.createElement("div");
    resize.className = "capture-resize";
    resize.tabIndex = 0;
    resize.setAttribute("role", "separator");
    resize.setAttribute("aria-orientation", "vertical");
    resize.setAttribute("aria-label", t`调整${columnTitle(column)}列宽`);
    resize.setAttribute("aria-valuemin", column.min ?? 50);
    resize.setAttribute("aria-valuemax", 1600);
    resize.setAttribute("aria-valuenow", columnWidth(column));
    const resizeTo = width => {
      setColumnWidth(column, width);
    };
    let resizeX;
    let originWidth;
    resize.addEventListener("pointerdown", event => {
      if (event.button !== 0) return;
      resizeX = event.clientX;
      originWidth = heading.offsetWidth;
      resize.setPointerCapture(event.pointerId);
    });
    resize.addEventListener("pointermove", event => {
      if (resize.hasPointerCapture(event.pointerId)) resizeTo(originWidth + event.clientX - resizeX);
    });
    resize.addEventListener('lostpointercapture', persistColumns);
    resize.addEventListener('dblclick', () => {
      fitColumn(column);
      persistColumns();
    });
    resize.addEventListener("keydown", event => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      event.preventDefault();
      resizeTo(heading.offsetWidth + (event.key === "ArrowLeft" ? -12 : 12));
      persistColumns();
    });
    heading.append(button, resize);
    updateSortHeading(heading);
    return heading;
  }

  function setColumnWidth(column, width) {
    width = Math.round(Math.min(1600, Math.max(column.min ?? 50, width)));
    widths.set(widthKey(column), width);
    header.children[visibleColumns.indexOf(column)].lastElementChild.setAttribute('aria-valuenow', width);
    layoutColumns();
  }

  function columnValue(record, column) {
    if (column === idColumn) {
      if (!history) return record.live_id;
      return allDates && record.history_date && record.history_id != null
        ? `${record.history_date} / ${String(record.history_id).padStart(12, '0')}` : record.history_id;
    }
    if (column.field === 'status') return record.status || null;
    return column.value ? column.value(record) : record[column.field];
  }

  function cellText(record, column) {
    if (column === idColumn && history && allDates && record.history_date && record.history_id != null) {
      return `${record.history_date} / ${record.history_id}`;
    }
    const value = columnValue(record, column);
    if (column.field === 'status' && !value) return record.pending ? '…' : '—';
    if (value == null || value === '') return '—';
    if (column.field === 'url') return decodeCaptureUrl(value);
    if (column.field === 'duration_ms') return `${value} ms`;
    if (column.field.endsWith('_bytes')) return formatCaptureSize(value);
    return String(value);
  }

  function fitColumn(column) {
    const context = document.createElement('canvas').getContext('2d');
    context.font = getComputedStyle(grid).font;
    let width = context.measureText(columnTitle(column)).width + 28;
    if (column.field === 'interceptors') {
      for (const id of ids) width = Math.max(width, (rows.get(id).interceptors?.length ?? 0) * 20 + 14);
    } else if (column.field !== 'icon') {
      const padding = column.field === 'application' ? 37 : 18;
      for (const id of ids) width = Math.max(width, context.measureText(cellText(rows.get(id), column)).width + padding);
    }
    setColumnWidth(column, Math.ceil(width));
  }

  function renderRow(record) {
    const row = document.createElement("div");
    row.className = "capture-row";
    row.dataset.id = record.id;
    row.dataset.state = captureRowState(record);
    row.setAttribute("role", "row");
    row.setAttribute('aria-description', {pending: t('进行中'), failed: t('失败'), completed: t('已完成')}[row.dataset.state]);
    for (const column of visibleColumns) {
      const cell = document.createElement("div");
      cell.setAttribute("role", "gridcell");
      if (column.align) cell.dataset.align = column.align;
      const field = column.field;
      if (field === 'icon') {
        const {glyph, label} = captureIcon(record);
        const icon = document.createElement('i');
        icon.className = 'capture-type-icon';
        icon.setAttribute('aria-hidden', 'true');
        icon.textContent = glyph;
        cell.append(icon);
        cell.title = label;
        cell.setAttribute('aria-label', label);
      } else if (field === 'interceptors' && record.interceptors?.length) {
        for (const name of record.interceptors) {
          const icon = document.createElement('i');
          icon.className = 'capture-interceptor-icon';
          icon.setAttribute('aria-hidden', 'true');
          icon.textContent = interceptorGlyphs[name] ?? '\ue869';
          cell.append(icon);
        }
        const label = columnValue(record, column);
        cell.title = label;
        cell.setAttribute('aria-label', label);
      } else {
        const value = cellText(record, column);
        cell.textContent = value;
        if (value !== '—') cell.title = value;
      }
      if (column === idColumn && record.rule_hit) {
        const mark = document.createElement("span");
        mark.className = "capture-rule-hit";
        mark.textContent = "•";
        mark.title = t("命中本地规则");
        cell.prepend(mark);
      }
      if (field === 'application') {
        const icon = document.createElement('i');
        icon.className = 'capture-app-icon';
        icon.setAttribute('aria-hidden', 'true');
        const application = record.application?.toLowerCase();
        icon.textContent = applicationGlyphs.get(application) ?? '\ue069';
        if (application === 'android') icon.classList.add('capture-app-android');
        if (record.application_inferred) cell.title = t`${record.application}（根据 User-Agent 推断）`;
        cell.prepend(icon);
      }
      if (field === 'status' && record.status) {
        cell.dataset.statusTone = captureStatusTone(record);
      }
      row.append(cell);
    }
    return row;
  }

  function refreshColumns() {
    header.replaceChildren(...visibleColumns.map(addHeading));
    grid.setAttribute('aria-colcount', visibleColumns.length);
    layoutColumns();
    paintedRows.clear();
    schedulePaint();
  }

  function moveColumn(column, target) {
    const index = visibleColumns.indexOf(column);
    if (index < 0 || index === target || target < 0 || target >= visibleColumns.length) return false;
    visibleColumns.splice(index, 1);
    visibleColumns.splice(target, 0, column);
    refreshColumns();
    persistColumns();
    return true;
  }

  function toggleColumn(column, visible) {
    if (visible) visibleColumns.push(column);
    else visibleColumns = visibleColumns.filter(item => item !== column);
    if (!visible && sortColumn === column) {
      sortColumn = idColumn;
      ascending = true;
      sortHistory = false;
      updateResults();
    }
    refreshColumns();
    persistColumns();
  }

  function columnChoice(column) {
    const label = document.createElement('label');
    const input = document.createElement('input');
    input.type = 'checkbox';
    input.checked = visibleColumns.includes(column);
    input.addEventListener('change', () => {
      toggleColumn(column, input.checked);
      updateColumnChoices();
    });
    label.append(input, column.title);
    return label;
  }

  function updateColumnChoices() {
    for (const input of columnMenu.querySelectorAll('input[type="checkbox"]')) {
      input.disabled = input.checked && visibleColumns.length === 1;
    }
    for (const button of headerPicker.querySelectorAll('button')) {
      button.disabled = visibleColumns.length === 1 && visibleColumns[0].field === button.dataset.field;
    }
  }

  function renderHeaderChoices() {
    headerPicker.replaceChildren();
    for (const column of [...headerColumns, ...customHeaders]) {
      const line = document.createElement('div');
      line.append(columnChoice(column));
      if (customHeaders.includes(column)) {
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.dataset.field = column.field;
        remove.textContent = '×';
        remove.setAttribute('aria-label', t`移除${column.title}`);
        remove.addEventListener('click', () => {
          customHeaders = customHeaders.filter(item => item !== column);
          widths.delete(column.field);
          toggleColumn(column, false);
          renderHeaderChoices();
          headerForm.elements.name.focus();
        });
        line.append(remove);
      }
      headerPicker.append(line);
    }
    updateColumnChoices();
  }

  function renderColumnChoices() {
    const general = document.createElement('div');
    general.className = 'capture-column-choices';
    columnPicker.replaceChildren(general);
    for (const column of columns.filter(column => !column.group)) general.append(columnChoice(column));
    for (const group of new Set(columns.map(column => column.group).filter(Boolean))) {
      const details = document.createElement('details');
      const summary = document.createElement('summary');
      const choices = document.createElement('div');
      summary.textContent = group;
      choices.className = general.className;
      for (const column of columns.filter(column => column.group === group)) choices.append(columnChoice(column));
      details.append(summary, choices);
      columnPicker.append(details);
    }
    renderHeaderChoices();
  }

  function closeColumnMenu(restoreFocus = false) {
    if (columnMenu.hidden) return;
    columnMenu.hidden = true;
    columnToggle.setAttribute('aria-expanded', 'false');
    if (restoreFocus) (columnMenuReturn?.isConnected ? columnMenuReturn : columnToggle).focus({preventScroll: true});
  }

  function positionColumnMenu() {
    if (!columnMenu.hidden) {
      columnMenu.style.top = `${Math.max(4, Math.min(columnMenuTop, window.innerHeight - columnMenu.offsetHeight - 4))}px`;
    }
  }

  new ResizeObserver(positionColumnMenu).observe(columnMenu);

  function openColumnMenu(x, y, returnFocus) {
    closeMenu();
    columnMenuReturn = returnFocus;
    columnMenuTop = y;
    columnMenu.hidden = false;
    columnToggle.setAttribute('aria-expanded', 'true');
    columnMenu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - columnMenu.offsetWidth - 4))}px`;
    positionColumnMenu();
    columnMenu.querySelector('input:enabled').focus({preventScroll: true});
  }

  function schedulePaint() {
    if (paintPending) return;
    paintPending = true;
    requestAnimationFrame(() => {
      paintPending = false;
      const start = Math.max(0, Math.floor(grid.scrollTop / rowHeight) - 4);
      const end = Math.min(ids.length, Math.ceil((grid.scrollTop + grid.clientHeight - header.offsetHeight) / rowHeight) + 4);
      const nextRows = new Map();
      const visible = [];
      for (let index = start; index < end; index++) {
        const id = ids[index];
        const record = rows.get(id);
        const previous = paintedRows.get(id);
        const entry = previous?.record === record ? previous : {record, node: renderRow(record), index: -1};
        const row = entry.node;
        if (entry.index !== index) {
          entry.index = index;
          row.classList.toggle("striped", index % 2 === 0);
          row.id = `${grid.id}-row-${index}`;
          row.setAttribute("aria-rowindex", index + 2);
        }
        const color = marked.has(id) ? highlight : undefined;
        if (row.dataset.highlight !== color) {
          if (color === undefined) delete row.dataset.highlight;
          else row.dataset.highlight = color;
        }
        nextRows.set(id, entry);
        visible.push(row);
      }
      paintedRows = nextRows;
      rowGroup.style.transform = `translateY(${start * rowHeight}px)`;
      const children = rowGroup.children;
      if (visible.length !== children.length || visible.some((row, index) => row !== children[index])) {
        rowGroup.replaceChildren(...visible);
      }
      paintSelection();
    });
  }

  function closeMenu(restoreFocus = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    contextId = null;
    if (restoreFocus) (menuAnchor?.isConnected ? menuAnchor : grid).focus({preventScroll: true});
    menuAnchor = undefined;
  }

  function openMenu(id, x, y, returnFocus) {
    if (!selection.has(id)) choose(id);
    contextId = id;
    menuAnchor = returnFocus;
    const record = rows.get(id);
    const comparable = getSelected().filter(item => !item.incognito).length;
    for (const button of menu.querySelectorAll("button")) {
      switch (button.dataset.captureAction) {
        case "edit_resend": button.disabled = !onAction; break;
        case "repeat": button.disabled = !onAction || !selection.size || selection.size > 100 || getSelected().some(row => row.incognito || row.pending || row.method === 'CONNECT' || !/^HTTP\/[123]/.test(row.protocol)); break;
        case "export_har": button.disabled = !onAction || comparable !== selection.size; break;
        case "bookmark":
        case "add_compare": button.disabled = !onAction || record.incognito; break;
        case "compare": button.disabled = !onAction || selection.size !== 2 || comparable !== 2; break;
        case "create-file-rule": button.disabled = !onAction || !/^https?:\/\//.test(record.url); break;
        case "add-mirror":
        case "add-gateway": button.disabled = !onAction || !/^(https?|wss?):\/\//.test(record.url); break;
        case "hide": button.hidden = history; break;
      }
    }
    menu.querySelector('[data-live-only]').hidden = history;
    menu.hidden = false;
    menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - menu.offsetHeight - 4))}px`;
    menu.querySelector("button:not(:disabled)").focus({preventScroll: true});
  }

  menu.addEventListener("click", event => {
    const button = event.target.closest("button");
    const record = rows.get(contextId);
    if (!button || !record) return;
    closeMenu(true);
    const selected = getSelected();
    switch (button.dataset.captureAction) {
      case "copy_url": copyText(record.url); break;
      case "view-url":
      case "copy_curl":
      case "create-file-rule":
      case "add-rewrite":
      case "add-breakpoint":
      case "add-script":
      case "add-mirror":
      case "add-gateway":
      case "edit_resend":
        onAction?.(button.dataset.captureAction, [record]); break;
      case "compare": onAction?.("compare", selected.filter(item => !item.incognito)); break;
      default: onAction?.(button.dataset.captureAction, selected); break;
    }
  });
  menu.addEventListener("keydown", event => {
    const buttons = Array.from(menu.querySelectorAll("button:not(:disabled):not([hidden])"));
    const index = buttons.indexOf(document.activeElement);
    switch (event.key) {
      case "ArrowDown": buttons[(index + 1) % buttons.length].focus(); break;
      case "ArrowUp": buttons[(index - 1 + buttons.length) % buttons.length].focus(); break;
      case "Home": buttons[0].focus(); break;
      case "End": buttons.at(-1).focus(); break;
      case "Tab": closeMenu(true); return;
      case "Escape": closeMenu(true); break;
      default: return;
    }
    event.preventDefault();
  });
  header.addEventListener('contextmenu', event => {
    event.preventDefault();
    openColumnMenu(event.clientX, event.clientY, event.target.closest('button') || columnToggle);
  });
  header.addEventListener('keydown', event => {
    if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
    event.preventDefault();
    const rect = event.target.getBoundingClientRect();
    openColumnMenu(rect.left, rect.bottom, event.target);
  });
  columnToggle.addEventListener('click', () => {
    if (!columnMenu.hidden) return closeColumnMenu(true);
    const rect = columnToggle.getBoundingClientRect();
    openColumnMenu(rect.right - 330, rect.bottom + 4, columnToggle);
  });
  columnMenu.addEventListener('wheel', event => {
    const {scrollTop, scrollHeight, clientHeight} = columnMenu;
    const atTop = scrollTop <= 0;
    const atBottom = scrollTop + clientHeight >= scrollHeight - 1;
    if (!event.deltaY || (event.deltaY < 0 ? atTop : atBottom)) event.preventDefault();
  }, {passive: false});
  columnMenu.addEventListener('keydown', event => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    closeColumnMenu(true);
  });
  getElement('capture-column-close').addEventListener('click', () => closeColumnMenu(true));
  getElement('capture-column-reset').addEventListener('click', () => {
    widths.clear();
    visibleColumns = [...defaultColumns];
    sortColumn = idColumn;
    ascending = true;
    sortHistory = false;
    refreshColumns();
    updateResults();
    renderColumnChoices();
    persistColumns();
  });
  headerForm.addEventListener('submit', event => {
    event.preventDefault();
    const name = headerForm.elements.name.value.trim();
    const side = headerForm.elements.side.value;
    const proposed = makeHeaderColumn(side, name);
    const existing = columnFromField(proposed.field);
    const message = headerName.test(name) ? '' : t('请输入有效的 HTTP 头部名称');
    headerError.textContent = message;
    headerError.hidden = !message;
    if (message) return;
    if (!existing) customHeaders.push(proposed);
    const column = existing ?? proposed;
    if (!visibleColumns.includes(column)) toggleColumn(column, true);
    headerForm.elements.name.value = '';
    renderHeaderChoices();
    headerForm.elements.name.focus();
  });
  document.addEventListener("pointerdown", event => {
    if (!menu.contains(event.target)) closeMenu();
    if (!columnMenu.contains(event.target) && !columnToggle.contains(event.target)) closeColumnMenu();
  });
  window.addEventListener("resize", () => {
    closeMenu();
    closeColumnMenu();
  });

  grid.addEventListener("scroll", () => {
    closeMenu();
    schedulePaint();
  }, {passive: true});
  new ResizeObserver(() => {
    grid.style.setProperty('--capture-viewport-height', `${grid.clientHeight}px`);
    schedulePaint();
  }).observe(grid);
  function revealRow(index) {
    if (index < 0) return;
    const headerHeight = header.offsetHeight;
    const top = index * rowHeight;
    if (top < grid.scrollTop) grid.scrollTop = top;
    else if (top + rowHeight + headerHeight > grid.scrollTop + grid.clientHeight) {
      grid.scrollTop = top + rowHeight + headerHeight - grid.clientHeight;
    }
  }
  rowGroup.addEventListener("click", event => {
    const row = event.target.closest("[data-id]");
    if (!row || !rows.has(row.dataset.id)) return;
    if (event.detail <= 1) doubleClickOnCurrent = current === row.dataset.id ? current : null;
    grid.focus({preventScroll: true});
    choose(row.dataset.id, event);
  });
  rowGroup.addEventListener("dblclick", event => {
    const row = event.target.closest("[data-id]");
    if (row && current === row.dataset.id) onActivate(current, current === doubleClickOnCurrent);
    doubleClickOnCurrent = null;
  });
  rowGroup.addEventListener("contextmenu", event => {
    const row = event.target.closest("[data-id]");
    if (!row || !rows.has(row.dataset.id)) return;
    event.preventDefault();
    openMenu(row.dataset.id, event.clientX, event.clientY);
  });
  grid.addEventListener("keydown", event => {
    if (event.target !== grid) return;
    const command = event.ctrlKey || event.metaKey;
    if (command && event.key.toLowerCase() === "a" && ids.length > 0) {
      event.preventDefault();
      selection.clear();
      for (const id of ids) selection.add(id);
      if (!selection.has(anchor)) anchor = ids[0];
      selectionChanged(selection.has(current) ? current : anchor);
      return;
    }
    if (command && event.shiftKey && event.key.toLowerCase() === "c" && current !== null) {
      event.preventDefault();
      onAction?.('copy_curl', [rows.get(current)]);
      return;
    }
    if (command && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "u" && current !== null) {
      event.preventDefault();
      onAction?.('view-url', [rows.get(current)]);
      return;
    }
    if (command) return;
    if (event.key === "Escape") {
      event.preventDefault();
      if (!onDeactivate()) clearSelection();
      return;
    }
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      if (current !== null) {
        event.preventDefault();
        const rect = grid.getBoundingClientRect();
        openMenu(current, rect.left + 12, rect.top + header.offsetHeight);
      }
      return;
    }
    if (event.key === "Enter" && current !== null) {
      event.preventDefault();
      onActivate(current);
      return;
    }
    if (ids.length === 0) return;
    const headerHeight = header.offsetHeight;
    const page = Math.max(1, Math.floor((grid.clientHeight - headerHeight) / rowHeight));
    let index = ids.indexOf(current);
    switch (event.key) {
      case "ArrowDown": index = event.altKey ? ids.length - 1 : index + 1; break;
      case "ArrowUp": index = event.altKey ? 0 : index === -1 ? ids.length - 1 : index - 1; break;
      case "PageDown": index += page; break;
      case "PageUp": index = index === -1 ? ids.length - page : index - page; break;
      case "Home": index = 0; break;
      case "End": index = ids.length - 1; break;
      default: return;
    }
    event.preventDefault();
    index = Math.max(0, Math.min(ids.length - 1, index));
    choose(ids[index], event);
    revealRow(index);
  });

  loadPreferences();
  refreshColumns();
  renderColumnChoices();
  return {
    receive(message) {
      if (message.replace) rows.clear();
      const previousCurrent = current;
      let orderChanged = message.replace || predicate !== null;
      let selectedChanged = false;
      for (const record of message.rows) {
        const previous = rows.get(record.id);
        orderChanged ||= !previous || previous.live_id !== record.live_id ||
          ((!history || sortHistory) && columnValue(previous, sortColumn) !== columnValue(record, sortColumn));
        selectedChanged ||= record.id === current;
        rows.set(record.id, record);
      }
      for (const id of message.removed ?? []) {
        orderChanged = rows.delete(id) || orderChanged;
      }
      if (orderChanged) updateResults();
      if (selectedChanged && current === previousCurrent) onSelect(current, false);
      schedulePaint();
    },
    getRow: id => rows.get(id),
    getRows,
    getSelected,
    openRequest(id) {
      if (!rows.has(id)) return;
      choose(id);
      onActivate(id);
      revealRow(ids.indexOf(id));
    },
    openPathMenu(requestIds, x, y, returnFocus) {
      const available = requestIds.filter(id => rows.has(id));
      if (!available.length) return;
      selection.clear();
      for (const id of available) selection.add(id);
      anchor = available[0];
      selectionChanged(anchor);
      openMenu(anchor, x, y, returnFocus);
    },
    selectionState: () => ({ids: [...selection], current, anchor}),
    restoreSelection(state) {
      selection.clear();
      for (const id of state?.ids ?? []) if (rows.has(id)) selection.add(id);
      anchor = rows.has(state?.anchor) ? state.anchor : null;
      selectionChanged(selection.has(state?.current) ? state.current : selection.values().next().value ?? null);
    },
    setMode(archived, showDates = false) {
      if (history !== archived || allDates !== showDates) {
        if (history !== archived) sortHistory = false;
        history = archived;
        allDates = showDates;
        refreshColumns();
      }
      updateResults();
    },
    refreshLanguage() {
      refreshColumns();
      renderColumnChoices();
      renderEmpty();
      onCount(ids.length, rows.size, selection.size, predicate ? ids : [], selection);
    },
    setRunning(next) { running = next; renderEmpty(); },
    fitColumns() {
      visibleColumns.forEach(fitColumn);
      persistColumns();
    },
    setHighlights(ids, color = '') {
      marked = new Set(ids);
      highlight = color;
      schedulePaint();
    },
    setPredicate(next) {
      predicate = next ?? null;
      grid.scrollTop = 0;
      updateResults();
    },
    clearSelection,
  };
}
