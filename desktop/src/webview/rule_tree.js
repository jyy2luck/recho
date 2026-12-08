const ruleDrafts = new Map(Object.entries(startupRuleWorkspace.drafts ?? {}));
const ruleFolders = {files: [], values: [], script_rules: [], scripts: [], ...startupRuleWorkspace.folders};
const ruleValueKinds = {text: '文本', json: 'JSON', javascript: 'JavaScript', python: 'Python'};
const scriptFileKinds = {python: 'Python', javascript: 'JavaScript'};
const scriptRuleOperations = ['reqScript', 'resScript', 'includeFilter', 'excludeFilter'];
const ruleTreeNames = {
  files: ['规则', '新建规则'],
  values: ['Value', '新建 Value'],
  script_rules: ['规则', '新建规则'],
  scripts: ['脚本', '新建脚本'],
};
let ruleTreeWidth;

function ruleTreeDivider(area, sidebar) {
  const divider = make('div', '', 'rule-tree-divider');
  divider.tabIndex = 0;
  divider.setAttribute('role', 'separator');
  divider.setAttribute('aria-orientation', 'vertical');
  divider.setAttribute('aria-label', '调整文件树宽度');
  function setWidth(width) {
    area.style.setProperty('--rule-tree-width', width + 'px');
  }
  if (ruleTreeWidth) setWidth(ruleTreeWidth);
  resizeWith(divider, () => sidebar.getBoundingClientRect().width, width => {
    ruleTreeWidth = Math.max(176, Math.min(area.clientWidth - 180, width));
    setWidth(ruleTreeWidth);
  }, 1);
  return divider;
}

function ruleTextIdentity(part, entry) {
  return part === 'files' ? JSON.stringify([entry.group || '', entry.name]) : entry.id;
}

function ruleTextKey(part, entry) {
  return JSON.stringify([part, ruleTextIdentity(part, entry)]);
}

function cacheRuleDraft(key, draft) {
  if (draft) ruleDrafts.set(key, draft);
  else if (!ruleDrafts.delete(key)) return;
  send({type: 'rule_draft', key, draft});
}

function reconcileRuleDrafts(view) {
  const {part, data} = view;
  const saved = new Map((data?.[part] ?? []).map(entry => [ruleTextKey(part, entry), entry]));
  for (const [key, draft] of [...ruleDrafts]) {
    if (draft.part !== part) continue;
    const entry = saved.get(ruleTextKey(part, draft.entry));
    if (entry && sameRuleText(entry, draft.entry)) cacheRuleDraft(key, null);
    else if (part === 'files' && draft.previous && key === JSON.stringify([part, draft.previous.name])) {
      const nextKey = ruleTextKey(part, draft.previous);
      if (!ruleDrafts.has(nextKey)) cacheRuleDraft(nextKey, draft);
      cacheRuleDraft(key, null);
    }
  }
}

function ruleTreeEntries(view) {
  const {part, data} = view;
  const entries = new Map((data?.[part] ?? []).map(entry => [ruleTextKey(part, entry), {previous: entry, entry}]));
  for (const [key, draft] of ruleDrafts) {
    if (draft.part !== part) continue;
    const saved = entries.get(key)?.previous;
    if (saved && sameRuleText(saved, draft.entry)) continue;
    entries.set(key, draft);
  }
  return entries;
}

function sameRuleText(first, second) {
  return first.text === second.text && first.name === second.name && first.kind === second.kind &&
    (first.group || '') === (second.group || '');
}

function ruleNameTaken(view, name, group, except) {
  for (const [key, {previous, entry}] of ruleTreeEntries(view)) {
    if (key !== except && [entry, previous].some(item => item?.name === name && (item.group || '') === (group || ''))) return true;
  }
  return false;
}

function newRuleTextEntry(view, context) {
  const group = context.group || '';
  const id = ruleId();
  switch (view.part) {
    case 'files':
      return {...defaultRuleFile(view.rewriteKind, context), enabled: false};
    case 'script_rules': {
      const pattern = context.url ? '$' + context.url.replace(/\s/g, encodeURIComponent) : 'api.example.com/search';
      const method = /^[A-Z]+$/i.test(context.method ?? '') ? ' includeFilter://m:' + context.method : '';
      return {id, name: '新建规则', group, enabled: false, match: {url: '*'},
        text: '# ' + pattern + ' reqScript://{A.check} resScript://{A.format}' + method + '\n'};
    }
    case 'scripts': {
      const kind = context.kind || 'python';
      const text = kind === 'python' ? 'def onRequest(context, request):\n    return request\n\n\ndef onResponse(context, response):\n    return response\n' : '';
      return {id, name: '新建脚本', group, kind, text};
    }
    default:
      return {id, name: '新建 Value', group, kind: 'text', text: ''};
  }
}

function addRuleText(view, context) {
  if (view.busy || !view.data) return;
  const {part} = view;
  if (!context.copy && !context.migrate && context.name === undefined) {
    ruleTreePrompt(view, ruleTreeNames[part][0] + '名称', '', (name, kind) => {
      if (!name) return '请输入名称';
      if (ruleNameTaken(view, name, context.group)) return '当前文件夹已存在同名条目';
      addRuleText(view, {...context, name, kind});
    }, undefined, '新建', part === 'scripts' ? scriptFileKinds : undefined);
    return;
  }
  let entry = newRuleTextEntry(view, context);
  if (context.copy) {
    entry = {...context.copy, name: context.copy.name + ' 副本'};
    if ('enabled' in entry) entry.enabled = false;
    if (part !== 'files') entry.id = ruleId();
  }
  if (context.migrate) {
    entry.name = context.migrate.name + '（迁移）';
    entry.group = context.migrate.folder || '';
    entry.text = '# 请按文本规则语法填写匹配条件和动作，验证后再停用原规则。\n# 原规则\n' +
      JSON.stringify(context.migrate, null, 2).split('\n').map(line => '# ' + line).join('\n') + '\n';
  }
  if (context.name !== undefined) entry.name = context.name;
  else {
    const name = entry.name;
    for (let suffix = 2; ruleNameTaken(view, entry.name, entry.group); suffix++) entry.name = name + ' ' + suffix;
  }
  const key = JSON.stringify([part, ruleId(), 'draft']);
  cacheRuleDraft(key, {part, previous: null, entry});
  view.search.value = '';
  openRuleTreePath(view, entry.group);
  selectRuleText(view, key)?.focus();
  drawRuleTree(view);
}

function selectRuleText(view, key) {
  const {editor, part} = view;
  const item = ruleTreeEntries(view).get(key);
  view.sourceAction?.remove();
  view.sourceAction = null;
  view.selected = item ? key : null;
  editor.ruleSave = null;
  editor.replaceChildren();
  for (const button of view.items.querySelectorAll('[data-rule-key]')) {
    button.setAttribute('aria-pressed', String(button.dataset.ruleKey === view.selected));
  }
  if (!item) {
    editor.append(make('p', '选择' + ruleTreeNames[part][0] + '以编辑', 'muted'));
    return;
  }
  const {previous, entry} = item;
  const form = make('div', '', 'workspace-editor rule-text-editor');
  const label = ruleTreeNames[part][0] + '内容';
  const source = ruleArea(form, label, entry.text);
  if (part === 'values' && entry.kind === 'text') source.style.fontFamily = 'inherit';
  source.dataset.ruleSource = '';
  source.setAttribute('aria-label', label);
  source.closest('label').firstChild.remove();
  source.closest('label').classList.add('rule-source-field');
  const diagnostics = make('div', '', 'rule-text-diagnostics');
  if (part === 'scripts') decorateRuleSource(source, entry.kind);
  if (part === 'files' || part === 'script_rules') {
    const operations = part === 'files' ? ruleOperations : scriptRuleOperations;
    decorateRuleSource(source, undefined, operations);
    source.addEventListener('keydown', event => {
      if (event.key !== 'Tab' || event.shiftKey || source.readOnly) return;
      const prefix = source.value.slice(0, source.selectionStart).match(/(?:^|\s)([A-Za-z]+)$/)?.[1];
      const operation = prefix && operations.find(operation => operation.toLowerCase().startsWith(prefix.toLowerCase()));
      if (!operation) return;
      event.preventDefault();
      source.setRangeText(operation + '://', source.selectionStart - prefix.length, source.selectionEnd, 'end');
      source.dispatchEvent(new Event('input', {bubbles: true}));
    });
    for (const diagnostic of (view.data?.diagnostics ?? []).filter(item =>
      item.file === previous?.name && (item.group || '') === (previous?.group || ''))) {
      diagnostics.append(workspaceButton('第 ' + diagnostic.line + ' 行 · ' + diagnostic.message, () => focusRuleLine(source, diagnostic.line)));
    }
  } else if (part === 'values') {
    for (const reference of view.data?.valueReferencesById?.[previous?.id] ?? []) {
      const path = reference.group ? reference.group + '/' + reference.file : reference.file;
      diagnostics.append(workspaceButton(path + ':' + reference.line, () => openRuleSource(reference)));
    }
  }
  if (diagnostics.childElementCount) form.append(diagnostics);
  source.addEventListener('input', () => {
    const current = ruleTreeEntries(view).get(key);
    if (!current) return;
    const entry = {...current.entry, text: source.value};
    const dirty = !current.previous || !sameRuleText(current.previous, entry);
    cacheRuleDraft(key, dirty ? {part, previous: current.previous, entry} : null);
    ruleRowDraft(view, key, dirty);
  });
  source.addEventListener('keydown', event => {
    if ((!event.ctrlKey && !event.metaKey) || event.altKey || event.key.toLowerCase() !== 's') return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat && !event.isComposing) saveRuleText(view, key);
  });
  editor.append(form);
  editor.ruleSave = () => {
    if (document.activeElement === source) saveRuleText(view, key);
  };
  return source;
}

function updateRuleTreeData(view, data) {
  view.data = {features: view.data?.features, hasLegacyRewrites: view.data?.hasLegacyRewrites,
    hasLegacyScripts: view.data?.hasLegacyScripts, ...data};
}

function saveRuleText(view, key, enable = false) {
  const item = ruleTreeEntries(view).get(key);
  if (view.busy || !item) return;
  const {part} = view;
  const entry = enable && (part === 'files' || part === 'script_rules') ? {...item.entry, enabled: true} : item.entry;
  if (!ruleDrafts.has(key) && entry.enabled === item.previous?.enabled) return;
  const source = view.editor.querySelector('[data-rule-source]');
  const focused = document.activeElement === source;
  if (source) source.readOnly = true;
  ruleData(view, {type: 'save', part, previous: item.previous, entry}, data => {
    updateRuleTreeData(view, data);
    cacheRuleDraft(key, null);
    const stored = data[part].find(item => ruleTextIdentity(part, item) === data.selected);
    if (stored && view.selected === key) {
      const next = selectRuleText(view, ruleTextKey(part, stored));
      if (next && source) {
        if (focused) next.focus({preventScroll: true});
        next.setSelectionRange(source.selectionStart, source.selectionEnd, source.selectionDirection);
        next.scrollTop = source.scrollTop;
        next.scrollLeft = source.scrollLeft;
      }
    }
    drawRules(view);
    report('已保存');
  }, () => { if (source) source.readOnly = false; });
}

function changeRuleText(view, key, changes) {
  if (view.busy) return;
  const {part} = view;
  const item = ruleTreeEntries(view).get(key);
  if (!item) return;
  const entry = {...item.entry, ...changes};
  if (!item.previous) {
    rememberRuleFolders(view, item.entry.group, entry.group);
    cacheRuleDraft(key, {part, previous: null, entry});
    drawRuleTree(view);
    return;
  }
  ruleData(view, {type: 'save', part, previous: item.previous, entry: {...item.previous, ...changes}}, data => {
    const draft = ruleDrafts.get(key);
    if (changes.group !== undefined) rememberRuleFolders(view, item.previous.group, changes.group);
    updateRuleTreeData(view, data);
    const previous = data[part].find(item => ruleTextIdentity(part, item) === data.selected);
    const nextKey = ruleTextKey(part, previous);
    if (draft) {
      if (key !== nextKey) cacheRuleDraft(key, null);
      cacheRuleDraft(nextKey, {part, previous, entry: {...draft.entry, ...changes}});
    }
    if (view.selected === key && nextKey !== key) {
      const source = selectRuleText(view, nextKey);
      if (source) source.setSelectionRange(0, 0);
    }
    drawRules(view);
  });
}

function removeRuleText(view, key) {
  const item = ruleTreeEntries(view).get(key);
  if (view.busy || !item) return;
  function removed() {
    rememberRuleFolders(view, item.entry.group);
    cacheRuleDraft(key, null);
    if (view.selected === key) selectRuleText(view, null);
    drawRules(view);
    report('已删除');
  }
  const saved = view.data[view.part].find(entry => ruleTextKey(view.part, entry) === key);
  if (!saved) return removed();
  ruleData(view, {type: 'save', part: view.part, previous: saved, entry: null}, data => {
    updateRuleTreeData(view, data);
    removed();
  });
}

function ruleRowDraft(view, key, dirty) {
  const row = view.ruleRows?.get(key);
  if (!row) return;
  row.marker.hidden = !dirty;
  if (row.checkbox) row.checkbox.hidden = dirty;
}

function ruleRowDelete(view, title, remove) {
  const actions = make('span', '', 'rule-row-delete');
  function close() {
    actions.replaceChildren(open);
    view.closeRuleDelete = null;
  }
  const open = workspaceButton('删除', () => {
    if (view.busy) return;
    view.closeRuleDelete?.();
    view.closeRuleDelete = close;
    actions.replaceChildren(yes, no);
    no.focus();
  });
  const no = workspaceButton('否', () => { close(); open.focus(); });
  const yes = workspaceButton('是', () => {
    if (view.busy) return;
    close();
    open.focus();
    remove();
  });
  open.setAttribute('aria-label', '删除「' + title + '」');
  yes.setAttribute('aria-label', '是，删除「' + title + '」');
  no.setAttribute('aria-label', '否，保留「' + title + '」');
  actions.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || !no.isConnected) return;
    event.preventDefault();
    event.stopPropagation();
    no.click();
  });
  actions.append(open);
  return {actions, open};
}

function ruleFolderPaths(view, entries = ruleTreeEntries(view)) {
  const paths = new Set(['', ...ruleFolders[view.part]]);
  for (const {entry} of entries.values()) paths.add(entry.group || '');
  for (const path of paths) {
    const separator = path.lastIndexOf('/');
    if (separator > 0) paths.add(path.slice(0, separator));
  }
  return paths;
}

function saveRuleFolders(view, folders) {
  ruleFolders[view.part] = [...new Set(folders)].filter(Boolean);
  send({type: 'rule_folders', part: view.part, folders: ruleFolders[view.part]});
}

function rememberRuleFolders(view, ...folders) {
  const current = ruleFolders[view.part];
  const additions = folders.filter(folder => folder && !current.includes(folder));
  if (additions.length) saveRuleFolders(view, [...current, ...additions]);
}

function openRuleTreePath(view, path) {
  const names = (path || '').split('/');
  while (names.length) {
    view.closedGroups.delete(names.join('/'));
    names.pop();
  }
}

function moveRuleText(view, key, folder) {
  const item = ruleTreeEntries(view).get(key);
  if (!item || (item.entry.group || '') === folder) return;
  if (ruleNameTaken(view, item.entry.name, folder, key)) return '此目录已有同名条目';
  openRuleTreePath(view, folder);
  changeRuleText(view, key, {group: folder});
}

function changeRuleFolder(view, from, to) {
  if (view.busy || from === to) return;
  const {part} = view;
  const contains = path => path === from || path.startsWith(from + '/');
  const destination = path => to === null ? '' : to + path.slice(from.length);
  const moveEntry = entry => contains(entry.group || '') ? {...entry, group: destination(entry.group || '')} : entry;
  const paths = ruleFolderPaths(view);
  const entries = ruleTreeEntries(view);
  const names = new Set();
  for (const {entry} of entries.values()) {
    const next = moveEntry(entry);
    const name = JSON.stringify([next.group || '', next.name]);
    if (names.has(name)) {
      view.error.textContent = '目标目录已有同名条目';
      return;
    }
    names.add(name);
  }
  ruleData(view, {type: 'regroup', part, from, to}, data => {
    const previousEntries = new Map((view.data[part] ?? []).map(entry => [ruleTextKey(part, entry), entry]));
    updateRuleTreeData(view, data);
    const saved = new Map(data[part].map(entry => [ruleTextKey(part, entry), entry]));
    for (const [key, draft] of [...ruleDrafts]) {
      if (draft.part !== part || !contains(draft.entry.group || '')) continue;
      const {previous, entry} = draft;
      const before = previousEntries.get(key);
      const nextKey = previous ? ruleTextKey(part, moveEntry(previous)) : key;
      const updated = saved.get(nextKey);
      const moved = updated && before && JSON.stringify(previous) === JSON.stringify(before) ? updated : previous;
      cacheRuleDraft(nextKey, {...draft, previous: moved, entry: moveEntry(entry)});
      if (key !== nextKey) cacheRuleDraft(key, null);
    }
    saveRuleFolders(view, [...paths].map(path => contains(path) ? destination(path) : path));
    if (to !== null) openRuleTreePath(view, to);
    const previous = entries.get(view.selected)?.previous;
    if (previous && contains(previous.group || '')) selectRuleText(view, ruleTextKey(part, moveEntry(previous)));
    drawRules(view);
  });
}

function ruleTreePrompt(view, label, value, apply, choices, submitLabel = '确定', languageChoices, preview) {
  view.treePrompt?.remove();
  const form = make('form', '', 'workspace-editor rule-tree-prompt');
  let control;
  if (choices) {
    const field = make('label', label);
    control = selectOptions(choices, value);
    field.append(control);
    form.append(field);
  } else if (value !== null) {
    control = networkInput(form, label, value);
    control.required = true;
  } else form.append(make('p', label));
  const language = languageChoices && networkInput(form, '语言', 'python', languageChoices);
  for (const text of preview ?? []) form.append(make('p', text, 'script-template-prompt-preview'));
  const buttons = make('div', '', 'workspace-toolbar');
  const submit = make('button', submitLabel);
  submit.type = 'submit';
  const cancel = workspaceButton('取消', () => form.remove());
  buttons.append(submit, cancel);
  form.append(buttons);
  form.addEventListener('submit', event => {
    event.preventDefault();
    if (view.busy) return;
    const next = choices ? control.value : control?.value.trim();
    const error = apply(next, language?.value);
    if (typeof error === 'string' && control) {
      control.setCustomValidity(error);
      control.reportValidity();
    } else form.remove();
  });
  control?.addEventListener('input', () => control.setCustomValidity(''));
  form.addEventListener('keydown', event => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    form.remove();
  });
  view.treePrompt = form;
  view.actions.after(form);
  if (control) {
    control.focus();
    if (!choices) control.select();
  } else cancel.focus();
}

function renameRuleTreeRow(view, anchor, label, name, apply) {
  view.cancelTreeRename?.();
  const input = make('input', '', 'rule-tree-rename');
  input.type = 'text';
  input.value = name;
  input.setAttribute('aria-label', label);
  const folder = anchor.matches('summary');
  const contents = [...anchor.childNodes];
  function close(restoreFocus = false) {
    if (view.cancelTreeRename !== close) return;
    view.cancelTreeRename = null;
    if (folder) anchor.replaceChildren(...contents);
    else input.replaceWith(anchor);
    if (restoreFocus) anchor.focus({preventScroll: true});
  }
  view.cancelTreeRename = close;
  input.addEventListener('click', event => event.stopPropagation());
  input.addEventListener('input', () => input.setCustomValidity(''));
  function commit(restoreFocus) {
    if (view.cancelTreeRename !== close) return;
    if (view.busy) return close(restoreFocus);
    const error = apply(input.value.trim());
    if (typeof error !== 'string') return close(restoreFocus);
    if (restoreFocus) {
      input.setCustomValidity(error);
      input.reportValidity();
    } else {
      view.error.textContent = error;
      close();
    }
  }
  input.addEventListener('blur', () => commit(false));
  input.addEventListener('keydown', event => {
    if (event.isComposing || (event.key !== 'Enter' && event.key !== 'Escape')) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape') return close(true);
    commit(true);
  });
  if (folder) anchor.replaceChildren(input);
  else anchor.replaceWith(input);
  input.focus({preventScroll: true});
  input.select();
}

function nameRuleFolder(view, parent, path = '', anchor = null) {
  function apply(name) {
    if (!name || /[\\\/]/.test(name) || name === '.' || name === '..') return '请输入有效的文件夹名称';
    const next = parent ? parent + '/' + name : name;
    if (next === path) return;
    if (ruleFolderPaths(view).has(next)) return '同名文件夹已存在';
    if (path) changeRuleFolder(view, path, next);
    else {
      saveRuleFolders(view, [...ruleFolders[view.part], next]);
      view.search.value = '';
      openRuleTreePath(view, next);
      drawRuleTree(view);
      [...view.items.querySelectorAll('summary')].find(item => item.dataset.folder === next)?.focus();
    }
  }
  if (anchor) renameRuleTreeRow(view, anchor, '重命名文件夹', path.split('/').at(-1), apply);
  else ruleTreePrompt(view, '文件夹名称', '', apply);
}

function renameRuleText(view, key, entry, anchor) {
  renameRuleTreeRow(view, anchor, '重命名', entry.name, name => {
    if (!name) return '请输入名称';
    if (name === entry.name) return;
    if (ruleNameTaken(view, name, entry.group, key)) return '此目录已有同名条目';
    changeRuleText(view, key, {name});
  });
}

let closeRuleTreeMenu;

function ruleTreeMenu(view, event, options) {
  event.preventDefault();
  event.stopPropagation();
  closeRuleTreeMenu?.();
  if (view.busy) return;
  const anchor = event.currentTarget;
  const menu = make('div', '', 'menu-items capture-tab-menu rule-tree-menu');
  menu.setAttribute('role', 'menu');
  const listeners = new AbortController();
  const {signal} = listeners;
  function close(focus = false) {
    listeners.abort();
    menu.remove();
    closeRuleTreeMenu = null;
    if (focus && anchor.isConnected) anchor.focus({preventScroll: true});
  }
  closeRuleTreeMenu = close;
  const buttons = options.map(([label, action, disabled]) => {
    const button = workspaceButton(label, () => { close(true); action(); });
    button.setAttribute('role', 'menuitem');
    button.disabled = Boolean(disabled);
    menu.append(button);
    return button;
  }).filter(button => !button.disabled);
  const owner = view.target.closest('dialog') ?? document.body;
  owner.append(menu);
  menu.style.left = menu.style.top = '0px';
  const origin = menu.getBoundingClientRect();
  const bounds = anchor.getBoundingClientRect();
  const x = event.clientX || bounds.left;
  const y = event.clientY || bounds.bottom;
  menu.style.left = Math.max(4, Math.min(x, innerWidth - origin.width - 4)) - origin.left + 'px';
  menu.style.top = Math.max(4, Math.min(y, innerHeight - origin.height - 4)) - origin.top + 'px';
  buttons[0]?.focus({preventScroll: true});
  menu.addEventListener('keydown', event => {
    if (event.key === 'Escape' || event.key === 'Tab') {
      if (event.key === 'Escape') event.preventDefault();
      event.stopPropagation();
      close(true);
    } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      event.preventDefault();
      const index = buttons.indexOf(document.activeElement) + (event.key === 'ArrowUp' ? -1 : 1);
      buttons[(index + buttons.length) % buttons.length]?.focus();
    }
  });
  document.addEventListener('pointerdown', event => { if (!menu.contains(event.target)) close(); }, {signal});
  view.items.addEventListener('scroll', () => close(), {signal});
  window.addEventListener('resize', () => close(), {signal});
}

function drawRuleTree(view) {
  const {part, items, actions} = view;
  const entries = ruleTreeEntries(view);
  const query = view.search.value.trim().toLowerCase();
  const isFile = part === 'files';
  const isRule = isFile || part === 'script_rules';
  const create = ruleTreeNames[part][1];
  closeRuleTreeMenu?.();
  view.closeRuleDelete?.();
  view.cancelTreeRename?.();
  view.ruleRows = new Map();
  actions.replaceChildren(
    workspaceButton(create, () => addRuleText(view, {group: ruleTreeEntries(view).get(view.selected)?.entry.group || ''})),
    workspaceButton('新建文件夹', () => nameRuleFolder(view, ''))
  );
  if (view.busy && !view.data) return;
  const paths = ruleFolderPaths(view, entries);
  const folders = new Map();
  const scroll = items.scrollTop;
  items.replaceChildren();
  items.ondragover = event => {
    if (view.busy || !entries.get(view.draggedRule)?.entry.group || event.target.closest('.rule-tree-folder')) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
  };
  items.ondrop = event => {
    if (view.busy || !view.draggedRule || event.target.closest('.rule-tree-folder')) return;
    event.preventDefault();
    const error = moveRuleText(view, view.draggedRule, '');
    view.draggedRule = null;
    if (error) view.error.textContent = error;
  };
  function folder(path) {
    if (folders.has(path)) return folders.get(path);
    const name = path.split('/').at(-1);
    const group = make('details', '', 'rule-tree-folder');
    const summary = make('summary', name);
    summary.dataset.folder = path;
    group.open = Boolean(query) || !view.closedGroups.has(path);
    group.append(summary);
    folders.set(path, group);
    const separator = path.lastIndexOf('/');
    (separator > 0 ? folder(path.slice(0, separator)) : items).append(group);
    group.addEventListener('toggle', () => {
      if (query) return;
      if (group.open) view.closedGroups.delete(path);
      else view.closedGroups.add(path);
    });
    summary.addEventListener('contextmenu', event => {
      const options = [
        ['在此' + create, () => addRuleText(view, {group: path})],
        ['新建子文件夹…', () => nameRuleFolder(view, path)],
      ];
      if (path) options.push(
        ['重命名文件夹…', () => nameRuleFolder(view, separator > 0 ? path.slice(0, separator) : '', path, summary)],
        ['删除文件夹…', () => {
          const count = [...ruleTreeEntries(view).values()].filter(({entry}) =>
            entry.group === path || entry.group?.startsWith(path + '/')).length;
          const message = count ? '删除此文件夹，并将其中的 ' + count + ' 个条目移到根目录？' : '删除「' + name + '」及其子文件夹？';
          ruleTreePrompt(view, message, null, () => changeRuleFolder(view, path, null), null, '删除文件夹');
        }]
      );
      ruleTreeMenu(view, event, options);
    });
    let expand;
    const clearDrop = () => { clearTimeout(expand); expand = null; summary.classList.remove('rule-tree-drop'); };
    summary.addEventListener('dragover', event => {
      if (!view.draggedRule || view.busy || (entries.get(view.draggedRule)?.entry.group || '') === path) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      summary.classList.add('rule-tree-drop');
      if (!group.open && !expand) expand = setTimeout(() => { group.open = true; }, 400);
    });
    summary.addEventListener('dragleave', clearDrop);
    summary.addEventListener('drop', event => {
      if (!view.draggedRule) return;
      event.preventDefault();
      event.stopPropagation();
      clearDrop();
      const key = view.draggedRule;
      view.draggedRule = null;
      const error = moveRuleText(view, key, path);
      if (error) view.error.textContent = error;
    });
    return group;
  }
  const lineActions = new Map();
  if (isFile) for (const line of view.data?.lines ?? []) {
    const identity = ruleTextIdentity(part, {group: line.group, name: line.file});
    if (!lineActions.has(identity)) lineActions.set(identity, new Set());
    const kinds = line.kinds ?? Object.keys(rewriteOperations).filter(kind =>
      line.actions.some(action => rewriteOperations[kind].includes(action)));
    for (const kind of kinds) lineActions.get(identity).add(kind);
  }
  const top = document.createDocumentFragment();
  for (const [key, {entry, previous}] of entries) {
    if (isFile && key !== view.selected) {
      const available = lineActions.get(ruleTextIdentity(part, previous ?? entry));
      const matches = entry.kind ? entry.kind === view.rewriteKind : available?.size
        ? available.has(view.rewriteKind)
        : view.rewriteKind === 'replaceRequest';
      if (!matches) continue;
    }
    if (query && !entry.name.toLowerCase().includes(query) && !entry.group?.toLowerCase().includes(query)) continue;
    const row = make('div', '', 'rule-workspace-row');
    const marker = make('span', '*', 'rule-row-draft');
    marker.title = '未保存';
    marker.setAttribute('role', 'img');
    marker.setAttribute('aria-label', '未保存');
    let checkbox;
    if (isRule) {
      checkbox = make('input');
      checkbox.type = 'checkbox';
      checkbox.checked = previous?.enabled !== false;
      checkbox.setAttribute('aria-label', '启用 ' + entry.name);
      checkbox.addEventListener('change', () => {
        const enabled = checkbox.checked;
        checkbox.checked = previous?.enabled !== false;
        if (!ruleDrafts.has(key)) changeRuleText(view, key, {enabled});
      });
      row.append(checkbox);
    }
    row.append(marker);
    view.ruleRows.set(key, {marker, checkbox});
    ruleRowDraft(view, key, !previous || !sameRuleText(previous, entry));
    const button = workspaceButton('', () => {
      if (!view.busy && view.selected !== key) selectRuleText(view, key);
    });
    button.append(make('span', entry.name, 'rule-row-title'));
    if (part === 'scripts') button.append(make('small', scriptFileKinds[entry.kind], 'script-row-language'));
    button.dataset.ruleKey = key;
    button.setAttribute('aria-pressed', String(key === view.selected));
    button.title = entry.name;
    button.draggable = true;
    button.addEventListener('dblclick', () => saveRuleText(view, key, true));
    button.addEventListener('dragstart', event => {
      if (view.busy) { event.preventDefault(); return; }
      view.draggedRule = key;
      event.dataTransfer.effectAllowed = 'move';
      event.dataTransfer.setData('text/plain', entry.name);
    });
    button.addEventListener('dragend', () => { view.draggedRule = null; });
    const {actions: deletion, open} = ruleRowDelete(view, entry.name, () => removeRuleText(view, key));
    button.addEventListener('contextmenu', event => {
      const current = ruleTreeEntries(view).get(key)?.entry;
      if (!current) return;
      const options = [
        ['重命名…', () => renameRuleText(view, key, current, button)],
        ['创建副本', () => addRuleText(view, {copy: current})],
        ['复制内容', () => copyText(current.text)],
        ['移动到…', () => ruleTreePrompt(view, '移动到', current.group || '', next => moveRuleText(view, key, next),
          [...ruleFolderPaths(view)].map(path => [path, path || '根目录']))],
      ];
      if (part === 'values') options.push(['Value 类型…', () => ruleTreePrompt(view, 'Value 类型', current.kind,
        kind => changeRuleText(view, key, {kind}), Object.entries(ruleValueKinds))]);
      else if (isRule && previous) for (const [label, down] of [['上移', false], ['下移', true]]) {
        const files = view.data[part];
        const identity = ruleTextIdentity(part, previous);
        const index = files.findIndex(file => ruleTextIdentity(part, file) === identity);
        options.push([label, () => ruleData(view, {type: 'move', part, key: identity, down}, data => {
          updateRuleTreeData(view, data);
          drawRules(view);
        }), down ? index >= files.length - 1 : index <= 0]);
      }
      options.push(['删除', () => open.click()]);
      ruleTreeMenu(view, event, options);
    });
    row.append(button, deletion);
    (entry.group ? folder(entry.group) : top).append(row);
  }
  items.prepend(top);
  for (const path of paths) if (path && (!query || path.toLowerCase().includes(query))) folder(path);
  items.scrollTop = scroll;
  if (!view.selected && !view.editor.firstChild) selectRuleText(view, null);
}
