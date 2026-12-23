const isMac = /^Mac/.test(navigator.platform);
const shortcutLabel = key => (isMac ? '⌘' : 'Ctrl+') + key;
function updateClearTitle() {
  document.querySelector('.capture-toolbar [data-action="clear"]').title =
    t('清空捕获 (') + (isMac ? '⇧⌘R' : 'Ctrl+Shift+R') + ')';
}
let currentDocument;
const byId = id => (id === 'workspace-page' && currentDocument) || document.getElementById(id);
const pageNames = t.table(() => ({ capture: t('工作区'), collections: t('集合'), environments: t('环境变量'), history: t('全部历史'), rules: t('规则'), settings: t('设置') }));
const quickGroups = t.table(() => ([
  ['protocol', ['HTTP', 'HTTPS', 'WebSocket', 'SSE']],
  ['version', ['HTTP1', 'HTTP2', 'HTTP3']],
  ['content', [['json', 'JSON'], ['xml', 'XML'], ['text/plain', t('文本')], ['html', 'HTML'], ['javascript', 'JS'], ['image/', t('图片')], ['video/', t('媒体')], ['binary', t('二进制')]]],
  ['status', ['1xx', '2xx', '3xx', '4xx', '5xx']],
]));
const saveModeButton = byId('save-mode');
const liveLimit = byId('live-limit');
const saveInterval = byId('save-interval');
const historyRetention = byId('history-retention');
for (const limit of captureLimits) liveLimit.add(new Option(limit + t(' 条'), limit));
for (const seconds of captureIntervals) saveInterval.add(new Option(seconds + t(' 秒'), seconds));
const quick = {};
const groups = new Map([['default', { name: t('调试'), rows: new Map(), paths: new Map() }]]);
const history = { request: 0, date: null, offset: 0, days: [], hasMore: false, loading: false, deleting: false, tabs: new Map(), selected: new Set(), anchor: null };
let page = 'capture';
let status;
let activeGroup = 'default';
let selectedCount = 0;
let protectedCaptures = new Set();
const captureFacets = t.table(() => ([['devices', t('设备')], ['apps', t('应用程序')], ['hosts', t('域名')]]));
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
let groupsLoaded = false;
let persistTimer;
let closePending = false;

function send(message) {
  window.ipc.postMessage(JSON.stringify(message));
}
function make(tag, text, className) {
  const element = document.createElement(tag);
  if (typeof text === 'function') {
    const node = document.createTextNode('');
    element.append(node);
    bindLabel(element, node, text);
  } else if (text) element.textContent = text;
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
bindAttribute(captureTabMenu, 'aria-label', () => t('标签操作'));
document.body.append(captureTabMenu);
let captureTabMenuAnchor;

function closeCaptureTabMenu(restoreFocus = false) {
  captureTabMenu.hidden = true;
  if (restoreFocus && captureTabMenuAnchor?.isConnected) captureTabMenuAnchor.focus();
  captureTabMenuAnchor = null;
}

function openCaptureTabMenu(tab, x, y) {
  const key = tab.dataset.value;
  const [kind, id] = readTab(key);
  const target = 1 - tabs.groupOf(key);
  const move = button(target === 1 ? t('移到右侧') : t('移到左侧'), 'move-workbench-tab', key);
  move.disabled = !tabs.canMove(key, target);
  const items = [move];
  if (kind === 'capture') {
    const rename = button(t('重命名标签'), 'rename-group', id);
    rename.disabled = key === defaultTab;
    const clear = button(t('清空捕获'), 'clear-group', id);
    const exportHar = button(t('导出此会话 HAR'), 'export-group-har', id);
    clear.disabled = !status;
    exportHar.disabled = ![...ensureGroup(id).rows.values()].some(row => !row.incognito);
    items.push(rename, exportHar, clear);
  }
  for (const item of items) item.setAttribute('role', 'menuitem');
  captureTabMenuAnchor = tab;
  captureTabMenu.replaceChildren(...items);
  captureTabMenu.hidden = false;
  captureTabMenu.style.left = `${Math.max(4, Math.min(x, innerWidth - captureTabMenu.offsetWidth - 4))}px`;
  captureTabMenu.style.top = `${Math.max(4, Math.min(y, innerHeight - captureTabMenu.offsetHeight - 4))}px`;
  captureTabMenu.querySelector('button:enabled')?.focus({ preventScroll: true });
}
captureTabMenu.addEventListener('keydown', event => {
  if (event.key === 'Escape' || event.key === 'Tab') {
    closeCaptureTabMenu(true);
    if (event.key === 'Escape') event.preventDefault();
  } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
    event.preventDefault();
    const choices = [...captureTabMenu.querySelectorAll('button:enabled')];
    const offset = event.key === 'ArrowUp' ? -1 : 1;
    if (choices.length) choices[(choices.indexOf(document.activeElement) + offset + choices.length) % choices.length].focus();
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
for (const type of ['dragover', 'drop']) {
  document.addEventListener(type, event => {
    if (event.dataTransfer && Array.from(event.dataTransfer.types).includes('Files') &&
        !event.target.closest('.collection-import-drop')) {
      event.preventDefault();
      event.dataTransfer.dropEffect = 'none';
    }
  });
}
function dialog(title, content, confirm, label = t('确定'), {danger = false, primary = false} = {}) {
  const modal = byId('shell-dialog');
  if (modal.open) modal.close();
  byId('shell-dialog-title').textContent = title;
  byId('shell-dialog-content').replaceChildren(content);
  const submit = byId('shell-confirm');
  const dismiss = modal.querySelector('footer [data-dialog-close]');
  submit.hidden = !confirm;
  submit.textContent = label;
  submit.classList.toggle('button-danger', danger);
  submit.classList.toggle('button-primary', primary);
  submit.disabled = false;
  for (const control of modal.querySelectorAll('[data-dialog-close]')) control.disabled = false;
  dismiss.textContent = confirm ? t('取消') : t('关闭');
  modal.returnValue = '';
  confirmDialog = confirm;
  modal.showModal();
  if (danger) dismiss.focus();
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
  bindAttribute(resizeHandle, 'aria-label', () => t('调整弹窗大小'));
  bindAttribute(resizeHandle, 'title', () => t('拖动或用方向键调整弹窗大小'));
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
    byId('status-count').textContent = t`共 ${visible} 项 · 已选择 ${count}`;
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
const settings = initializeSettings({
  send, openCertificates: () => certificates.open(), openPage: () => navigate('settings'),
  saveTheme: setThemePreference, installUpdate: () => closeWindow(false, true),
});
const records = initializeRecords({ send, dialog, openTab: openComposerTab });
const library = initializeLibrary();
const collections = initializeCollections();
const presets = initializePresets({ send, getConditions: () => captureConditions(true), applyConditions, dialog, report, copyText });
const theme = { ...savedTheme };
let menuState;
function syncNativeMenu() {
  if (!byId('window-bar').hidden) return;
  const modal = document.querySelector('dialog[open]');
  const workspace = byId('workspace-page');
  const composer = !workspace.hidden && workspace.querySelector('.composer-workspace');
  const rules = (modal || (!workspace.hidden && workspace))?.querySelector?.('.rule-workspace-editor');
  const state = {
    ready: Boolean(status), running: Boolean(status?.running), proxy: Boolean(status?.system_proxy),
    proxy_pending: Boolean(status?.system_proxy_pending), preferences: status?.proxy_preferences ?? null,
    selected: selectedCount > 0,
    clear: Boolean(status && selectedTab()?.startsWith('capture:') && !modal),
    save: Boolean(rules?.ruleSave || composer),
    close: Boolean(modal || selectedTab() !== defaultTab),
    sidebar: navigationDivider.hidden ? sidebarVisible : !byId('navigation-sidebar').hidden, theme,
  };
  const signature = JSON.stringify(state);
  if (signature !== menuState) {
    menuState = signature;
    send({ type: 'menu_state', state });
  }
}
const nativeMenuObserver = new MutationObserver(syncNativeMenu);
if (byId('window-bar').hidden) {
  nativeMenuObserver.observe(byId('workspace-layout'), { childList: true, subtree: true, attributes: true, attributeFilter: ['hidden'] });
  for (const modal of document.querySelectorAll('dialog')) nativeMenuObserver.observe(modal, { attributes: true, attributeFilter: ['open'] });
}
function applyTheme() {
  settings.setTheme(theme);
}
function setThemePreference(key, value) {
  theme[key] = value;
  applyTheme();
  send({ type: 'theme', theme });
  if (key === 'language' && changeLanguage(value)) refreshLanguage();
  syncNativeMenu();
}

function refreshLanguage() {
  settings.renderStatus();
  settings.renderUpdate();
  updateClearTitle();
  for (const option of liveLimit.options) option.text = option.value + t(' 条');
  for (const option of saveInterval.options) option.text = option.value + t(' 秒');
  groups.get('default').name = t('调试');
  records.refreshLanguage();
  for (const entry of builtInScriptTemplates) {
    const tab = navigationDocuments.get('templates:' + entry.id);
    if (tab) tab.title = entry.name;
  }
  for (const view of ruleViews) {
    if (view.part === 'templates' && !view.templateDraft && !view.dirty &&
        (view.navigation || view.selected?.startsWith('builtin-'))) drawScriptTemplates(view);
  }
  currentTabsSignature = null;
  drawWorkbenchTabs();
  renderMenus();
  renderQuickFilters();
  updateSidebarVisibility();
  updatePaneToggle('detail-toggle', t('详情面板'), inspectorVisible);
  const navigation = byId('navigation-sidebar');
  if (navigation.dataset.kind) updatePaneToggle('navigation-toggle', navigationEntries[navigation.dataset.kind][0], !navigation.hidden);
  const sidebar = byId('sidebar');
  const search = byId('capture-sidebar-search')?.value;
  const expanded = [...sidebar.querySelectorAll('details')].map(section => section.open);
  const scroll = sidebar.scrollTop;
  renderSidebar();
  sidebar.querySelectorAll('details').forEach((section, i) => section.open = expanded[i]);
  if (search) {
    byId('capture-sidebar-search').value = search;
    filterCaptureSidebar();
  }
  sidebar.scrollTop = scroll;
  restoreConditions(captureConditions());
  presets.refreshSelection();
  if (page === 'history') byId('history-page').textContent = history.loading
    ? t('正在读取历史记录…') : t`第 ${Math.floor(history.offset / 100) + 1} 页`;
  detail.refreshLanguage();
  captures.refreshLanguage();
  secondaryTraffic?.refreshLanguage();
  if (status) renderProxy();
  else updateActions();
}

function updatePaneToggle(id, label, expanded) {
  const toggle = byId(id);
  toggle.title = `${expanded ? t('收起') : t('展开')}${label}`;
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
  updatePaneToggle('detail-toggle', t('详情面板'), visible);
  if (visible) detail.setVisible(true);
  if (restoreFocus) byId('capture-grid').focus({ preventScroll: true });
}
function closeInspector() {
  if (!inspectorVisible) return false;
  setInspector(false);
  return true;
}
function resizeWith(separator, current, apply, direction, axis = () => 'x') {
  separator.addEventListener('pointerdown', event => {
    if (event.button !== 0 || !event.isPrimary) return;
    event.preventDefault();
    separator.setPointerCapture(event.pointerId);
    let initial = current();
    const coordinate = axis() === 'y' ? 'clientY' : 'clientX';
    let start = event[coordinate];
    let last = start;
    const move = next => {
      const position = next[coordinate];
      if (next.pointerId !== event.pointerId || position === last) return;
      last = position;
      const size = apply(initial + direction * (position - start));
      if (size !== undefined) {
        // A clamped splitter can move immediately when the pointer reverses.
        initial = size;
        start = position;
      }
    };
    separator.addEventListener('pointermove', move);
    separator.addEventListener('pointerup', move);
    separator.addEventListener('lostpointercapture', () => {
      separator.removeEventListener('pointermove', move);
      separator.removeEventListener('pointerup', move);
    }, { once: true });
  });
  separator.addEventListener('keydown', event => {
    const [before, after] = axis() === 'y' ? ['ArrowUp', 'ArrowDown'] : ['ArrowLeft', 'ArrowRight'];
    if (event.key !== before && event.key !== after) return;
    event.preventDefault();
    apply(current() + direction * (event.key === before ? -12 : 12));
  });
}
resizeWith(byId('sidebar-divider').querySelector('.pane-resize'), () => byId('sidebar').clientWidth,
  width => document.documentElement.style.setProperty('--sidebar-width', `${Math.max(180, Math.min(400, width))}px`), 1);
const detailResize = byId('detail-divider').querySelector('.pane-resize');
const detailPosition = {single: 'right', split: 'bottom'};
const detailDock = initializeDetailDock({
  resizeWith,
  isVisible: () => inspectorVisible,
  close: closeInspector,
  fitColumns: () => captures.fitColumns(),
  onPositionChange: setDetailPosition,
});
function setDetailPosition(position) {
  detailPosition[tabs.groups.length === 2 ? 'split' : 'single'] = position;
  detailDock.setPosition(position);
  secondaryTraffic?.setDetailPosition(position);
}
function updateSidebarVisibility() {
  byId('workbench').classList.toggle('sidebar-collapsed', !sidebarVisible);
  updatePaneToggle('sidebar-toggle', t('侧边栏'), sidebarVisible);
  for (const control of document.querySelectorAll('[data-action="sidebar"]:not(#sidebar-toggle)')) control.setAttribute('aria-pressed', sidebarVisible);
  syncNativeMenu();
}

const newTabItems = t.table(() => ([
  ['new-request', t('新建 HTTP')], ['new-raw', t('新建 HTTP 报文')],
  ['new-websocket', t('新建 WebSocket')], ['new-grpc', t('新建 gRPC')],
  ['protobuf', t('Protobuf 规范')], ['new-group', t('新建临时捕获')],
  ['import-clipboard', t('从剪贴板导入')],
]));
const tabs = createTabLayout();
const tabPanels = new Map();
const collectionPreviews = new Set();
const collectionSidebars = [];
const trafficLayouts = new Map();
const layoutRoot = byId('workspace-layout');
const trafficRoot = byId('workspace');
const tabStores = make('div');
tabStores.hidden = true;
layoutRoot.after(tabStores);
const fallbackPage = document.getElementById('workspace-page');
const defaultTab = 'capture:default';
let visibleTraffic = defaultTab;
let secondaryTraffic;
let engineGroup;
let currentTabsSignature;
tabs.open(defaultTab);

function readTab(key) {
  const separator = key.indexOf(':');
  return [key.slice(0, separator), key.slice(separator + 1)];
}

function selectedTab() {
  return tabs.groups[tabs.focused].active;
}

function isTrafficTab(key) {
  return key?.startsWith('capture:') || key?.startsWith('history:');
}

function openWorkbenchTab(kind, id = '', preview = false) {
  const key = kind + ':' + (id ?? '');
  const openingPreview = preview && tabs.groupOf(key) < 0 && !ruleDrafts.has(navigationDocuments.get(id)?.entryId);
  if (kind !== 'composer') {
    if (openingPreview) collectionPreviews.add(key);
    else if (!preview) collectionPreviews.delete(key);
  }
  let previous;
  if (openingPreview) {
    const requestPreviews = new Set(records.entries().filter(entry => entry.preview).map(entry => 'composer:' + entry.id));
    previous = tabs.groups[tabs.focused].tabs.find(tab => collectionPreviews.has(tab) || requestPreviews.has(tab));
  }
  tabs.open(key);
  if (previous) {
    tabs.move(key, tabs.focused, previous);
    const [kind, id] = readTab(previous);
    if (kind === 'composer') return records.close(id);
    discardTab(previous);
  }
  refreshWorkbench();
}

function openComposerTab(id) {
  const entry = records.entries().find(item => item.id === id);
  if (!entry?.collectionId && byId('navigation-sidebar').dataset.kind === 'collections') showNavigation();
  openWorkbenchTab('composer', id, Boolean(entry?.preview));
}

function pinWorkbenchTab(key) {
  const [kind, id] = readTab(key);
  if (kind === 'composer') records.pin(id);
  if (collectionPreviews.delete(key)) drawWorkbenchTabs();
}

function tabTitle(key) {
  const [kind, id] = readTab(key);
  if (kind === 'capture') {
    const group = ensureGroup(id);
    return [group.name, group.rows.size];
  }
  if (kind === 'history') return [id || t('全部历史'), undefined, false, collectionPreviews.has(key), 'history'];
  if (kind === 'composer') {
    const entry = records.entries().find(entry => entry.id === id);
    return [entry?.title || t('未命名'), undefined, entry?.unsaved, entry?.preview, entry?.collectionId ? 'collections' : undefined];
  }
  if (kind === 'collection') return [collections.folder(id)?.name ?? id.split('/').at(-1), undefined, false, collectionPreviews.has(key), 'collections'];
  if (kind === 'item') {
    const document = navigationDocuments.get(id);
    const dirty = ruleDrafts.has(document?.entryId) || tabPanels.get(key)?.dataset.dirty === 'true';
    return [document?.title, undefined, dirty, collectionPreviews.has(key), document?.navigation];
  }
  if (kind === 'library') return [t('书签与对比池')];
  return [pageNames[id]];
}

function keepPanel(node, parent) {
  if (node.parentElement !== parent) parent.append(node);
}

function setCaptureTabCount(tab, count) {
  const counter = tab.querySelector('.tab-count');
  const full = String(count);
  if (counter.title === full) return;
  counter.textContent = count < 10_000 ? `(${full})` : t('(1万+)');
  counter.title = full;
  tab.setAttribute('aria-label', `${tab.dataset.title} (${full})`);
}

function showTabList() {
  const content = make('div', '', 'tab-picker');
  const filter = make('input');
  filter.type = 'search';
  filter.placeholder = t('搜索标签');
  filter.setAttribute('aria-label', filter.placeholder);
  content.append(filter);
  const requests = new Map(records.entries().map(item => [item.id, item]));
  for (const group of tabs.groups) for (const key of group.tabs) {
    const [kind, id] = readTab(key);
    const request = kind === 'composer' && requests.get(id);
    const [title, , dirty] = tabTitle(key);
    const row = make('div', '', 'workspace-toolbar');
    const label = request?.url ? [title, request.method, request.url.split(/[?#]/)[0]].join('  ') : title;
    const open = workspaceButton(label + (dirty ? ' *' : ''), () => {
      byId('shell-dialog').close();
      selectTab(key);
    });
    open.title = label;
    open.setAttribute('aria-pressed', String(group.active === key));
    row.append(open);
    if (key !== defaultTab) row.append(workspaceIconButton(t`关闭 ${title}`, '\ue5cd', () => {
      byId('shell-dialog').close();
      closeWorkbenchTab(key);
    }));
    content.append(row);
  }
  filter.addEventListener('input', () => {
    for (const row of content.querySelectorAll('.workspace-toolbar')) {
      row.hidden = !row.textContent.toLowerCase().includes(filter.value.trim().toLowerCase());
    }
  });
  dialog(t('所有标签'), content);
  filter.focus();
}

function setupTabOverflow(bar) {
  const controls = make('div', '', 'tab-scroll');
  const step = direction => bar.scrollBy({left: direction * Math.max(120, bar.clientWidth * .7)});
  const back = workspaceIconButton(() => t('向左滚动'), '\ue5cb', () => step(-1));
  const next = workspaceIconButton(() => t('向右滚动'), '\ue5cc', () => step(1));
  controls.append(back, next, workspaceIconButton(() => t('所有标签'), '\ue5cf', showTabList));
  bar.after(controls);
  function update() {
    back.disabled = bar.scrollLeft <= 0;
    next.disabled = bar.scrollLeft + bar.clientWidth >= bar.scrollWidth - 1;
  }
  bar.addEventListener('scroll', update);
  bar.addEventListener('wheel', event => {
    if (controls.hidden || event.ctrlKey || event.deltaX || !event.deltaY) return;
    event.preventDefault();
    bar.scrollLeft += event.deltaY * (event.deltaMode === 1 ? 16 : 1);
  }, {passive: false});
  bar.refreshOverflow = () => {
    controls.hidden = true;
    controls.hidden = bar.scrollWidth <= bar.clientWidth + 1;
    if (!controls.hidden) bar.querySelector('.active')?.scrollIntoView({block: 'nearest', inline: 'nearest'});
    update();
  };
  new ResizeObserver(bar.refreshOverflow).observe(bar.parentElement);
}

function drawWorkbenchTabs() {
  const signature = JSON.stringify(tabs.groups.map(({tabs: keys, active}) =>
    [active, keys.map(key => {
      const [title, , unsaved, preview] = tabTitle(key);
      return [key, title, unsaved, preview];
    })]));
  if (signature === currentTabsSignature) return;
  currentTabsSignature = signature;
  if (!captureTabMenu.hidden) closeCaptureTabMenu();
  for (const index of [0, 1]) {
    const bar = byId('workbench-tabs-' + index);
    const group = tabs.groups[index];
    const scroll = bar.scrollLeft;
    const focused = bar.contains(document.activeElement) ? document.activeElement.dataset.value : '';
    bar.replaceChildren();
    for (const key of group?.tabs ?? []) {
      const [kind, id] = readTab(key);
      const [title, count, unsaved, preview, iconKind] = tabTitle(key);
      const selected = group.active === key;
      const row = make('div', '', 'workbench-tab view-tab' + (selected ? ' active' : ''));
      row.dataset.tabId = key;
      row.toggleAttribute('data-star', !!unsaved);
      row.toggleAttribute('data-preview', preview === true);
      row.setAttribute('role', 'presentation');
      const control = button(title, 'workbench-tab', key);
      if (iconKind) control.prepend(navigationIcon(iconKind));
      control.dataset.title = title;
      control.title = title;
      if (count !== undefined) {
        const caption = make('span', '', 'tab-caption');
        caption.dataset.widthLabel = `${title} (${captureLimits.at(-1)})`;
        const label = make('span', `${title} `);
        label.append(make('span', '', 'tab-count'));
        caption.append(label);
        const pulse = make('i', '\ue1b8');
        pulse.setAttribute('aria-hidden', 'true');
        control.replaceChildren(pulse, caption);
        setCaptureTabCount(control, count);
      }
      control.setAttribute('role', 'tab');
      control.setAttribute('aria-selected', selected);
      control.setAttribute('aria-haspopup', 'menu');
      control.setAttribute('aria-controls', 'workbench-pane-' + index);
      control.tabIndex = selected ? 0 : -1;
      if (kind === 'capture') control.addEventListener('dblclick', () => renameGroup(id));
      if (preview) control.addEventListener('dblclick', () => pinWorkbenchTab(key));
      row.append(control);
      if (unsaved) control.setAttribute('aria-label', t`${title}，未保存`);
      else if (preview) control.setAttribute('aria-label', t`${title}，预览`);
      if (key !== defaultTab) {
        const close = button('', 'close-workbench-tab', key);
        close.className = 'workbench-tab-close';
        close.title = t`关闭 ${title}`;
        close.setAttribute('aria-label', close.title);
        row.append(close);
      }
      bar.append(row);
    }
    if (!bar.refreshOverflow) setupTabOverflow(bar);
    bar.scrollLeft = scroll;
    bar.refreshOverflow();
    if (focused && index === tabs.focused) {
      [...bar.querySelectorAll('[role="tab"]')].find(tab => tab.dataset.value === focused)?.focus({preventScroll: true});
    }
  }
}

function updateWorkbenchFocus() {
  for (const pane of layoutRoot.querySelectorAll('[data-pane]')) {
    pane.toggleAttribute('data-focused', Number(pane.dataset.pane) === tabs.focused);
  }
  const key = selectedTab();
  const [kind, id] = readTab(key);
  currentDocument = tabPanels.get(key);
  if (status && kind === 'capture' && id !== engineGroup) {
    engineGroup = id;
    send({type: 'capture_group', group: id});
  }
  updateActions();
  syncNavigationSelection();
}

function mountWorkspacePage(key, host, ruleOptions) {
  if (key === 'page:settings') send({type: 'history_storage', release: false});
  const [kind, id] = readTab(key);
  let panel = tabPanels.get(key);
  if (!panel) {
    panel = make('section', '', 'workbench-document');
    tabPanels.set(key, panel);
    host.append(panel);
    if (kind === 'page') {
      if (id === 'settings') settings.mount(panel);
      else if (id === 'rules' && ruleOptions) renderRules(panel, ruleOptions);
      else renderWorkspace(id, panel);
    } else if (kind === 'collection') {
      panel.disposeCollection = mountCollectionDetail(panel, id);
    } else if (kind === 'item') {
      navigationDocuments.get(id)?.mount(panel);
    }
    if (kind === 'page' && id === 'environments') {
      const sidebar = make('aside', '', 'document-sidebar collection-sidebar');
      sidebar.dataset.kind = id;
      const wrapper = make('div', '', 'document-catalog');
      panel.replaceWith(wrapper);
      wrapper.append(sidebar, panel);
      collections.render(sidebar, id);
      collections.refresh();
    }
  }
  const workspace = panel.closest('.document-catalog') ?? panel;
  keepPanel(workspace, host);
  if (kind === 'composer') records.mount(id, panel);
}

function updateCollectionSidebar(host, key, pane) {
  const [kind, id] = readTab(key ?? '');
  const request = kind === 'composer' ? records.entries().find(entry => entry.id === id)?.collectionId : '';
  const visible = Boolean(request) || kind === 'collection' || kind === 'page' && id === 'collections';
  host.toggleAttribute('data-collection', visible);
  let sidebar = collectionSidebars[pane];
  if (!visible) {
    if (sidebar) sidebar.hidden = true;
    return;
  }
  if (!sidebar) {
    sidebar = make('aside', '', 'document-sidebar collection-sidebar');
    sidebar.dataset.kind = 'collections';
    bindAttribute(sidebar, 'aria-label', () => t('集合目录'));
    host.prepend(sidebar);
    collectionSidebars[pane] = sidebar;
    collections.render(sidebar, 'collections');
    collections.refresh();
  }
  sidebar.hidden = false;
  collections.selectDirectory(sidebar, kind === 'collection' ? id : '', request ?? '');
}

function refreshWorkbench(ruleOptions) {
  const split = tabs.groups.length === 2;
  const cases = tabs.groups.map(group => group.active);
  const traffic = cases.filter(isTrafficTab);
  const focused = selectedTab();
  const mainTraffic = traffic.includes(visibleTraffic) ? visibleTraffic : isTrafficTab(focused) ? focused : traffic[0];

  byId('workspace-divider').hidden = !split;
  byId('workbench-pane-1').parentElement.hidden = !split;
  detailDock.setPosition(detailPosition[split ? 'split' : 'single']);
  drawWorkbenchTabs();
  if (secondaryTraffic?.key && (traffic.length < 2 || secondaryTraffic.key === mainTraffic)) {
    secondaryTraffic.show(null, split);
  }
  for (const [key, panel] of tabPanels) {
    if (!cases.includes(key)) keepPanel(panel.closest('.document-catalog') ?? panel, tabStores);
  }
  if (!mainTraffic) keepPanel(trafficRoot, tabStores);
  for (const index of [0, 1]) {
    const host = byId('workbench-pane-' + index);
    const key = cases[index];
    updateCollectionSidebar(host, key, index);
    if (key === mainTraffic && key) {
      keepPanel(trafficRoot, host);
      activateTraffic(key);
    } else if (isTrafficTab(key)) {
      secondaryTraffic ??= createSecondaryTraffic();
      keepPanel(secondaryTraffic.root, host);
      secondaryTraffic.show(key, split);
    } else if (key) {
      mountWorkspacePage(key, host, ruleOptions);
    }
  }
  if (traffic.length < 2 && secondaryTraffic) {
    secondaryTraffic.show(null, split);
    keepPanel(secondaryTraffic.root, tabStores);
  }
  document.querySelectorAll('[data-action="new-group"]').forEach(node => node.disabled = !status);
  updateWorkbenchFocus();
}

function renderWorkbenchTabs() {
  const entries = new Set(records.entries().map(entry => 'composer:' + entry.id));
  for (const key of tabs.groups.flatMap(group => group.tabs)) {
    if (key.startsWith('composer:') && !entries.has(key)) discardTab(key);
  }
  for (const key of entries) tabs.open(key, 0, {activate: false});
  refreshWorkbench();
}

function discardTabPanel(key) {
  const panel = tabPanels.get(key);
  if (panel) {
    for (const view of ruleViews) if (view.target === panel) ruleViews.delete(view);
    panel.disposeCollection?.();
    (panel.closest('.document-catalog') ?? panel).remove();
    tabPanels.delete(key);
  }
}

function discardTab(key) {
  collectionPreviews.delete(key);
  const [kind, id] = readTab(key);
  if (kind === 'item') navigationDocuments.delete(id);
  if (kind === 'history') history.tabs.delete(id || null);
  discardTabPanel(key);
  tabs.close(key);
}

function collectionTabWithin(key, id, includeRoot) {
  const [kind, path] = readTab(key);
  return kind === 'collection' && (includeRoot && path === id || path.startsWith(`${id}/`));
}

function removeCollectionTabs(requestIds, folder, includeRoot = true) {
  const active = selectedTab();
  const request = records.entries().find(entry => 'composer:' + entry.id === active);
  if (requestIds.includes(request?.collectionId) || folder && collectionTabWithin(active, folder, includeRoot)) {
    showCollectionOverview(tabs);
  }
  for (const id of requestIds) records.collectionChanged(id);
  if (folder) updateCollectionTabs(folder, null, includeRoot);
}

function updateCollectionTabs(id, destination, includeRoot = true) {
  for (const key of tabs.groups.flatMap(group => group.tabs)) {
    if (!collectionTabWithin(key, id, includeRoot)) continue;
    if (!destination) {
      discardTab(key);
      continue;
    }
    const group = tabs.groups[tabs.groupOf(key)];
    const nextId = destination + readTab(key)[1].slice(id.length);
    const replacement = 'collection:' + nextId;
    if (collectionPreviews.delete(key)) collectionPreviews.add(replacement);
    const panel = tabPanels.get(key);
    if (panel) {
      tabPanels.delete(key);
      tabPanels.set(replacement, panel);
      panel.renameCollection(nextId);
    }
    group.tabs[group.tabs.indexOf(key)] = replacement;
    if (group.active === key) group.active = replacement;
  }
  refreshWorkbench();
}

function focusTab(key) {
  const group = tabs.groupOf(key);
  if (group !== -1) {
    const tab = [...byId('workbench-tabs-' + group).querySelectorAll('[role="tab"]')]
      .find(control => control.dataset.value === key);
    tab?.focus();
  }
}

function selectTab(key) {
  if (!tabs.select(key)) return;
  refreshWorkbench();
  focusTab(key);
}

function closeWorkbenchTab(key, afterClose) {
  if (!key || key === defaultTab) return;
  const [kind, id] = readTab(key);
  if (kind === 'composer') return records.close(id);
  const close = () => {
    if (visibleTraffic === key) visibleTraffic = null;
    trafficLayouts.delete(key);
    if (kind === 'history') history.tabs.delete(id || null);
    discardTab(key);
    if (kind === 'capture') {
      for (const row of groups.get(id)?.rows.keys() ?? []) expandedBodies.delete(row);
      groups.delete(id);
      persistGroups();
      if (id === engineGroup) {
        engineGroup = 'default';
        send({type: 'capture_group', group: 'default'});
      }
      send({type: 'close_group', group: id});
    }
    refreshWorkbench();
    focusTab(selectedTab());
    afterClose?.();
  };
  const rule = [...ruleViews].find(view => view.target === tabPanels.get(key));
  if (tabPanels.get(key)?.environmentEditor && tabTitle(key)[2]) {
    dialog(t('放弃修改？'), make('p', t('关闭后将丢失未保存的环境修改。')), close, t('放弃'), {danger: true});
  } else if (rule && (ruleDrafts.has(rule.selected) || (rule.part === 'templates' && rule.dirty))) {
    if (rule.busy) return;
    const entry = rule.selected;
    const content = make('div', '', 'workspace-toolbar');
    content.append(make('p', t('不保存将丢失当前修改。')), workspaceButton(t('不保存'), () => {
      ruleModal.close();
      if (rule.part !== 'templates') discardRuleDraft(rule, entry);
      close();
    }));
    dialog(t('保存对「') + tabTitle(key)[0] + t('」的修改？'), content, () => {
      ruleModal.close();
      if (rule.part === 'templates') {
        rule.editor.ruleSave(close);
        return false;
      }
      saveRuleText(rule, entry, () => {
        key = [...tabPanels].find(([, panel]) => panel === rule.target)?.[0] ?? key;
        close();
      });
      return false;
    }, t('保存'), {primary: true});
  } else if (rule?.dirty || rule?.busy) withRuleConfirmation(rule, close);
  else close();
}

function moveWorkbenchTab(key) {
  if (!tabs.move(key, 1 - tabs.groupOf(key))) return;
  pinWorkbenchTab(key);
  refreshWorkbench();
  focusTab(key);
}

installTabDragging(layoutRoot, tabs, key => {
  pinWorkbenchTab(key);
  refreshWorkbench();
  focusTab(key);
});
installTabMiddleClose(layoutRoot, closeWorkbenchTab);
resizeWith(byId('workspace-divider'), () => byId('workbench-pane-0').clientWidth, width => {
  const fraction = Math.max(.33, Math.min(.67, width / layoutRoot.clientWidth));
  layoutRoot.style.setProperty('--workspace-split-width', fraction * 100 + '%');
  byId('workspace-divider').setAttribute('aria-valuenow', Math.round(fraction * 100));
}, 1);
for (const event of ['pointerdown', 'focusin']) {
  layoutRoot.addEventListener(event, ({target, button}) => {
    if (button === 1 && target.closest('[data-tab-id]')) return;
    const pane = target.closest('[data-pane]');
    if (!pane || tabs.focused === Number(pane.dataset.pane)) return;
    if (tabs.focus(Number(pane.dataset.pane))) updateWorkbenchFocus();
  }, true);
}
layoutRoot.addEventListener('contextmenu', event => {
  const tab = event.target.closest('[data-action="workbench-tab"]');
  if (!tab) return;
  event.preventDefault();
  openCaptureTabMenu(tab, event.clientX, event.clientY);
});
layoutRoot.addEventListener('keydown', event => {
  const tab = event.target.closest('[data-action="workbench-tab"]');
  if (!tab) return;
  if (event.key === 'ContextMenu' || event.shiftKey && event.key === 'F10') {
    event.preventDefault();
    const bounds = tab.getBoundingClientRect();
    openCaptureTabMenu(tab, bounds.left, bounds.bottom);
    return;
  }
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const keys = tabs.groups[tabs.groupOf(tab.dataset.value)].tabs;
  const delta = event.key === 'ArrowLeft' ? -1 : 1;
  const index = event.key === 'Home' ? 0 : event.key === 'End' ? keys.length - 1 :
    (keys.indexOf(tab.dataset.value) + delta + keys.length) % keys.length;
  selectTab(keys[index]);
});

function renderMenus() {
  const menus = [
    [t('文件'), [...newTabItems, ['import-har', t('导入 HAR / Charles…')], ['export-har', t('导出所选 HAR…')], ['save-tab', t('保存')], ['close-tab', t('关闭标签')], ['exit', t('退出')]]],
    [t('编辑'), [['copy-url', t('复制所选 URL')]]],
    [t('视图'), ['capture', ...Object.keys(navigationEntries), 'settings'].map(id => ['page', navigationEntries[id]?.[0] ?? pageNames[id], id]).concat([['sidebar', t('显示侧边栏')]])],
    [t('工具'), [['library', t('书签与对比池')], ['proxy_terminal', t('代理终端')], ['codec', t('编码与格式化')], ['mcp', 'MCP'], ['tokens', t('访问令牌')]]],
    [t('调试'), [['capture', t('开始／停止调试')], ['clear', t('清空捕获')], ['capture-settings', t('抓包与存储')],
      ['highlights', t('自动高亮')], ['breakpoint', t('断点')], ['report_server', t('报告服务器')]]],
    [t('代理'), [['connection', t('连接设置')], ['system-proxy', t('系统代理')], ['restore-proxy', t('恢复系统代理')],
      ...[['http', 'HTTP'], ['https', 'HTTPS'], ['socks', 'SOCKS5'], ['auto', t('随调试启动启用系统代理')]].map(([key, label]) => ['proxy-preference', label, key]),
      ['ssl', t('SSL 配置')], ['upstream_tls', t('上游 TLS 证书')], ['access', t('访问控制')], ['upstream', t('二级代理')],
      ['gateway', t('网关')], ['mirror', t('镜像')], ['reverse', t('反向代理')], ['network_condition', t('网络环境')]]],
    [t('证书'), [['certificate', t('查看 CA 证书'), 'details'], ['certificate', t('安装 CA 证书到本机')],
      ['certificate-device', t('安装 CA 证书到 Android 设备'), 'android'], ['certificate-device', t('安装 CA 证书到 iOS 设备'), 'ios'],
      ['certificate-device', t('安装 CA 证书到 Firefox'), 'firefox'], ['certificate-device', t('安装 CA 证书到 Java VM'), 'java'],
      ['certificate-device', t('使用 Magisk 安装 CA 证书'), 'magisk'], ['export-ca', t('导出 CA 证书')]]],
    [t('帮助'), [['about', t('关于 recho')]]],
  ];
  for (const additions of document.querySelectorAll('#workbench-new .menu-items, #workbench-new-right .menu-items')) {
    additions.replaceChildren();
    for (const [id, label] of newTabItems) additions.append(button(label, id));
  }
  const region = byId('menus');
  region.replaceChildren();
  let hoverTimer;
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
      if (!menu.open) return;
      fitSubmenu(menu);
      for (const other of region.children) if (other !== menu) other.open = false;
    });
    menu.addEventListener('pointerenter', event => {
      if (event.pointerType !== 'touch') hoverTimer = setTimeout(() => {
        if (byId('app-menu').open) menu.open = true;
      }, 150);
    });
    menu.addEventListener('pointerleave', () => clearTimeout(hoverTimer));
    menu.firstElementChild.addEventListener('click', event => {
      clearTimeout(hoverTimer);
      if (menu.open) event.preventDefault();
    });
    menu.addEventListener('keydown', event => {
      const inList = list.contains(event.target);
      if (event.key === 'ArrowRight' && !inList) {
        menu.open = true;
        list.querySelector('button:enabled')?.focus();
      } else if (menu.open && ['Escape', 'ArrowLeft'].includes(event.key)) {
        menu.open = false;
        menu.firstElementChild.focus();
      } else if (['ArrowUp', 'ArrowDown'].includes(event.key)) {
        const choices = [...(inList ? list.querySelectorAll('button:enabled') : region.querySelectorAll('summary'))];
        const step = event.key === 'ArrowUp' ? -1 : 1;
        choices[(choices.indexOf(event.target) + step + choices.length) % choices.length]?.focus();
      } else return;
      event.preventDefault();
      event.stopPropagation();
    });
    region.append(menu);
  }
}
function fitSubmenu(menu) {
  menu.lastElementChild.style.maxHeight = `${Math.max(0, menu.getBoundingClientRect().bottom - 4)}px`;
}
window.addEventListener('resize', () => {
  const submenu = byId('menus').querySelector('details[open]');
  if (byId('app-menu').open && submenu) fitSubmenu(submenu);
});
const openDetailsMenus = 'details[open]:has(> .menu-items)';
function closeMenus(target = null) {
  for (const menu of document.querySelectorAll(openDetailsMenus)) {
    if (!menu.contains(target)) menu.open = false;
  }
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
  if (page === 'capture' && status?.enabled_list_filters?.length) root.append(make('span', t`MCP 筛选 (${status.enabled_list_filters.length})`, 'muted'));
}
const conditionFields = t.table(() => ([
  ['All', t('全部')], ['Url', 'URL'], ['Method', t('方法')], ['RequestType', t('请求类型')],
  ['RequestHeaders', t('请求头')], ['RequestBody', t('请求体')], ['ResponseType', t('响应类型')],
  ['ResponseHeaders', t('响应头')], ['ResponseBody', t('响应体')], ['Status', t('状态码')],
  ['Server', t('服务器地址')], ['Client', t('客户端地址')], ['Highlight', t('高亮')],
  ['Interceptor', t('拦截器')], ['Notes', t('备注')], ['Console', t('控制台')], ['Host', t('域名')],
  ['Path', t('路径')], ['Application', t('应用程序')],
]));
const conditionOperators = t.table(() => ([
  ['Contains', t('包含')], ['NotContains', t('不包含')], ['Equal', t('等于')], ['NotEqual', t('不等于')],
  ['Starts', t('开始于')], ['Ends', t('结束于')], ['Wildcard', t('匹配通配符')], ['NotWildcard', t('不匹配通配符')],
  ['Regex', t('匹配正则')], ['NotRegex', t('不匹配正则')],
]));
function conditionToggle(name, label, checked = false) {
  const container = make('label', label);
  const input = make('input');
  input.type = 'checkbox';
  input.name = name;
  input.checked = checked;
  container.prepend(input);
  return container;
}
function conditionButton(label, icon, action) {
  const control = workspaceButton('', action);
  control.className = 'icon-button condition-button';
  control.title = label;
  control.setAttribute('aria-label', label);
  const glyph = make('i', icon);
  glyph.setAttribute('aria-hidden', 'true');
  control.append(glyph);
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
function conditionRowsFull() {
  return byId('condition-list').querySelectorAll('.condition').length >= maxConditionRows;
}
function conditionHandle(row) {
  const handle = conditionButton(t('拖到组标题中间移入，上下键排序，左右方向键移出或移入'), '\ue945', () => {});
  handle.classList.add('condition-handle');
  handle.draggable = true;
  function move(before, parent = row.parentElement) {
    if (parent === row.parentElement && (before === row || before === row.nextElementSibling)) return;
    parent.insertBefore(row, before);
    updateConditionLimit();
    applyFilters();
    handle.focus();
  }
  handle.onkeydown = event => {
    const prev = row.previousElementSibling;
    const next = row.nextElementSibling;
    if (event.key === 'ArrowUp' && prev?.previousElementSibling) move(prev);
    else if (event.key === 'ArrowDown' && next) move(next.nextElementSibling);
    else if (event.key === 'ArrowLeft' && row.parentElement.dataset.depth !== '0') {
      const group = row.parentElement;
      move(group.nextElementSibling, group.parentElement);
    } else if (event.key === 'ArrowRight' && prev?.matches('.condition-group')) move(null, prev);
    else return;
    event.preventDefault();
  };
  handle.ondragstart = event => {
    const list = byId('condition-list');
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('application/x-recho-condition', 'move');
    event.dataTransfer.setDragImage(row, 10, 12);
    let marker, parent, before;
    function clear() {
      marker?.removeAttribute('data-insert');
      marker = null;
    }
    list.ondragenter = list.ondragover = e => {
      e.preventDefault();
      clear();
      e.dataTransfer.dropEffect = 'move';
      if (row.contains(e.target)) return;
      const target = e.target.closest('.condition, .condition-group-header');
      if (!target) {
        // Grid gaps belong to the group between its immediate children.
        parent = e.target.closest('.condition-group') ?? list.firstElementChild;
        before = [...parent.children].slice(1).find(child => child.getBoundingClientRect().top > e.clientY) ?? null;
        marker = before ?? parent.lastElementChild;
        marker.dataset.insert = before ? 'before' : 'after';
        return;
      }
      const rect = target.getBoundingClientRect();
      const y = (e.clientY - rect.top) / rect.height;
      const header = target.matches('.condition-group-header');
      if (header && (target.parentElement.dataset.depth === '0' || (y >= .25 && y <= .75))) {
        marker = target;
        parent = target.parentElement;
        before = null;
        marker.dataset.insert = 'inside';
      } else {
        marker = header ? target.parentElement : target;
        parent = marker.parentElement;
        before = y < .5 ? marker : marker.nextElementSibling;
        marker.dataset.insert = y < .5 ? 'before' : 'after';
      }
    };
    list.ondragleave = e => { if (!list.contains(e.relatedTarget)) clear(); };
    function finish() {
      clear();
      list.ondragenter = list.ondragover = list.ondragleave = list.ondrop = null;
      handle.ondragend = null;
    }
    list.ondrop = e => {
      e.preventDefault();
      if (marker) move(before, parent);
      finish();
    };
    handle.ondragend = finish;
  };
  return handle;
}
function addConditionGroup(parent, conditions) {
  const group = make('div', '', 'condition-group');
  const nested = parent.matches('.condition-group');
  parent.append(group);
  const header = make('div', '', 'condition-group-header');
  const mode = selectOptions([['And', t('全部满足 (AND)')], ['Or', t('任一满足 (OR)')]], conditions.any ? 'Or' : 'And');
  mode.setAttribute('aria-label', t('分组匹配方式'));
  const add = conditionButton(t('添加条件'), '\ue145', () => {
    addCondition(group).focus();
    updateConditionLimit();
    applyFilters();
  });
  add.classList.add('condition-add');
  const addGroup = conditionButton(t('添加条件组'), '\ue145', () => {
    const child = addConditionGroup(group, { any: false, items: [] });
    if (conditionRowsFull()) child.querySelector('select').focus();
    else addCondition(child).focus();
    updateConditionLimit();
    applyFilters();
  });
  addGroup.classList.add('condition-add-group');
  if (nested) header.append(conditionHandle(group));
  header.append(mode, add, addGroup);
  if (nested) header.append(conditionButton(t('解除分组'), '\ue236', () => {
    const owner = group.parentElement;
    const ownerMode = owner.firstElementChild.querySelector('select');
    if (owner.childElementCount === 2) ownerMode.value = mode.value;
    group.replaceWith(...Array.from(group.children).slice(1));
    updateConditionLimit();
    ownerMode.focus();
    applyFilters();
  }));
  if (nested) header.append(conditionButton(t('删除条件组'), '\ue872', () => {
    const parent = group.parentElement;
    group.remove();
    updateConditionLimit();
    (parent.querySelector('.condition-add:enabled') ?? parent.querySelector('select')).focus();
    applyFilters();
  }));
  group.append(header);
  for (const item of conditions.items) {
    if (item.group) addConditionGroup(group, item.group);
    else addCondition(group, item);
  }
  return group;
}
function addCondition(group, item = {}) {
  const line = make('div', '', 'condition');
  const field = selectOptions(conditionFields, item.field);
  field.name = 'field';
  field.setAttribute('aria-label', t('字段'));
  const operator = selectOptions(conditionOperators, item.operator);
  operator.name = 'operator';
  operator.setAttribute('aria-label', t('匹配方式'));
  const value = make('input');
  value.name = 'value';
  value.maxLength = 1000;
  value.placeholder = t('匹配内容');
  value.value = item.values?.join(', ') || item.value || '';
  if (item.values?.length) {
    value.dataset.values = JSON.stringify(item.values);
    value.addEventListener('input', () => delete value.dataset.values, { once: true });
  }
  value.setAttribute('aria-label', t('匹配内容'));
  const deep = conditionToggle('deep', t('深入'), item.deep);
  const deepInput = deep.firstElementChild;
  function updateField() {
    deepInput.disabled = field.value !== 'All';
    if (deepInput.disabled) deepInput.checked = false;
  }
  field.addEventListener('input', updateField);
  updateField();
  const groupNext = conditionButton(t('与下一条成组'), '{', () => {
    const owner = line.parentElement;
    const next = line.nextElementSibling;
    const child = addConditionGroup(owner, { any: false, items: [] });
    line.before(child);
    child.append(line, next);
    child.querySelector('select').focus();
    updateConditionLimit();
    applyFilters();
  });
  groupNext.classList.add('condition-group-next');
  const remove = conditionButton(t('删除条件'), '\ue872', () => {
    const owner = line.parentElement;
    line.remove();
    updateConditionLimit();
    (owner.querySelector('.condition-add:enabled') ?? owner.querySelector('select')).focus();
    applyFilters();
  });
  const enable = conditionToggle('enabled', '', item.enabled ?? true);
  enable.title = t('启用条件');
  enable.firstElementChild.setAttribute('aria-label', enable.title);
  const actions = make('div', '', 'condition-actions');
  actions.append(conditionToggle('sensitive', t('区分大小写'), item.sensitive), deep, groupNext, remove);
  line.append(conditionHandle(line), enable, field, operator, value, actions);
  group.append(line);
  return value;
}
function updateConditionLimit() {
  const list = byId('condition-list');
  const groups = [...list.querySelectorAll('.condition-group')];
  for (const group of groups) {
    const depth = Number(group.parentElement.dataset.depth ?? -1) + 1;
    group.dataset.depth = depth;
    group.style.setProperty('--condition-depth', depth);
  }
  list.style.setProperty('--condition-gutter', `${(Math.max(0, ...groups.map(group => Number(group.dataset.depth))) + 1) * 12}px`);
  const rowsFull = conditionRowsFull();
  const groupsFull = groups.length > maxConditionRows;
  for (const button of list.querySelectorAll('.condition-add')) button.disabled = rowsFull;
  for (const button of list.querySelectorAll('.condition-add-group')) button.disabled = groupsFull;
  for (const button of list.querySelectorAll('.condition-group-next')) {
    button.disabled = groupsFull || !button.closest('.condition').nextElementSibling?.matches('.condition');
  }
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
    return { any: group.firstElementChild.querySelector('select').value === 'Or', items };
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
  const query = byId('traffic-search').value.trim().toLowerCase();
  const { paths } = ensureGroup(activeGroup);
  if (page !== 'capture' || !query && !Object.values(facetFilters).some(filters => filters.size) && !paths.size && !conditionMatches && !enabledFilters.length && Object.values(quick).every(value => !value)) {
    captures.setPredicate(null);
    return;
  }
  captures.setPredicate(row => {
    if (query && ![row.url, row.method, row.status, row.application].some(value => String(value ?? '').toLowerCase().includes(query))) return false;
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

function renderTabs() { refreshWorkbench(); }
function renameGroup(id) {
  if (id === 'default') return;
  const group = groups.get(id);
  const name = make('input');
  name.value = group.name;
  name.maxLength = 80;
  name.setAttribute('aria-label', t('调试会话名称'));
  dialog(t('重命名调试标签'), name, () => {
    if (!name.value.trim()) return false;
    group.name = name.value.trim();
    renderTabs();
    persistGroups();
  });
  name.select();
}
function ensureGroup(id) {
  if (!groups.has(id)) groups.set(id, { name: t`调试 ${groups.size + 1}`, rows: new Map(), paths: new Map() });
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
  ensureGroup(id);
  openWorkbenchTab('capture', id);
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
  const id = message.group ?? engineGroup ?? activeGroup;
  const group = ensureGroup(id);
  const dirtyFacets = message.replace || message.removed?.length || message.rows.some(row => {
    const old = group.rows.get(row.id);
    return !old || old.client_ip !== row.client_ip || old.application !== row.application || old.host !== row.host || old.url !== row.url;
  });
  const previous = message.replace ? [...expandedBodies.keys()].filter(key => group.rows.has(key)) : [];
  if (message.replace) group.rows.clear();
  for (const row of message.rows) group.rows.set(row.id, row);
  for (const removed of message.removed ?? []) {
    group.rows.delete(removed);
    expandedBodies.delete(removed);
  }
  for (const key of previous) if (!group.rows.has(key)) expandedBodies.delete(key);
  if (page === 'capture' && id === activeGroup) {
    captures.receive(message);
    if (dirtyFacets) renderFacets();
    if (captureConditions(true).items.length || highlightsByGroup.get(id)?.conditions.items.length) scheduleConditions();
  }
  secondaryTraffic?.receive(message);
  updateActiveTab(id);
}
function updateActiveTab(id) {
  const key = 'capture:' + id;
  const group = groups.get(id);
  for (const tab of layoutRoot.querySelectorAll('[data-action="workbench-tab"]')) {
    if (tab.dataset.value === key) setCaptureTabCount(tab, group.rows.size);
  }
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
    search.placeholder = t('搜索设备、应用程序和域名');
    search.setAttribute('aria-label', search.placeholder);
    search.addEventListener('input', filterCaptureSidebar);
    sidebar.append(search);
    for (const [id, label] of [...captureFacets, ['paths', t('路径')]]) {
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
      count.title = t('清空') + label + t('选择');
      wrapper.append(count, facet);
      sidebar.append(wrapper);
    }
    renderFacets();
  } else if (page === 'history') {
    const dates = make('div', '', 'side-items history-date-list');
    dates.id = 'history-dates';
    dates.tabIndex = 0;
    dates.append(button(t('删除所选'), 'history-delete-dates'), button(t('全部日期'), 'history-date'));
    for (const day of history.days) {
      const row = make('div', '', 'history-date');
      const remove = button('×', 'history-delete-date', day.date);
      remove.title = t`删除 ${day.date} 的记录`;
      row.append(button(`${day.date}  (${day.total})`, 'history-date', day.date), remove);
      dates.append(row);
    }
    sidebar.append(section(t('日期'), dates));
    renderHistoryDateSelection();
  } else if (page === 'collections' || page === 'environments') {
    const catalog = make('div');
    catalog.id = 'collection-sidebar';
    catalog.dataset.kind = page;
    sidebar.append(catalog);
    collections.render(catalog, page);
    collections.refresh();
  }
}
function renderHistoryDateSelection() {
  const [kind, id] = readTab(selectedTab() ?? '');
  for (const entry of document.querySelectorAll(':is(#history-dates, .history-date-list) [data-action="history-date"]')) {
    const date = entry.dataset.value;
    entry.setAttribute('aria-pressed', Boolean(date && history.selected.has(date) || kind === 'history' && (date ?? '') === id));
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
  if ((!date || !event.shiftKey && !event.metaKey && !event.ctrlKey) && event.detail < 2) openHistoryTab(date ?? null, true);
}
function openHistoryTab(date, preview = false) {
  if (!history.tabs.has(date)) history.tabs.set(date, {});
  openWorkbenchTab('history', date, preview);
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
  return ip === '::1' || ip?.startsWith('127.') || (ip && ip === status?.host) ? t('本机') : ip;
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
          control.setAttribute('aria-label', t`路径 ${title}`);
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
          choice.title = t`筛选路径 ${title}`;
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
  count.setAttribute('aria-label', t`已选 ${total} 个${label}，清空选择`);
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
      if (!values.length && id === 'apps') target.append(make('span', t('暂无应用程序'), 'muted'));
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
  if (paths) renderFacetCount('paths', t('路径'), [...group.paths.values()].filter(Boolean).length);
  if (paths?.parentElement.open) renderPathTree(paths, group);
  filterCaptureSidebar();
}
function updateActions() {
  const key = selectedTab();
  const [kind, id] = readTab(key);
  const live = kind === 'capture';
  const selected = focusedCaptures()?.getSelected() ?? [];
  const hasSelection = selected.length > 0;
  const checks = {
    clear: status && live,
    'copy-url': hasSelection,
    'export-har': hasSelection && selected.every(row => !row.incognito),
    capture: status,
    port: status,
    'copy-proxy': status && !status.port_conflict,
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
  liveLimit.disabled = saveInterval.disabled = saveModeButton.disabled = !status?.port;
  historyRetention.disabled = !status || history.deleting;
  byId('status-count').hidden = !isTrafficTab(selectedTab());
  const evictions = byId('capture-evictions');
  evictions.hidden = page !== 'capture' || !status?.capture_evictions;
  if (!evictions.hidden) evictions.textContent = t`实时缓冲区已满，已移出 ${status.capture_evictions} 条记录`;
  secondaryTraffic?.refreshActions();
  syncNativeMenu();
}
let preferredHost;
function proxyAddress() {
  const host = status.hosts?.includes(preferredHost) || preferredHost === '127.0.0.1' ? preferredHost : status.host;
  return host + ':' + status.port;
}

const statusProxy = byId('status-proxy');
const statusMcp = byId('status-mcp');
const statusView = {target: byId('status-tools')};
statusProxy.onclick = event => {
  const hosts = new Set([status.host, ...(status.hosts ?? []), '127.0.0.1']);
  ruleTreeMenu(statusView, event, [
    ...Array.from(hosts, host => [host + ':' + status.port, () => {
      preferredHost = host;
      renderProxy();
    }, false, proxyAddress() === host + ':' + status.port ? '\ue5ca' : '']),
    null, [t('复制代理地址'), () => copyText(proxyAddress()), status.port_conflict],
    [t('修改端口'), () => settings.openPort()], [t('代理设置'), () => settings.open('connection')],
  ]);
};
byId('status-ca').onclick = event => ruleTreeMenu(statusView, event, [
  [t('CA 证书 · ') + certificates.trustState(), null, true], null,
  [t('安装到本机'), () => certificates.open()],
  [t('安装到 Android 设备'), () => certificates.open('android')],
  [t('安装到 iOS 设备'), () => certificates.open('ios')],
  [t('更多安装方式'), [['Firefox', 'firefox'], ['Java VM', 'java'], ['Magisk', 'magisk']]
    .map(([label, page]) => [label, () => certificates.open(page)])],
  null, [t('查看 CA 证书'), () => certificates.open('details')], [t('导出 CA 证书'), () => certificates.open('exports')],
]);
statusMcp.onclick = event => {
  const endpoint = 'http://127.0.0.1:' + status.port + '/mcp';
  const enabled = status.mcp_enabled;
  ruleTreeMenu(statusView, event, [
    [statusMcp.title, null, true], null,
    [t('复制服务地址'), () => copyText(endpoint)],
    [t('复制 MCP 配置（不含令牌）'), () => copyText(JSON.stringify({mcpServers: {recho: {
      url: endpoint + '?scope=minimal', headers: {Authorization: 'Bearer <ACCESS_TOKEN>'},
    }}}, null, 2))],
    [t('配置 MCP 客户端'), () => mcp.open()], null,
    [enabled ? t('暂停服务（本次运行）') : t('启动服务'), () => send({type: 'mcp_enabled', enabled: !enabled})],
    [t('MCP 设置'), () => mcp.open('service')],
  ]);
};

function portConflictText(port) {
  return t`端口 ${port} 已被占用，请修改端口或关闭占用该端口的程序。`;
}

function renderProxy() {
  captures.setRunning(status.running);
  secondaryTraffic?.setRunning(status.running);
  const address = byId('address');
  address.textContent = t('代理地址  ') + proxyAddress();
  address.title = proxyAddress();
  statusProxy.disabled = !status.port;
  statusMcp.disabled = !status.port || status.port_conflict;
  for (const id of ['port-conflict', 'change-conflict-port', 'retry-port']) byId(id).hidden = !status.port_conflict;
  const conflict = byId('port-conflict');
  conflict.textContent = status.port_conflict ? t`端口 ${status.port} 已被占用` : '';
  conflict.title = status.port_conflict ? portConflictText(status.port) : '';
  statusProxy.toggleAttribute('data-conflict', status.port_conflict);
  statusProxy.textContent = proxyAddress();
  statusProxy.dataset.running = status.running;
  statusProxy.title = conflict.title || (status.running ? t('抓包运行中') : t('抓包已停止')) + (status.system_proxy ? t(' · 系统代理已开启') : t(' · 系统代理已关闭'));
  statusMcp.dataset.running = status.mcp_enabled;
  statusMcp.title = status.mcp_enabled ? t('MCP 服务运行中') : t('MCP 服务已暂停');
  address.dataset.running = status.running;
  byId('proxy-dot').dataset.running = status.running;
  const toggle = byId('capture');
  toggle.querySelector('i').textContent = status.running ? '\ue047' : '\ue037';
  toggle.querySelector('span').textContent = status.running ? t('停止') : t('调试');
  for (const proxy of document.querySelectorAll('[data-action="system-proxy"]')) {
    proxy.setAttribute('aria-pressed', status.system_proxy);
    proxy.title = status.system_proxy_pending || status.system_proxy ? t('恢复系统代理') : t('启用系统代理');
  }
  for (const control of document.querySelectorAll('[data-action="proxy-preference"]')) {
    const key = control.dataset.value;
    control.setAttribute('aria-pressed', status.proxy_preferences?.[key] || false);
    control.disabled = !status.proxy_preferences || key === 'socks' && !status.socks_supported;
  }
  const captureMenu = byId('menus').querySelector('[data-action="capture"]');
  captureMenu.textContent = (status.running ? t('停止调试   ') : t('启动调试   ')) + shortcutLabel('G');
  saveModeButton.setAttribute('aria-checked', status.incognito);
  saveModeButton.title = status.incognito ? t('新抓包仅保留在内存中') : t('新抓包自动存入历史记录');
  liveLimit.value = status.live_capture_limit;
  saveInterval.value = status.archive_interval;
  historyRetention.value = status.retention_days;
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
  byId('history-page').textContent = t('正在读取历史记录…');
  updateActions();
  send({
    type: 'history', request: ++history.request, date: history.date, offset, query: byId('traffic-search').value.trim(),
    conditions: captureConditions(true),
    quick: { protocol: quick.protocol ?? '', version: quick.version ?? '', content_type: quick.content ?? '', status: Number(quick.status?.[0] ?? 0) },
  });
}
function receiveHistory(message) {
  if (message.request === 0) {
    if (!message.error) updateNavigationHistory(message.days);
    return;
  }
  if (page !== 'history' || message.request !== history.request) return;
  history.loading = false;
  byId('history-page').textContent = t`第 ${Math.floor(history.offset / 100) + 1} 页`;
  if (message.error) { updateActions(); return report(message.error, true); }
  updateNavigationHistory(message.days);
  history.hasMore = message.has_more;
  installRows(message.rows);
  if (history.restore) {
    history.restore = false;
    restoreTrafficLayout();
  }
  if (message.rows.length === 0 && history.offset > 0) return loadHistory(Math.max(0, history.offset - 100));
  renderSidebar();
}
function prepareHistoryDeletion(target, key = visibleTraffic) {
  if (history.deleting || !target.dates?.length && !key?.startsWith('history:')) return;
  history.deleting = true;
  updateActions();
  send({ type: 'prepare_history_delete', ...target });
}
function confirmHistoryDeletion(message) {
  if (!history.deleting || !message.count || document.querySelector('dialog[open]')) {
    send({ type: 'confirm_history_delete', token: message.token, accepted: false });
    history.deleting = false;
    updateActions();
    if (!message.count) report(t('没有可删除的历史记录'));
    return;
  }
  const scope = message.dates.length ? `（${message.dates.join('、')}）` : '';
  const extra = message.active ? t(' 列表中仍打开的匹配记录也会被移除。') : '';
  const modal = byId('shell-dialog');
  dialog(t('删除历史记录'), make('p', t`确定删除 ${message.count} 条历史记录${scope}？${extra}`), () => {}, t('删除'), {danger: true});
  modal.addEventListener('close', () => {
    const accepted = modal.returnValue === 'confirm';
    send({ type: 'confirm_history_delete', token: message.token, accepted });
    if (!accepted) { history.deleting = false; updateActions(); }
  }, { once: true });
}
function showWorkbenchPanel(root) {
  openWorkbenchTab('library');
  const panel = tabPanels.get('library:');
  panel.replaceChildren(root);
}

function activateTraffic(key) {
  if (key === visibleTraffic) return;
  if (visibleTraffic) {
    trafficLayouts.set(visibleTraffic, {
      ...trafficLayouts.get(visibleTraffic),
      selection: captures.selectionState(),
      detailVisible: inspectorVisible,
      scroll: byId('capture-grid').scrollTop,
      query: byId('traffic-search').value,
    });
  }
  if (visibleTraffic?.startsWith('capture:')) rememberGroup();
  else if (visibleTraffic?.startsWith('history:') && history.tabs.has(history.date)) storeHistoryTab();
  visibleTraffic = key;
  clearTimeout(historyTimer);
  clearTimeout(conditionTimer);
  conditionRequest++;
  const [kind, id] = readTab(key);
  page = kind;
  if (page === 'capture') activeGroup = id;
  else history.date = id || null;
  byId('traffic-search').value = trafficLayouts.get(key)?.query ?? '';
  if (inspectorVisible) setInspector(false);
  captures.clearSelection();
  captures.setMode(page === 'history', page === 'history' && history.date === null);
  byId('history-pagination').hidden = page !== 'history';
  renderSidebar();
  if (page === 'capture') {
    installCaptureGroup();
    restoreTrafficLayout();
  }
  else {
    history.restore = true;
    restoreHistoryTab();
    installRows([]);
    loadHistory(history.tabs.get(history.date)?.offset);
  }
  applyFilters();
}

function restoreTrafficLayout() {
  const saved = trafficLayouts.get(visibleTraffic);
  if (!saved) return;
  captures.restoreSelection(saved.selection);
  byId('capture-grid').scrollTop = saved.scroll ?? 0;
  setInspector(Boolean(saved.detailVisible));
}

function navigate(next) {
  if (Object.hasOwn(navigationEntries, next)) return showNavigation(next);
  if (next === 'capture') {
    showNavigation();
    sidebarVisible = true;
    updateSidebarVisibility();
    return openWorkbenchTab('capture', activeGroup);
  }
  return openWorkbenchTab('page', next);
}
function changeSave(incognito) {
  send({type: 'capture_settings', mode: incognito ? 'incognito' : 'automatic',
    limit: Number(liveLimit.value), interval: Number(saveInterval.value)});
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
  const count = number(t('每条请求的发送次数'), 1, Math.floor(100 / rows.length));
  const delay = number(t('开始延迟（毫秒）'), 0, 60_000);
  const interval = number(t('请求间隔（毫秒）'), 0, 60_000);
  dialog(t`重放所选的 ${rows.length} 条请求`, fields, () => {
    if (![count, delay, interval].every(input => input.reportValidity())) return false;
    send({type: 'repeat_captures', ids: rows.map(row => row.id), count: count.valueAsNumber, delay: delay.valueAsNumber, interval: interval.valueAsNumber});
  }, t('开始重放'));
}

function clearGroup(id) {
  const group = groups.get(id);
  if (!status || !group?.rows.size || document.querySelector('dialog[open]')) return;
  send({type: 'clear', group: id});
}

function focusedCaptures() {
  const key = selectedTab();
  if (key === visibleTraffic) return captures;
  if (key === secondaryTraffic?.key) return secondaryTraffic;
}
function selectedAction(action, rows = focusedCaptures()?.getSelected() ?? []) {
  if (action === 'view-url' && rows[0]) {
    const content = make('div', '', 'workspace-editor');
    const url = ruleArea(content, t('完整 URL'), rows[0].url, 4);
    url.readOnly = true;
    return dialog(t('查看 URL'), content, () => copyText(url.value), t('复制 URL'));
  }
  if (action === 'copy_curl' && rows.length) return send({ type: 'copy_curl', row: rows[0] });
  if (action === 'repeat' && rows.length) return openRepeat(rows);
  if (action === 'hide' && page === 'capture' && rows.length) return send({ type: 'hide_captures', group: activeGroup, ids: rows.map(row => row.id) });
  if (action === 'copy-url' && rows.length) return copyText(rows.map(row => row.url).join('\n'));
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
  if (['create-file-rule', 'add-rewrite', 'add-breakpoint', 'add-script'].includes(action) && rows[0])
    return openCaptureRule(action, rows[0], selectedTab());
  if (action === 'add-mirror' || action === 'add-gateway')
    return openTool(action.slice(4), null, rows[0]);
  if (action === 'clipboard_error') return report(t('无法访问剪贴板'), true);
  if (action === 'edit_resend') return records.open({ row: rows[0] });
  return openTool(action, null, rows);
}

function action(name, value, target, event) {
  switch (name) {
    case 'page': return navigate(value, value === 'capture');
    case 'tools': return showNavigation('tools');
    case 'dismiss-error': return report('', true);
    case 'dismiss-notice': return report('');
    case 'sidebar':
      if (!navigationDivider.hidden) return showNavigation(byId('navigation-sidebar').dataset.kind);
      sidebarVisible = !sidebarVisible;
      return updateSidebarVisibility();
    case 'rail-toggle': {
      const expanded = target.getAttribute('aria-expanded') === 'false';
      target.setAttribute('aria-expanded', expanded);
      target.title = expanded ? t('收起应用侧栏') : t('展开应用侧栏');
      target.setAttribute('aria-label', target.title);
      return;
    }
    case 'inspector': return setInspector(!inspectorVisible);
    case 'connection': return settings.open('connection');
    case 'port': return settings.openPort();
    case 'retry-port': if (status?.port_conflict) send({type: 'capture', running: true}); return;
    case 'copy-proxy': if (status && !status.port_conflict) copyText(proxyAddress()); return;
    case 'capture': if (status) send({ type: 'capture', running: !status.running }); return;
    case 'cancel-repeat': return send({type: 'cancel_repeat'});
    case 'system-proxy': if (status) send({ type: 'system_proxy', enabled: !status.system_proxy && !status.system_proxy_pending }); return;
    case 'proxy-preference': return settings.togglePreference(value);
    case 'restore-proxy': return send({ type: 'system_proxy', enabled: false });
    case 'clear':
      if (selectedTab().startsWith('capture:')) return clearGroup(readTab(selectedTab())[1]);
      return;
    case 'clear-group': return clearGroup(value);
    case 'rename-group': return renameGroup(value);
    case 'capture-settings': return settings.open('storage');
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
    case 'workbench-tab': return selectTab(value);
    case 'close-workbench-tab': return closeWorkbenchTab(value);
    case 'move-workbench-tab': return moveWorkbenchTab(value);
    case 'history-date': return selectHistoryDate(value, event);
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
    case 'theme-color': return setThemePreference('color', value);
    case 'theme-appearance': return setThemePreference('appearance', value);
    case 'certificate': return certificates.open(value === 'details' ? 'details' : 'local');
    case 'certificate-device': return certificates.open(value);
    case 'export-ca': return certificates.open('exports');
    case 'certificate-action': return certificates.export(value);
    case 'about': return settings.open('about');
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
    case 'save-tab': {
      const [kind, id] = readTab(selectedTab());
      return saveActiveRule() || kind === 'composer' && records.save(id);
    }
    case 'close-tab': {
      const modal = document.activeElement?.closest('dialog[open]') ?? document.querySelector('dialog[open]');
      if (modal) return requestDialogClose(modal);
      return closeWorkbenchTab(selectedTab());
    }
    case 'exit': return closeWindow();
    case 'window-minimize': return send({ type: 'window_minimize' });
    case 'window-maximize': return send({ type: 'window_maximize' });
    default: return openTool(name, target?.textContent.trim());
  }
}

async function closeWindow(confirmed = false, installUpdate = false) {
  if (closePending) return;
  const template = [...ruleViews].find(view => view.part === 'templates' && view.dirty);
  if (confirmed !== true && template) {
    const key = [...tabPanels].find(([, panel]) => panel === template.target)?.[0];
    if (key) {
      selectTab(key);
      return closeWorkbenchTab(key, installUpdate ? () => closeWindow(false, true) : undefined);
    }
  }
  const changes = confirmed === true ? [] : changedRuleDrafts();
  if (changes.length) {
    const content = make('div', '', 'tab-picker');
    for (const [key, draft] of changes) {
      const {part, entry, previous} = draft;
      const navigation = part === 'values' ? 'values' : 'rules';
      const row = make('div', '', 'workspace-toolbar');
      const label = [navigationEntries[navigation][0], entry.group, entry.name].filter(Boolean).join(' / ');
      const open = workspaceButton(label, () => {
        byId('shell-dialog').close();
        showNavigation(navigation, true);
        openRuleNavigationItem({navigation, part}, key, entry.name, false);
      });
      open.title = label;
      row.append(open, make('span', previous ? t('已修改') : t('新建草稿')), workspaceButton(t('放弃'), () => {
        dialog(t('放弃当前草稿？'), make('p', label), () => {
          byId('shell-dialog').close();
          const tab = 'item:' + navigation + ':' + key;
          if (!previous && tabs.groupOf(tab) >= 0) discardTab(tab);
          discardRuleDraft({part}, key);
          refreshWorkbench();
          if (changedRuleDrafts().length) closeWindow(false, installUpdate);
          return false;
        }, t('放弃'), {danger: true});
      }));
      content.append(row);
    }
    const discardAll = installUpdate ? t('放弃全部修改并更新') : t('放弃全部修改并退出');
    const discard = installUpdate ? t('放弃并更新') : t('放弃并退出');
    const keep = installUpdate ? t('保留草稿并更新') : t('保留草稿并退出');
    content.append(make('p', t('下次打开时可继续编辑保留的草稿。')), workspaceButton(discardAll, () => {
      dialog(t('确认放弃全部草稿？'), make('p', t('此操作无法撤销。')), () => {
        for (const [key] of changes) cacheRuleDraft(key, null);
        closeWindow(true, installUpdate);
      }, discard, {danger: true});
    }));
    return dialog(t('有 ') + changes.length + t(' 项未保存的修改'), content, () => closeWindow(true, installUpdate), keep);
  }
  closePending = installUpdate ? 'update' : true;
  try {
    await records.flushPending?.();
    rememberGroup();
    persistGroups(true);
    send({ type: 'window_close', install_update: installUpdate });
  } catch (error) {
    closePending = false;
    report(error.message || String(error), true);
  }
}

function importClipboard(message) {
  function importText(text) {
    let value;
    try { value = JSON.parse(text.trim()); } catch { /* cURL and invalid JSON are handled by the request importer. */ }
    if (value?.format === 'recho-collection' || typeof value?.info?.schema === 'string' ||
        value?.openapi || value?.swagger || value?.log?.entries || value?.__export_format ||
        value?.type === 'collection.insomnia.rest/5.0') collections.importCollection(text);
    else records.importText(text);
  }
  if (message.text?.trim()) return importText(message.text);
  const panel = make('div', '', 'workspace-editor');
  if (message.error) panel.append(make('p', message.error, 'workspace-error'));
  const input = make('textarea');
  input.rows = 8;
  input.placeholder = t('粘贴 cURL、请求 JSON 或集合 JSON');
  input.setAttribute('aria-label', t('请求文本'));
  panel.append(input);
  dialog(t('从剪贴板导入'), panel, () => {
    if (!input.value.trim()) return false;
    const text = input.value;
    byId('shell-dialog').addEventListener('close', () => importText(text), { once: true });
  }, t('导入'));
}

document.addEventListener('pointerdown', event => {
  if (!event.target.closest('#window-drag')) closeMenus(event.target);
  if (!captureTabMenu.contains(event.target)) closeCaptureTabMenu();
}, true);
document.addEventListener('click', event => {
  const detailsMenu = event.target.closest('details[open] > .menu-items');
  if (detailsMenu && event.target.closest('button')) {
    const railMenu = detailsMenu.closest('#rail > .chrome-menu');
    if (railMenu?.contains(document.activeElement)) railMenu.firstElementChild.focus({preventScroll: true});
    detailsMenu.parentElement.open = false;
  }
  const control = event.target.closest('[data-action],[data-page],[data-nav]');
  if (captureTabMenu.contains(control)) closeCaptureTabMenu(true);
  if (control?.closest('#menus')) byId('app-menu').open = false;
  if (control?.dataset.nav) showNavigation(control.dataset.nav);
  else if (control?.dataset.page === 'capture' && navigationDivider.hidden && selectedTab()?.startsWith('capture:')) {
    sidebarVisible = !sidebarVisible;
    updateSidebarVisibility();
  } else if (control?.dataset.page) navigate(control.dataset.page);
  else if (control?.dataset.action) action(control.dataset.action, control.dataset.value, control, event);
  closeMenus(event.target);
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
    if (!byId('window-bar').hidden) {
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
  if (event.key.toLowerCase() === 'f' && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey
      && !event.defaultPrevented && !document.querySelector('dialog[open]')) {
    const panel = event.target.closest('.composer-results, .detail-phase');
    const search = panel?.querySelector('[data-body-search]');
    if (search) {
      event.preventDefault();
      if (search.getAttribute('aria-pressed') === 'true') panel.querySelector('.detail-search input').focus();
      else search.click();
      return;
    }
  }
  if (event.key === 'Escape') {
    const menuOpen = document.querySelector(openDetailsMenus);
    const railMenu = document.activeElement.closest('#rail > .chrome-menu[open]');
    closeMenus();
    railMenu?.querySelector('summary').focus();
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
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && event.target.closest('#history-dates, .history-date-list') && !history.deleting) {
    event.preventDefault();
    history.selected = new Set(history.days.map(day => day.date));
    history.anchor ??= history.days[0]?.date ?? null;
    renderHistoryDateSelection();
  }

  if ((!event.ctrlKey && !event.metaKey) || event.altKey || event.repeat) return;
  const key = event.key.toLowerCase();
  const editing = event.target.closest('input,textarea,select,[contenteditable="true"]');
  const shortcut = { n: 'new-request', t: 'new-request', o: 'import-har', g: 'capture', s: 'save-tab', w: 'close-tab', q: 'exit' }[key];
  const clearShortcut = key === 'r' && event.shiftKey || key === 'x' && event.ctrlKey && !editing;
  if (clearShortcut && selectedTab().startsWith('capture:') && status && !document.querySelector('dialog[open]')) { event.preventDefault(); action('clear'); }
  else if (shortcut && (status || key === 'q') && (!event.metaKey || key === 'n')) {
    event.preventDefault();
    action(shortcut);
  }
});
{
  const panel = byId('conditions');
  const scroll = byId('condition-scroll');
  const separator = byId('condition-resize');
  const captures = byId('capture-split');
  function heightRange() {
    const current = panel.offsetHeight;
    const content = current + scroll.scrollHeight - scroll.clientHeight;
    const available = current + captures.offsetHeight - parseFloat(getComputedStyle(captures).minHeight);
    const max = Math.max(0, Math.floor(Math.min(content, available)));
    return { current, min: Math.min(64, max), max };
  }
  resizeWith(separator, () => panel.offsetHeight, height => {
    const { current, min, max } = heightRange();
    const next = Math.round(Math.min(max, Math.max(min, height)));
    if (next !== current) panel.style.setProperty('--condition-height', `${next}px`);
    return next;
  }, 1, () => 'y');
  const observer = new ResizeObserver(() => {
    const { current, min, max } = heightRange();
    if (!current) return;
    separator.setAttribute('aria-valuenow', current);
    separator.setAttribute('aria-valuemin', min);
    separator.setAttribute('aria-valuemax', max);
  });
  for (const element of [captures, byId('condition-list')]) observer.observe(element);
  panel.addEventListener('input', () => applyFilters());
}
byId('traffic-search').addEventListener('input', () => {
  if (page === 'history') scheduleConditions();
  else applyFilters(false);
});
saveModeButton.onclick = () => changeSave(!status.incognito);
liveLimit.onchange = saveInterval.onchange = () => changeSave(status.incognito);
historyRetention.addEventListener('change', event => {
  const previous = status.retention_days;
  const days = Number(event.target.value);
  event.target.value = String(previous);
  const save = () => send({ type: 'history_retention', previous, days });
  if (days && (!previous || days < previous)) {
    dialog(t('缩短历史保留时间'), make('p', t`超过 ${days} 天的历史记录将被删除。`), save, t('保存'));
  } else save();
});

window.rechoReceive = message => {
  if (typeof message.error === 'string') message.error = t(message.error);
  if (typeof message.notice === 'string') message.notice = t(message.notice);
  const conflict = message.type === 'error' && message.request == null &&
    /^Proxy port ([0-9]+) is already in use$/.exec(message.message);
  if (conflict) {
    // The port dialog owns failed edits. The status bar follows the active listener.
    return settings.receive({...message, message: portConflictText(conflict[1])});
  }
  if (typeof message.message === 'string' && ['notice', 'error', 'close_failed', 'reset_failed'].includes(message.type)) {
    message.message = t(message.message);
  }
  settings.receive(message);
  certificates.receive(message);
  mcp.receive(message);
  switch (message.type) {
    case 'update_status':
      if (message.state === 'error' && closePending === 'update') closePending = false;
      return;
    case 'menu_action': return action(message.name, message.value ?? undefined);
    case 'window_close_requested': return closeWindow();
    case 'close_failed': closePending = false; return report(message.message, true);
    case 'clipboard_read': return message.collection_id ? collections.paste(message) : importClipboard(message);
    case 'toolbox_media': return receiveToolboxMedia(message);
    case 'window_maximized': {
      byId('window-resize').hidden = message.maximized;
      const control = document.querySelector('[data-action="window-maximize"]');
      control.title = message.maximized ? t('还原') : t('最大化');
      control.setAttribute('aria-label', control.title);
      control.querySelector('i').textContent = message.maximized ? '\ue3e0' : '\ue3c6';
      return;
    }
    case 'pending_breakpoints': {
      const badge = byId('pending-breakpoints');
      badge.hidden = !message.entries?.length;
      badge.textContent = t`断点 ${message.entries?.length ?? 0}`;
      return receiveWorkspace(message);
    }
    case 'status': {
      const listChanged = JSON.stringify(status?.enabled_list_filters) !== JSON.stringify(message.enabled_list_filters);
      const historyChanged = status?.history_expiration_revision !== message.history_expiration_revision;
      const initial = !status;
      status = message;
      if (initial && !engineGroup) {
        engineGroup = status.group || 'default';
        if (engineGroup !== 'default') selectGroup(engineGroup);
      }
      if (page === 'capture' && listChanged) { renderQuickFilters(); applyFilters(false); }
      if (historyChanged) {
        if (page === 'history') loadHistory(history.offset);
        secondaryTraffic?.receive({type: 'history_deleted'});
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
          if (id !== 'default' && options.name) group.name = options.name;
          group.options = options;
          tabs.open('capture:' + id, 0, {activate: false});
          if (options.highlights?.items.length) highlightsByGroup.set(id, {conditions: options.highlights, color: options.highlight_color || '蓝色'});
        }
        renderTabs();
        if (page === 'capture') {
          restoreGroup();
          renderFacets();
          applyFilters(false);
          scheduleConditions();
        }
      }
      break;
    case 'search_presets': presets.receive(message); break;
    case 'rows': receiveRows(message); break;
    case 'detail': case 'protocol_messages':
      detail.receive(message);
      secondaryTraffic?.receive(message);
      break;
    case 'clipboard_written':
      report(message.error ? t`无法访问剪贴板：${message.error}` : t('已复制'), Boolean(message.error));
      break;
    case 'toolbox_crypto': receiveToolboxCrypto(message); break;
    case 'request_draft': case 'request_result': case 'request_progress': case 'record_workspace': case 'composer_changed': case 'composer_socket': records.receive(message); break;
    case 'collection': collections.receive(message); break;
    case 'library': case 'library_changed': library.receive(message); break;
    case 'history':
      receiveHistory(message);
      secondaryTraffic?.receive(message);
      break;
    case 'history_delete_plan': confirmHistoryDeletion(message); break;
    case 'history_deleted':
      history.deleting = false;
      report(t`已删除 ${message.count} 条历史记录`);
      if (page === 'history') {
        captures.clearSelection();
        loadHistory();
      }
      else if (byId('navigation-sidebar').querySelector('[data-panel="history"]')) refreshNavigationHistory();
      secondaryTraffic?.receive(message);
      break;
    case 'cache_cleared':
      if (message.error) break;
      history.deleting = false;
      history.selected.clear();
      for (const [group, state] of groups) {
        state.paths.clear();
        receiveRows({type: 'rows', group, replace: true, rows: [], removed: []});
      }
      if (page === 'history') {
        captures.clearSelection();
        loadHistory();
      }
      secondaryTraffic?.receive({type: 'history_deleted'});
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
      selectGroup(message.group);
      report(t`已导入 ${message.count} 条记录`);
      break;
    }
    case 'certificate': break;
    case 'error':
      if (message.request == null) {
        history.deleting = false;
        engineGroup = status?.group;
        updateActions();
        report(message.message, true);
      } else {
        detail.receive(message);
        secondaryTraffic?.receive(message);
      }
      break;
    default: receiveWorkspace(message);
  }
};
updateClearTitle();
renderMenus();
for (const control of document.querySelectorAll('button[title]:not([aria-label])')) {
  if (!control.textContent.trim() || control.firstElementChild?.tagName === 'I' && control.children.length === 1)
    bindAttribute(control, 'aria-label', () => control.title);
}
renderSidebar();
renderWorkbenchTabs();
renderQuickFilters();
restoreConditions();
setInspector(false);
applyTheme();
updateActions();
send({ type: 'ready' });
settings.checkUpdate(true);
records.prepare();
library.refresh();
