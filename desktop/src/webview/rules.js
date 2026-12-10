const ruleFeatures = {rewrite: '重写', breakpoint: '断点', script: '脚本'};
const rewriteKinds = {
  replaceRequest: ['替换请求', '使用预设的方法、路径、请求头或正文', 'request'],
  replaceResponse: ['替换响应', '使用预设的状态码、响应头或正文', 'response'],
  redirect: ['重定向 URL', '将请求转发到指定的 URL', 'request'],
  modifyRequest: ['修改请求', '逐项修改查询参数、请求头或正文', 'request'],
  modifyResponse: ['修改响应', '逐项修改响应头或正文', 'response'],
};
const rewriteOperations = {
  replaceRequest: ['reqBody'],
  replaceResponse: ['resBody', 'file', 'statusCode'],
  redirect: ['host', 'url'],
  modifyRequest: ['reqHeaders', 'urlParams', 'method', 'reqReplace', 'reqMerge', 'reqEdits', 'headerReplace', 'delete'],
  modifyResponse: ['resHeaders', 'replaceStatus', 'resReplace', 'resMerge', 'resEdits', 'headerReplace', 'delete'],
};
const ruleOperations = [...new Set([
  ...Object.values(rewriteOperations).flat().filter(name => name !== 'url'),
  'reqScript', 'resScript', 'reqDelay', 'resDelay', 'includeFilter', 'excludeFilter', 'lineProps',
])];
let ruleSequence = 0;
const ruleCallbacks = new Map();
let pendingBreakpoints = [];
let breakpointView;
const deferredBreakpoints = new Set();
const ruleViews = new Set();

function ruleRequest(action, callback) {
  const request = ++ruleSequence;
  const message = action.type === 'save_script_templates'
    ? {...action, request} : {type: 'rule_workspace', request, action};
  if (new TextEncoder().encode(JSON.stringify(message)).length > 512 * 1024) {
    queueMicrotask(() => callback(null, '规则工作区请求超过 512 KiB 传输上限'));
    return;
  }
  ruleCallbacks.set(request, callback);
  send(message);
}

function ruleData(view, action, callback = () => {}, finished = () => {}) {
  view.error.textContent = '';
  view.busy = true;
  view.target.setAttribute('aria-busy', 'true');
  ruleRequest(action, (data, error) => {
    view.busy = false;
    view.target.removeAttribute('aria-busy');
    finished(error || data?.error);
    if (!view.toolbar.isConnected) return;
    view.error.textContent = error || data?.error || '';
    if (!error) {
      if (!data?.error && ['save', 'move', 'save_tree', 'reorder_tree', 'delete_tree', 'rewrite_kind', 'use_script_template'].includes(action.type)) view.changed = true;
      callback(data);
    }
  });
}

function renderRules(target, {category = 'rules', part = category === 'breakpoint' ? 'rules' : 'files', rewriteKind = 'replaceRequest', capture, source, selections = new Map(), changed = false, focusTabs = false} = {}) {
  const toolbar = make('header', '', 'workspace-toolbar rule-workspace-toolbar');
  const error = make('p', '', 'workspace-error rule-workspace-error');
  error.setAttribute('role', 'alert');
  const area = make('div', '', 'rule-workspace-split');
  const sidebar = make('aside', '', 'rule-workspace-sidebar');
  const actions = make('div', '', 'workspace-toolbar rule-item-actions');
  const items = make('div', '', 'rule-workspace-items');
  const editor = make('section', '', 'rule-workspace-editor');
  const search = make('input');
  search.type = 'search';
  search.placeholder = {values: '搜索 Values', scripts: '搜索脚本', templates: '搜索模板'}[part] || '搜索规则';
  search.setAttribute('aria-label', search.placeholder);
  const sidebarControls = make('div', '', 'rule-sidebar-controls');
  sidebarControls.append(search, actions);
  sidebar.append(sidebarControls, items);
  if (part === 'rules') area.append(sidebar, editor);
  else {
    area.classList.add('rule-text-workspace');
    if (category === 'script') area.classList.add('script-workspace-split');
    area.append(sidebar, ruleTreeDivider(area, sidebar), editor);
  }
  target.replaceChildren(toolbar, error, area);
  const view = {target, toolbar, area, error, actions, items, editor, search, part, category, rewriteKind, selections, closedGroups: new Set(), capture, changed, focusTabs};
  if (part === 'templates') view.selected = selections.get(part);
  for (const other of ruleViews) if (!other.target.isConnected || other.target === target) ruleViews.delete(other);
  ruleViews.add(view);
  search.addEventListener('input', () => drawRules(view));
  loadRules(view, () => {
    if (source) showRuleSource(view, source);
    else if (capture && part === 'files') addRuleText(view, capture);
    else if (capture) createRule(view, capture);
    else {
      const selection = selections.get(part);
      if (part === 'rules') {
        const entry = view.data?.rules?.find(entry => entry.id === selection);
        if (entry) editRule(view, entry);
      } else if (part !== 'templates' && ruleTreeEntries(view).has(selection)) selectRuleText(view, selection);
    }
  });
}

function loadRules(view, after) {
  ruleData(view, {type: 'load', part: view.part === 'templates' ? 'files' : view.part}, data => {
    view.data = data;
    if (view.part !== 'rules') reconcileRuleDrafts(view);
    drawRules(view);
    after?.();
  });
}

function ruleCategory(entry, category) {
  const phases = [entry.request ?? {}, entry.response ?? {}];
  if (category === 'breakpoint') return phases.some(phase => phase.breakpoint);
  const scriptKeys = ['python', 'script', 'pythonValue', 'scriptValue'];
  if (category === 'script') return phases.some(phase => scriptKeys.some(key => key in phase));
  return !category || entry.mock || entry.mockBody || phases.some(phase => Object.keys(phase).some(key => !['breakpoint', 'pythonReuse', ...scriptKeys].includes(key)));
}

function withRuleConfirmation(view, callback, message) {
  if (view.busy) return;
  if (view.dirty || message) {
    const previousFocus = document.activeElement;
    const confirmation = make('div', '', 'workspace-toolbar rule-confirm');
    const keep = workspaceButton(message ? '取消' : '继续编辑', () => {
      confirmation.remove();
      previousFocus?.focus();
    });
    confirmation.setAttribute('role', 'group');
    confirmation.setAttribute('aria-label', message || '放弃未保存的修改？');
    confirmation.append(make('p', message || '放弃未保存的修改？'), workspaceButton(message ? '确定' : '放弃修改', () => {
      confirmation.remove();
      callback();
    }), keep);
    view.target.querySelector('.rule-confirm')?.remove();
    view.error.after(confirmation);
    confirmation.scrollIntoView({block: 'nearest'});
    keep.focus();
  } else callback();
}

function guardRuleDialog(event) {
  if (event.type === 'submit' && event.submitter?.value !== 'cancel') return;
  const modal = event.currentTarget;
  const view = [...ruleViews].find(view => modal.contains(view.target));
  if (!view || (!view.busy && !view.dirty)) return;
  event.preventDefault();
  withRuleConfirmation(view, () => {
    view.dirty = false;
    modal.close('cancel');
  });
}

const ruleModal = document.getElementById('shell-dialog');
ruleModal.addEventListener('submit', guardRuleDialog);
ruleModal.addEventListener('cancel', guardRuleDialog);
ruleModal.addEventListener('close', () => {
  if (!ruleModal.open || !breakpointView?.root.isConnected) breakpointView = null;
  if (!ruleModal.open) {
    closeRuleTreeMenu?.();
    const closed = [...ruleViews].find(view => ruleModal.contains(view.target));
    if (closed) {
      ruleViews.delete(closed);
      const workspace = [...ruleViews].find(view => view.target === byId('workspace-page'));
      if (closed.changed && workspace && workspace.part !== 'rules' && !workspace.busy) {
        loadRules(workspace, () => {
          if (workspace.part !== 'templates') refreshRuleTree(workspace);
        });
      }
    }
  }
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
  toolbar.replaceChildren();
  const switchTab = (nextPart, nextCategory) => switchRuleTab(view, nextPart, nextCategory);
  if (category !== 'breakpoint') {
    const parts = workspaceTabList('规则工作区');
    for (const [key, label] of [['files', 'Rules'], ['values', 'Values'], ['templates', '模板管理']]) {
      const selected = (part === 'rules' ? 'files' : part) === key;
      parts.append(workspaceTab(label, area, () => switchTab(key), selected));
    }
    toolbar.append(parts);
    if (focusTabs) parts.querySelector('[aria-selected="true"]')?.focus({preventScroll: true});
  }
  if (category === 'breakpoint') {
    const current = view.data?.features?.[category] !== false;
    const toggle = networkInput(toolbar, '启用' + ruleFeatures[category], current, 'checkbox');
    toggle.addEventListener('change', () => {
      const enabled = toggle.checked;
      if (view.busy) { toggle.checked = current; return; }
      ruleData(view, {type: 'feature', feature: category, enabled, expected: current}, () => loadRules(view));
    });
    toolbar.append(workspaceButton('待处理断点 (' + pendingBreakpoints.length + ')', openBreakpointQueue));
  }
  const tools = make('div', '', 'workspace-toolbar rule-workspace-tools');
  if (part === 'files' || part === 'templates') {
    const templates = workspaceButton('脚本模板 ▾', event => openScriptTemplateMenu(view, event));
    templates.setAttribute('aria-haspopup', 'menu');
    tools.append(templates, ruleMenuButton(view, '规则工具', [
      ['重写语法帮助', openRewriteHelp],
      ['脚本语法帮助', openScriptHelp],
      ['脚本控制台', openRuleLogs],
      ['Python 环境', openScriptRuntime],
      ...(view.data?.hasLegacyRewrites ? [['管理旧重写', () => switchTab('rules', 'rewrite')]] : []),
      ...(view.data?.hasLegacyScripts ? [['管理旧脚本', () => switchTab('rules', 'script')]] : []),
    ]));
  }
  if (part === 'templates') {
    toolbar.append(tools);
    return drawScriptTemplates(view);
  }
  const importRules = () => withRuleConfirmation(view, openRuleTransfer);
  tools.append(part === 'values' ? workspaceButton('导入', importRules) : ruleMenuButton(view, '导入', [
    ['从文件导入…', importRules],
    ['导入分享规则…', () => withRuleConfirmation(view, () => importSharedRule(view))],
  ]));
  tools.append(
    workspaceButton(part === 'values' ? '导出 Values' : '导出规则', () => exportRules(part === 'values')),
    workspaceButton('刷新', () => {
      withRuleConfirmation(view, () => {
        if (part === 'rules') {
          view.editor.replaceChildren();
          view.editor.ruleSave = null;
          view.selected = null;
        }
        view.dirty = false;
        loadRules(view, () => {
          if (part !== 'rules' && view.selected) selectRuleText(view, view.selected);
        });
      });
    }),
  );
  toolbar.append(tools);

  if (part !== 'rules') return drawRuleTree(view);
  const list = view.data?.rules ?? [];
  const selected = list.find(entry => entry.id === view.selected);
  const selectedIndex = list.indexOf(selected);
  const query = search.value.trim().toLowerCase();
  actions.replaceChildren(workspaceButton(category === 'script' ? '新建脚本' : '新建规则', () => {
    withRuleConfirmation(view, () => createRule(view, {group: selected?.group || selected?.folder || ''}));
  }));
  if (selected) {
    actions.append(workspaceButton('复制', () => {
      withRuleConfirmation(view, () => editRule(view, null, {copy: selected}));
    }));
    if (category === 'rewrite') {
      actions.append(workspaceButton('创建文本迁移草稿', () => withRuleConfirmation(view, () => {
        renderRules(view.target, {category, part: 'files', rewriteKind, selections: view.selections, capture: {migrate: selected}});
      })));
    }
    for (const [label, down] of [['上移', false], ['下移', true]]) {
      const move = workspaceButton(label, () => {
        if (view.busy) return;
        ruleData(view, {type: 'move', part, key: selected.id, down}, data => {
          view.data = data;
          drawRules(view);
        });
      });
      move.disabled = down ? selectedIndex === list.length - 1 : selectedIndex === 0;
      actions.append(move);
    }
    actions.append(workspaceButton('删除', () => withRuleConfirmation(view, () =>
      saveRule(view, selected, null), '删除「' + selected.name + '」？')));
  }
  const scroll = items.scrollTop;
  items.replaceChildren();
  const groups = new Map();
  for (const entry of list) {
    if (!ruleCategory(entry, category)) continue;
    const folder = entry.group || entry.folder || '';
    const behavior = view.data?.behaviors?.[entry.id];
    if (query && ![entry.name, folder, entry.match?.method, entry.match?.url, behavior]
      .some(value => value?.toLowerCase().includes(query))) continue;
    if (!groups.has(folder)) groups.set(folder, []);
    groups.get(folder).push(entry);
  }
  for (const [folder, entries] of groups) {
    const group = make('details');
    const forceOpen = Boolean(query) || entries.some(entry => entry.id === view.selected);
    group.open = forceOpen || !view.closedGroups.has(folder);
    group.addEventListener('toggle', () => {
      if (forceOpen) return;
      if (group.open) view.closedGroups.delete(folder);
      else view.closedGroups.add(folder);
    });
    group.append(make('summary', folder || '根目录'));
    for (const entry of entries) {
      const row = make('div', '', 'rule-workspace-row');
      const enabled = make('input');
      enabled.type = 'checkbox';
      enabled.checked = entry.enabled !== false;
      enabled.setAttribute('aria-label', '启用 ' + entry.name);
      enabled.addEventListener('change', () => {
        if (view.busy || (view.dirty && view.selected === entry.id)) {
          enabled.checked = entry.enabled !== false;
          return;
        }
        const next = enabled.checked;
        enabled.checked = entry.enabled !== false;
        ruleData(view, {type: 'save', part, previous: entry, entry: {...entry, enabled: next}}, data => {
          view.data = data;
          if (view.selected === entry.id) editRule(view, data.rules.find(item => item.id === entry.id));
          else drawRules(view);
        });
      });
      row.append(enabled);
      const name = workspaceButton('', () => {
        withRuleConfirmation(view, () => editRule(view, entry));
      });
      const current = view.selected === entry.id;
      name.setAttribute('aria-pressed', String(current));
      const title = make('span', entry.name + (current && view.dirty ? ' *' : ''), 'rule-row-title');
      name.append(title);
      const method = entry.match?.method ?? '*';
      const url = entry.match?.url ?? '';
      const pattern = url.replace(/^.*?:\/\//, '');
      const last = pattern.lastIndexOf('/');
      const tail = pattern.slice(last + 1);
      const short = last >= 0 && tail && tail !== '*' ? `…/${tail}` : pattern;
      const behavior = view.data?.behaviors?.[entry.id];
      name.append(make('small', `${method}  ${short}${behavior ? `  ·  ${behavior}` : ''}`));
      name.title = [entry.name, `${method}  ${url}`, behavior].filter(Boolean).join('\n');
      row.append(name);
      group.append(row);
    }
    items.append(group);
  }
  if (!groups.size) items.append(make('p', '暂无条目', 'muted'));
  items.scrollTop = scroll;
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

function decorateRuleSource(source, language, operations = ruleOperations) {
  const plain = language === 'text';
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

  let lines, styles, renderedStart, renderedEnd;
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
        lineNumbers.push(index + 1);
        if (syntax) highlightScriptLine(lines[index], syntax, styles[index], rows);
        else highlightRuleLine(lines[index], styles[index], rows, operations);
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
    editor.style.setProperty('--rule-line-digits', `${String(lines.length).length}ch`);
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
    renderedStart = undefined;
    render();
  }

  source.addEventListener('input', update);
  source.addEventListener('scroll', render);
  const resize = new ResizeObserver(() => {
    if (source.isConnected) render();
    else resize.disconnect();
  });
  resize.observe(source);
  update();
}

function createRule(view, context = {}) {
  if (view.part !== 'rules' || view.category !== 'rewrite' || context.imported) return editRule(view, null, context);
  view.selected = null;
  view.dirty = false;
  const choices = make('fieldset', '', 'rewrite-choices');
  choices.append(make('legend', '选择重写行为'));
  for (const [kind, [title, description]] of Object.entries(rewriteKinds)) {
    const choice = workspaceButton('', () => {
      if (view.busy) return;
      editRule(view, null, {...context, rewriteKind: kind});
      if (kind !== 'replaceRequest' || !context.id) return;
      const form = view.editor.firstElementChild;
      ruleData(view, {type: 'load_rewrite_request', id: context.id}, data => {
        if (view.editor.firstElementChild === form && !view.dirty) editRule(view, null, {...context, rewriteKind: kind, originalRequest: data});
      });
    });
    choice.append(make('strong', title), make('small', description));
    choices.append(choice);
  }
  view.editor.replaceChildren(choices);
  view.editor.ruleSave = null;
  drawRules(view);
  choices.querySelector('button')?.focus();
}

function defaultRuleFile({group = '', url: address, method: requestMethod, captureAction} = {}) {
  let name = '新建规则';
  let text = '';
  if (address) {
    try { name = '规则 ' + new URL(address).host; } catch {}
    const pattern = '$' + address.replace(/\s/g, encodeURIComponent);
    const method = /^[A-Z]+$/i.test(requestMethod ?? '') ? ' includeFilter://m:' + requestMethod : '';
    const action = captureAction === 'add-script' ? ' reqScript://{A.check}' : '';
    text = pattern + action + method + (method && !action ? ' ' : '');
  }
  return {name, group, enabled: false, text};
}

function defaultLocalRule(category, capture) {
  const entry = {
    id: ruleId(), name: '新建规则', enabled: Boolean(category),
    match: {url: capture?.url ?? '', method: capture?.method ?? '*'},
  };
  if (capture?.url) {
    let host = capture.url;
    try { host = new URL(capture.url).host || capture.url; } catch {}
    entry.name = (ruleFeatures[category] ?? '规则') + ' ' + host;
  }
  if (category === 'breakpoint') entry.request = {breakpoint: true};
  else if (category === 'script') {
    entry.request = {python: pythonScriptStarter.request};
    entry.response = {python: pythonScriptStarter.response};
  } else if (capture?.rewriteKind) {
    const kind = capture.rewriteKind;
    const [, , phase] = rewriteKinds[kind];
    if (kind === 'redirect') entry.request = {redirect: ''};
    else if (kind.startsWith('modify')) entry[phase] = {mode: 'modify', edits: []};
    else {
      const action = {mode: 'replace'};
      if (kind === 'replaceRequest' && capture.url) {
        if (capture.method) action.method = capture.method;
        try {
          const url = new URL(capture.url);
          if (url.pathname.startsWith('/')) action.path = url.pathname + url.search;
        } catch {}
        const original = capture.originalRequest;
        if (original) {
          action.headers = rewriteHeaderLines(original.headers);
          if (!original.base64 && !original.notice) action.body = original.body;
        }
      }
      entry[phase] = action;
    }
  }
  return entry;
}

function editRule(view, previous = null, context = {}) {
  const {part, editor: target, category} = view;
  if (part !== 'rules') {
    if (previous) {
      selectRuleText(view, ruleTextKey(part, previous));
      drawRules(view);
    } else addRuleText(view, context);
    return;
  }
  const form = make('fieldset', '', 'workspace-editor');
  let entry = previous || context.imported || context.copy;
  if (context.copy) entry = {...entry, id: ruleId(), name: entry.name + ' 副本'};
  if (!entry) {
    entry = defaultLocalRule(category, context);
    const selected = view.data?.rules?.find(rule => rule.id === view.selected);
    if (!category && selected?.folder) entry.folder = selected.folder;
  }
  view.selected = previous?.id;
  view.dirty = !previous && Boolean((context.url && !context.rewriteKind) || context.copy || context.imported);
  const footer = make('div', '', 'workspace-toolbar');
  let autosave;
  let draftRevision = 0;
  const save = workspaceButton('保存', () => {
    if (view.busy || !name.reportValidity()) return;
    clearTimeout(autosave);
    try {
      saveRule(view, previous, read());
    } catch (error) {
      view.error.textContent = error.message;
    }
  });
  const fields = localRuleFields(form, entry, view);
  const valueError = view.data?.valueErrors?.[entry.id];
  if (valueError) form.prepend(make('p', valueError, 'workspace-error'));
  const {name, read} = fields;
  footer.append(workspaceButton('JSON 编辑', event => fields.toggle(event.currentTarget)));
  footer.append(workspaceButton('复制分享规则', () => {
    try {
      ruleRequest({type: 'copy_rule', rule: read()}, (data, error) => {
        if (error) report(error, true);
        else copyText(data.text);
      });
    } catch (error) { view.error.textContent = error.message; }
  }));
  name.required = true;
  function saveScriptDraft() {
    if (!form.isConnected || form.closest('dialog:not([open])') || !view.dirty || view.target.querySelector('.rule-confirm')) return;
    if (view.busy) { autosave = setTimeout(saveScriptDraft, 1000); return; }
    try {
      const draft = read();
      if (draft.name !== previous.name || draft.folder !== previous.folder || draft.enabled !== (previous.enabled !== false) ||
          draft.match.url !== previous.match.url || draft.match.method !== (previous.match.method || '*') ||
          JSON.stringify(draft.match.exclude ?? []) !== JSON.stringify(previous.match.exclude ?? [])) return;
      const revision = draftRevision;
      ruleData(view, {type: 'save', part, previous, entry: draft}, data => {
        const stored = data.rules?.find(rule => rule.id === data.selected);
        if (!stored || !form.isConnected) return;
        previous = stored;
        view.data = data;
        view.dirty = draftRevision !== revision;
        drawRules(view);
      });
    } catch (error) {
      view.error.textContent = error.message;
    }
  }
  form.addEventListener('input', event => {
    ++draftRevision;
    view.dirty = true;
    const title = view.items.querySelector('[aria-pressed="true"] .rule-row-title');
    if (title) title.textContent = `${name.value.trim() || entry.name} *`;
    clearTimeout(autosave);
    if (category === 'script' && previous && event.target.matches('.rule-script-editor textarea')) {
      autosave = setTimeout(saveScriptDraft, 1200);
    }
  });
  footer.append(save, workspaceButton('取消', () => withRuleConfirmation(view, () => {
    view.selected = null;
    view.dirty = false;
    target.replaceChildren();
    target.ruleSave = null;
    drawRules(view);
  })));
  target.replaceChildren(form, footer);
  target.ruleSave = () => save.click();
  drawRules(view);
}

function localRuleFields(form, entry, view) {
  const guided = make('div', '', 'rule-guided');
  form.append(guided);
  const name = networkInput(guided, '名称', entry.name);
  const folder = networkInput(guided, '分组', entry.folder);
  const enabled = networkInput(guided, '启用规则', entry.enabled !== false, 'checkbox');
  const url = networkInput(guided, '匹配 URL', entry.match.url);
  const method = networkInput(guided, '匹配方法', entry.match.method ?? '*');
  const exclude = networkInput(guided, '排除 URL（每行一项）', entry.match.exclude, 'lines');
  const actionFields = make('div', '', 'rule-guided');
  guided.append(actionFields);
  function drawActions(data) {
    actionFields.replaceChildren();
    const kind = (!view.category || view.category === 'rewrite') && rewriteKind(data);
    if (kind) return rewriteRuleActions(actionFields, data, kind);
    if (view.category === 'script') return scriptRuleActions(actionFields, data, view);
    return genericRuleActions(actionFields, data);
  }
  let actions = drawActions(entry);
  const json = ruleArea(form, '规则 JSON', '', 20);
  json.parentElement.hidden = true;
  function readGuided() {
    const data = {...entry, name: name.value.trim(), enabled: enabled.checked, match: {
      ...entry.match, url: url.value.trim(), method: method.value.trim() || '*',
      exclude: exclude.value.split('\n').map(value => value.trim()).filter(Boolean),
    }};
    if (folder.value.trim()) data.folder = folder.value.trim();
    else delete data.folder;
    actions.read(data);
    return data;
  }
  function readJson() {
    const data = JSON.parse(json.value);
    if (typeof data?.match?.url !== 'string' || typeof data?.name !== 'string') throw new Error('规则 JSON 缺少名称或匹配 URL');
    return {...data, id: entry.id};
  }
  return {
    name,
    read: () => guided.hidden ? readJson() : readGuided(),
    toggle(button) {
      try {
        if (!guided.hidden) {
          json.value = JSON.stringify(readGuided(), null, 2);
        } else {
          const data = readJson();
          const nextExclude = (data.match.exclude ?? []).join('\n');
          actions = drawActions(data);
          entry = data;
          name.value = data.name;
          folder.value = data.folder ?? '';
          enabled.checked = data.enabled !== false;
          url.value = data.match.url;
          method.value = data.match.method ?? '*';
          exclude.value = nextExclude;
        }
        guided.hidden = !guided.hidden;
        json.parentElement.hidden = !guided.hidden;
        button.textContent = guided.hidden ? '表单编辑' : 'JSON 编辑';
      } catch (error) { report(error.message, true); }
    },
  };
}

function scriptRuleActions(guided, entry, view) {
  const section = make('div');
  const header = make('div', '', 'workspace-view-header');
  const tabs = workspaceTabList('脚本阶段');
  header.append(tabs);
  const editors = make('div');
  const controls = [];
  for (const [key, label, callback] of [['request', '请求前', 'onRequest'], ['response', '响应后', 'onResponse']]) {
    const action = entry[key] ?? {};
    const panel = make('section', '', 'rule-script-editor');
    const python = ruleArea(panel, `Python · ${callback}`, action.python ?? '', 13);
    python.placeholder = `def ${callback}(context, ${key}):\n    return ${key}`;
    decorateRuleSource(python, 'python');
    const advanced = make('details', '', 'rule-script-options');
    advanced.append(make('summary', '脚本选项'));
    const pythonValue = networkInput(advanced, 'Python Value 名称或 ID', action.pythonValue);
    const reuse = networkInput(advanced, '复用 Python 进程', action.pythonReuse, 'checkbox');
    const js = ruleArea(advanced, 'JavaScript', action.script ?? '', 7);
    decorateRuleSource(js, 'javascript');
    const jsValue = networkInput(advanced, 'JavaScript Value 名称或 ID', action.scriptValue);
    panel.append(advanced);
    advanced.open = Boolean(action.pythonValue || action.pythonReuse || action.script || action.scriptValue);
    const tab = workspaceTab(label, panel, () => {
      for (const control of controls) {
        const selected = control.tab === tab;
        selectWorkspaceTab(control.tab, control.panel, selected);
        control.panel.hidden = !selected;
      }
    });
    tabs.append(tab);
    editors.append(panel);
    controls.push({key, tab, panel, python, pythonValue, reuse, js, jsValue});
  }
  (controls.find(({key}) => ruleCategory({[key]: entry[key]}, 'script')) ?? controls[0]).tab.click();
  const consolePanel = make('section', '', 'rule-script-console');
  consolePanel.append(make('strong', '脚本控制台'));
  appendScriptLogs(consolePanel, {rule_id: entry.id});
  const layout = make('div', '', 'rule-script-layout');
  layout.append(editors, consolePanel);
  if (view?.selected === entry.id) {
    header.append(make('small', '已保存规则的代码编辑会自动保存', 'muted'));
  }
  section.append(header, layout);
  guided.append(section);
  return {
    read(data) {
      for (const {key, python, pythonValue, reuse, js, jsValue} of controls) {
        const next = {...data[key]};
        for (const [field, input] of [['python', python], ['pythonValue', pythonValue], ['script', js], ['scriptValue', jsValue]]) {
          if (input.value.trim()) next[field] = field.endsWith('Value') ? input.value.trim() : input.value;
          else delete next[field];
        }
        if (reuse.checked && (next.python || next.pythonValue)) next.pythonReuse = true;
        else if (next.pythonReuse !== false) delete next.pythonReuse;
        if (Object.keys(next).length) data[key] = next;
        else delete data[key];
      }
    },
  };
}

function genericRuleActions(guided, entry) {
  const phases = Object.fromEntries([['request', '请求操作'], ['response', '响应操作'], ['mock', '模拟响应']].map(([key, label]) => {
    const fields = make('details');
    fields.open = Boolean(entry[key]);
    fields.append(make('summary', label));
    const area = ruleArea(fields, label + ' JSON', entry[key] ? JSON.stringify(entry[key], null, 2) : '', 8);
    const presets = {
      ...(key === 'request' ? {redirect: '重定向 URL'} : {}),
      ...(key === 'mock' ? {mock: '模拟响应'} : {replace: '替换正文', modify: '修改', breakpoint: '断点', python: 'Python', javascript: 'JavaScript'}),
    };
    const choice = networkInput(fields, '添加操作', '', {'': '选择操作', ...presets});
    choice.addEventListener('change', () => {
      try {
        const selected = {
          redirect: {redirect: ''}, replace: {mode: 'replace', body: ''},
          modify: {mode: 'modify', edits: []}, breakpoint: {breakpoint: true},
          python: {python: key === 'request' ? 'def onRequest(context, request):\n    return request\n' : 'def onResponse(context, response):\n    return response\n'},
          javascript: {script: '// JavaScript'},
          mock: {status: 200, headers: {'content-type': 'text/plain'}, body: ''},
        }[choice.value];
        if (selected) {
          area.value = JSON.stringify({...selected, ...JSON.parse(area.value || '{}')}, null, 2);
          area.dispatchEvent(new Event('input', {bubbles: true}));
          area.focus();
        }
      } catch (error) { report(error.message, true); }
      choice.value = '';
    });
    if (key !== 'mock') {
      const reuse = networkInput(fields, '复用 Python 进程（模块状态可能跨请求保留）', false, 'checkbox');
      const updateReuse = () => {
        let action;
        try { action = JSON.parse(area.value || '{}'); }
        catch { reuse.disabled = true; return; }
        reuse.disabled = !(action?.python || action?.pythonValue);
        reuse.parentElement.hidden = reuse.disabled;
        reuse.checked = action?.pythonReuse === true;
      };
      area.addEventListener('input', updateReuse);
      reuse.addEventListener('change', () => {
        const action = JSON.parse(area.value);
        if (reuse.checked) action.pythonReuse = true;
        else delete action.pythonReuse;
        area.value = JSON.stringify(action, null, 2);
        area.dispatchEvent(new Event('input', {bubbles: true}));
      });
      updateReuse();
      const sample = ruleArea(fields, '修改预览输入', '', 2);
      const result = make('pre', '', 'rule-preview');
      fields.append(workspaceButton('预览修改', () => {
        try {
          const edit = JSON.parse(area.value || '{}').edits?.[0];
          if (!edit) throw new Error('请先添加一个修改操作');
          ruleRequest({type: 'rewrite_preview', edit, sample: sample.value}, (data, error) => {
            result.textContent = error || data.result;
          });
        } catch (error) { result.textContent = error.message; }
      }), result);
    }
    guided.append(fields);
    return [key, area];
  }));
  return {
    read(data) {
      for (const [key, area] of Object.entries(phases)) {
        if (area.value.trim()) data[key] = JSON.parse(area.value);
        else delete data[key];
      }
    },
  };
}

function rewriteKind(entry) {
  if (entry.mock || Boolean(entry.request) === Boolean(entry.response)) return;
  const phase = entry.request ? 'Request' : 'Response';
  const action = entry.request ?? entry.response;
  if (entry.request && typeof action.redirect === 'string'
      && Object.keys(action).every(key => ['redirect', 'preserveHost'].includes(key))) return 'redirect';
  if (action.mode === 'replace' && Object.keys(action).every(key =>
    ['mode', 'method', 'path', 'status', 'headers', 'replaceHeaders', 'body', 'bodyFile', 'bodyValue'].includes(key))) return 'replace' + phase;
  if (action.mode === 'modify' && Array.isArray(action.edits)
      && Object.keys(action).every(key => ['mode', 'edits'].includes(key))) return 'modify' + phase;
}

function rewriteHeaderLines(text) {
  const headers = new Map();
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    const colon = line.indexOf(':');
    if (colon < 1) throw new Error('每行请求头或响应头需要使用「名称: 值」格式');
    const name = line.slice(0, colon).trim().toLowerCase();
    const value = line.slice(colon + 1).trim();
    headers.set(name, headers.has(name) ? [].concat(headers.get(name), value) : value);
  }
  return Object.fromEntries(headers);
}

function rewriteRuleActions(root, entry, kind) {
  const [title, , phase] = rewriteKinds[kind];
  root.append(make('h3', title, 'rewrite-action-heading'));
  const action = entry[phase];
  let read;
  if (kind === 'redirect') {
    const destination = networkInput(root, '目标 URL', action.redirect);
    destination.placeholder = 'https://example.com/path';
    const preserve = networkInput(root, '保留原请求的 Host', action.preserveHost, 'checkbox');
    read = () => {
      if (!destination.value.trim()) throw new Error('请填写重定向目标 URL');
      return {redirect: destination.value.trim(), preserveHost: preserve.checked};
    };
  } else if (kind.startsWith('replace')) read = replaceRuleFields(root, action, phase);
  else read = modifyRuleFields(root, action, phase);
  return {read(data) { data[phase] = read(); }};
}

function replaceRuleFields(root, action, phase) {
  const request = phase === 'request';
  const method = request ? networkInput(root, '替换请求方法', action.method) : null;
  const path = request ? networkInput(root, '替换请求路径', action.path) : null;
  const status = request ? null : networkInput(root, '替换响应状态码', action.status, 'number');
  for (const input of [method, path, status]) {
    if (input) input.placeholder = '保留原值';
  }
  if (status) {
    status.required = false;
    status.min = 200;
    status.max = 599;
  }
  const replaceHeaders = networkInput(root, request ? '替换全部请求头' : '替换全部响应头', Boolean(action.headers), 'checkbox');
  const initialHeaders = Object.entries(action.headers ?? {}).flatMap(([name, value]) =>
    value === null ? [] : [].concat(value).map(text => name + ': ' + text)).join('\n');
  const headers = ruleArea(root, '头部（每行一项）', initialHeaders, 5);
  headers.placeholder = 'Content-Type: application/json';
  const bodyKind = networkInput(root, request ? '请求体' : '响应体',
    action.bodyFile !== undefined ? 'file' : action.bodyValue !== undefined ? 'value' : action.body === '' ? 'empty' : action.body !== undefined ? 'text' : '',
    {'': '保留原值', empty: '清空', text: '文本', file: '本地文件', value: 'Value'});
  const body = ruleArea(root, '文本正文', action.body ?? '', 7);
  const fileRow = make('div', '', 'workspace-toolbar rewrite-file');
  const file = networkInput(fileRow, '文件路径', action.bodyFile);
  const pick = workspaceButton('选择文件', () => {
    pick.disabled = true;
    ruleRequest({type: 'pick_rewrite_body'}, (data, error) => {
      if (!pick.isConnected) return;
      pick.disabled = false;
      if (error) report(error, true);
      else if (data.path) {
        file.value = data.path;
        file.dispatchEvent(new Event('input', {bubbles: true}));
      }
    });
  });
  fileRow.append(pick);
  root.append(fileRow);
  const bodyValue = networkInput(root, 'Value ID', action.bodyValue);
  const update = () => {
    headers.parentElement.hidden = !replaceHeaders.checked;
    body.parentElement.hidden = bodyKind.value !== 'text';
    fileRow.hidden = bodyKind.value !== 'file';
    bodyValue.parentElement.hidden = bodyKind.value !== 'value';
  };
  replaceHeaders.addEventListener('change', update);
  bodyKind.addEventListener('change', update);
  update();
  return () => {
    const next = {mode: 'replace'};
    if (method?.value.trim()) next.method = method.value.trim();
    if (path?.value.trim()) next.path = path.value.trim();
    if (status) {
      if (!status.validity.valid) throw new Error('响应状态码必须为 200 到 599 的整数');
      if (status.value) next.status = status.valueAsNumber;
    }
    if (replaceHeaders.checked) next.headers = headers.value === initialHeaders && action.headers ? action.headers : rewriteHeaderLines(headers.value);
    if (bodyKind.value === 'empty') next.body = '';
    if (bodyKind.value === 'text') next.body = body.value;
    if (bodyKind.value === 'file') {
      if (!file.value.trim()) throw new Error('请选择替换正文的本地文件');
      next.bodyFile = file.value.trim();
    }
    if (bodyKind.value === 'value') {
      if (!bodyValue.value.trim()) throw new Error('请填写替换正文的 Value ID');
      next.bodyValue = bodyValue.value.trim();
    }
    return next;
  };
}

function modifyRuleFields(root, action, phase) {
  const types = {
    ...(phase === 'request' ? {queryAdd: '添加查询参数', queryReplace: '替换查询参数', queryRemove: '删除查询参数'} : {}),
    headerAdd: '添加头部', headerReplace: '替换头部', headerRemove: '删除头部', body: '替换正文片段',
  };
  const list = make('div', '', 'rule-guided');
  const edits = new Map();
  function addEdit(edit, focus = false) {
    const item = make('fieldset', '', 'workspace-editor workspace-matcher');
    const type = networkInput(item, '操作', edit.type, types);
    const enabled = networkInput(item, '启用操作', edit.enabled !== false, 'checkbox');
    const search = ruleArea(item, '匹配内容', edit.search ?? '', 2);
    const replacement = ruleArea(item, '替换为', edit.replacement ?? '', 2);
    const regex = networkInput(item, '正则表达式', edit.regex, 'checkbox');
    const caseSensitive = networkInput(item, '区分大小写', edit.caseSensitive !== false, 'checkbox');
    const read = () => ({
      type: type.value, enabled: enabled.checked,
      search: search.parentElement.hidden ? '' : search.value,
      replacement: replacement.parentElement.hidden ? '' : replacement.value,
      regex: !regex.parentElement.hidden && regex.checked,
      caseSensitive: caseSensitive.checked,
    });
    function update() {
      const add = type.value.endsWith('Add');
      search.parentElement.hidden = regex.parentElement.hidden = caseSensitive.parentElement.hidden = add;
      replacement.parentElement.hidden = type.value.endsWith('Remove');
      replacement.placeholder = type.value === 'queryAdd' ? 'name=value' : type.value === 'headerAdd' ? 'Name: value' : '';
    }
    function changed() { list.dispatchEvent(new Event('input', {bubbles: true})); }
    type.addEventListener('change', update);
    update();
    const buttons = make('div', '', 'workspace-toolbar');
    buttons.append(workspaceButton('上移', () => {
      if (!item.previousElementSibling) return;
      item.previousElementSibling.before(item);
      changed();
    }), workspaceButton('下移', () => {
      if (!item.nextElementSibling) return;
      item.nextElementSibling.after(item);
      changed();
    }), workspaceButton('移除', () => {
      edits.delete(item);
      item.remove();
      changed();
    }));
    const preview = make('details', '', 'rewrite-edit-preview');
    preview.append(make('summary', '预览修改'));
    const sample = ruleArea(preview, '测试内容', '', 2);
    sample.addEventListener('input', event => event.stopPropagation());
    const result = make('pre', '', 'rule-preview');
    result.setAttribute('aria-live', 'polite');
    preview.append(workspaceButton('运行预览', () => {
      ruleRequest({type: 'rewrite_preview', edit: read(), sample: sample.value}, (data, error) => {
        result.textContent = error || data.result;
      });
    }), result);
    item.append(buttons, preview);
    edits.set(item, read);
    list.append(item);
    if (focus) { changed(); type.focus(); }
  }
  for (const edit of action.edits) addEdit(edit);
  root.append(list, workspaceButton('添加修改操作', () => addEdit({type: 'body'}, true)));
  return () => ({mode: 'modify', edits: Array.from(list.children, item => edits.get(item)())});
}

function saveRule(view, previous, entry) {
  ruleData(view, {type: 'save', part: view.part, previous, entry}, data => {
    view.data = data;
    view.capture = undefined;
    view.dirty = false;
    view.target.querySelector('.rule-confirm')?.remove();
    const selected = data[view.part].find(item => item[view.part === 'files' ? 'name' : 'id'] === data.selected);
    if (selected) editRule(view, selected);
    else {
      view.selected = null;
      view.editor.replaceChildren();
      view.editor.ruleSave = null;
      drawRules(view);
    }
    report(entry ? '已保存' : '已删除');
  });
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
    view.error.textContent = candidates.length > 1 ? '请在左侧选择对应文件夹下的同名规则' : '规则文件已移除';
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
  const value = networkInput(row, '响应状态码', status.code, 'number');
  value.min = 200;
  value.max = 599;
  row.append(workspaceButton('更新草稿', () => {
    if (!control || view.busy || ruleDrafts.has(key) || !value.reportValidity()) return;
    const lines = entry.text.split('\n');
    const bytes = new TextEncoder().encode(lines[match.line - 1]);
    const decode = bytes => new TextDecoder().decode(bytes);
    if (decode(bytes.slice(status.start, status.end)) !== String(status.code)) {
      view.error.textContent = '文件规则已变更，请刷新后重新选择。';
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

function openRulesDialog(options = {}) {
  const target = make('div', '', 'workspace-dialog-list rule-workspace-dialog');
  dialog(options.category === 'breakpoint' ? '断点' : '规则', target);
  renderRules(target, options);
}

function openCaptureRule(action, record) {
  const category = action === 'add-breakpoint' ? 'breakpoint' : 'rules';
  openRulesDialog({category, capture: {...record, captureAction: action}});
}

function openRuleSource(source) {
  if (source?.file) openRulesDialog({part: 'files', source});
}

function openRewriteHelp() {
  openRuleHelp('rewrite_help', '重写语法帮助');
}

function openScriptHelp() {
  openRuleHelp('script_help', '脚本语法帮助');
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

function importSharedRule(view) {
  const root = make('div', '', 'workspace-editor');
  const text = ruleArea(root, '分享内容', '');
  const state = make('p', '', 'workspace-error');
  const summary = make('pre', '', 'rule-preview');
  let data;
  const inspect = workspaceButton('预览', () => ruleRequest({type: 'preview_shared_rule', text: text.value}, (result, error) => {
    data = error ? null : result;
    state.textContent = error ?? '';
    summary.textContent = data?.summary ?? '';
    apply.disabled = !data;
  }));
  const apply = workspaceButton('导入到编辑器', () => {
    if (!data) return;
    byId('shell-dialog').close();
    if (view.target.isConnected && view.part === 'rules') editRule(view, null, {imported: data.rule});
    else {
      const target = make('div', '', 'workspace-dialog-list rule-workspace-dialog');
      dialog('导入分享规则', target);
      renderRules(target, {part: 'rules', capture: {imported: data.rule}});
    }
  });
  apply.disabled = true;
  text.addEventListener('input', () => {
    data = null;
    apply.disabled = true;
    summary.textContent = '';
  });
  root.append(state, summary, inspect, apply);
  dialog('导入分享规则', root);
}

function saveActiveRule() {
  const dialogContent = byId('shell-dialog').open ? byId('shell-dialog-content') : null;
  const target = dialogContent ?? (!byId('workspace-page').hidden ? byId('workspace-page') : null);
  const editor = target?.querySelector('.rule-workspace-editor');
  if (!editor?.ruleSave) return false;
  editor.ruleSave();
  return true;
}

function appendScriptLogs(root, filter = {}) {
  const status = make('p', '正在读取…', 'muted');
  const logs = make('div', '', 'rule-preview rule-script-output');
  logs.tabIndex = 0;
  logs.setAttribute('aria-label', '脚本日志');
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
          const phase = log.phase === 'response' ? '响应' : '请求';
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
      status.textContent = error ?? (hasLogs ? '' : '暂无脚本日志');
      status.hidden = !status.textContent;
      timer = setTimeout(refresh, filter.value_id ? 250 : 1500);
    });
  }
  if (!filter.value_id) root.append(workspaceButton('刷新', refresh));
  root.append(status, logs);
  queueMicrotask(refresh);
}

function openRuleLogs() {
  const root = make('div');
  appendScriptLogs(root);
  dialog('脚本日志', root);
}

function openScriptRuntime() {
  const form = make('fieldset', '', 'workspace-editor');
  const executable = networkInput(form, 'Python 3 可执行文件', '');
  executable.required = true;
  executable.disabled = true;
  executable.placeholder = 'python3';
  const status = make('p', '正在读取…', 'workspace-error');
  let expected;
  const save = workspaceButton('保存', () => {
    if (!executable.reportValidity()) return;
    if (!executable.value.trim()) { status.textContent = '请输入 Python 命令或可执行文件路径。'; return; }
    save.disabled = executable.disabled = true;
    ruleRequest({type: 'script_runtime', executable: executable.value.trim(), expected}, (_, error) => {
      if (!form.isConnected) return;
      save.disabled = executable.disabled = false;
      status.textContent = error ?? '';
      if (!error) openRulesDialog();
    });
  });
  save.disabled = true;
  const footer = make('div', '', 'workspace-toolbar');
  footer.append(save, workspaceButton('返回规则', () => openRulesDialog()));
  form.append(status, footer);
  dialog('Python 环境', form);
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
    else if (data.name) report('已导出 ' + data.name);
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
    state.textContent = '正在处理…';
    ruleRequest(action, (data, error) => {
      root.disabled = false;
      state.classList.toggle('workspace-error', Boolean(error));
      state.textContent = error ?? '';
      if (!error && root.isConnected) callback(data);
    });
  }
  function draw() {
    sources.replaceChildren();
    const sourcesToPick = view?.part === 'values' ? [['values', 'Values 文件']] :
      [['rules', '规则文件或 Recho 导出包'], ['values', 'Values 文件']];
    for (const [part, label] of sourcesToPick) {
      sources.append(workspaceButton(files[part] || label + '…', () => request({type: 'pick_import', values: part === 'values'}, data => {
        files = data;
        preview = undefined;
        choices = {};
        draw();
      })));
      if (files[part]) sources.append(workspaceButton('移除', () => request({type: 'remove_import', values: part === 'values'}, data => {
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
    const {rules, files: count, values} = preview.counts;
    results.append(make('p', rules + ' 条本地规则 · ' + count + ' 份手写文件 · ' + values + ' 个 Values'));
    function updateCommit() {
      commit.disabled = !preview.canImport || (preview.conflicts ?? []).some(item => !choices[item.key]);
    }
    for (const item of preview.conflicts ?? []) {
      const control = networkInput(results, item.kind + ' · ' + item.name, choices[item.key] || '', {'': '请选择', keep: '保留现有', replace: '替换现有'});
      control.addEventListener('change', () => {
        if (control.value) choices[item.key] = control.value;
        else delete choices[item.key];
        commit.disabled = true;
        state.classList.remove('workspace-error');
        state.textContent = '冲突选择已更改，请重新预览导入。';
      });
      if (item.affected?.length) results.append(make('p', '受影响 · ' + item.affected.join('、'), 'muted'));
    }
    for (const item of preview.diagnostics ?? []) results.append(make('p', item.file + ':' + item.line + ' ' + item.message, 'muted'));
    updateCommit();
  }
  const destination = {folder, values_only: view?.part === 'values'};
  const inspect = workspaceButton('预览导入', () => request({type: 'import', choices, ...destination}, data => { preview = data; draw(); }));
  const commit = workspaceButton('导入', () => request({type: 'import', choices, ...destination, expected: preview.expected}, data => {
    byId('shell-dialog').close();
    report('已导入规则与 Values');
    const rulesPage = [...ruleViews].find(view => view.target === byId('workspace-page'));
    if (rulesPage && !rulesPage.dirty) loadRules(rulesPage, () => {
      if (folder && rulesPage.part !== 'templates' && rulesPage.part !== 'rules') {
        openRuleTreePath(rulesPage, folder);
        refreshRuleTree(rulesPage);
      }
    });
    if (data.firstFile && !folder) openRuleSource({file: data.firstFile, group: data.firstFileGroup, line: 1});
  }));
  const label = view?.part === 'values' ? '导入 Values' : '导入规则与 Values';
  const hint = view?.part === 'values' ? '支持 Recho (.json) 和 Whistle Values (.txt)。' :
    '支持 Recho (.json) 和 Whistle (.txt)，可同时导入规则与 Values。';
  root.append(make('p', hint, 'muted'), sources, results, state, inspect, commit);
  dialog(folder ? label + '到「' + folder + '」' : label, root);
  request({type: 'clear_import'}, draw);
}

function breakpointTitle(item) {
  return (item.phase === 'request' ? '请求' : '响应') + '断点 · ' + item.ruleName;
}

function openBreakpointQueue() {
  const root = make('div', '', 'workspace-editor');
  for (const item of pendingBreakpoints) root.append(workspaceButton([breakpointTitle(item), item.request.method, item.request.url].join(' · '), () => openBreakpoint(item)));
  if (!pendingBreakpoints.length) root.append(make('p', '暂无待处理断点', 'muted'));
  dialog('待处理断点', root);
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
    if (!live) state.textContent = '断点已失效，请求已结束、取消或超时。';
  }
  function load() {
    view.waiting = true;
    update();
    fields.replaceChildren(make('p', '正在读取报文…', 'muted'));
    ruleRequest({type: 'breakpoint', id: item.id}, (data, error) => {
      view.waiting = false;
      if (!root.isConnected) return;
      fields.replaceChildren();
      state.textContent = error ?? '';
      if (error) fields.append(workspaceButton('重新读取报文', load));
      else {
        const request = item.phase === 'request';
        const entry = data[item.phase];
        const method = request && networkInput(fields, '方法', entry.method);
        const url = request && networkInput(fields, 'URL', entry.url);
        const status = !request && networkInput(fields, '状态码', entry.status ?? 200, 'number');
        if (status) { status.min = 100; status.max = 599; }
        const headerText = Object.entries(entry.headers ?? {}).flatMap(([name, value]) =>
          (Array.isArray(value) ? value : [value]).map(value => name + ': ' + value)).join('\n');
        const headers = ruleArea(fields, '消息头', headerText, 5);
        const binary = 'bodyBase64' in entry;
        const original = entry.bodyBase64 ?? entry.body;
        let body;
        const bodyTitle = binary ? 'Base64 正文' : '正文';
        if (original?.length > 256 * 1024 || original == null) {
          const replace = workspaceButton(original == null ? '添加正文' : '替换完整正文', () => {
            body = ruleArea(fields, bodyTitle, '');
            replace.remove();
            body.focus();
          });
          if (original != null) fields.append(make('p', '正文长度 ' + original.length + '，直接继续会保留原正文。', 'muted'));
          fields.append(replace);
        } else {
          body = ruleArea(fields, bodyTitle, original);
        }
        read = () => {
          const bodyChanged = body && body.value !== original;
          if (!bodyChanged && headers.value === headerText && (request ? method.value === entry.method && url.value === entry.url : status.valueAsNumber === entry.status)) return null;
          if (status && !status.reportValidity()) throw new Error('状态码无效');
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
  const defer = workspaceButton('稍后处理', () => byId('shell-dialog').close());
  const drop = workspaceButton('中止', () => resolve(true));
  const resume = workspaceButton('继续', () => resolve(false));
  footer.append(defer, drop, resume);
  root.append(make('p', item.request.method + '  ' + item.request.url), make('small', '到期时间 ' + item.expiresAt, 'muted'), state, fields, footer);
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
  if (message.type === 'rule_workspace') {
    const callback = ruleCallbacks.get(message.request);
    ruleCallbacks.delete(message.request);
    callback?.(message.data, message.error);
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
