function createSecondaryTraffic() {
  const root = make('section', '', 'secondary-traffic');
  root.id = 'traffic-secondary';
  root.style.cssText = 'display: flex; flex: 1; flex-direction: column; min-width: 0; min-height: 0';
  root.hidden = true;
  bindAttribute(root, 'aria-label', () => t('分屏捕获记录'));

  const toolbar = make('div', '', 'filter-toolbar');
  const search = make('input');
  search.type = 'search';
  bindAttribute(search, 'placeholder', () => t('搜索请求、方法、状态'));
  bindAttribute(search, 'aria-label', () => search.placeholder);
  search.style.flex = '1';
  const actions = make('div', '', 'filter-actions');
  const [position, columns, splitPane] = trafficMarkup;
  actions.append(position, columns);
  toolbar.append(search, actions);
  const paging = make('div', '', 'capture-toolbar');
  const remove = workspaceButton(() => t('删除所选'), () => {
    if (kind !== 'history' || history.deleting) return;
    const rows = traffic.getSelected();
    if (!rows.length) return;
    prepareHistoryDeletion({ids: rows.map(row => row.id)}, key);
    refreshActions();
  });
  remove.disabled = true;
  const previous = workspaceButton(() => t('上一页'), () => loadHistory(state.offset - 100));
  const next = workspaceButton(() => t('下一页'), () => loadHistory(state.offset + 100));
  const summary = make('span');
  summary.setAttribute('role', 'status');
  paging.append(remove, previous, next, summary);
  root.append(toolbar, paging, splitPane);
  translateMarkup(root);
  const elements = new Map();
  for (const element of root.querySelectorAll('[id]')) {
    elements.set(element.id, element);
    element.id += '-secondary';
  }
  for (const element of root.querySelectorAll('[aria-controls], [aria-labelledby]')) {
    for (const attribute of ['aria-controls', 'aria-labelledby']) {
      if (!element.hasAttribute(attribute)) continue;
      const targets = element.getAttribute(attribute).split(/\s+/);
      element.setAttribute(attribute, targets.map(id => elements.get(id)?.id ?? id).join(' '));
    }
  }
  const getElement = id => elements.get(id);
  const grid = getElement('capture-grid');
  grid.removeAttribute('aria-activedescendant');
  getElement('capture-rows').replaceChildren();
  getElement('capture-context-menu').hidden = true;
  getElement('capture-column-options').hidden = true;
  const detailPanel = getElement('detail');
  const detailToggle = getElement('detail-toggle');
  detailToggle.removeAttribute('data-action');
  getElement('detail-selection').hidden = true;
  getElement('detail-placeholder').hidden = false;
  getElement('detail-request-content').replaceChildren();
  getElement('detail-response-content').querySelector('.detail-content').replaceChildren();
  getElement('detail-response-toolbar').replaceChildren();
  detailPanel.querySelectorAll('details[open]').forEach(item => item.open = false);
  tabStores.append(root);

  let key;
  let kind;
  let id;
  let state;
  let request = Number.MAX_SAFE_INTEGER;
  let pendingHistory;
  let historySelection;
  let searchTimer;
  let detailVisible;

  const traffic = initializeCaptures({
    getElement,
    copyText,
    preferences: savedCaptureColumns,
    onSelect(rowId, reset) {
      if (reset) inspector.select(rowId);
      else inspector.refresh();
    },
    onCount() {
      if (!key) return;
      refreshActions();
      updateActions();
    },
    onActivate(_id, toggle) { setInspector(!toggle || !detailVisible); },
    onDeactivate: () => setInspector(false),
    onAction(name, rows) {
      if (name === 'hide') {
        if (kind === 'capture' && rows.length) send({type: 'hide_captures', group: id, ids: rows.map(row => row.id)});
      } else selectedAction(name, rows);
    },
  });
  const inspector = initializeDetail({getElement, send, getRow: rowId => traffic.getRow(rowId), copyText, onRuleSource: openRuleSource});
  const dock = initializeDetailDock({
    getElement,
    resizeWith,
    isVisible: () => detailVisible,
    close: () => setInspector(false),
    fitColumns: () => traffic.fitColumns(),
    onPositionChange: setDetailPosition,
  });

  function setInspector(visible) {
    if (detailVisible === visible && detailPanel.hidden === !visible) return false;
    const restoreFocus = !visible && (detailPanel.contains(document.activeElement) ||
      document.activeElement === detailToggle.previousElementSibling);
    detailVisible = visible;
    splitPane.classList.toggle('with-detail', visible);
    detailPanel.hidden = !visible;
    detailToggle.title = visible ? t('收起详情面板') : t('展开详情面板');
    detailToggle.setAttribute('aria-label', detailToggle.title);
    detailToggle.setAttribute('aria-expanded', visible);
    detailToggle.previousElementSibling.hidden = !visible;
    inspector.setVisible(visible);
    if (restoreFocus) grid.focus({preventScroll: true});
    return true;
  }

  function install(rows) {
    traffic.receive({type: 'rows', replace: true, rows: [...rows], removed: []});
  }

  function refreshActions() {
    remove.disabled = kind !== 'history' || history.deleting || !traffic.getSelected().length;
  }

  function updatePaging(loading = false) {
    previous.disabled = loading || !state.offset;
    next.disabled = loading || !state.hasMore;
    summary.textContent = loading ? t('正在读取归档…') : t`第 ${Math.floor(state.offset / 100) + 1} 页`;
  }

  function loadHistory(offset = 0, preserveSelection = false) {
    if (kind !== 'history') return;
    clearTimeout(searchTimer);
    state.offset = Math.max(0, offset);
    pendingHistory = --request;
    historySelection = preserveSelection ? state.selection : undefined;
    if (!preserveSelection) {
      state.selection = undefined;
      traffic.clearSelection();
    }
    updatePaging(true);
    send({type: 'history', request: pendingHistory, date: id || null, offset: state.offset, query: search.value.trim()});
  }

  function applySearch() {
    const query = search.value.trim().toLowerCase();
    traffic.setPredicate(query ? row =>
      [row.url, row.method, row.status, row.application].some(value => String(value ?? '').toLowerCase().includes(query)) : null);
  }

  search.addEventListener('input', () => {
    state.query = search.value;
    if (kind === 'history') {
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => loadHistory(), 150);
    } else applySearch();
  });
  detailToggle.addEventListener('click', () => setInspector(!detailVisible));
  setInspector(false);

  return {
    root,
    get key() { return key; },
    getSelected: traffic.getSelected,
    refreshActions,
    setDetailPosition: dock.setPosition,
    show(nextKey, split) {
      dock.setPosition(detailPosition[split ? 'split' : 'single']);
      if (nextKey === key) return;
      clearTimeout(searchTimer);
      if (state && !historySelection) {
        state.selection = traffic.selectionState();
        state.detailVisible = detailVisible;
        state.scroll = grid.scrollTop;
      }
      pendingHistory = undefined;
      historySelection = undefined;
      setInspector(false);
      traffic.clearSelection();
      key = nextKey;
      root.hidden = !key;
      if (!key) {
        kind = id = state = undefined;
        return;
      }
      [kind, id] = readTab(key);
      state = trafficLayouts.get(key) ?? {};
      trafficLayouts.set(key, state);
      search.value = state.query ?? '';
      paging.hidden = kind !== 'history';
      traffic.setMode(kind === 'history', kind === 'history' && !id);
      traffic.setPredicate(null);
      if (kind === 'history') {
        install([]);
        loadHistory(state.offset ?? 0, true);
      } else {
        install(groups.get(id)?.rows.values() ?? []);
        applySearch();
        traffic.restoreSelection(state.selection);
        grid.scrollTop = state.scroll ?? 0;
        setInspector(Boolean(state.detailVisible));
      }
    },
    receive(message) {
      if (message.type === 'detail' || message.type === 'protocol_messages') return inspector.receive(message);
      if (kind === 'capture' && message.type === 'rows' && (message.group ?? engineGroup) === id) return traffic.receive(message);
      if (kind !== 'history') return;
      if (message.type === 'history_deleted') {
        state.selection = traffic.selectionState();
        return loadHistory(state.offset, true);
      }
      if (message.type !== 'history' || message.request !== pendingHistory) return;
      pendingHistory = undefined;
      state.hasMore = message.has_more;
      updatePaging();
      if (message.error) {
        summary.textContent = message.error;
        return;
      }
      if (!message.rows.length && state.offset) return loadHistory(state.offset - 100);
      install(message.rows);
      if (historySelection) {
        traffic.restoreSelection(historySelection);
        historySelection = undefined;
        grid.scrollTop = state.scroll ?? 0;
        setInspector(Boolean(state.detailVisible));
      }
    },
    refreshLanguage() {
      traffic.refreshLanguage();
      inspector.refreshLanguage();
      if (kind === 'history' && state) updatePaging(Boolean(pendingHistory));
      updatePaneToggle(detailToggle.id, t('详情面板'), detailVisible);
    },
    setRunning(running) { traffic.setRunning(running); },
  };
}
