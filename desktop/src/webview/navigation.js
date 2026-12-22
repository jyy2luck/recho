const navigationEntries = t.table(() => ({
  collections: [t('集合'), '\ue53b'],
  environments: [t('环境变量'), '\ue24a'],
  history: [t('全部历史'), '\ue889'],
  rules: [t('规则'), 'rules'],
  values: [t('规则资源'), 'values'],
  templates: [t('模板管理'), 'templates'],
  tools: [t('工具箱'), '\ue869'],
}));
const ruleNavigationParts = {rules: 'files', values: 'values', templates: 'templates'};
const navigationDocuments = new Map();

for (const button of document.querySelectorAll('#rail [data-nav]')) {
  button.setAttribute('aria-controls', 'navigation-sidebar');
  button.setAttribute('aria-expanded', 'false');
  button.firstElementChild.replaceWith(navigationIcon(button.dataset.nav));
}

function navigationIcon(kind) {
  const glyph = navigationEntries[kind]?.[1];
  if (!glyph) return;
  const icon = glyph.length === 1 ? make('i', glyph) : make('span', '', 'navigation-icon');
  icon.setAttribute('aria-hidden', 'true');
  if (glyph.length > 1) icon.dataset.icon = glyph;
  return icon;
}

const navigationWidths = new Map();
const navigationDivider = document.getElementById('navigation-divider');
resizeWith(navigationDivider.querySelector('.pane-resize'), () => byId('navigation-sidebar').clientWidth, width => {
  const size = Math.max(180, Math.min(400, width)) + 'px';
  navigationWidths.set(byId('navigation-sidebar').dataset.kind, size);
  byId('workbench').style.setProperty('--navigation-width', size);
}, 1);
document.getElementById('navigation-toggle').addEventListener('click', () => showNavigation(byId('navigation-sidebar').dataset.kind));

function showNavigation(kind, forceOpen = false) {
  const root = byId('navigation-sidebar');
  const previous = root.dataset.kind;
  const opening = kind && (forceOpen || root.hidden || previous !== kind);
  const buttons = [...document.querySelectorAll('#rail [data-nav]')];
  if (!opening && root.contains(document.activeElement)) {
    buttons.find(button => button.dataset.nav === previous)?.focus();
  }
  if (!root.hidden && previous) navigationWidths.set(previous + ':scroll', root.scrollTop);
  root.hidden = !opening;
  navigationDivider.hidden = !kind;
  byId('workbench').toggleAttribute('data-navigation', Boolean(kind));
  if (kind) {
    byId('workbench').style.setProperty('--navigation-width', navigationWidths.get(kind) ?? '260px');
    updatePaneToggle('navigation-toggle', navigationEntries[kind][0], opening);
  }
  if (opening) root.dataset.kind = kind;
  updateSidebarVisibility();
  for (const button of buttons) {
    button.setAttribute('aria-expanded', String(Boolean(opening && button.dataset.nav === kind)));
  }
  if (!opening) return;
  let panel = [...root.children].find(child => child.dataset.panel === kind);
  if (!panel) {
    panel = make('section', '', 'navigation-panel');
    panel.dataset.panel = kind;
    root.append(panel);
    if (kind === 'tools') renderToolbox(panel);
    else if (kind === 'collections' || kind === 'environments') {
      panel.classList.add('collection-sidebar');
      panel.dataset.kind = kind;
      collections.render(panel, kind);
      collections.refresh();
    } else if (kind === 'history') {
      renderHistoryDates(panel);
      refreshNavigationHistory();
    } else {
      renderRules(panel, {part: ruleNavigationParts[kind], navigation: kind});
    }
  }
  for (const child of root.children) child.hidden = child !== panel;
  root.scrollTop = navigationWidths.get(kind + ':scroll') ?? 0;
  syncNavigationSelection();
}

function syncNavigationSelection() {
  const [kind, id] = readTab(selectedTab() ?? '');
  const collection = byId('navigation-sidebar').querySelector('[data-panel="collections"]');
  if (collection) {
    const request = kind === 'composer' ? records.entries().find(entry => entry.id === id)?.collectionId : '';
    collections.selectDirectory(collection, kind === 'collection' ? id : '', request ?? '');
  }
  const environments = byId('navigation-sidebar').querySelector('[data-panel="environments"]');
  const current = kind === 'item' ? navigationDocuments.get(id) : null;
  if (environments) {
    for (const row of environments.querySelectorAll('[data-environment]')) {
      if (current?.navigation === 'environments' && current.entryId === row.dataset.environment) {
        row.setAttribute('aria-current', 'page');
      } else row.removeAttribute('aria-current');
    }
  }
  for (const view of ruleViews) {
    if (!view.navigation) continue;
    const key = current?.navigation === view.navigation ? current.entryId : null;
    view.selected = key;
    for (const row of view.items.querySelectorAll('[data-rule-key], [data-template]')) {
      row.setAttribute('aria-pressed', String((row.dataset.ruleKey ?? row.dataset.template) === key));
    }
  }
  renderHistoryDateSelection();
}

function openNavigationDocument(document, preview) {
  const id = document.navigation + ':' + document.entryId;
  if (!navigationDocuments.has(id)) navigationDocuments.set(id, document);
  openWorkbenchTab('item', id, preview);
}

function openRuleNavigationItem(view, key, title, preview) {
  const {navigation, part} = view;
  openNavigationDocument({navigation, entryId: key, title, mount(target) {
    renderRules(target, {part, document: true, selections: new Map([[part, this.entryId]])});
    target.addEventListener('input', () => pinWorkbenchTab('item:' + navigation + ':' + this.entryId));
  }}, preview);
}

function updateRuleNavigation(view, keys = new Map(), removed = new Set()) {
  const navigation = view.navigation ?? Object.keys(ruleNavigationParts).find(kind => ruleNavigationParts[kind] === view.part);
  const entries = ruleTreeEntries(view);
  for (const [id, item] of [...navigationDocuments]) {
    if (item.navigation !== navigation) continue;
    const oldTab = 'item:' + id;
    if (removed.has(item.entryId)) {
      discardTab(oldTab);
      continue;
    }
    const target = tabPanels.get(oldTab);
    const editor = [...ruleViews].find(candidate => candidate.target === target);
    const key = keys.get(item.entryId) ?? item.entryId;
    const current = entries.get(key)?.entry;
    if (!current) continue;
    item.title = current.name;
    if (item.entryId !== key) {
      item.entryId = key;
      const nextId = navigation + ':' + key;
      const nextTab = 'item:' + nextId;
      const group = tabs.groups[tabs.groupOf(oldTab)];
      navigationDocuments.delete(id);
      navigationDocuments.set(nextId, item);
      group.tabs[group.tabs.indexOf(oldTab)] = nextTab;
      if (group.active === oldTab) group.active = nextTab;
      if (collectionPreviews.delete(oldTab)) collectionPreviews.add(nextTab);
      if (target) {
        tabPanels.delete(oldTab);
        tabPanels.set(nextTab, target);
      }
    }
    if (editor && editor !== view && !editor.busy && !editor.dirty) {
      editor.data = view.data;
      selectRuleText(editor, key);
    }
  }
  for (const sidebar of ruleViews) {
    if (sidebar !== view && sidebar.navigation === navigation && !sidebar.busy) {
      if (sidebar.cancelTreeRename) {
        sidebar.refreshAfterRename = true;
        continue;
      }
      sidebar.data = view.data;
      drawRules(sidebar);
    }
  }
  refreshWorkbench();
}

function openEnvironment(environment, preview = false) {
  const entryId = environment?.id ?? '';
  openNavigationDocument({navigation: 'environments', entryId, title: environment?.name ?? t('新建环境'), mount(target) {
    const view = {kind: 'environments', target, editor: target, editId: entryId,
      tabKey: 'item:environments:' + entryId};
    target.classList.add('environment-document');
    target.environmentEditor = view;
    if (entryId) inspectWorkspaceCatalog(view, entryId);
    else editWorkspaceCatalog(view, null);
    target.addEventListener('input', () => pinWorkbenchTab(view.tabKey));
  }}, preview);
}

function saveEnvironmentDocument(view, environment) {
  const previousKey = view.tabKey;
  const [, previousId] = readTab(previousKey);
  const document = navigationDocuments.get(previousId);
  const key = 'item:environments:' + environment.id;
  if (key !== previousKey) {
    const group = tabs.groups[tabs.groupOf(previousKey)];
    group.tabs[group.tabs.indexOf(previousKey)] = key;
    if (group.active === previousKey) group.active = key;
    navigationDocuments.delete(previousId);
    navigationDocuments.set('environments:' + environment.id, document);
    tabPanels.delete(previousKey);
    tabPanels.set(key, view.target);
    view.tabKey = key;
  }
  document.entryId = environment.id;
  document.title = environment.name;
  drawWorkbenchTabs();
  syncNavigationSelection();
}

function removeEnvironmentDocument(id) {
  const key = 'item:environments:' + id;
  if (tabs.groupOf(key) === -1) return;
  discardTab(key);
  refreshWorkbench();
}

function updateEnvironmentDocuments(active) {
  for (const target of tabPanels.values()) {
    const view = target.environmentEditor;
    if (!view?.editId || !view.active || view.changedActive) continue;
    view.active.checked = active === view.editId;
  }
}

function renderHistoryDates(panel) {
  panel.replaceChildren(make('header', () => t('全部历史'), 'navigation-heading'));
  const dates = make('div', '', 'side-items history-date-list');
  dates.tabIndex = 0;
  const all = button(() => t('全部日期'), 'history-date');
  all.addEventListener('dblclick', () => openHistoryTab(null));
  dates.append(button(() => t('删除所选'), 'history-delete-dates'), all);
  for (const day of history.days) {
    const row = make('div', '', 'history-date');
    const entry = button(`${day.date}  (${day.total})`, 'history-date', day.date);
    entry.addEventListener('dblclick', () => openHistoryTab(day.date));
    const remove = button('×', 'history-delete-date', day.date);
    remove.setAttribute('aria-label', t`删除 ${day.date} 的记录`);
    row.append(entry, remove);
    dates.append(row);
  }
  panel.append(dates);
  renderHistoryDateSelection();
}

function refreshNavigationHistory() {
  send({type: 'history', request: 0, date: null, offset: 0, query: '', conditions: [], quick: {}});
}

function updateNavigationHistory(days) {
  const changed = days.length !== history.days.length ||
    days.some((day, index) => day.date !== history.days[index].date || day.total !== history.days[index].total);
  history.days = days;
  const available = new Set(days.map(day => day.date));
  for (const date of history.selected) if (!available.has(date)) history.selected.delete(date);
  const panel = byId('navigation-sidebar').querySelector('[data-panel="history"]');
  if (panel && changed) renderHistoryDates(panel);
  else renderHistoryDateSelection();
}
