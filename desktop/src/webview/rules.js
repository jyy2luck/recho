const ruleFeatures = t.table(() => ({rewrite: t('重写'), breakpoint: t('断点'), script: t('脚本')}));
const rewriteOperations = {
  replaceRequest: ['reqBody'],
  replaceResponse: ['resBody', 'file', 'statusCode'],
  redirect: ['host', 'url'],
  modifyRequest: ['reqHeaders', 'urlParams', 'method', 'reqReplace', 'reqMerge', 'reqEdits', 'headerReplace', 'delete'],
  modifyResponse: ['resHeaders', 'replaceStatus', 'resReplace', 'resMerge', 'resEdits', 'headerReplace', 'delete'],
};
const ruleOperations = [...new Set([
  ...Object.values(rewriteOperations).flat().filter(name => name !== 'url'),
   'reqScript', 'resScript', 'afterReqScript', 'afterResScript', 'breakpoint', 'reqDelay', 'resDelay', 'includeFilter', 'excludeFilter', 'lineProps',
])];
let ruleSequence = 0;
const ruleCallbacks = new Map();
let pendingBreakpoints = [];
let breakpointView;
const deferredBreakpoints = new Set();
const ruleViews = new Set();
let ruleRefreshPending = false;
let ruleComparison;

function ruleRequest(action, callback) {
  const request = ++ruleSequence;
  const message = action.type === 'save_script_templates'
    ? {...action, request} : {type: 'rule_workspace', request, action};
  if (new TextEncoder().encode(JSON.stringify(message)).length > 512 * 1024) {
    queueMicrotask(() => callback(null, t('规则工作区请求超过 512 KiB 传输上限')));
    return;
  }
  ruleCallbacks.set(request, callback);
  send(message);
}

function ruleData(view, action, callback = () => {}, finished = () => {}, {listOperation = false} = {}) {
  view.error.textContent = '';
  view.busy = true;
  view.target.setAttribute('aria-busy', 'true');
  ruleRequest(action, (data, error) => {
    view.busy = false;
    view.target.removeAttribute('aria-busy');
    finished(error || data?.error);
    const stale = isRuleWorkspaceConflict(error);
    if (stale) ruleRefreshPending = true;
    if (!view.toolbar.isConnected) return;
    view.error.textContent = stale ? (listOperation ? t('列表已更新，请重试') : t('工作区已更新，请核对后重试')) : error || data?.error || '';
    if (!error) {
      if (!data?.error && ['save', 'move', 'save_tree', 'reorder_tree', 'delete_tree', 'rewrite_kind', 'use_script_template'].includes(action.type)) view.changed = true;
      callback(data);
    }
  });
}

function isRuleWorkspaceConflict(error) {
  return error?.startsWith('409: ');
}

function renderRules(target, {category = 'rules', part = 'files', rewriteKind = 'replaceRequest', capture, source, selections = new Map(), changed = false, focusTabs = false, navigation, document: entryDocument} = {}) {
  target.classList.toggle('rule-navigation', Boolean(navigation));
  target.classList.toggle('rule-document', Boolean(entryDocument));
  const toolbar = make('header', '', 'workspace-toolbar rule-workspace-toolbar');
  const error = make('p', '', 'workspace-error rule-workspace-error');
  error.setAttribute('role', 'alert');
  const conflict = make('p', '', 'workspace-error rule-workspace-error');
  conflict.setAttribute('role', 'status');
  const area = make('div', '', 'rule-workspace-split');
  const sidebar = make('aside', '', 'rule-workspace-sidebar');
  const actions = make('div', '', 'workspace-toolbar rule-item-actions');
  const items = make('div', '', 'rule-workspace-items');
  items.addEventListener('pointerdown', event => {
    if (event.button === 0 && event.target.closest('[data-rule-select]')) items.dataset.pointerFocus = '';
  });
  items.addEventListener('focusout', event => {
    if (!items.contains(event.relatedTarget)) delete items.dataset.pointerFocus;
  });
  items.addEventListener('keydown', event => {
    if (['Tab', 'ArrowUp', 'ArrowDown', 'Enter', ' '].includes(event.key)) delete items.dataset.pointerFocus;
  });
  const editor = make('section', '', 'rule-workspace-editor');
  const search = make('input');
  search.type = 'search';
  bindAttribute(search, 'placeholder', () => ({values: t('搜索规则资源'), templates: t('搜索模板')})[part] || t('搜索规则'));
  bindAttribute(search, 'aria-label', () => search.placeholder);
  const sidebarControls = make('div', '', 'rule-sidebar-controls');
  sidebarControls.append(search, actions);
  sidebar.append(sidebarControls, items);
  {
    area.classList.add('rule-text-workspace');
    area.append(sidebar, ruleTreeDivider(area, sidebar), editor);
  }
  target.replaceChildren(toolbar, error, conflict, area);
  const view = {target, toolbar, area, error, conflict, actions, items, editor, search, part, category, rewriteKind, selections, closedGroups: new Set(), capture, changed, focusTabs, navigation, entryDocument};
  if (part === 'templates') view.selected = selections.get(part);
  for (const other of ruleViews) if (!other.target.isConnected || other.target === target) ruleViews.delete(other);
  ruleViews.add(view);
  search.addEventListener('input', () => drawRules(view));
  loadRules(view, () => {
    if (source) showRuleSource(view, source);
    else if (capture && part === 'files') addRuleText(view, capture);

    else {
      const selection = selections.get(part);
      if (part !== 'templates' && ruleTreeEntries(view).has(selection)) selectRuleText(view, selection);
    }
  });
}

function loadRules(view, after) {
  ruleData(view, {type: 'load', part: view.part === 'templates' ? 'files' : view.part}, data => {
    view.data = data;
    reconcileRuleDrafts(view);
    drawRules(view);
    after?.();
  });
}

function syncOpenRuleViews() {
  if (!ruleRefreshPending || ruleCallbacks.size) return;
  ruleRefreshPending = false;
  if (![...ruleViews].some(view => view.target.isConnected && view.part !== 'templates')) return;
  ruleRequest({type: 'sync'}, (data, error) => {
    if (ruleCallbacks.size || ruleRefreshPending) {
      ruleRefreshPending = true;
    } else if (!error) {
      applyRuleSnapshots(data);
    } else {
      ruleComparison?.refreshFailed(error);
    }
  });
}

function refreshOpenRuleViews() {
  ruleRefreshPending = true;
  syncOpenRuleViews();
}

function applyRuleSnapshots(data) {
  const entries = {};
  for (const part of ['files', 'values']) {
    entries[part] = new Map(data[part][part].map(entry => [ruleTextKey(part, entry), entry]));
  }
  if (ruleComparison) ruleComparison.update(entries[ruleComparison.part].get(ruleComparison.key));
  for (const view of ruleViews) {
    const {part, selected, data: previous} = view;
    const next = data[part];
    if (!next || !view.target.isConnected) continue;
    if (view.cancelTreeRename) {
      view.refreshAfterRename = true;
      continue;
    }
    const changed = key => JSON.stringify(previous?.[key]) !== JSON.stringify(next[key]);
    if (!Object.keys(next).some(key => key !== part && changed(key))) continue;
    const before = storedRuleText(view, selected);
    const current = entries[part].get(selected);
    const hasDraft = ruleDrafts.has(selected);
    view.data = next;
    reconcileRuleDrafts(view);
    const editorChanged = !before || !current || !sameRuleText(before, current) ||
      changed('valueCompletions') || changed('diagnostics') || changed('valueReferencesById');
    if (!hasDraft && editorChanged && view.editor.querySelector('[data-rule-source]')) {
      refreshRuleTree(view, selected, true);
    } else {
      drawRules(view);
    }
  }
  for (const item of navigationDocuments.values()) {
    const entry = entries[ruleNavigationParts[item.navigation]]?.get(item.entryId);
    if (entry) item.title = entry.name;
  }
  drawWorkbenchTabs();
}

function withRuleConfirmation(view, callback, message) {
  if (view.busy) return;
  if (view.dirty || message) {
    const previousFocus = document.activeElement;
    const confirmation = make('div', '', 'workspace-toolbar rule-confirm');
    const keep = workspaceButton(message ? t('取消') : t('继续编辑'), () => {
      confirmation.remove();
      previousFocus?.focus();
    });
    confirmation.setAttribute('role', 'group');
    confirmation.setAttribute('aria-label', message || t('放弃未保存的修改？'));
    confirmation.append(make('p', message || t('放弃未保存的修改？')), workspaceButton(message ? t('确定') : t('放弃修改'), () => {
      confirmation.remove();
      callback();
    }), keep);
    view.target.querySelector('.rule-confirm')?.remove();
    view.error.after(confirmation);
    confirmation.scrollIntoView({block: 'nearest'});
    keep.focus();
  } else callback();
}

const ruleModal = document.getElementById('shell-dialog');
ruleModal.addEventListener('close', () => {
  if (!ruleModal.open || !breakpointView?.root.isConnected) breakpointView = null;
  if (!ruleModal.open) closeRuleTreeMenu?.();
  showNextBreakpoint();
});

function switchRuleTab(view, part, category = 'rules') {
  if (view.part === part && view.category === category) return;
  const focusTabs = view.toolbar.contains(document.activeElement) && document.activeElement.matches('.view-tab');
  withRuleConfirmation(view, () => {
    view.selections.set(view.part, view.selected);
    renderRules(view.target, {part, category, selections: view.selections, changed: view.changed, focusTabs});
  });
}

function drawRules(view) {
  const {part, category, rewriteKind, toolbar, area, actions, items, search} = view;
  const focusTabs = toolbar.contains(document.activeElement) && document.activeElement.matches('.view-tab') ||
    view.focusTabs && document.activeElement === document.body;
  view.focusTabs = false;
  showRuleDraftConflict(view);
  toolbar.replaceChildren();
  const switchTab = (nextPart, nextCategory) => switchRuleTab(view, nextPart, nextCategory);
  if (view.navigation) {
    const heading = make('h2', navigationEntries[view.navigation][0]);
    view.draftCount = make('span', ruleDraftCount(part) || '', 'rule-draft-count');
    view.draftCount.title = t('当前草稿');
    heading.append(view.draftCount);
    toolbar.append(heading);
  } else if (category !== 'breakpoint' && !view.entryDocument) {
    const parts = workspaceTabList(() => t('规则工作区'));
    for (const [key, label] of [['files', t('规则')], ['values', t('规则资源')], ['templates', t('模板管理')]]) {
      const selected = part === key;
      parts.append(workspaceTab(label, area, () => switchTab(key), selected));
    }
    toolbar.append(parts);
    if (focusTabs) parts.querySelector('[aria-selected="true"]')?.focus({preventScroll: true});
  }
  if (category === 'breakpoint') {
    const current = view.data?.features?.[category] !== false;
    const toggle = networkInput(toolbar, t('启用') + ruleFeatures[category], current, 'checkbox');
    toggle.addEventListener('change', () => {
      const enabled = toggle.checked;
      if (view.busy) { toggle.checked = current; return; }
      ruleData(view, {type: 'feature', feature: category, enabled, expected: current}, () => loadRules(view));
    });
    toolbar.append(workspaceButton(t('待处理断点 (') + pendingBreakpoints.length + ')', openBreakpointQueue));
  }
  const tools = make('div', '', 'workspace-toolbar rule-workspace-tools');
  if (view.entryDocument && part !== 'templates') {
    const save = workspaceButton(() => t('保存'), () => view.editor.ruleSave?.());
    save.title = t('保存 (') + shortcutLabel('S') + ')';
    const edit = command => {
      const source = view.editor.querySelector('[data-rule-source]');
      if (!source || view.busy) return;
      source.focus();
      document.execCommand(command);
    };
    view.discardButton = workspaceButton(() => t('放弃修改'), () => {
      const key = view.selected;
      if (view.busy || !ruleDrafts.has(key)) return;
      dialog(t('放弃修改？'), make('p', () => t('未保存的修改将会丢失。')), () => {
        const existing = storedRuleText(view, key);
        discardRuleDraft(view, key);
        if (!existing) {
          updateRuleNavigation(view, new Map(), new Set([key]));
          refreshWorkbench();
        }
      }, t('放弃修改'), {danger: true});
    });
    view.discardButton.disabled = !ruleDrafts.has(view.selected);
    tools.append(workspaceButton(() => t('撤销'), () => edit('undo')), workspaceButton(() => t('重做'), () => edit('redo')), view.discardButton, save);
  }
  if (part === 'files' || part === 'templates') {
    const templates = workspaceButton(() => t('脚本模板 ▾'), event => openScriptTemplateMenu(view, event));
    templates.setAttribute('aria-haspopup', 'menu');
    tools.append(templates, ruleMenuButton(view, t('规则工具'), [
      [t('重写语法帮助'), openRewriteHelp],
      [t('脚本语法帮助'), openScriptHelp],
      [t('脚本控制台'), openRuleLogs],
      [t('Python 环境'), openScriptRuntime],
    ]));
  }
  if (part === 'templates') {
    toolbar.append(tools);
    return drawScriptTemplates(view);
  }
  const importRules = () => withRuleConfirmation(view, openRuleTransfer);
  tools.append(part === 'values' ? workspaceButton(() => t('导入'), importRules) : ruleMenuButton(view, t('导入'), [
    [t('从文件导入…'), importRules],

  ]));
  tools.append(
    workspaceButton(part === 'values' ? t('导出规则资源') : t('导出规则'), () => exportRules(part === 'values')),
    workspaceButton(() => t('刷新'), () => {
      withRuleConfirmation(view, () => {
        view.dirty = false;
        loadRules(view, () => {
          if (view.selected) selectRuleText(view, view.selected);
        });
      });
    }),
  );
  toolbar.append(tools);

  return drawRuleTree(view);
}

function ruleId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, '0')).join('');
}

function ruleArea(parent, label, value, rows = 10) {
  const control = networkInput(parent, label, value.split('\n'), 'lines');
  control.rows = rows;
  control.spellcheck = false;
  return control;
}

function highlightRuleLine(line, style, content, operations) {
  if (style) {
    content.append(make('span', line, style));
    return;
  }
  let first = true;
  for (const token of line.match(/\s+|#[\s\S]*|[A-Za-z]+:\/\/\{[^}]*\}(?=\s|$)|\S+/g) ?? []) {
    const operation = token.indexOf('://');
    if (token.startsWith('#')) {
      content.append(make('span', token, 'rule-comment'));
    } else if (operation > 0 && operations.includes(token.slice(0, operation))) {
      content.append(make('span', token.slice(0, operation + 3), 'rule-operation'),
        make('span', token.slice(operation + 3), 'rule-operand'));
      first = false;
    } else if (first && token.trim()) {
      content.append(make('span', token, 'rule-pattern'));
      first = false;
    } else {
      content.append(token);
    }
  }
}

const scriptSyntax = {
  python: {
    keywords: new Set('and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield'.split(' ')),
    tokens: /(?<comment>#.*)|(?:\b(?:br|rb|fr|rf|[bfru]))?(?<string>"""|'''|"|')|(?<number>\b0[xob][\da-f_]+|\b\d[\d_]*(?:\.[\d_]*)?(?:e[+-]?[\d_]+)?j?|\.\d[\d_]*(?:e[+-]?[\d_]+)?j?)|(?<word>[\p{ID_Start}_][\p{ID_Continue}]*)/giu,
  },
  javascript: {
    keywords: new Set('async await break case catch class const continue debugger default delete do else export extends false finally for function if import in instanceof let new null of return static super switch this throw true try typeof undefined var void while with yield'.split(' ')),
    tokens: /(?<comment>\/\/.*)|(?<block>\/\*)|(?<string>["'\x60])|(?<number>\b0[xob][\da-f_]+n?|\b\d[\d_]*(?:\.[\d_]*)?(?:e[+-]?[\d_]+)?n?|\.\d[\d_]*(?:e[+-]?[\d_]+)?)|(?<word>[\p{ID_Start}_$][\p{ID_Continue}$]*)/giu,
  },
};

function scriptStringEnd(line, start, delimiter) {
  if (delimiter === '*/') {
    const close = line.indexOf(delimiter, start);
    return close < 0 ? -1 : close + delimiter.length;
  }
  for (let index = start; index < line.length; index++) {
    if (line[index] === '\\') index++;
    else if (line.startsWith(delimiter, index)) return index + delimiter.length;
  }
  return -1;
}

// shortcut: string interpolation and JavaScript regex literals need a parser for syntax inside them.
function highlightScriptLine(line, syntax, delimiter, content) {
  let cursor = 0;
  let definition = false;
  const {tokens, keywords} = syntax;
  while (cursor < line.length) {
    if (delimiter) {
      const end = scriptStringEnd(line, cursor, delimiter);
      const klass = delimiter === '*/' ? 'rule-code-comment' : 'rule-code-string';
      content?.append(make('span', line.slice(cursor, end < 0 ? line.length : end), klass));
      if (end < 0) break;
      cursor = end;
      delimiter = '';
      continue;
    }
    tokens.lastIndex = cursor;
    const match = tokens.exec(line);
    if (!match) {
      content?.append(line.slice(cursor));
      break;
    }
    const {comment, block, string, number, word} = match.groups;
    const keyword = keywords.has(word);
    const plain = line.slice(cursor, match.index);
    if (plain) content?.append(plain);
    const klass = comment || block ? 'rule-code-comment'
      : string ? 'rule-code-string'
      : number ? 'rule-code-number'
      : keyword ? 'rule-code-keyword'
      : word && definition && /^\s*\*?\s*$/.test(plain) ? 'rule-code-definition' : '';
    if (klass) content?.append(make('span', match[0], klass));
    else content?.append(match[0]);
    definition = keyword && (word === 'def' || word === 'function' || word === 'class');
    delimiter = block ? '*/' : string ?? '';
    cursor = tokens.lastIndex;
  }
  if (delimiter === '"' || delimiter === "'") {
    const trailingBackslashes = line.match(/\\+$/)?.[0].length ?? 0;
    if (trailingBackslashes % 2 === 0) return '';
  }
  return delimiter;
}

function highlightHttpLine(line, index, firstBodyLine, content) {
  if (index === 0) {
    const request = /^(\S+)([ \t]+\S+[ \t]+)(HTTP\/\d(?:\.\d)?)([ \t]*)$/.exec(line);
    if (request) {
      content.append(make('span', request[1], 'rule-code-keyword'), request[2],
        make('span', request[3], 'rule-code-number'), request[4]);
      return;
    }
  } else if (firstBodyLine === -1 || index < firstBodyLine) {
    const header = /^([^:\s]+)(:.*)$/.exec(line);
    if (header) {
      content.append(make('span', header[1], 'rule-code-string'), header[2]);
      return;
    }
  }
  content.append(line);
}

function editorPattern(query, sensitive, whole, regex) {
  let pattern = regex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (whole) pattern = '(?<![\\p{L}\\p{N}_])(?:' + pattern + ')(?![\\p{L}\\p{N}_])';
  return new RegExp(pattern, sensitive ? 'gmu' : 'gimu');
}

function attachEditorSearch(editor, panel, source) {
  const bar = make('span', '', 'editor-find');
  const layer = make('span', '', 'editor-matches');
  layer.setAttribute('aria-hidden', 'true');
  const query = make('input');
  query.type = 'search';
  bindAttribute(query, 'placeholder', () => t('查找'));
  bindAttribute(query, 'aria-label', () => t('在当前编辑器中查找'));
  const count = make('span');
  count.setAttribute('role', 'status');
  let matches = [], index = 0;
  function control(name, title, action) {
    const button = workspaceButton(name, action);
    bindAttribute(button, 'title', title);
    bindAttribute(button, 'aria-label', title);
    return button;
  }
  const flags = [['Aa', () => t('区分大小写')], ['ab', () => t('全词匹配')], ['.*', () => t('正则表达式')]].map(([name, title]) => {
    const button = control(name, title, () => {
      button.setAttribute('aria-pressed', button.getAttribute('aria-pressed') !== 'true');
      search();
      query.focus();
    });
    button.setAttribute('aria-pressed', 'false');
    return button;
  });
  const prev = control('↑', () => t('上一项'), () => move(-1));
  const next = control('↓', () => t('下一项'), () => move(1));
  function close() {
    bar.hidden = true;
    layer.remove();
    layer.replaceChildren();
    layer.matchSource = '';
    matches = [];
    source.focus({preventScroll: true});
  }
  bar.append(query, ...flags, count, prev, next, control('×', () => t('关闭查找'), close));
  bar.hidden = true;
  editor.append(bar);
  function align() {
    if (bar.hidden) return;
    layer.style.width = source.clientWidth + 'px';
    layer.style.height = source.clientHeight + 'px';
    layer.style.whiteSpace = getComputedStyle(source).whiteSpace;
    layer.scrollTop = source.scrollTop;
    layer.scrollLeft = source.scrollLeft;
  }
  function move(delta, reveal = true) {
    if (!matches.length) return;
    matches[index].classList.remove('current');
    index = (index + delta + matches.length) % matches.length;
    const mark = matches[index];
    mark.classList.add('current');
    count.textContent = (index + 1) + '/' + matches.length + (matches.length === 10000 ? '+' : '');
    if (!reveal) return;
    source.scrollTop = mark.offsetTop - source.clientHeight / 2;
    source.scrollLeft = mark.offsetLeft - source.clientWidth / 2;
    align();
  }
  function search(reveal = true) {
    if (bar.hidden) return;
    matches = [];
    let pattern;
    count.textContent = query.value ? t('无结果') : '';
    try {
      if (query.value) pattern = editorPattern(query.value, ...flags.map(b => b.getAttribute('aria-pressed') === 'true'));
    } catch {
      count.textContent = t('正则无效');
    }
    layer.matchSource = pattern ? source.value : '';
    renderMatchSource(layer, pattern, matches);
    prev.disabled = next.disabled = !matches.length;
    index = 0;
    align();
    move(0, reveal);
  }
  query.oninput = () => search();
  bar.oninput = event => event.stopPropagation();
  bar.onclick = event => event.stopPropagation();
  source.addEventListener('input', () => search(false));
  source.addEventListener('scroll', align);
  editor.addEventListener('keydown', event => {
    if (event.isComposing || event.altKey) return;
    const mod = event.ctrlKey || event.metaKey;
    if (mod && event.key.toLowerCase() === 'f') {
      const selected = source.value.slice(source.selectionStart, source.selectionEnd);
      if (selected && event.target === source) query.value = selected;
      bar.hidden = false;
      panel.append(layer);
      query.focus();
      query.select();
      search();
    } else if (bar.hidden) return;
    else if (event.key === 'Escape') close();
    else if (event.key === 'F3' || (mod && event.key.toLowerCase() === 'g') ||
        (event.target === query && event.key === 'Enter')) move(event.shiftKey ? -1 : 1);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }, true);
  return align;
}

function decorateRuleSource(source, language, operations = ruleOperations, diffMarker) {
  const plain = language === 'text';
  const http = language === 'http';
  const syntax = scriptSyntax[language];
  const field = source.parentElement;
  const editor = make('span', '', 'rule-source-editor');
  if (plain) editor.classList.add('rule-plain-editor');
  if (syntax) editor.classList.add('rule-code-editor');
  const gutter = make('span', '', 'rule-source-gutter');
  const numbers = make('span');
  const panel = make('span', '', 'rule-source-panel');
  const overlay = plain ? null : make('span', '', 'rule-source-overlay');
  const content = overlay && make('span');
  gutter.setAttribute('aria-hidden', 'true');
  gutter.append(numbers);
  if (overlay) {
    overlay.setAttribute('aria-hidden', 'true');
    overlay.append(content);
    panel.append(overlay);
    source.wrap = 'off';
  }
  panel.append(source);
  editor.append(gutter, panel);
  field.classList.add('rule-source-field');
  field.append(editor);
  const alignSearch = attachEditorSearch(editor, panel, source);

  let lines, styles, firstBodyLine, renderedStart, renderedEnd, changedLines;
  function render() {
    const {clientWidth, clientHeight, scrollTop, scrollLeft} = source;
    if (plain) {
      numbers.style.width = `${clientWidth}px`;
      numbers.style.transform = `translateY(${-scrollTop}px)`;
      return;
    }
    if (!clientHeight) return;
    const style = getComputedStyle(source);
    const lineHeight = parseFloat(style.lineHeight);
    const first = Math.max(0, Math.floor((scrollTop - parseFloat(style.paddingTop)) / lineHeight));
    const last = Math.min(lines.length, Math.ceil((scrollTop + clientHeight) / lineHeight));
    if (first !== renderedStart || last !== renderedEnd) {
      const rows = document.createDocumentFragment();
      const lineNumbers = [];
      for (let index = first; index < last; index++) {
        const changed = changedLines?.includes(index + 1);
        lineNumbers.push((changed ? diffMarker : '') + (index + 1));
        const row = changed ? make('span', '', 'rule-diff-line') : rows;
        if (diffMarker) row.append(lines[index]);
        else if (syntax) highlightScriptLine(lines[index], syntax, styles[index], row);
        else if (http) highlightHttpLine(lines[index], index, firstBodyLine, row);
        else highlightRuleLine(lines[index], styles[index], row, operations);
        if (changed) rows.append(row);
        rows.append('\n');
      }
      numbers.textContent = lineNumbers.join('\n');
      content.replaceChildren(rows);
      renderedStart = first;
      renderedEnd = last;
    }
    overlay.style.width = `${clientWidth}px`;
    overlay.style.height = `${clientHeight}px`;
    const offset = first * lineHeight - scrollTop;
    numbers.style.transform = `translateY(${offset}px)`;
    content.style.transform = `translate(${-scrollLeft}px, ${offset}px)`;
  }

  function update() {
    const previous = lines ?? [];
    lines = source.value.split('\n');
    editor.style.setProperty('--rule-line-digits', `${String(lines.length).length + (diffMarker ? 1 : 0)}ch`);
    if (plain) {
      // Match the textarea's wrapping so each number stays on its logical line.
      while (numbers.childElementCount > lines.length) numbers.lastElementChild.remove();
      const rows = document.createDocumentFragment();
      for (const [index, line] of lines.entries()) {
        if (index < previous.length) {
          if (previous[index] !== line) numbers.children[index].textContent = line;
          continue;
        }
        const row = make('span', line);
        row.dataset.line = index + 1;
        rows.append(row);
      }
      numbers.append(rows);
      render();
      return;
    }
    if (diffMarker) {
      renderedStart = undefined;
      render();
      return;
    }
    if (http) firstBodyLine = lines.indexOf('', 1);
    else {
      let embedded = false;
      let delimiter = '';
      styles = lines.map(line => {
        if (syntax) {
          const opened = delimiter;
          delimiter = highlightScriptLine(line, syntax, delimiter);
          return opened;
        }
        if (embedded ? line.trim() === '```' : line.trimStart().startsWith('```')) {
          embedded = !embedded;
          return 'rule-fence';
        }
        return embedded ? 'rule-operand' : '';
      });
    }
    renderedStart = undefined;
    render();
  }

  source.addEventListener('input', update);
  source.addEventListener('scroll', render);
  const resize = new ResizeObserver(() => {
    if (source.isConnected) { render(); alignSearch(); }
    else resize.disconnect();
  });
  resize.observe(source);
  update();
  return changed => {
    changedLines = changed;
    renderedStart = undefined;
    render();
  };
}

function defaultRuleFile({group = '', url: address, method: requestMethod, captureAction} = {}) {
  let name = t('新建规则');
  let text = '';
  if (address) {
    try { name = t('规则 ') + new URL(address).host; } catch {}
    const pattern = '$' + address.replace(/\s/g, encodeURIComponent);
    const method = /^[A-Z]+$/i.test(requestMethod ?? '') ? ' includeFilter://m:' + requestMethod : '';
    const action = captureAction === 'add-script' ? ' reqScript://{A.check}' : captureAction === 'add-breakpoint' ? ' breakpoint://request' : '';
    text = pattern + action + method + (method && !action ? ' ' : '');
  }
  return {name, group, enabled: false, text};
}

function focusRuleLine(control, line, expected) {
  const lines = control.value.split('\n');
  let index = Math.max(0, Number(line) - 1);
  if (expected && lines[index] !== expected) index = lines.indexOf(expected);
  if (index < 0 || index >= lines.length) return;
  const start = lines.slice(0, index).reduce((size, line) => size + line.length + 1, 0);
  control.focus();
  control.setSelectionRange(start, start + lines[index].length);
  control.scrollTop = Math.max(0, index * (parseFloat(getComputedStyle(control).lineHeight) || 18) - control.clientHeight / 2);
}

function showRuleSource(view, source) {
  const candidates = (view.data?.files ?? []).filter(item => item.name === source.file);
  const sourceLines = (view.data?.lines ?? []).filter(item => item.file === source.file && item.line === source.line
    && (!source.text || item.text === source.text));
  let entry = candidates.find(item => (item.group || '') === (source.group || ''));
  if (!source.group && sourceLines.length === 1) {
    entry = candidates.find(item => (item.group || '') === (sourceLines[0].group || '')) ?? entry;
  }
  if (!entry && !source.group && candidates.length === 1) [entry] = candidates;
  if (!entry) {
    view.error.textContent = candidates.length > 1 ? t('请在左侧选择对应文件夹下的同名规则') : t('规则文件已移除');
    return;
  }
  const match = sourceLines.find(item => (item.group || '') === (entry.group || ''));
  const key = ruleTextKey(view.part, entry);
  const control = selectRuleText(view, key);
  drawRules(view);
  if (control) focusRuleLine(control, source.line, source.text);
  const status = match?.editableStatus;
  if (!status) return;
  const row = make('div', '', 'workspace-toolbar');
  const value = networkInput(row, () => t('响应状态码'), status.code, 'number');
  value.min = 200;
  value.max = 599;
  row.append(workspaceButton(() => t('更新草稿'), () => {
    if (!control || view.busy || ruleDrafts.has(key) || !value.reportValidity()) return;
    const lines = entry.text.split('\n');
    const bytes = new TextEncoder().encode(lines[match.line - 1]);
    const decode = bytes => new TextDecoder().decode(bytes);
    if (decode(bytes.slice(status.start, status.end)) !== String(status.code)) {
      view.error.textContent = t('文件规则已变更，请刷新后重新选择。');
      return;
    }
    lines[match.line - 1] = decode(bytes.slice(0, status.start)) + value.value + decode(bytes.slice(status.end));
    control.value = lines.join('\n');
    control.dispatchEvent(new Event('input', {bubbles: true}));
    focusRuleLine(control, source.line);
    row.remove();
  }));
  if (!ruleDrafts.has(key)) {
    view.sourceAction = row;
    view.items.before(row);
  }
}

function openRulesTab(options, captureTab) {
  const key = 'page:rules';
  const target = tabPanels.get(key);
  const view = [...ruleViews].find(item => item.target === target);
  if (isTrafficTab(captureTab)) placeRulesBesideCapture(tabs, captureTab, key);
  else tabs.open(key);
  refreshWorkbench(view ? undefined : options);
  if (!options || !view) return focusTab(key);
  if (view.busy) return report(t('规则工作区正在处理，请稍后重试'), true);
  withRuleConfirmation(view, () => {
    view.selections.set(view.part, view.selected);
    renderRules(target, {selections: view.selections, changed: view.changed, ...options});
    focusTab(key);
  });
}

function openCaptureRule(action, record, captureTab) {
  const category = action === 'add-breakpoint' ? 'breakpoint' : 'rules';
  openRulesTab({category, capture: {...record, captureAction: action}}, captureTab);
}

function openRuleSource(source) {
  if (source?.file) openRulesTab({part: 'files', source});
}

function openRewriteHelp() {
  openRuleHelp('rewrite_help', t('重写语法帮助'));
}

function openScriptHelp() {
  openRuleHelp('script_help', t('脚本语法帮助'));
}

function openRuleHelp(type, title) {
  ruleRequest({type}, (data, error) => {
    if (error) return report(error, true);
    const content = make('article', '', 'rule-help');
    content.tabIndex = 0;
    content.autofocus = true;
    // The host renders the bundled Markdown and escapes raw HTML.
    content.innerHTML = data.html;
    dialog(title, content);
  });
}

function saveActiveRule() {
  if (byId('shell-dialog').open) return false;
  const target = tabPanels.get(selectedTab());
  if (target?.environmentEditor?.save) {
    target.environmentEditor.save();
    return true;
  }
  const editor = target?.querySelector('.rule-workspace-editor');
  if (!editor?.ruleSave) return false;
  editor.ruleSave();
  return true;
}

function appendScriptLogs(root, filter = {}) {
  const status = make('p', () => t('正在读取…'), 'muted');
  const logs = make('div', '', 'rule-preview rule-script-output');
  logs.tabIndex = 0;
  bindAttribute(logs, 'aria-label', () => t('脚本日志'));
  logs.hidden = true;
  let timer;
  let pending;
  let since = 0;
  let hasLogs = false;
  const visible = () => root.isConnected && !root.closest('[hidden], dialog:not([open])');
  function refresh() {
    if (!visible() || pending) return;
    pending = true;
    clearTimeout(timer);
    ruleRequest({type: 'script_logs', ...filter, since}, (data, error) => {
      pending = false;
      if (!visible()) return;
      if (data?.logs) {
        const entries = data.logs;
        hasLogs = entries.length > 0;
        const tail = logs.scrollTop + logs.clientHeight >= logs.scrollHeight - 2;
        logs.hidden = !hasLogs;
        logs.replaceChildren(...entries.map(log => {
          const time = new Date(log.timestamp).toLocaleTimeString();
          const phase = log.phase === 'response' ? t('响应') : t('请求');
          const message = make('div', '', 'rule-script-output-entry');
          message.append(
            make('div', `${time} · ${phase} · ${log.url}`, 'muted'),
            make('pre', log.text, log.error ? 'rule-script-output-error' : ''),
          );
          return message;
        }));
        if (tail) logs.scrollTop = logs.scrollHeight;
      }
      since = data?.revision ?? since;
      status.textContent = error ?? (hasLogs ? '' : t('暂无脚本日志'));
      status.hidden = !status.textContent;
      timer = setTimeout(refresh, filter.value_id ? 250 : 1500);
    });
  }
  if (!filter.value_id) root.append(workspaceButton(() => t('刷新'), refresh));
  root.append(status, logs);
  queueMicrotask(refresh);
}

function openRuleLogs() {
  const root = make('div');
  appendScriptLogs(root);
  dialog(t('脚本日志'), root);
}

function openScriptRuntime() {
  const form = make('fieldset', '', 'workspace-editor');
  const executable = networkInput(form, () => t('Python 3 可执行文件'), '');
  executable.required = true;
  executable.disabled = true;
  executable.placeholder = 'python3';
  const status = make('p', () => t('正在读取…'), 'workspace-error');
  let expected;
  const save = workspaceButton(() => t('保存'), () => {
    if (!executable.reportValidity()) return;
    if (!executable.value.trim()) { status.textContent = t('请输入 Python 命令或可执行文件路径。'); return; }
    save.disabled = executable.disabled = true;
    ruleRequest({type: 'script_runtime', executable: executable.value.trim(), expected}, (_, error) => {
      if (!form.isConnected) return;
      save.disabled = executable.disabled = false;
      status.textContent = error ?? '';
      if (!error) {
        byId('shell-dialog').close();
        openRulesTab();
      }
    });
  });
  save.disabled = true;
  const footer = make('div', '', 'workspace-toolbar');
  footer.append(save, workspaceButton(() => t('返回规则'), () => {
    byId('shell-dialog').close();
    openRulesTab();
  }));
  form.append(status, footer);
  dialog(t('Python 环境'), form);
  ruleRequest({type: 'script_runtime'}, (data, error) => {
    if (!form.isConnected) return;
    status.textContent = error ?? '';
    if (error) return;
    executable.value = expected = data.executable;
    save.disabled = executable.disabled = false;
  });
}

function exportRules(values, folder) {
  ruleRequest({type: 'export', values, folder}, (data, error) => {
    if (error) report(error, true);
    else if (data.name) report(t('已导出 ') + data.name);
  });
}

function openRuleTransfer({view, folder} = {}) {
  const root = make('fieldset', '', 'workspace-editor');
  const sources = make('div', '', 'workspace-toolbar');
  const state = make('p', '', 'muted rule-transfer-status');
  state.setAttribute('role', 'status');
  const results = make('div');
  let files = {};
  let preview;
  let choices = {};
  function request(action, callback) {
    root.disabled = true;
    state.classList.remove('workspace-error');
    state.textContent = t('正在处理…');
    ruleRequest(action, (data, error) => {
      root.disabled = false;
      state.classList.toggle('workspace-error', Boolean(error));
      state.textContent = error ?? '';
      if (!error && root.isConnected) callback(data);
    });
  }
  function draw() {
    sources.replaceChildren();
    const sourcesToPick = view?.part === 'values' ? [['values', t('Values 文件')]] :
      [['rules', t('规则文件或 Recho 导出包')], ['values', t('Values 文件')]];
    for (const [part, label] of sourcesToPick) {
      sources.append(workspaceButton(files[part] || label + '…', () => request({type: 'pick_import', values: part === 'values'}, data => {
        files = data;
        preview = undefined;
        choices = {};
        draw();
      })));
      if (files[part]) sources.append(workspaceButton(() => t('移除'), () => request({type: 'remove_import', values: part === 'values'}, data => {
        files = data;
        preview = undefined;
        choices = {};
        draw();
      })));
    }
    inspect.disabled = !files.rules && !files.values;
    results.replaceChildren();
    commit.disabled = true;
    if (!preview) return;
    const {files: count, values} = preview.counts;
    results.append(make('p', count + t(' 份规则文件 · ') + values + t(' 个 Values')));
    function updateCommit() {
      commit.disabled = !preview.canImport || (preview.conflicts ?? []).some(item => !choices[item.key]);
    }
    for (const item of preview.conflicts ?? []) {
      const control = networkInput(results, item.kind + ' · ' + item.name, choices[item.key] || '', {'': t('请选择'), keep: t('保留现有'), replace: t('替换现有')});
      control.addEventListener('change', () => {
        if (control.value) choices[item.key] = control.value;
        else delete choices[item.key];
        commit.disabled = true;
        state.classList.remove('workspace-error');
        state.textContent = t('冲突选择已更改，请重新预览导入。');
      });
      if (item.affected?.length) results.append(make('p', t('受影响 · ') + item.affected.join('、'), 'muted'));
    }
    for (const item of preview.diagnostics ?? []) results.append(make('p', item.file + ':' + item.line + ' ' + item.message, 'muted'));
    updateCommit();
  }
  const destination = {folder, values_only: view?.part === 'values'};
  const inspect = workspaceButton(() => t('预览导入'), () => request({type: 'import', choices, ...destination}, data => { preview = data; draw(); }));
  const commit = workspaceButton(() => t('导入'), () => request({type: 'import', choices, ...destination, expected: preview.expected}, data => {
    byId('shell-dialog').close();
    report(t('已导入规则与 Values'));
    const rulesPage = [...ruleViews].find(view => view.target === byId('workspace-page'));
    if (rulesPage && !rulesPage.dirty) loadRules(rulesPage, () => {
      if (folder && rulesPage.part !== 'templates' && rulesPage.part !== 'rules') {
        openRuleTreePath(rulesPage, folder);
        refreshRuleTree(rulesPage);
      }
    });
    if (data.firstFile && !folder) openRuleSource({file: data.firstFile, group: data.firstFileGroup, line: 1});
  }));
  const label = view?.part === 'values' ? t('导入 Values') : t('导入规则与 Values');
  const hint = view?.part === 'values' ? t('支持 Recho (.json) 和 Whistle Values (.txt)。') :
    t('支持 Recho (.json) 和 Whistle (.txt)，可同时导入规则与 Values。');
  root.append(make('p', hint, 'muted'), sources, results, state, inspect, commit);
  dialog(folder ? label + t('到「') + folder + '」' : label, root);
  request({type: 'clear_import'}, draw);
}

function breakpointTitle(item) {
  return (item.phase === 'request' ? t('请求') : t('响应')) + t('断点 · ') + item.ruleName;
}

function openBreakpointQueue() {
  const root = make('div', '', 'workspace-editor');
  for (const item of pendingBreakpoints) root.append(workspaceButton([breakpointTitle(item), item.request.method, item.request.url].join(' · '), () => openBreakpoint(item)));
  if (!pendingBreakpoints.length) root.append(make('p', () => t('暂无待处理断点'), 'muted'));
  dialog(t('待处理断点'), root);
}

function openBreakpoint(item) {
  const root = make('div', '', 'workspace-editor');
  const fields = make('fieldset', '', 'workspace-editor');
  const state = make('p', '', 'workspace-error');
  const footer = make('div', '', 'workspace-toolbar');
  const view = {item, root, state, waiting: false};
  breakpointView = view;
  let read;
  function update() {
    const live = pendingBreakpoints.some(entry => entry.id === item.id);
    fields.disabled = view.waiting || !live;
    drop.disabled = view.waiting || !live;
    resume.disabled = view.waiting || !live || !read;
    if (!live) state.textContent = t('断点已失效，请求已结束、取消或超时。');
  }
  function load() {
    view.waiting = true;
    update();
    fields.replaceChildren(make('p', () => t('正在读取报文…'), 'muted'));
    ruleRequest({type: 'breakpoint', id: item.id}, (data, error) => {
      view.waiting = false;
      if (!root.isConnected) return;
      fields.replaceChildren();
      state.textContent = error ?? '';
      if (error) fields.append(workspaceButton(() => t('重新读取报文'), load));
      else {
        const request = item.phase === 'request';
        const entry = data[item.phase];
        const method = request && networkInput(fields, () => t('方法'), entry.method);
        const url = request && networkInput(fields, 'URL', entry.url);
        const status = !request && networkInput(fields, () => t('状态码'), entry.status ?? 200, 'number');
        if (status) { status.min = 100; status.max = 599; }
        const headerText = Object.entries(entry.headers ?? {}).flatMap(([name, value]) =>
          (Array.isArray(value) ? value : [value]).map(value => name + ': ' + value)).join('\n');
        const headers = ruleArea(fields, t('消息头'), headerText, 5);
        const binary = 'bodyBase64' in entry;
        const original = entry.bodyBase64 ?? entry.body;
        let body;
        const bodyTitle = binary ? t('Base64 正文') : t('正文');
        if (original?.length > 256 * 1024 || original == null) {
          const replace = workspaceButton(original == null ? t('添加正文') : t('替换完整正文'), () => {
            body = ruleArea(fields, bodyTitle, '');
            replace.remove();
            body.focus();
          });
          if (original != null) fields.append(make('p', t('正文长度 ') + original.length + t('，直接继续会保留原正文。'), 'muted'));
          fields.append(replace);
        } else {
          body = ruleArea(fields, bodyTitle, original);
        }
        read = () => {
          const bodyChanged = body && body.value !== original;
          if (!bodyChanged && headers.value === headerText && (request ? method.value === entry.method && url.value === entry.url : status.valueAsNumber === entry.status)) return null;
          if (status && !status.reportValidity()) throw new Error(t('状态码无效'));
          return {...(request ? {method: method.value, url: url.value} : {status: status.valueAsNumber}),
            ...(headers.value !== headerText ? {headers: headers.value} : {}), ...(bodyChanged ? {body: body.value} : {})};
        };
      }
      update();
    });
  }
  function resolve(discard) {
    let message;
    try { message = discard ? null : read(); }
    catch (error) { state.textContent = error.message; return; }
    view.waiting = true;
    update();
    ruleRequest({type: 'resolve', id: item.id, drop: discard, message}, (_, error) => {
      view.waiting = false;
      if (!root.isConnected) return;
      if (error) {
        state.textContent = error;
        update();
      } else byId('shell-dialog').close();
    });
  }
  const defer = workspaceButton(() => t('稍后处理'), () => byId('shell-dialog').close());
  const drop = workspaceButton(() => t('中止'), () => resolve(true));
  const resume = workspaceButton(() => t('继续'), () => resolve(false));
  footer.append(defer, drop, resume);
  root.append(make('p', item.request.method + '  ' + item.request.url), make('small', t('到期时间 ') + item.expiresAt, 'muted'), state, fields, footer);
  dialog(breakpointTitle(item), root);
  deferredBreakpoints.add(item.id);
  view.update = update;
  load();
}

function showNextBreakpoint() {
  if (byId('shell-dialog').open) return;
  const next = pendingBreakpoints.filter(item => !deferredBreakpoints.has(item.id)).sort((a, b) => a.expiresAt.localeCompare(b.expiresAt))[0];
  if (next) openBreakpoint(next);
}

function receiveRules(message) {
  if (message.type === 'rule_workspace_changed') {
    refreshOpenRuleViews();
    return true;
  }
  if (message.type === 'rule_workspace') {
    const callback = ruleCallbacks.get(message.request);
    ruleCallbacks.delete(message.request);
    callback?.(message.data, message.error);
    syncOpenRuleViews();
    return true;
  }
  if (message.type !== 'pending_breakpoints') return false;
  pendingBreakpoints = message.entries ?? [];
  for (const id of deferredBreakpoints) if (!pendingBreakpoints.some(item => item.id === id)) deferredBreakpoints.delete(id);
  if (breakpointView?.root.isConnected) breakpointView.update();
  for (const view of ruleViews) {
    if (view.category === 'breakpoint' && view.target.isConnected) drawRules(view);
  }
  showNextBreakpoint();
  return true;
}
