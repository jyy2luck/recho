const byId = id => document.getElementById(id);
const pageNames = { capture: '工作台', collections: '集合', environments: '环境变量', history: '历史', rules: '规则', tools: '调试工具' };
const toolGroups = [
  ['调试', [['highlights', '自动高亮'], ['rules', '全部规则'], ['rewrite', '重写'], ['breakpoint', '断点'], ['script', '脚本']]],
  ['代理', [['ssl', 'SSL 配置'], ['access', '访问控制'], ['upstream', '二级代理'], ['gateway', '网关'], ['mirror', '镜像'], ['reverse', '反向代理']]],
  ['本地工具', [['mcp', 'MCP'], ['tokens', '访问令牌'], ['certificate', '安装 CA 证书']]],
];
const themeColors = [['monochrome', '黑白'], ['green', '绿'], ['blue', '蓝'], ['purple', '紫色'], ['berry', '莓红'], ['orange', '橙']];
const appearances = [['system', '跟随系统'], ['dark', '深'], ['light', '浅']];
const quickGroups = [
  ['protocol', ['HTTP', 'HTTPS', 'WebSocket', 'SSE']],
  ['version', ['HTTP1', 'HTTP2', 'HTTP3']],
  ['content', [['json', 'JSON'], ['xml', 'XML'], ['text/plain', '文本'], ['html', 'HTML'], ['javascript', 'JS'], ['image/', '图片'], ['video/', '媒体'], ['binary', '二进制']]],
  ['status', ['1xx', '2xx', '3xx', '4xx', '5xx']],
];
const archiveModes = [['manual', '手动归档'], ['automatic', '自动归档'], ['incognito', '无痕抓包']];
const quick = {};
const groups = new Map([['default', { name: '调试', rows: new Map() }]]);
const history = { request: 0, date: null, offset: 0, days: [], hasMore: false };
let page = 'capture';
let status;
let activeGroup = 'default';
let selectedCount = 0;
let appFilter = '';
let hostFilter = '';
let sidebarVisible = true;
let inspectorVisible = false;
let historyTimer;
let conditionTimer;
let conditionRequest = 0;
let conditionMatches;
const highlightsByGroup = new Map();
let noticeTimer;
let confirmDialog;
let requestedGroup;
let closingGroup;
let compareRows = [];
let certificateStatus;
let groupsLoaded = false;
let persistTimer;

function send(message) {
  window.ipc.postMessage(JSON.stringify(message));
}
function make(tag, text, className) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (className) element.className = className;
  return element;
}
function button(label, action, value) {
  const element = make('button', label);
  element.type = 'button';
  element.dataset.action = action;
  if (value !== undefined) element.dataset.value = value;
  return element;
}
function selectOptions(options, value) {
  const select = make('select');
  for (const [id, label] of options) {
    const option = make('option', label);
    option.value = id;
    select.append(option);
  }
  if (value !== undefined) select.value = value;
  return select;
}
function report(message, error = false) {
  byId(error ? 'error' : 'notice').textContent = message;
  if (!error) {
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => { byId('notice').textContent = ''; }, 5000);
  }
}
function copyText(text) {
  if (!text) return;
  const field = make('textarea');
  field.value = text;
  field.style.cssText = 'position:fixed;left:-1000px;top:0';
  const prior = document.activeElement;
  (document.querySelector('dialog[open]') || document.body).append(field);
  field.select();
  const copied = document.execCommand('copy');
  field.remove();
  prior?.focus();
  report(copied ? '已复制' : '无法访问剪贴板', !copied);
}
function dialog(title, content, confirm, label = '确定') {
  const modal = byId('shell-dialog');
  if (modal.open) modal.close();
  byId('shell-dialog-title').textContent = title;
  byId('shell-dialog-content').replaceChildren(content);
  const submit = byId('shell-confirm');
  submit.hidden = !confirm;
  submit.textContent = label;
  modal.returnValue = '';
  confirmDialog = confirm;
  modal.showModal();
}
byId('shell-dialog').addEventListener('submit', event => {
  if (event.submitter?.value === 'confirm' && confirmDialog?.() === false) event.preventDefault();
});

const captures = initializeCaptures({
  onSelect(id, reset) {
    if (reset) detail.select(id);
    else detail.refresh();
    if (id && reset) setInspector(true);
    updateActions();
  },
  onCount(visible, total, selection = captures.getSelected().length) {
    selectedCount = selection;
    byId('status-count').textContent = `共 ${visible} 项 · 已选择 ${selection}`;
    updateActions();
  },
  onActivate() { setInspector(true); },
  onAction(action, rows) { selectedAction(action, rows); },
});
const detail = initializeDetail({ send, getRow: id => captures.getRow(id) });
const settings = initializeSettings({ send, openCertificates });
const records = initializeRecords({ send, dialog });
const presets = initializePresets({ send, captureConditions, getConditions: captureConditions, applyConditions, dialog, report, copyText });
const theme = { ...savedTheme };
function applyTheme() {
  settings.setTheme(theme.color);
  settings.setAppearance(theme.appearance);
  document.documentElement.dataset.appearance = theme.appearance;
}
function setThemePreference(key, value) {
  theme[key] = value;
  applyTheme();
  send({ type: 'theme', theme });
}

function setInspector(visible) {
  inspectorVisible = visible;
  byId('capture-split').classList.toggle('with-detail', visible);
  byId('detail-divider').hidden = !visible;
  byId('detail').hidden = !visible;
  const toggle = document.querySelector('[data-action="inspector"]');
  toggle.setAttribute('aria-pressed', visible);
  toggle.title = visible ? '隐藏详情面板' : '显示详情面板';
}
function resizeWith(separator, current, apply, direction) {
  separator.addEventListener('pointerdown', event => {
    if (event.button !== 0) return;
    event.preventDefault();
    separator.setPointerCapture(event.pointerId);
    const initial = current();
    const move = next => apply(initial + direction * (next.clientX - event.clientX));
    separator.addEventListener('pointermove', move);
    separator.addEventListener('lostpointercapture', () => separator.removeEventListener('pointermove', move), { once: true });
  });
  separator.addEventListener('keydown', event => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    apply(current() + direction * (event.key === 'ArrowLeft' ? -12 : 12));
  });
}
resizeWith(byId('sidebar-divider'), () => byId('sidebar').clientWidth,
  width => document.documentElement.style.setProperty('--sidebar-width', `${Math.max(180, Math.min(400, width))}px`), 1);
resizeWith(byId('detail-divider'), () => byId('detail').clientWidth, width => {
  const split = byId('capture-split').clientWidth;
  document.documentElement.style.setProperty('--detail-width', `${Math.min(70, Math.max(28, width / split * 100))}%`);
}, -1);
function updateSidebarVisibility() {
  byId('workbench').classList.toggle('no-sidebar', !sidebarVisible || page === 'rules');
  document.querySelector('[data-action="sidebar"]').setAttribute('aria-pressed', sidebarVisible);
}

function renderMenus() {
  const menus = [
    ['文件', [['new-request', '新建 API 请求'], ['new-raw', '新建原始请求'], ['import-har', '导入 HAR'], ['export-har', '导出所选 HAR'], ['exit', '退出']]],
    ['编辑', [['copy-url', '复制所选 URL']]],
    ['视图', [['page', '规则', 'rules'], ['sidebar', '显示侧边栏'], ['theme', '主题'], ['appearance', '外观']]],
    ['工具', [['mcp', 'MCP'], ['tokens', '访问令牌']]],
    ['调试', [['capture', '开始／停止调试'], ['archive', '归档捕获'], ['clear', '清空捕获'], ['archive-mode', '抓包保存'], ['capture-settings', '实时保留设置'], ...toolGroups[0][1], ...toolGroups[1][1]]],
    ['代理', [['connection', '连接设置'], ['system-proxy', '系统代理'], ['restore-proxy', '恢复系统代理'],
      ...[['http', 'HTTP'], ['https', 'HTTPS'], ['socks', 'SOCKS5'], ['auto', '随调试启动启用系统代理']].map(([key, label]) => ['proxy-preference', label, key])]],
    ['证书', [['certificate', '查看 CA 证书', 'details'], ['certificate', '安装 CA 证书到本机'],
      ['certificate-device', '安装 CA 证书到 Android 设备', 'android'], ['certificate-device', '安装 CA 证书到 iOS 设备', 'ios'],
      ['certificate-device', '安装 CA 证书到 Firefox', 'firefox'], ['certificate-device', '安装 CA 证书到 Java VM', 'java'],
      ['certificate-device', '使用 Magisk 安装 CA 证书', 'magisk'], ['export-ca', '导出 CA 证书']]],
    ['帮助', [['about', '关于 recho']]],
  ];
  const region = byId('menus');
  for (const [title, items] of menus) {
    const menu = make('details');
    const list = make('div', '', 'menu-items');
    for (const [id, label, value] of items) list.append(button(label, id, value));
    menu.append(make('summary', title), list);
    menu.addEventListener('toggle', () => {
      if (menu.open) for (const other of region.children) if (other !== menu) other.open = false;
    });
    menu.addEventListener('pointerenter', () => {
      if ([...region.children].some(other => other.open)) menu.open = true;
    });
    region.append(menu);
  }
}
function closeMenus() {
  for (const menu of byId('menus').children) menu.open = false;
}
function renderQuickFilters() {
  const root = byId('quick-filters');
  const all = button('All', 'quick');
  all.setAttribute('aria-pressed', Object.values(quick).every(value => !value));
  root.replaceChildren(all);
  for (const [key, values] of quickGroups) {
    const group = make('div', '', 'filter-group');
    for (const choice of values) {
      const [value, label] = Array.isArray(choice) ? choice : [choice, choice];
      const option = button(label, 'quick', value);
      option.dataset.filter = key;
      option.setAttribute('aria-pressed', quick[key] === value);
      group.append(option);
    }
    root.append(group);
  }
}
const conditionFields = [
  ['All', '全部'], ['Url', 'URL'], ['Method', '方法'], ['RequestType', '请求类型'],
  ['RequestHeaders', '请求头'], ['RequestBody', '请求体'], ['ResponseType', '响应类型'],
  ['ResponseHeaders', '响应头'], ['ResponseBody', '响应体'], ['Status', '状态码'],
  ['Server', '服务器地址'], ['Client', '客户端地址'], ['Highlight', '高亮'],
  ['Interceptor', '拦截器'], ['Notes', '备注'], ['Console', '控制台'], ['Host', '域名'],
  ['Path', '路径'], ['Application', '应用程序'],
];
const conditionOperators = [
  ['Contains', '包含'], ['NotContains', '不包含'], ['Equal', '等于'], ['NotEqual', '不等于'],
  ['Starts', '开始于'], ['Ends', '结束于'], ['Wildcard', '匹配通配符'], ['NotWildcard', '不匹配通配符'],
  ['Regex', '匹配正则'], ['NotRegex', '不匹配正则'],
];
function conditionToggle(name, label, checked = false) {
  const container = make('label', label);
  const input = make('input');
  input.type = 'checkbox';
  input.name = name;
  input.checked = checked;
  container.prepend(input);
  return container;
}
function addCondition(item = {}) {
  const line = make('div', '', 'condition');
  const field = selectOptions(conditionFields, item.field);
  field.name = 'field';
  field.setAttribute('aria-label', '字段');
  const operator = selectOptions(conditionOperators, item.operator);
  operator.name = 'operator';
  operator.setAttribute('aria-label', '匹配方式');
  const value = make('input');
  value.name = 'value';
  value.maxLength = 1000;
  value.placeholder = '匹配内容';
  value.value = item.values?.join(', ') || item.value || '';
  if (item.values?.length) {
    value.dataset.values = JSON.stringify(item.values);
    value.addEventListener('input', () => delete value.dataset.values, { once: true });
  }
  value.setAttribute('aria-label', '匹配内容');
  const deep = conditionToggle('deep', '深入', item.deep);
  function updateField() {
    deep.hidden = !['All', 'RequestBody', 'ResponseBody'].includes(field.value);
    if (deep.hidden) deep.firstElementChild.checked = false;
  }
  field.addEventListener('change', updateField);
  updateField();
  line.append(conditionToggle('enabled', '启用', item.enabled ?? true), field, operator, value, conditionToggle('sensitive', '区分大小写', item.sensitive), deep, button('×', 'remove-condition'));
  byId('condition-list').append(line);
}
function captureConditions() {
  const items = [];
  for (const row of byId('condition-list').children) {
    const field = name => row.querySelector(`[name="${name}"]`);
    if (!field('enabled').checked || !field('value').value) continue;
    items.push({
      field: field('field').value, operator: field('operator').value, value: field('value').value,
      ...(field('value').dataset.values ? {values: JSON.parse(field('value').dataset.values)} : {}),
      enabled: true, sensitive: field('sensitive').checked, deep: field('deep').checked,
    });
  }
  return { any: byId('condition-mode').value === 'any', items };
}
function applyConditions(conditions) {
  byId('condition-mode').value = conditions.any ? 'any' : 'all';
  byId('condition-list').replaceChildren();
  for (const item of conditions.items ?? []) addCondition(item);
  if (conditions.items?.length) {
    byId('conditions').hidden = false;
    document.querySelector('[data-action="conditions"]').setAttribute('aria-pressed', 'true');
  }
  applyFilters();
}
function rememberGroup() {
  if (page !== 'capture') return;
  const group = ensureGroup(activeGroup);
  const highlighted = highlightsByGroup.get(activeGroup);
  group.options = { ...group.options, application: appFilter, host: hostFilter,
    protocol: quick.protocol ?? '', version: quick.version ?? '', content_type: quick.content ?? '',
    status: Number(quick.status?.[0] ?? 0), conditions: captureConditions(),
    highlights: highlighted?.conditions, highlight_color: highlighted?.color };
}
function persistGroups() {
  if (!groupsLoaded) return;
  clearTimeout(persistTimer);
  persistTimer = setTimeout(() => {
    const spaces = Object.fromEntries([...groups].map(([id, group]) => [id, { ...group.options, name: group.name }]));
    send({ type: 'capture_spaces', spaces });
  }, 180);
}
function restoreGroup() {
  const options = ensureGroup(activeGroup).options || {};
  Object.assign(quick, { protocol: options.protocol || '', version: options.version || '', content: options.content_type || '', status: options.status ? `${options.status}xx` : '' });
  appFilter = options.application || '';
  hostFilter = options.host || '';
  conditionMatches = undefined;
  captures.setHighlights([], '');
  renderQuickFilters();
  byId('condition-list').replaceChildren();
  byId('condition-mode').value = options.conditions?.any ? 'any' : 'all';
  for (const item of options.conditions?.items ?? []) addCondition(item);
}
function scheduleConditions() {
  clearTimeout(conditionTimer);
  const conditions = captureConditions();
  const request = ++conditionRequest;
  if (page === 'history') {
    clearTimeout(historyTimer);
    historyTimer = setTimeout(() => loadHistory(), 150);
  } else if (page === 'capture' && (conditions.items.length || highlightsByGroup.get(activeGroup)?.conditions.items.length)) {
    const highlights = highlightsByGroup.get(activeGroup);
    conditionTimer = setTimeout(() => {
      send({ type: 'filter_captures', request, ids: [...ensureGroup(activeGroup).rows.keys()], conditions, highlights: highlights?.conditions, highlight: highlights?.color });
    }, 140);
  } else {
    conditionMatches = undefined;
    captures.setHighlights([], '');
  }
}
function matchesContent(row, content) {
  const mime = row.content_type;
  switch (content) {
    case 'text/plain': return mime.startsWith('text/') && !['html', 'xml', 'javascript', 'ecmascript', 'css', 'event-stream'].some(type => mime.includes(type));
    case 'javascript':
      if (mime) return mime.includes('javascript') || mime.includes('ecmascript');
      try { return new URL(row.url).pathname.toLowerCase().endsWith('.js'); } catch { return false; }
    case 'video/': return mime.startsWith('audio/') || mime.startsWith('video/');
    case 'binary': return row.binary || ['octet-stream', 'pdf', 'zip'].some(type => mime.includes(type));
    default: return mime.includes(content);
  }
}
function applyFilters(refreshConditions = true) {
  presets.refreshSelection?.();
  if (refreshConditions) scheduleConditions();
  if (refreshConditions && page === 'capture') {
    rememberGroup();
    persistGroups();
  }
  captures.setFilter(page === 'history' ? '' : byId('search').value);
  if (page !== 'capture' || !appFilter && !hostFilter && !conditionMatches && Object.values(quick).every(value => !value)) {
    captures.setPredicate(null);
    return;
  }
  captures.setPredicate(row => {
    if (conditionMatches && !conditionMatches.has(row.id)) return false;
    if ((appFilter && row.application !== appFilter) || (hostFilter && row.host !== hostFilter)) return false;
    if (quick.protocol === 'HTTP' && !row.url.startsWith('http:')) return false;
    if (quick.protocol === 'HTTPS' && !row.url.startsWith('https:')) return false;
    if (quick.protocol === 'WebSocket' && !row.websocket) return false;
    if (quick.protocol === 'SSE' && row.content_type !== 'text/event-stream') return false;
    if (quick.version && !row.protocol.startsWith(quick.version.replace('HTTP', 'HTTP/'))) return false;
    if (quick.content && !matchesContent(row, quick.content)) return false;
    if (quick.status && Math.floor(row.status / 100) !== Number(quick.status[0])) return false;
    return true;
  });
}

function renderTabs() {
  const root = byId('capture-tabs');
  if (page === 'history') {
    const tab = button(`历史 · ${history.date || '全部日期'}`, 'history-date');
    tab.setAttribute('aria-selected', 'true');
    tab.setAttribute('role', 'tab');
    root.replaceChildren(tab);
    return;
  }
  root.replaceChildren();
  for (const [id, group] of groups) {
    const selected = id === activeGroup;
    const box = make('div', '', `capture-tab${selected ? ' active' : ''}`);
    const tab = button(selected ? `◉  ${group.name} (${group.rows.size})` : group.name, 'group', id);
    tab.setAttribute('role', 'tab');
    tab.setAttribute('aria-selected', selected);
    tab.addEventListener('dblclick', () => renameGroup(id));
    box.append(tab);
    if (id !== 'default') {
      const close = button('×', 'close-group', id);
      close.setAttribute('aria-label', `关闭 ${group.name}`);
      box.append(close);
    }
    root.append(box);
  }
  const add = button('+', 'new-group');
  add.title = '新建调试会话';
  root.append(add);
}
function renameGroup(id) {
  const group = groups.get(id);
  const name = make('input');
  name.value = group.name;
  name.maxLength = 64;
  name.setAttribute('aria-label', '调试会话名称');
  dialog('重命名调试标签', name, () => {
    if (!name.value.trim()) return false;
    group.name = name.value.trim();
    renderTabs();
    persistGroups();
  });
  name.select();
}
function ensureGroup(id) {
  if (!groups.has(id)) groups.set(id, { name: `调试 ${groups.size + 1}`, rows: new Map() });
  return groups.get(id);
}
function newGroup() {
  const uuid = [...crypto.getRandomValues(new Uint8Array(16))];
  uuid[6] = (uuid[6] & 15) | 64;
  uuid[8] = (uuid[8] & 63) | 128;
  const raw = uuid.map(byte => byte.toString(16).padStart(2, '0')).join('');
  const id = `webview-${raw.slice(0, 8)}-${raw.slice(8, 12)}-${raw.slice(12, 16)}-${raw.slice(16, 20)}-${raw.slice(20)}`;
  ensureGroup(id);
  selectGroup(id);
}
function selectGroup(id) {
  if (id === activeGroup || requestedGroup) return;
  requestedGroup = id;
  rememberGroup();
  send({ type: 'capture_group', group: id });
}
function installRows(rows) {
  captures.receive({ type: 'rows', replace: true, rows: [...rows], removed: [] });
}
function receiveRows(message) {
  const id = message.group ?? activeGroup;
  const group = ensureGroup(id);
  const dirtyFacets = message.replace || message.rows.some(row => !group.rows.has(row.id)) || message.removed?.length;
  if (message.replace) group.rows.clear();
  for (const row of message.rows) group.rows.set(row.id, row);
  for (const removed of message.removed ?? []) group.rows.delete(removed);
  if (page === 'capture' && id === activeGroup) {
    captures.receive(message);
    if (dirtyFacets) renderFacets();
    if (captureConditions().items.length || highlightsByGroup.get(id)?.conditions.items.length) scheduleConditions();
    updateActiveTab();
  }
}
function updateActiveTab() {
  const tab = byId('capture-tabs').querySelector('.active [role="tab"]');
  const group = ensureGroup(activeGroup);
  if (tab) tab.textContent = `◉  ${group.name} (${group.rows.size})`;
}
function section(title, content) {
  const section = make('details');
  section.open = true;
  section.append(make('summary', title), content);
  return section;
}
function sidebarSection(title, entries) {
  const items = make('div', '', 'side-items');
  for (const [action, label, value] of entries) items.append(button(label, action, value));
  return section(title, items);
}
function renderSidebar() {
  const sidebar = byId('sidebar');
  sidebar.replaceChildren(make('header', pageNames[page]));
  if (page === 'capture') {
    sidebar.append(sidebarSection('规范文件', [['protobuf', '新建 Protobuf']]),
      sidebarSection('收藏', [['compare', `对比池 (${compareRows.length})`]]),
      sidebarSection('书签', [['bookmarks', '我的书签']]),
      sidebarSection('设备', [['certificate', '安装 CA 证书']]));
    for (const [id, label] of [['apps', '应用程序'], ['hosts', '域名']]) {
      const items = make('div', '', 'side-items');
      items.id = id;
      sidebar.append(section(label, items));
    }
    renderFacets();
  } else if (page === 'history') {
    const dates = make('div', '', 'side-items');
    dates.append(button('全部日期', 'history-date'));
    for (const day of history.days) {
      const row = make('div', '', 'history-date');
      const remove = button('×', 'history-delete-date', day.date);
      remove.title = `删除 ${day.date} 的记录`;
      row.append(button(`${day.date}  (${day.total})`, 'history-date', day.date), remove);
      dates.append(row);
    }
    sidebar.append(section('日期', dates));
    for (const entry of sidebar.querySelectorAll('[data-action="history-date"]')) entry.setAttribute('aria-pressed', (entry.dataset.value ?? null) === history.date);
  } else if (page === 'tools') {
    for (const [title, items] of toolGroups) sidebar.append(sidebarSection(title, items));
  }
}
function renderFacets() {
  if (page !== 'capture') return;
  const rows = ensureGroup(activeGroup).rows.values();
  const apps = new Set();
  const hosts = new Set();
  for (const row of rows) {
    if (row.application) apps.add(row.application);
    if (row.host) hosts.add(row.host);
  }
  for (const [id, options, current] of [['apps', apps, appFilter], ['hosts', hosts, hostFilter]]) {
    const target = byId(id);
    if (!target) continue;
    const values = [...options].sort((left, right) => left.localeCompare(right, 'zh-CN'));
    const signature = JSON.stringify([current, values]);
    if (signature === target.dataset.signature) continue;
    target.dataset.signature = signature;
    target.replaceChildren();
    if (!values.length && id === 'apps') target.append(make('span', '暂无应用程序', 'muted'));
    for (const value of values) {
      const option = button(value, 'facet', value);
      option.dataset.filter = id;
      option.title = value;
      option.setAttribute('aria-pressed', current === value);
      target.append(option);
    }
  }
}
function updateActions() {
  const live = page === 'capture';
  const hasSelection = selectedCount > 0;
  const checks = {
    archive: status && live && !status.incognito && ensureGroup(activeGroup).rows.size > 0,
    clear: status && live,
    'copy-url': hasSelection,
    'export-har': hasSelection,
    capture: status,
    port: status,
    'copy-proxy': status,
    'system-proxy': status && (status.running || status.system_proxy_pending || status.system_proxy),
    'restore-proxy': status?.system_proxy_pending || status?.system_proxy,
    'history-delete': page === 'history' && hasSelection,
  };
  for (const [name, enabled] of Object.entries(checks)) {
    for (const action of document.querySelectorAll(`[data-action="${name}"]`)) action.disabled = !enabled;
  }
  byId('save-mode').disabled = !status;
}
function renderProxy() {
  const address = byId('address');
  address.textContent = `代理地址  ${status.host}:${status.port}`;
  address.title = `${status.host}:${status.port}`;
  address.dataset.running = status.running;
  byId('proxy-dot').dataset.running = status.running;
  const toggle = byId('capture');
  toggle.querySelector('i').textContent = status.running ? '\ue047' : '\ue037';
  toggle.querySelector('span').textContent = status.running ? '停止' : '调试';
  for (const proxy of document.querySelectorAll('[data-action="system-proxy"]')) {
    proxy.setAttribute('aria-pressed', status.system_proxy);
    proxy.title = status.system_proxy_pending || status.system_proxy ? '恢复系统代理' : '启用系统代理';
  }
  for (const control of document.querySelectorAll('[data-action="proxy-preference"]')) {
    const key = control.dataset.value;
    control.setAttribute('aria-pressed', status.proxy_preferences?.[key] || false);
    control.disabled = !status.proxy_preferences || key === 'socks' && !status.socks_supported;
  }
  const captureMenu = byId('menus').querySelector('[data-action="capture"]');
  captureMenu.textContent = status.running ? '停止调试   Ctrl+G' : '启动调试   Ctrl+G';
  byId('save-mode').value = status.incognito ? 'incognito' : status.auto_save_captures ? 'automatic' : 'manual';
  updateActions();
}
function loadHistory(offset = 0) {
  if (page !== 'history') return;
  history.offset = offset;
  send({
    type: 'history', request: ++history.request, date: history.date, offset, query: byId('search').value.slice(0, 400),
    conditions: captureConditions(),
    quick: { protocol: quick.protocol ?? '', version: quick.version ?? '', content_type: quick.content ?? '', status: Number(quick.status?.[0] ?? 0) },
  });
}
function receiveHistory(message) {
  if (page !== 'history' || message.request !== history.request) return;
  if (message.error) return report(message.error, true);
  history.days = message.days;
  history.hasMore = message.has_more;
  installRows(message.rows);
  byId('history-page').textContent = `${history.offset + (message.rows.length ? 1 : 0)}–${history.offset + message.rows.length}`;
  document.querySelector('[data-action="history-prev"]').disabled = history.offset === 0;
  document.querySelector('[data-action="history-next"]').disabled = !history.hasMore;
  renderSidebar();
}
function prepareHistoryDeletion(target) {
  if (page === 'history') send({ type: 'prepare_history_delete', ...target });
}
function confirmHistoryDeletion(message) {
  if (page !== 'history' || !message.count) {
    send({ type: 'confirm_history_delete', token: message.token, accepted: false });
    if (!message.count) report('没有可删除的历史记录');
    return;
  }
  const scope = message.dates.length ? `（${message.dates.join('、')}）` : '';
  const extra = message.active ? ' 列表中仍打开的匹配记录也会被移除。' : '';
  const modal = byId('shell-dialog');
  dialog('删除历史记录', make('p', `确定删除 ${message.count} 条历史记录${scope}？${extra}`), () => {}, '删除');
  modal.addEventListener('close', () => send({ type: 'confirm_history_delete', token: message.token, accepted: modal.returnValue === 'confirm' }), { once: true });
}
function navigate(next) {
  if (page === next) return;
  rememberGroup();
  page = next;
  captures.clearSelection();
  if (inspectorVisible) setInspector(false);
  const traffic = page === 'capture' || page === 'history';
  byId('traffic').hidden = !traffic;
  byId('workspace-page').hidden = traffic;
  byId('history-pagination').hidden = page !== 'history';
  for (const item of document.querySelectorAll('#rail [data-page]')) item.setAttribute('aria-pressed', item.dataset.page === page);
  updateSidebarVisibility();
  renderSidebar();
  renderTabs();
  if (page === 'capture') { restoreGroup(); installRows(ensureGroup(activeGroup).rows.values()); }
  else if (page === 'history') { installRows([]); loadHistory(history.offset); }
  else { renderWorkspace(page); }
  applyFilters();
  updateActions();
}
function captureSettings(mode = byId('save-mode').value) {
  const list = make('div', '', 'preference-list');
  const fields = [
    ['抓包保存', selectOptions(archiveModes, mode)],
    ['实时记录上限', selectOptions([500, 1000, 1500, 2000, 2500, 3000].map(value => [value, `${value} 条`]), status?.live_capture_limit ?? 1500)],
    ['自动归档间隔', selectOptions([5, 10, 20, 30, 60].map(value => [value, `${value} 秒`]), status?.archive_interval ?? 10)],
  ];
  for (const [name, control] of fields) {
    const label = make('label', name);
    label.append(control);
    list.append(label);
  }
  const [save, limit, interval] = fields.map(([, control]) => control);
  const syncInterval = () => { interval.disabled = save.value !== 'automatic'; };
  save.addEventListener('change', syncInterval);
  syncInterval();
  dialog('抓包保存', list, () => changeSave(save.value, Number(limit.value), Number(interval.value)), '保存');
}
function changeSave(mode, limit = status?.live_capture_limit ?? 1500, interval = status?.archive_interval ?? 10) {
  send({type: 'capture_settings', mode, limit, interval});
}
function choiceDialog(title, options, current, change) {
  const list = make('div', '', 'preference-list');
  for (const [id, name] of options) {
    const label = make('label', name);
    const input = make('input');
    input.type = 'radio';
    input.name = 'preference';
    input.value = id;
    input.checked = current === id;
    input.addEventListener('change', () => change(id));
    label.append(input);
    list.append(label);
  }
  dialog(title, list);
}
function openCertificates(details = false) {
  const content = make('div', '', 'preference-list');
  content.id = 'certificate-content';
  content.dataset.details = details;
  dialog(details ? 'CA 证书信息' : '安装 CA 证书', content);
  renderCertificate();
  send({ type: 'certificate', action: 'check' });
}
function renderCertificate() {
  const content = byId('certificate-content');
  if (!content) return;
  const state = certificateStatus;
  const label = !state ? '正在检查…' : state.trusted ? '系统已信任' : state.installed ? '已安装，尚未信任' : '尚未安装';
  content.replaceChildren(make('p', label));
  if (state?.subject) {
    for (const [name, value] of [['主题', state.subject], ['颁发者', state.issuer], ['有效期', `${state.not_before} – ${state.not_after}`], ['SHA-256', state.sha256]]) {
      const row = make('div');
      row.append(make('strong', name), make('p', value, 'certificate-value'));
      content.append(row);
    }
  }
  const controls = make('div', '', 'certificate-controls');
  if (content.dataset.details !== 'true') controls.append(button(state?.trusted ? '移除信任' : '安装并信任', 'certificate-confirm', state?.trusted ? 'untrust' : 'trust'));
  for (const [id, name] of [['check', '重新检查'], ['copy', '复制证书'], ['reveal', '打开证书位置'], ['open_keychain', '证书管理器']]) {
    controls.append(button(name, 'certificate-action', id));
  }
  content.append(controls);
  if (content.dataset.details !== 'true') {
    const devices = make('div', '', 'certificate-controls');
    for (const [id, name] of [['android', 'Android'], ['ios', 'iOS'], ['firefox', 'Firefox'], ['java', 'Java VM'], ['magisk', 'Magisk']]) devices.append(button(name, 'certificate-device', id));
    content.append(devices);
  }
  if (state?.error) content.append(make('p', state.error, 'certificate-error'));
}
function certificateDevice(device) {
  const pages = {
    android: ['Android', '在设备的安全设置里选择安装 CA 证书，再选择已导出的证书。应用是否信任用户安装的 CA 取决于其网络安全配置。', 'export_der', '导出 CA 证书 (.crt)'],
    ios: ['iOS', '在设备上打开证书并安装描述文件。安装完成后，在“设置 → 通用 → 关于本机 → 证书信任设置”中启用对 recho CA 的完全信任。', 'export_der', '导出 CA 证书 (.crt)'],
    firefox: ['Firefox', '在“设置 → 隐私与安全 → 证书 → 查看证书”中打开证书颁发机构列表，导入证书并选择信任此 CA 识别网站。', 'export_der', '导出 CA 证书 (.crt)'],
    java: ['Java VM', '可将证书导入目标 JDK 的系统信任库，或导出后导入应用指定的信任库。', 'java_trust', '选择 JDK 并安装 CA'],
    magisk: ['Magisk', '导出 Magisk 模块，将 ZIP 移到目标设备，然后在 Magisk 的模块页从本地安装并重启。', 'export_magisk', '导出 Magisk 模块 (.zip)'],
  };
  const [name, instructions, action, label] = pages[device];
  const content = make('div', '', 'preference-list');
  content.append(make('p', instructions));
  const buttons = make('div', '', 'certificate-controls');
  buttons.append(button(label, device === 'java' ? 'certificate-confirm' : 'certificate-action', action));
  if (device === 'java') buttons.append(button('导出 CA 证书 (.crt)', 'certificate-action', 'export_der'));
  if (device === 'android') buttons.append(button('通过 ADB 发送证书', 'certificate-action', 'android_send'));
  content.append(buttons);
  dialog(`安装 CA 证书到 ${name}`, content);
}
function certificateExports() {
  const choices = make('div', '', 'preference-list');
  for (const [id, label] of [['export_der', 'DER (.crt)'], ['export_pem', 'PEM (.pem)'], ['export_android', 'Android (.0)'], ['export_magisk', 'Magisk (.zip)']]) {
    choices.append(button(label, 'certificate-action', id));
  }
  dialog('导出 CA 证书', choices);
}
function selectedAction(action, rows = captures.getSelected()) {
  if (action === 'copy-url') return copyText(rows.map(row => row.url).join('\n'));
  if (action === 'export_har' || action === 'export-har') {
    if (rows.length) send({ type: 'export_har', ids: rows.map(row => row.id) });
    return;
  }
  if (action === 'bookmark' || action === 'add_compare') {
    const eligible = rows.filter(row => !row.incognito);
    if (!eligible.length) return;
    send({ type: 'save_records', kind: action === 'bookmark' ? 'bookmark' : 'compare_pool', ids: eligible.map(row => row.id) });
    if (action === 'bookmark') return;
    for (const row of eligible) if (!compareRows.some(item => item.id === row.id)) compareRows.push(row);
    renderSidebar();
    return report(`对比池 ${compareRows.length} 项`);
  }
  if (action === 'compare') {
    return records.openComparison(rows.length >= 2 ? rows.slice(0, 2) : []);
  }
  if (action === 'clipboard_error') return report('无法访问剪贴板', true);
  if (action === 'edit_resend') return records.open({ row: rows[0] });
  return openTool(action, null, rows);
}

function action(name, value, target) {
  switch (name) {
    case 'page': return navigate(value);
    case 'sidebar': sidebarVisible = !sidebarVisible; return updateSidebarVisibility();
    case 'inspector': return setInspector(!inspectorVisible);
    case 'connection': return settings.open();
    case 'port': return settings.openPort();
    case 'copy-proxy': return copyText(status && `${status.host}:${status.port}`);
    case 'capture': if (status) send({ type: 'capture', running: !status.running }); return;
    case 'system-proxy': if (status) send({ type: 'system_proxy', enabled: !status.system_proxy && !status.system_proxy_pending }); return;
    case 'proxy-preference': return settings.togglePreference(value);
    case 'restore-proxy': return send({ type: 'system_proxy', enabled: false });
    case 'archive': return send({ type: 'archive' });
    case 'clear': return send({ type: 'clear' });
    case 'archive-mode': case 'capture-settings': return captureSettings();
    case 'quick':
      if (value) quick[target.dataset.filter] = quick[target.dataset.filter] === value ? '' : value;
      else for (const key of Object.keys(quick)) delete quick[key];
      renderQuickFilters();
      return applyFilters();
    case 'conditions':
      if (!byId('condition-list').children.length) addCondition();
      byId('conditions').hidden = !byId('conditions').hidden;
      target.setAttribute('aria-pressed', !byId('conditions').hidden);
      return;
    case 'add-condition': return addCondition();
    case 'remove-condition': target.closest('.condition').remove(); return applyFilters();
    case 'clear-conditions': byId('condition-list').replaceChildren(); addCondition(); return applyFilters();
    case 'facet':
      if (target.dataset.filter === 'apps') appFilter = appFilter === value ? '' : value;
      else hostFilter = hostFilter === value ? '' : value;
      renderFacets();
      return applyFilters();
    case 'new-group': return newGroup();
    case 'group': return selectGroup(value);
    case 'close-group':
      if (value === activeGroup) { closingGroup = value; selectGroup('default'); return; }
      groups.delete(value);
      persistGroups();
      send({ type: 'close_group', group: value });
      return renderTabs();
    case 'history-date': history.date = value ?? null; renderTabs(); return loadHistory();
    case 'history-prev': return loadHistory(Math.max(0, history.offset - 100));
    case 'history-next': return loadHistory(history.offset + 100);
    case 'history-delete-date': return prepareHistoryDeletion({ dates: [value] });
    case 'history-delete': return prepareHistoryDeletion({ ids: captures.getSelected().map(row => row.id) });
    case 'highlights': {
      const group = activeGroup;
      return openHighlightEditor({ ...highlightsByGroup.get(group), onSave(conditions, color) {
        highlightsByGroup.set(group, { conditions, color });
        applyFilters();
      } });
    }
    case 'theme': return choiceDialog('主题', themeColors, theme.color, value => setThemePreference('color', value));
    case 'appearance': return choiceDialog('外观', appearances, theme.appearance, value => setThemePreference('appearance', value));
    case 'certificate': return openCertificates(value === 'details');
    case 'certificate-device': return certificateDevice(value);
    case 'export-ca': return certificateExports();
    case 'certificate-action': return send({ type: 'certificate', action: value });
    case 'certificate-confirm':
      if (value === 'java_trust') return dialog('安装 CA 到 Java 信任库', make('p', '确定后请选择要修改的 JDK 目录。'), () => send({ type: 'certificate', action: value }));
      return dialog(value === 'trust' ? '安装并信任 CA 证书' : '移除 CA 证书信任',
        make('p', value === 'trust' ? '信任此 CA 后，本机客户端可以解密通过 recho 的 HTTPS 调试流量。' : '确认移除 recho CA 的系统信任。'),
        () => send({ type: 'certificate', action: value }));
    case 'about': return dialog('关于 recho', make('p', 'recho 0.1.0 · 本地抓包与调试工具'));
    case 'compare': return selectedAction(name, []);
    case 'copy-url': case 'export-har': return selectedAction(name);
    case 'import-har': return send({ type: 'import_har' });
    case 'new-request': return records.open();
    case 'new-raw': return records.open({ raw: true });
    case 'protobuf': return records.openProto();
    case 'exit': return send({ type: 'window_close' });
    default: return openTool(name, target.textContent.trim());
  }
}

document.addEventListener('click', event => {
  const control = event.target.closest('[data-action],[data-page]');
  if (control?.dataset.page) navigate(control.dataset.page);
  else if (control?.dataset.action) action(control.dataset.action, control.dataset.value, control);
  if (!event.target.closest('#menus summary')) closeMenus();
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape') closeMenus();
  if (event.key === 'Delete' && page === 'history' && event.target.closest('#capture-grid') && selectedCount > 0) {
    event.preventDefault();
    prepareHistoryDeletion({ ids: captures.getSelected().map(row => row.id) });
  }
  const shortcutPage = { F1: 'capture', F2: 'collections', F3: 'environments', F4: 'history' }[event.key];
  if (shortcutPage && !event.ctrlKey && !event.metaKey && !event.altKey) { event.preventDefault(); navigate(shortcutPage); }
  if ((!event.ctrlKey && !event.metaKey) || event.altKey || /^(INPUT|TEXTAREA|SELECT)$/.test(event.target.tagName)) return;
  if (event.ctrlKey && page === 'capture' && event.key.toLowerCase() === 'x' && status) { event.preventDefault(); send({ type: 'clear' }); }
  if (event.key.toLowerCase() === 'g' && status) { event.preventDefault(); send({ type: 'capture', running: !status.running }); }
  if (event.key.toLowerCase() === 't') { event.preventDefault(); records.open(); }
});
byId('search').addEventListener('input', () => {
  if (page === 'history') { clearTimeout(historyTimer); historyTimer = setTimeout(() => loadHistory(), 180); }
  else applyFilters();
});
byId('conditions').addEventListener('input', () => applyFilters());
byId('conditions').addEventListener('change', () => applyFilters());
byId('save-mode').addEventListener('change', () => changeSave(byId('save-mode').value));

window.rechoReceive = message => {
  settings.receive(message);
  switch (message.type) {
    case 'status': {
      status = message;
      if (status.group && status.group !== activeGroup) {
        if (closingGroup === activeGroup) {
          groups.delete(closingGroup);
          send({ type: 'close_group', group: closingGroup });
        }
        closingGroup = undefined;
        activeGroup = status.group;
        requestedGroup = undefined;
        if (page === 'capture') {
          restoreGroup();
          captures.clearSelection();
          installRows(ensureGroup(activeGroup).rows.values());
          renderFacets();
          renderTabs();
          applyFilters();
        }
      }
      renderProxy();
      break;
    }
    case 'capture_spaces':
      if (message.error) report(message.error, true);
      else {
        groupsLoaded = true;
        for (const [id, options] of Object.entries(message.spaces)) {
          const group = ensureGroup(id);
          if (options.name) group.name = options.name;
          group.options = options;
          if (options.highlights?.items.length) highlightsByGroup.set(id, {conditions: options.highlights, color: options.highlight_color || '蓝色'});
        }
        if (page === 'capture') {
          restoreGroup();
          renderTabs();
          renderFacets();
          applyFilters(false);
          scheduleConditions();
        }
      }
      break;
    case 'search_presets': presets.receive(message); break;
    case 'rows': receiveRows(message); break;
    case 'detail': detail.receive(message); break;
    case 'request_draft': case 'request_result': case 'record_workspace': records.receive(message); break;
    case 'history': receiveHistory(message); break;
    case 'history_delete_plan': confirmHistoryDeletion(message); break;
    case 'history_deleted':
      report(`已删除 ${message.count} 条历史记录`);
      captures.clearSelection();
      loadHistory();
      break;
    case 'capture_matches':
      if (page === 'capture' && message.request === conditionRequest) {
        if (message.error) report(message.error, true);
        else {
          conditionMatches = message.visible && new Set(message.visible);
          captures.setHighlights(message.marked, highlightsByGroup.get(activeGroup)?.color);
          applyFilters(false);
        }
      }
      break;
    case 'notice': report(message.message); break;
    case 'har_imported': {
      ensureGroup(message.group).name = message.name;
      navigate('capture');
      selectGroup(message.group);
      report(`已导入 ${message.count} 条记录`);
      break;
    }
    case 'certificate':
      if (message.subject || message.error) {
        certificateStatus = message;
        renderCertificate();
      }
      if (message.copy) copyText(message.copy);
      if (message.notice || message.error) report(message.notice || message.error, Boolean(message.error));
      break;
    case 'error':
      if (message.request == null) {
        requestedGroup = undefined;
        closingGroup = undefined;
        report(message.message, true);
      } else detail.receive(message);
      break;
    default: receiveWorkspace(message);
  }
};
renderMenus();
renderSidebar();
renderTabs();
renderQuickFilters();
setInspector(false);
applyTheme();
updateActions();
send({ type: 'ready' });
