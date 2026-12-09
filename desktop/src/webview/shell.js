const byId = id => document.getElementById(id);
const pageNames = { capture: '工作台', collections: '集合', environments: '环境变量', history: '历史', rules: '规则', tools: '调试工具' };
const toolGroups = [
  ['调试', [['highlights', '自动高亮'], ['rule-workspace', '规则'], ['breakpoint', '断点'], ['report_server', '报告服务器']]],
  ['代理', [['ssl', 'SSL 配置'], ['upstream_tls', '上游 TLS 证书'], ['access', '访问控制'], ['upstream', '二级代理'], ['gateway', '网关'], ['mirror', '镜像'], ['reverse', '反向代理'], ['network_condition', '网络环境']]],
  ['本地工具', [['proxy_terminal', '代理终端'], ['codec', '编码与格式化'], ['mcp', 'MCP'], ['tokens', '访问令牌'], ['certificate', '安装 CA 证书']]],
];
const themeColors = [['monochrome', '黑白'], ['green', '绿'], ['blue', '蓝'], ['purple', '紫色'], ['berry', '莓红'], ['orange', '橙']];
const appearances = [['system', '跟随系统'], ['dark', '深'], ['light', '浅']];
const quickGroups = [
  ['protocol', ['HTTP', 'HTTPS', 'WebSocket', 'SSE']],
  ['version', ['HTTP1', 'HTTP2', 'HTTP3']],
  ['content', [['json', 'JSON'], ['xml', 'XML'], ['text/plain', '文本'], ['html', 'HTML'], ['javascript', 'JS'], ['image/', '图片'], ['video/', '媒体'], ['binary', '二进制']]],
  ['status', ['1xx', '2xx', '3xx', '4xx', '5xx']],
];
const archiveModes = ['manual', 'automatic', 'incognito'].map((mode, index) => [mode, ...captureModeLabels[index]]);
const saveModeButton = byId('save-mode');
const saveModeMenu = byId('capture-save-menu');
const captureSave = saveModeButton.parentElement;
const quick = {};
const groups = new Map([['default', { name: '调试', rows: new Map(), paths: new Map() }]]);
const history = { request: 0, date: null, offset: 0, days: [], hasMore: false, loading: false, deleting: false, tabs: new Map(), selected: new Set(), anchor: null };
let page = 'capture';
let status;
let activeGroup = 'default';
let selectedCount = 0;
let protectedCaptures = new Set();
const captureFacets = [['devices', '设备'], ['apps', '应用程序'], ['hosts', '域名']];
const facetFilters = {devices: new Set(), apps: new Set(), hosts: new Set()};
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
let groupsLoaded = false;
let persistTimer;
let closePending = false;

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
const captureTabMenu = make('div', '', 'menu-items capture-tab-menu');
captureTabMenu.hidden = true;
captureTabMenu.setAttribute('role', 'menu');
captureTabMenu.setAttribute('aria-label', '调试标签操作');
document.body.append(captureTabMenu);
let captureTabMenuAnchor;

function closeCaptureTabMenu(restoreFocus = false) {
  captureTabMenu.hidden = true;
  if (restoreFocus && captureTabMenuAnchor?.isConnected) captureTabMenuAnchor.focus();
  captureTabMenuAnchor = null;
}

function openCaptureTabMenu(tab, x, y) {
  const id = tab.dataset.value;
  const rename = button('重命名标签', 'rename-group', id);
  const clear = button('清空捕获', 'clear-group', id);
  const exportHar = button('导出此会话 HAR', 'export-group-har', id);
  clear.disabled = !status;
  exportHar.disabled = ![...ensureGroup(id).rows.values()].some(row => !row.incognito);
  for (const item of [rename, exportHar, clear]) item.setAttribute('role', 'menuitem');
  captureTabMenuAnchor = tab;
  captureTabMenu.replaceChildren(clear, rename, exportHar);
  captureTabMenu.hidden = false;
  captureTabMenu.style.left = `${Math.max(4, Math.min(x, innerWidth - captureTabMenu.offsetWidth - 4))}px`;
  captureTabMenu.style.top = `${Math.max(4, Math.min(y, innerHeight - captureTabMenu.offsetHeight - 4))}px`;
  captureTabMenu.querySelector('button:enabled').focus({ preventScroll: true });
}
captureTabMenu.addEventListener('keydown', event => {
  if (event.key === 'Escape' || event.key === 'Tab') {
    closeCaptureTabMenu(true);
    if (event.key === 'Escape') event.preventDefault();
  } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
    event.preventDefault();
    const choices = [...captureTabMenu.querySelectorAll('button:enabled')];
    choices.find(choice => choice !== document.activeElement)?.focus();
  }
});
window.addEventListener('resize', () => closeCaptureTabMenu());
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

const dropdownSelect = 'select:not([multiple], [data-native-select]):is(:not([size]), [size="1"])';
const selectMenu = make('div', '', 'menu-items select-menu');
selectMenu.id = 'select-menu';
selectMenu.setAttribute('role', 'listbox');
let menuSelect;
let menuChoice;

function closeSelectMenu() {
  if (!menuSelect) return;
  menuSelect.setAttribute('aria-expanded', 'false');
  menuSelect.removeAttribute('aria-controls');
  menuSelect.removeAttribute('aria-activedescendant');
  menuSelect = menuChoice = undefined;
  selectMenu.remove();
}

function focusSelectChoice(choice) {
  if (!choice) return;
  menuChoice?.removeAttribute('data-active');
  menuChoice = choice;
  choice.setAttribute('data-active', '');
  menuSelect.setAttribute('aria-activedescendant', choice.id);
  const { offsetTop, offsetHeight } = choice;
  if (offsetTop < selectMenu.scrollTop) selectMenu.scrollTop = offsetTop;
  else if (offsetTop + offsetHeight > selectMenu.scrollTop + selectMenu.clientHeight) {
    selectMenu.scrollTop = offsetTop + offsetHeight - selectMenu.clientHeight;
  }
}

function openSelectMenu(select) {
  closeSelectMenu();
  select.focus({ preventScroll: true });
  menuSelect = select;
  select.setAttribute('aria-expanded', 'true');
  select.setAttribute('aria-controls', selectMenu.id);
  selectMenu.replaceChildren(...Array.from(select.options, (option, index) => {
    const choice = make('button', option.label);
    choice.type = 'button';
    choice.tabIndex = -1;
    choice.id = `select-choice-${index}`;
    choice.disabled = option.matches(':disabled');
    choice.setAttribute('role', 'option');
    choice.setAttribute('aria-selected', String(option.selected));
    choice.addEventListener('click', () => {
      closeSelectMenu();
      if (!select.isConnected || !select.contains(option) || option.matches(':disabled') || select.matches(':disabled')) return;
      select.focus({ preventScroll: true });
      if (option.selected) return;
      select.selectedIndex = option.index;
      select.dispatchEvent(new Event('input', { bubbles: true }));
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    return choice;
  }));

  const modal = select.closest('dialog');
  const inPopover = modal && typeof selectMenu.showPopover === 'function';
  if (inPopover) selectMenu.setAttribute('popover', 'manual');
  else selectMenu.removeAttribute('popover');
  (modal ?? document.body).append(selectMenu);
  if (inPopover) selectMenu.showPopover();
  const bounds = modal && !inPopover ? modal.getBoundingClientRect() : { left: 0, top: 0, right: innerWidth, bottom: innerHeight };
  const { left, top, bottom, width } = select.getBoundingClientRect();
  const roomBelow = bounds.bottom - bottom - 5;
  const roomAbove = top - bounds.top - 5;
  selectMenu.style.position = modal && !inPopover ? 'absolute' : 'fixed';
  selectMenu.style.minWidth = `${Math.min(width, bounds.right - bounds.left - 10)}px`;
  selectMenu.style.maxWidth = `${bounds.right - bounds.left - 10}px`;
  selectMenu.style.maxHeight = `${Math.max(36, roomBelow, roomAbove)}px`;
  const above = selectMenu.offsetHeight > roomBelow && roomAbove > roomBelow;
  selectMenu.style.left = `${Math.max(5, Math.min(left - bounds.left, bounds.right - bounds.left - selectMenu.offsetWidth - 5))}px`;
  selectMenu.style.top = `${(above ? top - selectMenu.offsetHeight : bottom) - bounds.top}px`;
  focusSelectChoice(selectMenu.querySelector('[aria-selected="true"]:enabled') ?? selectMenu.querySelector('button:enabled'));
}

document.addEventListener('pointerdown', event => {
  if (event.button === 0 && event.target.matches(`${dropdownSelect}:enabled`)) event.preventDefault();
  if (menuSelect !== event.target && !selectMenu.contains(event.target)) closeSelectMenu();
}, true);
document.addEventListener('click', event => {
  if (!event.target.matches(`${dropdownSelect}:enabled`)) return;
  event.preventDefault();
  if (menuSelect === event.target) closeSelectMenu();
  else openSelectMenu(event.target);
}, true);
document.addEventListener('focusin', event => {
  if (menuSelect !== event.target && !selectMenu.contains(event.target)) closeSelectMenu();
});
document.addEventListener('scroll', event => {
  if (event.target !== selectMenu) closeSelectMenu();
}, true);
window.addEventListener('resize', closeSelectMenu);
document.addEventListener('keydown', event => {
  if (!event.target.matches(`${dropdownSelect}:enabled`) && !selectMenu.contains(event.target)) return;
  const { key } = event;
  if (key === 'Tab') { closeSelectMenu(); return; }
  if (!menuSelect && !['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(key)) return;
  if (key.length > 1 && !['ArrowDown', 'ArrowUp', 'Home', 'End', 'Enter', 'Escape'].includes(key)) return;
  if (event.ctrlKey || event.metaKey) return;
  event.preventDefault();
  event.stopPropagation();
  if (!menuSelect) { openSelectMenu(event.target); return; }
  if (key === 'Escape') { closeSelectMenu(); return; }
  if (key === 'Enter' || key === ' ') { menuChoice?.click(); return; }
  const choices = [...selectMenu.querySelectorAll('button:enabled')];
  const index = choices.indexOf(menuChoice);
  if (key === 'Home') focusSelectChoice(choices[0]);
  else if (key === 'End') focusSelectChoice(choices.at(-1));
  else if (key === 'ArrowDown') focusSelectChoice(choices[Math.min(index + 1, choices.length - 1)]);
  else if (key === 'ArrowUp') focusSelectChoice(choices[Math.max(index - 1, 0)]);
  else focusSelectChoice([...choices.slice(index + 1), ...choices.slice(0, index + 1)].find(choice =>
    choice.textContent.toLowerCase().startsWith(key.toLowerCase())));
}, true);

function report(message, error = false) {
  byId(error ? 'error' : 'notice').textContent = message;
  document.querySelector(`[data-action="dismiss-${error ? 'error' : 'notice'}"]`).hidden = !message;
  if (!error) {
    clearTimeout(noticeTimer);
    if (message) noticeTimer = setTimeout(() => report(''), 5000);
  }
}
function copyText(text) {
  if (text) send({type: 'clipboard_write', text});
}
document.addEventListener('contextmenu', event => {
  if (!event.target.isContentEditable && !event.target.closest('input, textarea')) event.preventDefault();
});
function dialog(title, content, confirm, label = '确定', {danger = false} = {}) {
  const modal = byId('shell-dialog');
  if (modal.open) modal.close();
  byId('shell-dialog-title').textContent = title;
  byId('shell-dialog-content').replaceChildren(content);
  const submit = byId('shell-confirm');
  submit.hidden = !confirm;
  submit.textContent = label;
  submit.classList.toggle('button-danger', danger);
  modal.returnValue = '';
  confirmDialog = confirm;
  modal.showModal();
}
byId('shell-dialog').addEventListener('submit', event => {
  if (event.submitter?.value === 'confirm' && confirmDialog?.() === false) event.preventDefault();
});

function requestDialogClose(modal) {
  if (!modal.open) return;
  if (modal.requestClose) modal.requestClose('cancel');
  else if (modal.dispatchEvent(new Event('cancel', { cancelable: true }))) modal.close('cancel');
}

for (const control of byId('shell-dialog').querySelectorAll('[data-dialog-close]')) {
  control.addEventListener('click', () => requestDialogClose(control.closest('dialog')));
}

for (const modal of document.querySelectorAll('dialog')) {
  const heading = modal.querySelector('header');
  const resizeHandle = make('button', '', 'resize-grip');
  resizeHandle.type = 'button';
  resizeHandle.setAttribute('aria-label', '调整弹窗大小');
  resizeHandle.title = '拖动或用方向键调整弹窗大小';
  modal.append(resizeHandle);
  let x = 0, y = 0, drag, resizeDrag, backdropPress;
  function positionModal(left, top) {
    const bounds = modal.getBoundingClientRect();
    x += Math.max(0, Math.min(innerWidth - bounds.width, left)) - bounds.left;
    y += Math.max(0, Math.min(innerHeight - bounds.height, top)) - bounds.top;
    modal.style.translate = `${x}px ${y}px`;
  }
  function resizeModal(bounds, deltaX, deltaY) {
    modal.dataset.resized = '';
    modal.style.width = `${Math.max(260, Math.min(innerWidth - 32, bounds.width + deltaX))}px`;
    modal.style.height = `${Math.max(144, Math.min(innerHeight - 32, bounds.height + deltaY))}px`;
    positionModal(bounds.left, bounds.top);
  }
  const onBackdrop = event => {
    if (event.target !== modal) return false;
    const { left, top, right, bottom } = modal.getBoundingClientRect();
    return event.clientX < left || event.clientX >= right || event.clientY < top || event.clientY >= bottom;
  };
  modal.addEventListener('pointerdown', event => { backdropPress = event.button === 0 && onBackdrop(event); });
  modal.addEventListener('click', event => {
    if (backdropPress && onBackdrop(event)) requestDialogClose(modal);
    backdropPress = false;
  });
  heading.addEventListener('pointerdown', event => {
    if (event.button !== 0 || event.target.closest('button, a, input, select, textarea')) return;
    event.preventDefault();
    heading.setPointerCapture(event.pointerId);
    drag = { pointer: event.pointerId, startX: event.clientX, startY: event.clientY, x, y, bounds: modal.getBoundingClientRect() };
  });
  heading.addEventListener('pointermove', event => {
    if (drag?.pointer !== event.pointerId) return;
    const { left, top, right, bottom } = drag.bounds;
    x = drag.x + Math.max(-left, Math.min(window.innerWidth - right, event.clientX - drag.startX));
    y = drag.y + Math.max(-top, Math.min(window.innerHeight - bottom, event.clientY - drag.startY));
    modal.style.translate = `${x}px ${y}px`;
  });
  heading.addEventListener('lostpointercapture', () => { drag = null; });
  resizeHandle.addEventListener('pointerdown', event => {
    if (event.button !== 0 || !event.isPrimary) return;
    resizeHandle.setPointerCapture(event.pointerId);
    resizeDrag = { pointer: event.pointerId, x: event.clientX, y: event.clientY, bounds: modal.getBoundingClientRect() };
  });
  resizeHandle.addEventListener('pointermove', event => {
    if (resizeDrag?.pointer !== event.pointerId) return;
    resizeModal(resizeDrag.bounds, event.clientX - resizeDrag.x, event.clientY - resizeDrag.y);
  });
  resizeHandle.addEventListener('lostpointercapture', () => { resizeDrag = null; });
  resizeHandle.addEventListener('keydown', event => {
    const delta = { ArrowLeft: [-16, 0], ArrowRight: [16, 0], ArrowUp: [0, -16], ArrowDown: [0, 16] }[event.key];
    if (!delta) return;
    event.preventDefault();
    resizeModal(modal.getBoundingClientRect(), ...delta);
  });
  window.addEventListener('resize', () => {
    if (modal.open) {
      const { left, top } = modal.getBoundingClientRect();
      positionModal(left, top);
    }
  });
  modal.addEventListener('close', () => {
    x = y = 0;
    drag = resizeDrag = null;
    backdropPress = false;
    modal.removeAttribute('data-resized');
    modal.style.removeProperty('translate');
    modal.style.removeProperty('width');
    modal.style.removeProperty('height');
  });
}

const captures = initializeCaptures({
  preferences: savedCaptureColumns,
  savePreferences: preferences => send({type: 'capture_columns', preferences}),
  copyText,
  onSelect(id, reset) {
    if (reset) detail.select(id);
    else detail.refresh();
    updateActions();
  },
  onCount(visible, total, count, matches, selection) {
    selectedCount = count;
    byId('status-count').textContent = `共 ${visible} 项 · 已选择 ${count}`;
    const next = new Set(page === 'capture' ? [...matches, ...selection] : []);
    if (next.size !== protectedCaptures.size || [...next].some(id => !protectedCaptures.has(id))) {
      protectedCaptures = next;
      send({ type: 'protect_live_captures', ids: [...next] });
    }
    updateActions();
  },
  onActivate(_id, toggle) { setInspector(!toggle || !inspectorVisible); },
  onDeactivate: closeInspector,
  onAction(action, rows) { selectedAction(action, rows); },
});
const detail = initializeDetail({ send, getRow: id => captures.getRow(id), copyText, onRuleSource: source => openRuleSource(source) });
const certificates = initializeCertificates({ send, copyText });
const mcp = initializeMcp();
const settings = initializeSettings({ send, openCertificates: () => certificates.open() });
const records = initializeRecords({ send, dialog });
const library = initializeLibrary();
const collections = initializeCollections();
const presets = initializePresets({ send, getConditions: () => captureConditions(true), applyConditions, dialog, report, copyText });
const theme = { ...savedTheme };
let menuState;
function syncNativeMenu() {
  if (!byId('menus').hidden) return;
  const modal = document.querySelector('dialog[open]');
  const workspace = byId('workspace-page');
  const composer = !workspace.hidden && workspace.querySelector('.composer-workspace');
  const rules = (modal || (!workspace.hidden && workspace))?.querySelector?.('.rule-workspace-editor');
  const state = {
    ready: Boolean(status), running: Boolean(status?.running), proxy: Boolean(status?.system_proxy),
    proxy_pending: Boolean(status?.system_proxy_pending), preferences: status?.proxy_preferences ?? null,
    archive: !document.querySelector('[data-action="archive"]').disabled, selected: selectedCount > 0,
    clear: Boolean(status && page === 'capture' && !modal),
    save: Boolean(rules?.ruleSave || composer),
    close: Boolean(modal || composer || page === 'history' || page === 'capture' && activeGroup !== 'default'),
    sidebar: sidebarVisible, mode: captureMode(), limit: status?.live_capture_limit ?? 1500,
    interval: status?.archive_interval ?? 10, theme,
  };
  const signature = JSON.stringify(state);
  if (signature !== menuState) {
    menuState = signature;
    send({ type: 'menu_state', state });
  }
}
const nativeMenuObserver = new MutationObserver(syncNativeMenu);
if (byId('menus').hidden) {
  nativeMenuObserver.observe(byId('workspace-page'), { childList: true, subtree: true, attributes: true, attributeFilter: ['hidden'] });
  for (const modal of document.querySelectorAll('dialog')) nativeMenuObserver.observe(modal, { attributes: true, attributeFilter: ['open'] });
}
function applyTheme() {
  settings.setTheme(theme.color);
  settings.setAppearance(theme.appearance);
  document.documentElement.dataset.appearance = theme.appearance;
}
function setThemePreference(key, value) {
  theme[key] = value;
  applyTheme();
  send({ type: 'theme', theme });
  syncNativeMenu();
}

function updatePaneToggle(id, label, expanded) {
  const toggle = byId(id);
  toggle.title = `${expanded ? '收起' : '展开'}${label}`;
  toggle.setAttribute('aria-label', toggle.title);
  toggle.setAttribute('aria-expanded', expanded);
  toggle.previousElementSibling.hidden = !expanded;
}

function setInspector(visible) {
  const restoreFocus = !visible && (byId('detail').contains(document.activeElement) || document.activeElement === detailResize);
  if (!visible) detail.setVisible(false);
  inspectorVisible = visible;
  byId('capture-split').classList.toggle('with-detail', visible);
  byId('detail').hidden = !visible;
  updatePaneToggle('detail-toggle', '详情面板', visible);
  if (visible) detail.setVisible(true);
  if (restoreFocus) byId('capture-grid').focus({ preventScroll: true });
}
function closeInspector() {
  if (!inspectorVisible) return false;
  setInspector(false);
  return true;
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
resizeWith(byId('sidebar-divider').querySelector('.pane-resize'), () => byId('sidebar').clientWidth,
  width => document.documentElement.style.setProperty('--sidebar-width', `${Math.max(180, Math.min(400, width))}px`), 1);
const detailResize = byId('detail-divider').querySelector('.pane-resize');
resizeWith(detailResize, () => byId('detail').clientWidth, width => {
  if (!inspectorVisible) return;
  if (width <= 72) {
    closeInspector();
    return;
  }
  const split = byId('capture-split').clientWidth;
  document.documentElement.style.setProperty('--detail-width', `${Math.min(70, Math.max(28, width / split * 100))}%`);
}, -1);
detailResize.addEventListener('dblclick', () => captures.fitColumns());
function updateSidebarVisibility() {
  const workbench = byId('workbench');
  workbench.classList.toggle('no-sidebar', page === 'rules');
  workbench.classList.toggle('sidebar-collapsed', !sidebarVisible);
  updatePaneToggle('sidebar-toggle', '侧边栏', sidebarVisible);
  for (const control of document.querySelectorAll('[data-action="sidebar"]:not(#sidebar-toggle)')) control.setAttribute('aria-pressed', sidebarVisible);
  syncNativeMenu();
}

const newTabItems = [
  ['new-request', '新建 HTTP'], ['new-raw', '新建 HTTP 报文'],
  ['new-websocket', '新建 WebSocket'], ['new-grpc', '新建 gRPC'],
  ['protobuf', 'Protobuf 规范'], ['new-group', '新建临时捕获'],
  ['import-clipboard', '从剪贴板导入'],
];
function renderWorkbenchTabs() {
  const root = byId('composer-tabs');
  root.replaceChildren();
  records.renderTabs?.(root);
  root.hidden = !root.childElementCount;
  byId('workbench-tab-row').hidden = page === 'rules';
}
function renderMenus() {
  const menus = [
    ['文件', [...newTabItems, ['import-har', '导入 HAR / Charles…'], ['export-har', '导出所选 HAR…'], ['save-tab', '保存'], ['close-tab', '关闭标签'], ['exit', '退出']]],
    ['编辑', [['copy-url', '复制所选 URL']]],
    ['视图', [...Object.entries(pageNames).map(([id, name]) => ['page', name, id]), ['sidebar', '显示侧边栏'], ['theme', '主题'], ['appearance', '外观']]],
    ['工具', [['tools', '调试工具'], ['library', '书签与对比池'], ['mcp', 'MCP'], ['tokens', '访问令牌']]],
    ['调试', [['capture', '开始／停止调试'], ['archive', '归档捕获'], ['clear', '清空捕获'], ['archive-mode', '抓包保存'], ['capture-settings', '实时保留设置'], ...toolGroups[0][1], ...toolGroups[1][1]]],
    ['代理', [['connection', '连接设置'], ['system-proxy', '系统代理'], ['restore-proxy', '恢复系统代理'],
      ...[['http', 'HTTP'], ['https', 'HTTPS'], ['socks', 'SOCKS5'], ['auto', '随调试启动启用系统代理']].map(([key, label]) => ['proxy-preference', label, key])]],
    ['证书', [['certificate', '查看 CA 证书', 'details'], ['certificate', '安装 CA 证书到本机'],
      ['certificate-device', '安装 CA 证书到 Android 设备', 'android'], ['certificate-device', '安装 CA 证书到 iOS 设备', 'ios'],
      ['certificate-device', '安装 CA 证书到 Firefox', 'firefox'], ['certificate-device', '安装 CA 证书到 Java VM', 'java'],
      ['certificate-device', '使用 Magisk 安装 CA 证书', 'magisk'], ['export-ca', '导出 CA 证书']]],
    ['帮助', [['about', '关于 recho']]],
  ];
  const additions = byId('workbench-new').querySelector('.menu-items');
  for (const [id, label] of newTabItems) additions.append(button(label, id));
  const region = byId('menus');
  for (const [title, items] of menus) {
    const menu = make('details');
    const list = make('div', '', 'menu-items');
    for (const [id, label, value] of items) {
      const control = button(label, id, value);
      if (['sidebar', 'system-proxy', 'proxy-preference'].includes(id)) {
        control.setAttribute('aria-pressed', id === 'sidebar' && sidebarVisible);
        control.disabled = id !== 'sidebar';
      }
      list.append(control);
    }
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
const openDetailsMenus = 'details[open]:has(> .menu-items)';
function closeMenus(target = null) {
  for (const menu of document.querySelectorAll(openDetailsMenus)) {
    if (!menu.contains(target)) menu.open = false;
  }
}
function captureMode() {
  return status?.incognito ? 'incognito' : status?.auto_save_captures ? 'automatic' : 'manual';
}
function closeCaptureSaveMenu(restoreFocus = false) {
  saveModeMenu.hidden = true;
  saveModeButton.setAttribute('aria-expanded', 'false');
  if (restoreFocus) saveModeButton.focus();
}
window.addEventListener('resize', () => closeCaptureSaveMenu());
function openCaptureSaveMenu() {
  const mode = captureMode();
  const setting = (control, selected, description) => {
    control.setAttribute('aria-pressed', selected);
    if (description) control.title = description;
    return control;
  };
  const modes = archiveModes.map(([value, label, description]) =>
    setting(button(label, 'capture-mode', value), value === mode, description));
  saveModeMenu.replaceChildren(...modes, make('hr'));
  for (const [action, label, values, current, unit, description, enabled] of [
    ['capture-limit', '实时列表上限', captureLimits, status.live_capture_limit, '条', '超过上限后批量处理最早的已完成记录。', true],
    ['capture-interval', '自动归档间隔', captureIntervals, status.archive_interval, '秒',
      mode === 'automatic' ? '自动归档等待成批保存的最长时间，达到批量上限时提前保存。' : '切换到自动归档模式即可调整。', mode === 'automatic'],
  ]) {
    const caption = `${label} · ${current} ${unit}`;
    if (enabled) {
      const options = make('details');
      const summary = make('summary', caption);
      summary.title = description;
      const choices = make('div', '', 'capture-save-choices');
      for (const value of values) choices.append(setting(button(`${value} ${unit}`, action, value), value === current));
      options.append(summary, choices);
      saveModeMenu.append(options);
    } else {
      const disabled = make('button', caption);
      disabled.type = 'button';
      disabled.disabled = true;
      disabled.title = description;
      saveModeMenu.append(disabled);
    }
  }
  saveModeMenu.style.maxHeight = `${Math.max(0, innerHeight - saveModeButton.getBoundingClientRect().bottom - 5)}px`;
  saveModeMenu.hidden = false;
  saveModeButton.setAttribute('aria-expanded', 'true');
  modes.find(control => control.dataset.value === mode)?.focus();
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
  if (page === 'capture' && status?.enabled_list_filters?.length) root.append(make('span', `MCP 筛选 (${status.enabled_list_filters.length})`, 'muted'));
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
function conditionMenu(label, title, choices) {
  const control = workspaceButton(label, event => {
    const panel = byId('conditions');
    ruleTreeMenu({ target: panel, items: panel }, event, choices());
  });
  control.title = title;
  control.setAttribute('aria-label', title);
  control.setAttribute('aria-haspopup', 'menu');
  return control;
}
function conditionHasValue(item) {
  return item.enabled !== false && (item.group ? item.group.items.some(conditionHasValue) : Boolean(item.values?.length || item.value));
}
function groupedConditions(conditions) {
  const source = conditions?.items ?? [];
  const fallback = conditions?.any ? 'Or' : 'And';
  const relations = source.slice(1).map(item => item.relation ?? fallback);
  const items = source.map(({ relation, ...item }) => item.group ? { ...item, group: groupedConditions(item.group) } : item);
  if (!relations.includes('And') || !relations.includes('Or')) {
    return { any: (relations[0] ?? fallback) === 'Or', items };
  }
  // In the flat editor, only an active row can start an OR branch.
  const branches = [[]];
  let sawActive = false;
  items.forEach((item, index) => {
    const active = conditionHasValue(item);
    if (active && sawActive && relations[index - 1] === 'Or') branches.push([]);
    branches.at(-1).push(item);
    sawActive ||= active;
  });
  if (branches.length === 1) return { any: false, items };
  return { any: true, items: branches.map(branch => branch.length === 1 ? branch[0] : { group: { any: false, items: branch } }) };
}
const maxConditionRows = 32;
function conditionLimit(selector) {
  return byId('condition-list').querySelectorAll(selector).length >= maxConditionRows;
}
function addConditionGroup(parent, conditions, depth = 0) {
  const group = make('div', '', 'condition-group');
  group.dataset.depth = depth;
  group.style.setProperty('--condition-depth', depth);
  parent.append(group);
  const header = make('div', '', 'condition-group-header');
  const mode = selectOptions([['And', '全部满足 (AND)'], ['Or', '任一满足 (OR)']], conditions.any ? 'Or' : 'And');
  mode.setAttribute('aria-label', '分组匹配方式');
  const add = conditionMenu('+ ▾', '添加条件或条件组', () => [
    ['添加条件', () => {
      addCondition(group).focus();
      applyFilters();
    }, conditionLimit('.condition')],
    ['添加条件组', () => {
      const child = addConditionGroup(group, { any: false, items: [] }, depth + 1);
      if (conditionLimit('.condition')) child.querySelector('select').focus();
      else addCondition(child).focus();
      updateConditionLimit();
      applyFilters();
    }, conditionLimit('.condition-group:not([data-depth="0"])')],
  ]);
  add.classList.add('condition-add');
  header.append(mode, add);
  if (depth) header.append(conditionMenu('…', '条件组操作', () => [
    ['删除条件组', () => {
      group.remove();
      updateConditionLimit();
      parent.querySelector('.condition-add').focus();
      applyFilters();
    }],
  ]));
  group.append(header);
  for (const item of conditions.items) {
    if (item.group) addConditionGroup(group, item.group, depth + 1);
    else addCondition(group, item);
  }
  return group;
}
function addCondition(group, item = {}) {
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
  const deepInput = deep.firstElementChild;
  function updateField() {
    deepInput.disabled = field.value !== 'All';
    if (deepInput.disabled) deepInput.checked = false;
  }
  field.addEventListener('input', updateField);
  updateField();
  const edit = conditionMenu('…', '条件操作', () => {
    const owner = line.parentElement;
    const next = line.nextElementSibling;
    return [
      ['与下一条成组', () => {
        const child = addConditionGroup(owner, { any: false, items: [] }, Number(owner.dataset.depth) + 1);
        line.before(child);
        child.append(line, next);
        child.querySelector('select').focus();
        updateConditionLimit();
        applyFilters();
      }, !next?.matches('.condition') || conditionLimit('.condition-group:not([data-depth="0"])')],
      ['删除条件', () => {
        line.remove();
        updateConditionLimit();
        owner.querySelector('.condition-add').focus();
        applyFilters();
      }],
    ];
  });
  const enable = conditionToggle('enabled', '', item.enabled ?? true);
  enable.title = '启用条件';
  enable.firstElementChild.setAttribute('aria-label', enable.title);
  line.append(enable, field, operator, value, conditionToggle('sensitive', '区分大小写', item.sensitive), deep, edit);
  group.append(line);
  updateConditionLimit();
  return value;
}
function updateConditionLimit() {
  const list = byId('condition-list');
  const groups = [...list.querySelectorAll('.condition-group')];
  list.style.setProperty('--condition-gutter', `${(Math.max(0, ...groups.map(group => Number(group.dataset.depth))) + 1) * 12}px`);
  const full = conditionLimit('.condition') && groups.length > maxConditionRows;
  for (const button of list.querySelectorAll('.condition-add')) button.disabled = full;
}
function captureConditions(activeOnly = false) {
  function readGroup(group) {
    const items = [];
    for (const row of Array.from(group.children).slice(1)) {
      if (row.matches('.condition-group')) {
        const child = readGroup(row);
        if (!activeOnly || child.items.length) items.push({ group: child });
      } else {
        const field = name => row.querySelector(`[name="${name}"]`);
        const value = field('value');
        const item = {
          field: field('field').value, operator: field('operator').value, value: value.value,
          ...(value.dataset.values ? { values: JSON.parse(value.dataset.values) } : {}),
          enabled: field('enabled').checked, sensitive: field('sensitive').checked, deep: field('deep').checked,
        };
        if (!activeOnly || conditionHasValue(item)) items.push(item);
      }
    }
    return { any: group.firstElementChild.firstElementChild.value === 'Or', items };
  }
  const root = byId('condition-list').firstElementChild;
  return root ? readGroup(root) : { any: false, items: [] };
}
function restoreConditions(conditions) {
  const list = byId('condition-list');
  list.replaceChildren();
  const grouped = groupedConditions(conditions);
  if (!grouped.items.length) grouped.items.push({});
  addConditionGroup(list, grouped);
  updateConditionLimit();
}
function applyConditions(conditions) {
  restoreConditions(conditions);
  if (conditions.items?.length) {
    byId('conditions').hidden = false;
    document.querySelector('[data-action="conditions"]').setAttribute('aria-pressed', 'true');
  }
  applyFilters();
}
function rememberGroup() {
  if (page !== 'capture') return;
  const group = ensureGroup(activeGroup);
  group.selection = captures.selectionState();
  const highlighted = highlightsByGroup.get(activeGroup);
  group.options = { ...group.options, applications: [...facetFilters.apps], hosts: [...facetFilters.hosts], devices: [...facetFilters.devices],
    protocol: quick.protocol ?? '', version: quick.version ?? '', content_type: quick.content ?? '',
    status: Number(quick.status?.[0] ?? 0), conditions: captureConditions(),
    highlights: highlighted?.conditions, highlight_color: highlighted?.color };
}
function persistGroups(immediate = false) {
  if (!groupsLoaded) return;
  clearTimeout(persistTimer);
  const persist = () => {
    const spaces = Object.fromEntries([...groups].map(([id, group]) => [id, { ...group.options, name: group.name }]));
    send({ type: 'capture_spaces', spaces });
  };
  if (immediate) persist();
  else persistTimer = setTimeout(persist, 180);
}
function restoreGroup() {
  const group = ensureGroup(activeGroup);
  const options = group.options || {};
  Object.assign(quick, { protocol: options.protocol || '', version: options.version || '', content: options.content_type || '', status: options.status ? `${options.status}xx` : '' });
  facetFilters.apps = new Set(options.applications);
  facetFilters.hosts = new Set(options.hosts);
  facetFilters.devices = new Set(options.devices);
  conditionMatches = undefined;
  captures.setHighlights([], '');
  renderQuickFilters();
  restoreConditions(options.conditions);
}
function storeHistoryTab() {
  history.tabs.set(history.date, { offset: history.offset, quick: {...quick}, conditions: captureConditions() });
}
function restoreHistoryTab() {
  const tab = history.tabs.get(history.date) ?? {};
  for (const key of Object.keys(quick)) delete quick[key];
  Object.assign(quick, tab.quick);
  renderQuickFilters();
  restoreConditions(tab.conditions);
}
function scheduleConditions() {
  clearTimeout(conditionTimer);
  const conditions = captureConditions(true);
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
  const enabledFilters = status?.enabled_list_filters ?? [];
  const { paths } = ensureGroup(activeGroup);
  if (page !== 'capture' || !Object.values(facetFilters).some(filters => filters.size) && !paths.size && !conditionMatches && !enabledFilters.length && Object.values(quick).every(value => !value)) {
    captures.setPredicate(null);
    return;
  }
  captures.setPredicate(row => {
    if (enabledFilters.length) {
      const applicable = enabledFilters.map(id => row.list_matches?.[id]).filter(value => value !== undefined);
      if (applicable.length && !applicable.some(Boolean)) return false;
    }
    if (conditionMatches && !conditionMatches.has(row.id)) return false;
    if (!matchesCaptureFacets(row)) return false;
    if (paths.size && !pathChecked(paths, capturePathKey(row))) return false;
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
  closeCaptureTabMenu();
  const root = byId('capture-tabs');
  root.replaceChildren();
  for (const [id, group] of groups) {
    const selected = page === 'capture' && !byId('traffic').hidden && id === activeGroup;
    const box = make('div', '', `capture-tab${selected ? ' active' : ''}`);
    const tab = button(id === activeGroup ? `◉  ${group.name} (${group.rows.size})` : group.name, 'group', id);
    tab.setAttribute('role', 'tab');
    tab.setAttribute('aria-selected', selected);
    tab.setAttribute('aria-haspopup', 'menu');
    tab.addEventListener('dblclick', () => renameGroup(id));
    tab.addEventListener('contextmenu', event => {
      event.preventDefault();
      const bounds = tab.getBoundingClientRect();
      openCaptureTabMenu(tab, event.clientX || bounds.left, event.clientY || bounds.bottom);
    });
    tab.addEventListener('keydown', event => {
      if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
      event.preventDefault();
      const bounds = tab.getBoundingClientRect();
      openCaptureTabMenu(tab, bounds.left, bounds.bottom);
    });
    box.append(tab);
    if (id !== 'default') {
      const close = button('×', 'close-group', id);
      close.setAttribute('aria-label', `关闭 ${group.name}`);
      box.append(close);
    }
    root.append(box);
  }
  for (const date of history.tabs.keys()) {
    const selected = page === 'history' && !byId('traffic').hidden && date === history.date;
    const box = make('div', '', `capture-tab${selected ? ' active' : ''}`);
    const label = date || '全部历史';
    const tab = button(label, 'history-tab', date ?? '');
    tab.setAttribute('role', 'tab');
    tab.setAttribute('aria-selected', selected);
    const close = button('×', 'close-history-tab', date ?? '');
    close.setAttribute('aria-label', `关闭 ${label}`);
    box.append(tab, close);
    root.append(box);
  }
  renderWorkbenchTabs();
}
function renameGroup(id) {
  const group = groups.get(id);
  const name = make('input');
  name.value = group.name;
  name.maxLength = 80;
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
  if (!groups.has(id)) groups.set(id, { name: `调试 ${groups.size + 1}`, rows: new Map(), paths: new Map() });
  return groups.get(id);
}
function newGroup() {
  navigate('capture', true);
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
function installCaptureGroup() {
  const group = ensureGroup(activeGroup);
  restoreGroup();
  installRows(group.rows.values());
  captures.restoreSelection(group.selection);
}
function receiveRows(message) {
  const id = message.group ?? activeGroup;
  const group = ensureGroup(id);
  const dirtyFacets = message.replace || message.removed?.length || message.rows.some(row => {
    const old = group.rows.get(row.id);
    return !old || old.client_ip !== row.client_ip || old.application !== row.application || old.host !== row.host || old.url !== row.url;
  });
  if (message.replace) group.rows.clear();
  for (const row of message.rows) group.rows.set(row.id, row);
  for (const removed of message.removed ?? []) group.rows.delete(removed);
  if (page === 'capture' && id === activeGroup) {
    captures.receive(message);
    if (dirtyFacets) renderFacets();
    if (captureConditions(true).items.length || highlightsByGroup.get(id)?.conditions.items.length) scheduleConditions();
    updateActiveTab();
  }
}
function updateActiveTab() {
  const tab = byId('capture-tabs').querySelector(`[data-action="group"][data-value="${activeGroup}"]`);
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
    const search = make('input');
    search.id = 'capture-sidebar-search';
    search.type = 'search';
    search.placeholder = '搜索设备、应用程序和域名';
    search.setAttribute('aria-label', search.placeholder);
    search.addEventListener('input', filterCaptureSidebar);
    sidebar.append(search);
    for (const [id, label] of [...captureFacets, ['paths', '路径']]) {
      const items = make('div', '', 'side-items');
      items.id = id;
      const facet = section(label, items);
      if (id === 'paths') {
        facet.open = Boolean(ensureGroup(activeGroup).paths.size);
        facet.addEventListener('toggle', () => {
          if (facet.open && facet.isConnected) renderFacets();
        });
      }
      const wrapper = make('div', '', 'capture-facet');
      const count = button('', 'clear-facet', id);
      count.id = id + '-selection-count';
      count.title = '清空' + label + '选择';
      wrapper.append(count, facet);
      sidebar.append(wrapper);
    }
    renderFacets();
  } else if (page === 'history') {
    const dates = make('div', '', 'side-items');
    dates.id = 'history-dates';
    dates.tabIndex = 0;
    dates.append(button('删除所选', 'history-delete-dates'), button('全部日期', 'history-date'));
    for (const day of history.days) {
      const row = make('div', '', 'history-date');
      const remove = button('×', 'history-delete-date', day.date);
      remove.title = `删除 ${day.date} 的记录`;
      row.append(button(`${day.date}  (${day.total})`, 'history-date', day.date), remove);
      dates.append(row);
    }
    sidebar.append(section('日期', dates));
    renderHistoryDateSelection();
  } else if (page === 'collections' || page === 'environments') {
    const catalog = make('div');
    catalog.id = 'collection-sidebar';
    catalog.dataset.kind = page;
    sidebar.append(catalog);
    collections.render(catalog, page);
    collections.refresh();
  } else if (page === 'tools') {
    for (const [title, items] of toolGroups) sidebar.append(sidebarSection(title, items));
  }
}
function renderHistoryDateSelection() {
  for (const entry of document.querySelectorAll('#history-dates [data-action="history-date"]')) {
    const date = entry.dataset.value;
    entry.setAttribute('aria-pressed', date ? history.selected.has(date) : history.date === null && !history.selected.size);
  }
  updateActions();
}
function selectHistoryDate(date, event = {}) {
  if (!date) {
    history.selected.clear();
    history.anchor = null;
  } else {
    const additive = event.metaKey || event.ctrlKey;
    if (!additive) history.selected.clear();
    const ordered = history.days.map(day => day.date);
    const first = event.shiftKey ? ordered.indexOf(history.anchor) : -1;
    const last = ordered.indexOf(date);
    if (first >= 0 && last >= 0) {
      for (const day of ordered.slice(Math.min(first, last), Math.max(first, last) + 1)) history.selected.add(day);
    } else {
      history.anchor = date;
      if (!additive || !history.selected.delete(date)) history.selected.add(date);
    }
  }
  renderHistoryDateSelection();
  if (!date || !event.shiftKey && !event.metaKey && !event.ctrlKey) openHistoryTab(date ?? null);
}
function openHistoryTab(date) {
  const priorDate = history.date;
  if (page === 'history' && history.tabs.has(priorDate)) storeHistoryTab();
  history.date = date;
  if (!history.tabs.has(date)) history.tabs.set(date, {});
  if (page !== 'history' || byId('traffic').hidden) return navigate('history', true);
  if (priorDate === date) return;
  captures.clearSelection();
  captures.setMode(true, date === null);
  restoreHistoryTab();
  renderTabs();
  loadHistory(history.tabs.get(date)?.offset);
}
function closeHistoryTab(date = history.date) {
  if (!history.tabs.delete(date)) return;
  if (page === 'history' && history.date === date) {
    navigate('capture', true);
    history.date = history.tabs.keys().next().value ?? null;
    return;
  }
  renderTabs();
}
function capturePathKey(row) {
  let authority = row.host;
  try { authority = new URL(row.url).host || authority; } catch { /* Use the captured host for tunnels. */ }
  return authority + capturePath(row.url).replace(/\/+$/, '');
}
function pathChecked(filters, path) {
  while (true) {
    if (filters.has(path)) return filters.get(path);
    const slash = path.lastIndexOf('/');
    if (slash < 0) return false;
    path = path.slice(0, slash);
  }
}
function selectCapturePath(filters, path, checked) {
  // Keep only overrides so new requests inherit the nearest directory's choice.
  for (const other of filters.keys()) {
    if (other === path || other.startsWith(`${path}/`)) filters.delete(other);
  }
  if (pathChecked(filters, path) !== checked) filters.set(path, checked);
}
function captureDevice(row) {
  const ip = row.client_ip;
  return ip === '::1' || ip?.startsWith('127.') || (ip && ip === status?.host) ? '本机' : ip;
}
function matchesFacet(id, value) {
  return !facetFilters[id].size || facetFilters[id].has(value);
}
function matchesCaptureFacets(row) {
  return matchesFacet('devices', captureDevice(row)) && matchesFacet('apps', row.application) && matchesFacet('hosts', row.host);
}
function renderPathTree(root, group) {
  const filters = group.paths;
  const paths = new Map([...filters.keys()].map(path => [path, []]));
  for (const row of group.rows.values()) {
    if (!row.host || !matchesCaptureFacets(row)) continue;
    const path = capturePathKey(row);
    if (!paths.has(path)) paths.set(path, []);
    paths.get(path).push(row);
  }
  const entries = [...paths.keys()].sort().map(path => [path, paths.get(path)]);
  const signature = JSON.stringify([activeGroup, entries.map(([path, records]) => [path, records.map(row => row.id)])]);
  if (root.dataset.signature !== signature) {
    const expanded = new Map([...root.querySelectorAll('details')].map(node => [node.dataset.path, node.open]));
    const focus = root.contains(document.activeElement) && document.activeElement.dataset.path;
    function renderLevel(container, entries, start = 0) {
      const folders = new Map();
      for (const entry of entries) {
        const full = entry[0];
        const end = full.indexOf('/', start);
        const path = end === -1 ? full : full.slice(0, end);
        if (!folders.has(path)) folders.set(path, []);
        folders.get(path).push(entry);
      }
      for (const [path, entries] of folders) {
        const label = decodeCaptureUrl(path.slice(start)) || '/';
        const title = decodeCaptureUrl(path);
        function pathControl(control) {
          control.dataset.path = path;
          control.title = title;
          control.setAttribute('aria-label', `路径 ${title}`);
          const showMenu = (x, y) => {
            const ids = entries.flatMap(([, records]) => records.map(row => row.id));
            captures.openPathMenu(ids, x, y, control);
          };
          control.addEventListener('contextmenu', event => {
            event.preventDefault();
            showMenu(event.clientX, event.clientY);
          });
          control.addEventListener('keydown', event => {
            if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
            event.preventDefault();
            const bounds = control.getBoundingClientRect();
            showMenu(bounds.left, bounds.bottom);
          });
        }
        function pathFilter() {
          const choice = make('input');
          choice.type = 'checkbox';
          choice.dataset.path = path;
          choice.title = `筛选路径 ${title}`;
          choice.setAttribute('aria-label', choice.title);
          choice.addEventListener('change', () => {
            selectCapturePath(filters, path, choice.checked);
            renderFacets();
            applyFilters(false);
          });
          updatePathCheck(choice, filters);
          return choice;
        }
        const records = paths.get(path) ?? [];
        if (start > 0 && entries.length === 1 && records.length === 1) {
          const row = make('div', '', 'path-leaf');
          const request = button(label, 'path-request', records[0].id);
          pathControl(request);
          row.append(request, pathFilter());
          container.append(row);
          continue;
        }
        const folder = section(label, make('div', '', 'side-items'));
        const summary = folder.firstElementChild;
        const children = folder.lastElementChild;
        pathControl(summary);
        folder.dataset.path = path;
        folder.open = expanded.get(path) ?? [...filters.keys()].some(selected => selected === path || selected.startsWith(`${path}/`));
        function renderContents() {
          if (children.childElementCount) return;
          renderLevel(children, entries.filter(([entry]) => entry !== path), path.length + 1);
          for (const row of records) {
            const request = button(`${row.method} #${row.live_id}`, 'path-request', row.id);
            request.dataset.path = row.id;
            request.title = row.url;
            children.append(request);
          }
        }
        folder.addEventListener('toggle', () => { if (folder.open) renderContents(); });
        if (folder.open) renderContents();
        const row = make('div', '', 'path-folder');
        row.append(pathFilter(), folder);
        container.append(row);
      }
    }
    const focusTag = document.activeElement.tagName;
    root.replaceChildren();
    renderLevel(root, entries);
    if (focus) [...root.querySelectorAll(`${focusTag}[data-path]`)].find(control => control.dataset.path === focus)?.focus({ preventScroll: true });
    root.dataset.signature = signature;
  }
  for (const choice of root.querySelectorAll('input[type="checkbox"]')) updatePathCheck(choice, filters);
}
function updatePathCheck(choice, filters) {
  const { path } = choice.dataset;
  choice.indeterminate = [...filters.keys()].some(other => other.startsWith(`${path}/`));
  choice.checked = !choice.indeterminate && pathChecked(filters, path);
}
function renderFacetCount(id, label, total) {
  const count = byId(id + '-selection-count');
  count.hidden = !total;
  count.textContent = total;
  count.setAttribute('aria-label', `已选 ${total} 个${label}，清空选择`);
}
function filterCaptureSidebar() {
  const search = byId('capture-sidebar-search');
  if (!search) return;
  const query = search.value.trim().toLowerCase();
  for (const id of ['devices', 'apps', 'hosts']) {
    const group = byId(id);
    for (const item of group.querySelectorAll('.facet-option')) {
      item.hidden = !item.dataset.value.toLowerCase().includes(query);
    }
    if (query && group.querySelector('.facet-option:not([hidden])')) group.parentElement.open = true;
  }
}
function renderFacets() {
  if (page !== 'capture') return;
  const group = ensureGroup(activeGroup);
  const devices = new Set(facetFilters.devices);
  const apps = new Set(facetFilters.apps);
  const hosts = new Set(facetFilters.hosts);
  for (const row of group.rows.values()) {
    const device = captureDevice(row);
    if (device) devices.add(device);
    if (!matchesFacet('devices', device)) continue;
    if (row.application) apps.add(row.application);
    if (row.host && matchesFacet('apps', row.application)) hosts.add(row.host);
  }
  const options = {devices, apps, hosts};
  for (const [id, label] of captureFacets) {
    const target = byId(id);
    if (!target) continue;
    const selected = facetFilters[id];
    renderFacetCount(id, label, selected.size);
    const values = [...options[id]].sort((left, right) => left.localeCompare(right, 'zh-CN'));
    const signature = JSON.stringify(values);
    const selection = JSON.stringify([...selected]);
    if (signature === target.dataset.signature && selection === target.dataset.selection) continue;
    target.dataset.selection = selection;
    if (signature !== target.dataset.signature) {
      const focused = target.contains(document.activeElement) && document.activeElement.closest('.facet-option')?.dataset.value;
      target.dataset.signature = signature;
      target.replaceChildren();
      if (!values.length && id === 'apps') target.append(make('span', '暂无应用程序', 'muted'));
      for (const value of values) {
        const option = make('label', '', 'facet-option');
        option.dataset.value = value;
        option.title = value;
        const check = make('input');
        check.type = 'checkbox';
        check.addEventListener('change', () => {
          const filters = facetFilters[id];
          if (check.checked) filters.add(value);
          else filters.delete(value);
          renderFacets();
          applyFilters();
        });
        option.append(make('span', value), check);
        target.append(option);
        if (focused === value) check.focus({ preventScroll: true });
      }
    }
    for (const option of target.querySelectorAll('.facet-option')) {
      option.lastElementChild.checked = selected.has(option.dataset.value);
    }
  }
  const paths = byId('paths');
  if (paths) renderFacetCount('paths', '路径', [...group.paths.values()].filter(Boolean).length);
  if (paths?.parentElement.open) renderPathTree(paths, group);
  filterCaptureSidebar();
}
function updateActions() {
  const live = page === 'capture';
  const hasSelection = selectedCount > 0;
  const checks = {
    archive: status && live && !status.incognito && ensureGroup(activeGroup).rows.size > 0,
    clear: status && live,
    'copy-url': hasSelection,
    'export-har': hasSelection && captures.getSelected().every(row => !row.incognito),
    capture: status,
    port: status,
    'copy-proxy': status,
    'system-proxy': status && (status.running || status.system_proxy_pending || status.system_proxy),
    'restore-proxy': status?.system_proxy_pending || status?.system_proxy,
    'history-delete': page === 'history' && hasSelection && !history.deleting,
    'history-delete-date': page === 'history' && !history.deleting,
    'history-delete-dates': page === 'history' && history.selected.size > 0 && !history.deleting,
    'history-prev': page === 'history' && !history.loading && history.offset > 0,
    'history-next': page === 'history' && !history.loading && history.hasMore,
    'new-request': status, 'new-raw': status, 'new-websocket': status, 'new-grpc': status,
    protobuf: status, 'new-group': status, 'import-clipboard': status, 'import-har': status,
  };
  for (const [name, enabled] of Object.entries(checks)) {
    for (const action of document.querySelectorAll(`[data-action="${name}"]`)) action.disabled = !enabled;
  }
  saveModeButton.disabled = !status?.port;
  byId('history-retention').disabled = !status || history.deleting;
  byId('status-count').hidden = page === 'rules';
  const evictions = byId('capture-evictions');
  evictions.hidden = page !== 'capture' || !status?.capture_evictions;
  if (!evictions.hidden) evictions.textContent = `实时缓冲区已满，已移出 ${status.capture_evictions} 条记录`;
  syncNativeMenu();
}
function renderProxy() {
  captures.setRunning(status.running);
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
  const [, label, description] = archiveModes.find(([mode]) => mode === captureMode());
  saveModeButton.querySelector('span').textContent = label;
  saveModeButton.title = description;
  byId('history-retention').value = String(status.retention_days);
  updateActions();
}
function loadHistory(offset = 0) {
  if (page !== 'history') return;
  clearTimeout(historyTimer);
  if (history.offset !== offset) captures.clearSelection();
  history.offset = offset;
  storeHistoryTab();
  history.loading = true;
  history.hasMore = false;
  byId('history-page').textContent = '正在读取归档…';
  updateActions();
  send({
    type: 'history', request: ++history.request, date: history.date, offset, query: '',
    conditions: captureConditions(true),
    quick: { protocol: quick.protocol ?? '', version: quick.version ?? '', content_type: quick.content ?? '', status: Number(quick.status?.[0] ?? 0) },
  });
}
function receiveHistory(message) {
  if (page !== 'history' || message.request !== history.request) return;
  history.loading = false;
  byId('history-page').textContent = `第 ${Math.floor(history.offset / 100) + 1} 页`;
  if (message.error) { updateActions(); return report(message.error, true); }
  history.days = message.days;
  const dates = new Set(message.days.map(day => day.date));
  for (const selected of history.selected) if (!dates.has(selected)) history.selected.delete(selected);
  history.hasMore = message.has_more;
  installRows(message.rows);
  if (message.rows.length === 0 && history.offset > 0) return loadHistory(Math.max(0, history.offset - 100));
  renderSidebar();
}
function prepareHistoryDeletion(target) {
  if (page !== 'history' || history.deleting) return;
  history.deleting = true;
  updateActions();
  send({ type: 'prepare_history_delete', ...target });
}
function confirmHistoryDeletion(message) {
  if (page !== 'history' || !message.count) {
    send({ type: 'confirm_history_delete', token: message.token, accepted: false });
    history.deleting = false;
    updateActions();
    if (!message.count) report('没有可删除的历史记录');
    return;
  }
  const scope = message.dates.length ? `（${message.dates.join('、')}）` : '';
  const extra = message.active ? ' 列表中仍打开的匹配记录也会被移除。' : '';
  const modal = byId('shell-dialog');
  dialog('删除历史记录', make('p', `确定删除 ${message.count} 条历史记录${scope}？${extra}`), () => {}, '删除', {danger: true});
  modal.addEventListener('close', () => {
    const accepted = modal.returnValue === 'confirm';
    send({ type: 'confirm_history_delete', token: message.token, accepted });
    if (!accepted) { history.deleting = false; updateActions(); }
  }, { once: true });
}
function showWorkbenchPanel(root) {
  records.unmount(root);
  if (inspectorVisible) setInspector(false);
  byId('traffic').hidden = true;
  byId('workspace-page').replaceChildren(root);
  byId('workspace-page').hidden = false;
  renderTabs();
}
function navigate(next, reset = false, discardRuleDraft = false) {
  const showingCollectionRequest = next === 'collections' && byId('workspace-page').querySelector('.composer-workspace');
  if (page === next && !reset && !showingCollectionRequest) return;
  if (page === next && next === 'capture' && !byId('traffic').hidden) return;
  const ruleView = [...ruleViews].find(view => view.target === byId('workspace-page'));
  if (!discardRuleDraft && !byId('workspace-page').hidden && (ruleView?.dirty || ruleView?.busy)) {
    withRuleConfirmation(ruleView, () => navigate(next, reset, true));
    return;
  }
  if (ruleView) ruleViews.delete(ruleView);
  closeRuleTreeMenu?.();
  closeSelectMenu();
  records.unmount();
  rememberGroup();
  if (page === 'history' && history.tabs.has(history.date)) storeHistoryTab();
  page = next;
  if (page === 'history' && !history.tabs.has(history.date)) history.tabs.set(history.date, {});
  captures.clearSelection();
  captures.setMode(page === 'history', page === 'history' && history.date === null);
  if (inspectorVisible) setInspector(false);
  const traffic = page === 'capture' || page === 'history';
  byId('traffic').hidden = !traffic;
  byId('workspace-page').hidden = traffic;
  byId('history-pagination').hidden = page !== 'history';
  for (const item of document.querySelectorAll('#rail [data-page]')) item.setAttribute('aria-pressed', item.dataset.page === page);
  updateSidebarVisibility();
  renderSidebar();
  if (page === 'capture') installCaptureGroup();
  else if (page === 'history') { restoreHistoryTab(); installRows([]); }
  else { renderWorkspace(page); }
  renderTabs();
  applyFilters();
  if (page === 'history') loadHistory(history.tabs.get(history.date)?.offset);
  updateActions();
}
function captureSettings(mode = captureMode()) {
  const list = make('div', '', 'preference-list');
  const fields = [
    ['抓包保存', selectOptions(archiveModes, mode)],
    ['实时列表上限', selectOptions(captureLimits.map(value => [value, `${value} 条`]), status?.live_capture_limit ?? 1500)],
    ['自动归档间隔', selectOptions(captureIntervals.map(value => [value, `${value} 秒`]), status?.archive_interval ?? 10)],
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
function openRepeat(rows) {
  const fields = make('div', '', 'workspace-editor');
  const number = (label, initial, max) => {
    const input = networkInput(fields, label, initial, 'number');
    input.min = initial;
    input.max = max;
    input.step = 1;
    input.required = true;
    return input;
  };
  const count = number('每条请求的发送次数', 1, Math.floor(100 / rows.length));
  const delay = number('开始延迟（毫秒）', 0, 60_000);
  const interval = number('请求间隔（毫秒）', 0, 60_000);
  dialog(`重放所选的 ${rows.length} 条请求`, fields, () => {
    if (![count, delay, interval].every(input => input.reportValidity())) return false;
    send({type: 'repeat_captures', ids: rows.map(row => row.id), count: count.valueAsNumber, delay: delay.valueAsNumber, interval: interval.valueAsNumber});
  }, '开始重放');
}

function selectedAction(action, rows = captures.getSelected()) {
  if (action === 'view-url' && rows[0]) {
    const content = make('div', '', 'workspace-editor');
    const url = ruleArea(content, '完整 URL', rows[0].url, 4);
    url.readOnly = true;
    return dialog('查看 URL', content, () => copyText(url.value), '复制 URL');
  }
  if (action === 'copy_curl' && rows.length) return send({ type: 'copy_curl', row: rows[0] });
  if (action === 'repeat' && rows.length) return openRepeat(rows);
  if (action === 'hide' && page === 'capture' && rows.length) return send({ type: 'hide_captures', group: activeGroup, ids: rows.map(row => row.id) });
  if (action === 'copy-url') return copyText(rows.map(row => row.url).join('\n'));
  if (action === 'export_har' || action === 'export-har') {
    if (rows.length && rows.every(row => !row.incognito)) send({ type: 'export_har', ids: rows.map(row => row.id) });
    return;
  }
  if (action === 'bookmark' || action === 'add_compare') {
    const eligible = rows.filter(row => !row.incognito);
    if (!eligible.length) return;
    send({ type: 'save_records', kind: action === 'bookmark' ? 'bookmark' : 'compare_pool', ids: eligible.map(row => row.id) });
    return;
  }
  if (action === 'compare') {
    const ids = rows.filter(row => !row.incognito).map(row => row.id);
    if (rows.length !== 2 || ids.length !== 2) return;
    send({ type: 'save_records', kind: 'compare_now', ids });
    return library.open(true);
  }
  if (['create-file-rule', 'add-rewrite', 'add-breakpoint', 'add-script'].includes(action))
    return openCaptureRule(action, rows[0]);
  if (action === 'add-mirror' || action === 'add-gateway')
    return openTool(action.slice(4), null, rows[0]);
  if (action === 'clipboard_error') return report('无法访问剪贴板', true);
  if (action === 'edit_resend') return records.open({ row: rows[0] });
  return openTool(action, null, rows);
}

function action(name, value, target, event) {
  switch (name) {
    case 'page': return navigate(value, value === 'capture');
    case 'tools': return navigate('tools');
    case 'dismiss-error': return report('', true);
    case 'dismiss-notice': return report('');
    case 'sidebar': sidebarVisible = !sidebarVisible; return updateSidebarVisibility();
    case 'inspector': return setInspector(!inspectorVisible);
    case 'connection': return settings.open();
    case 'port': return settings.openPort();
    case 'copy-proxy': return copyText(status && `${status.host}:${status.port}`);
    case 'capture': if (status) send({ type: 'capture', running: !status.running }); return;
    case 'cancel-repeat': return send({type: 'cancel_repeat'});
    case 'system-proxy': if (status) send({ type: 'system_proxy', enabled: !status.system_proxy && !status.system_proxy_pending }); return;
    case 'proxy-preference': return settings.togglePreference(value);
    case 'restore-proxy': return send({ type: 'system_proxy', enabled: false });
    case 'archive': return send({ type: 'archive' });
    case 'clear':
      if (status && page === 'capture' && !document.querySelector('dialog[open]')) {
        send({ type: 'clear', group: activeGroup });
      }
      return;
    case 'clear-group': return send({ type: 'clear', group: value });
    case 'rename-group': return renameGroup(value);
    case 'archive-mode': case 'capture-settings': return captureSettings();
    case 'quick':
      if (value) quick[target.dataset.filter] = quick[target.dataset.filter] === value ? '' : value;
      else for (const key of Object.keys(quick)) delete quick[key];
      renderQuickFilters();
      return applyFilters();
    case 'conditions':
      byId('conditions').hidden = !byId('conditions').hidden;
      target.setAttribute('aria-pressed', !byId('conditions').hidden);
      return;
    case 'path-request': return captures.openRequest(value);
    case 'clear-facet':
      (value === 'paths' ? ensureGroup(activeGroup).paths : facetFilters[value]).clear();
      target.parentElement.querySelector('summary').focus();
      renderFacets();
      return applyFilters();
    case 'new-group': return newGroup();
    case 'export-group-har': return selectedAction('export-har', [...ensureGroup(value).rows.values()].filter(row => !row.incognito));
    case 'group': navigate('capture', true); return selectGroup(value);
    case 'close-group':
      if (value === activeGroup) { closingGroup = value; selectGroup('default'); return; }
      groups.delete(value);
      persistGroups();
      send({ type: 'close_group', group: value });
      return renderTabs();
    case 'history-date': return selectHistoryDate(value, event);
    case 'history-tab': return selectHistoryDate(value || undefined);
    case 'close-history-tab': return closeHistoryTab(value || null);
    case 'history-refresh': return loadHistory(history.offset);
    case 'history-prev': return loadHistory(Math.max(0, history.offset - 100));
    case 'history-next': return loadHistory(history.offset + 100);
    case 'history-delete-date': return prepareHistoryDeletion({ dates: [value] });
    case 'history-delete-dates': return prepareHistoryDeletion({ dates: [...history.selected] });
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
    case 'theme-color': return setThemePreference('color', value);
    case 'theme-appearance': return setThemePreference('appearance', value);
    case 'capture-mode': if (status) return changeSave(value); return;
    case 'capture-limit': if (status) return changeSave(captureMode(), Number(value)); return;
    case 'capture-interval':
      if (status?.auto_save_captures && !status.incognito) return changeSave('automatic', status.live_capture_limit, Number(value));
      return;
    case 'certificate': return certificates.open(value === 'details' ? 'details' : 'local');
    case 'certificate-device': return certificates.open(value);
    case 'export-ca': return certificates.open('exports');
    case 'certificate-action': return certificates.export(value);
    case 'about': return dialog('关于 recho', byId('about-content').content.cloneNode(true));
    case 'compare': return selectedAction(name, []);
    case 'bookmarks': case 'library': return library.open(false, value);
    case 'copy-url': case 'export-har': return selectedAction(name);
    case 'import-har': return send({ type: 'import_har' });
    case 'new-request': return records.open();
    case 'new-raw': return records.open({ kind: 'raw' });
    case 'new-websocket': return records.open({ kind: 'websocket' });
    case 'new-grpc': return records.open({ kind: 'grpc' });
    case 'protobuf': return records.openProto();
    case 'import-clipboard': return send({ type: 'clipboard_read' });
    case 'save-tab': return saveActiveRule() || records.saveActive?.();
    case 'close-tab': {
      const modal = document.activeElement?.closest('dialog[open]') ?? document.querySelector('dialog[open]');
      if (modal) return requestDialogClose(modal);
      if (records.closeActive?.()) return;
      if (page === 'history') return closeHistoryTab();
      if (page === 'capture' && activeGroup !== 'default') return action('close-group', activeGroup);
      return;
    }
    case 'exit': return closeWindow();
    case 'window-minimize': return send({ type: 'window_minimize' });
    case 'window-maximize': return send({ type: 'window_maximize' });
    default: return openTool(name, target?.textContent.trim());
  }
}

async function closeWindow() {
  if (closePending) return;
  closePending = true;
  try {
    await records.flushPending?.();
    rememberGroup();
    persistGroups(true);
    send({ type: 'window_close' });
  } catch (error) {
    closePending = false;
    report(error.message || String(error), true);
  }
}

function importClipboard(message) {
  function importText(text) {
    let value;
    try { value = JSON.parse(text.trim()); } catch { /* cURL and invalid JSON are handled by the request importer. */ }
    if (value?.format === 'recho-collection' || typeof value?.info?.schema === 'string') collections.importCollection(text);
    else records.importText(text);
  }
  if (message.text?.trim()) return importText(message.text);
  const panel = make('div', '', 'workspace-editor');
  if (message.error) panel.append(make('p', message.error, 'workspace-error'));
  const input = make('textarea');
  input.rows = 8;
  input.placeholder = '粘贴 cURL、请求 JSON 或集合 JSON';
  input.setAttribute('aria-label', '请求文本');
  panel.append(input);
  dialog('从剪贴板导入', panel, () => {
    if (!input.value.trim()) return false;
    const text = input.value;
    byId('shell-dialog').addEventListener('close', () => importText(text), { once: true });
  }, '导入');
}

document.addEventListener('pointerdown', event => {
  if (!event.target.closest('#window-drag')) closeMenus(event.target);
  if (!saveModeMenu.hidden && !captureSave.contains(event.target)) closeCaptureSaveMenu();
  if (!captureTabMenu.contains(event.target)) closeCaptureTabMenu();
}, true);
document.addEventListener('click', event => {
  const detailsMenu = event.target.closest('details[open] > .menu-items');
  if (detailsMenu && event.target.closest('button')) detailsMenu.parentElement.open = false;
  const control = event.target.closest('[data-action],[data-page]');
  if (captureTabMenu.contains(control)) closeCaptureTabMenu(true);
  if (control?.dataset.page) navigate(control.dataset.page, control.dataset.page === 'capture');
  else if (control?.dataset.action) action(control.dataset.action, control.dataset.value, control, event);
  closeMenus(event.target);
  const choseCaptureSetting = saveModeMenu.contains(control);
  if (!saveModeMenu.hidden && (choseCaptureSetting || !captureSave.contains(event.target))) {
    closeCaptureSaveMenu(choseCaptureSetting);
  }
});
byId('window-drag').addEventListener('mousedown', event => {
  if (event.button !== 0 || event.detail !== 1) return;
  if (document.querySelector(openDetailsMenus)) closeMenus();
  else send({ type: 'window_drag' });
});
byId('window-drag').addEventListener('dblclick', () => action('window-maximize'));
{
  const grip = byId('window-resize');
  let drag;
  function resizeWindow(width, height) {
    send({ type: 'window_resize', width: Math.max(0, Math.round(width)), height: Math.max(0, Math.round(height)) });
  }
  grip.addEventListener('pointerdown', event => {
    if (!event.isPrimary || event.button !== 0) return;
    if (!byId('window-drag').hidden) {
      send({ type: 'window_drag_resize' });
      return;
    }
    grip.setPointerCapture(event.pointerId);
    drag = { pointer: event.pointerId, x: event.screenX, y: event.screenY, width: innerWidth, height: innerHeight };
  });
  grip.addEventListener('pointermove', event => {
    if (drag?.pointer === event.pointerId) {
      resizeWindow(drag.width + event.screenX - drag.x, drag.height + event.screenY - drag.y);
    }
  });
  grip.addEventListener('lostpointercapture', () => { drag = undefined; });
  grip.addEventListener('keydown', event => {
    const delta = { ArrowLeft: [-16, 0], ArrowRight: [16, 0], ArrowUp: [0, -16], ArrowDown: [0, 16] }[event.key];
    if (!delta) return;
    event.preventDefault();
    resizeWindow(innerWidth + delta[0], innerHeight + delta[1]);
  });
}
document.addEventListener('keydown', event => {
  if (event.key === 'Escape') {
    const menuOpen = document.querySelector(openDetailsMenus) || !saveModeMenu.hidden;
    closeMenus();
    if (!saveModeMenu.hidden) closeCaptureSaveMenu(true);
    if (!event.defaultPrevented && !menuOpen && !document.querySelector('dialog[open]') && closeInspector()) {
      event.preventDefault();
    }
  }
  if (event.code === 'KeyJ' && event.altKey && !event.metaKey && !event.ctrlKey && !event.shiftKey
      && !event.repeat && !document.querySelector('dialog[open]')) {
    event.preventDefault();
    openTool('network_condition');
    return;
  }
  if (event.key === 'Delete' && page === 'history' && event.target.closest('#capture-grid') && selectedCount > 0) {
    event.preventDefault();
    prepareHistoryDeletion({ ids: captures.getSelected().map(row => row.id) });
  }
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && event.target.closest('#history-dates') && !history.deleting) {
    event.preventDefault();
    history.selected = new Set(history.days.map(day => day.date));
    history.anchor ??= history.days[0]?.date ?? null;
    renderHistoryDateSelection();
  }
  const shortcutPage = { F1: 'capture', F2: 'collections', F3: 'environments', F4: 'history' }[event.key];
  if (shortcutPage && !event.ctrlKey && !event.metaKey && !event.altKey) { event.preventDefault(); navigate(shortcutPage, shortcutPage === 'capture'); }
  if ((!event.ctrlKey && !event.metaKey) || event.altKey || event.repeat) return;
  const key = event.key.toLowerCase();
  const editing = event.target.closest('input,textarea,select,[contenteditable="true"]');
  const shortcut = { n: 'new-request', t: 'new-request', o: 'import-har', g: 'capture', s: 'save-tab', w: 'close-tab', q: 'exit' }[key];
  const clearShortcut = key === 'r' && event.shiftKey || key === 'x' && event.ctrlKey && !editing;
  if (clearShortcut && page === 'capture' && status && !document.querySelector('dialog[open]')) { event.preventDefault(); action('clear'); }
  else if (shortcut && (status || key === 'q') && (!event.metaKey || key === 'n')) {
    event.preventDefault();
    action(shortcut);
  }
});
byId('conditions').addEventListener('input', () => applyFilters());
saveModeButton.addEventListener('click', () => {
  if (saveModeMenu.hidden) openCaptureSaveMenu();
  else closeCaptureSaveMenu();
});
captureSave.addEventListener('focusout', event => {
  if (event.relatedTarget && !captureSave.contains(event.relatedTarget)) closeCaptureSaveMenu();
});
byId('history-retention').addEventListener('change', event => {
  const previous = status.retention_days;
  const days = Number(event.target.value);
  event.target.value = String(previous);
  const save = () => send({ type: 'history_retention', previous, days });
  if (days && (!previous || days < previous)) {
    dialog('缩短历史保留时间', make('p', `超过 ${days} 天的历史记录将被删除。`), save, '保存');
  } else save();
});

window.rechoReceive = message => {
  settings.receive(message);
  certificates.receive(message);
  mcp.receive(message);
  switch (message.type) {
    case 'menu_action': return action(message.name, message.value ?? undefined);
    case 'window_close_requested': return closeWindow();
    case 'close_failed': closePending = false; return report(message.message, true);
    case 'clipboard_read': return importClipboard(message);
    case 'window_maximized': {
      byId('window-resize').hidden = message.maximized;
      const control = document.querySelector('[data-action="window-maximize"]');
      control.title = message.maximized ? '还原' : '最大化';
      control.setAttribute('aria-label', control.title);
      control.querySelector('i').textContent = message.maximized ? '\ue3e0' : '\ue3c6';
      return;
    }
    case 'pending_breakpoints': {
      const badge = byId('pending-breakpoints');
      badge.hidden = !message.entries?.length;
      badge.textContent = `断点 ${message.entries?.length ?? 0}`;
      return receiveWorkspace(message);
    }
    case 'status': {
      const listChanged = JSON.stringify(status?.enabled_list_filters) !== JSON.stringify(message.enabled_list_filters);
      const historyChanged = status?.history_expiration_revision !== message.history_expiration_revision;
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
          captures.clearSelection();
          installCaptureGroup();
          renderFacets();
          applyFilters();
        }
        renderTabs();
      }
      if (page === 'capture' && listChanged) { renderQuickFilters(); applyFilters(false); }
      if (page === 'history' && historyChanged) loadHistory(history.offset);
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
    case 'detail': case 'protocol_messages': detail.receive(message); break;
    case 'clipboard_written':
      report(message.error ? `无法访问剪贴板：${message.error}` : '已复制', Boolean(message.error));
      break;
    case 'request_draft': case 'request_result': case 'request_progress': case 'record_workspace': case 'composer_changed': case 'composer_socket': records.receive(message); break;
    case 'collection': collections.receive(message); break;
    case 'library': case 'library_changed': library.receive(message); break;
    case 'history': receiveHistory(message); break;
    case 'history_delete_plan': confirmHistoryDeletion(message); break;
    case 'history_deleted':
      history.deleting = false;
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
    case 'repeat_state': document.querySelector('[data-action="cancel-repeat"]').hidden = !message.running; break;
    case 'har_imported': {
      ensureGroup(message.group).name = message.name;
      navigate('capture');
      selectGroup(message.group);
      report(`已导入 ${message.count} 条记录`);
      break;
    }
    case 'certificate': break;
    case 'error':
      if (message.request == null) {
        history.deleting = false;
        updateActions();
        requestedGroup = undefined;
        closingGroup = undefined;
        report(message.message, true);
      } else detail.receive(message);
      break;
    default: receiveWorkspace(message);
  }
};
renderMenus();
for (const control of document.querySelectorAll('button[title]:not([aria-label])')) {
  if (!control.textContent.trim() || control.firstElementChild?.tagName === 'I' && control.children.length === 1)
    control.setAttribute('aria-label', control.title);
}
renderSidebar();
renderTabs();
renderWorkbenchTabs();
renderQuickFilters();
restoreConditions();
setInspector(false);
applyTheme();
updateActions();
send({ type: 'ready' });
records.prepare();
library.refresh();
