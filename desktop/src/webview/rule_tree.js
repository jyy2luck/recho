const ruleDrafts = new Map(Object.entries(startupRuleWorkspace.drafts ?? {}));
const ruleFolders = {files: [], values: [], script_rules: [], scripts: [], ...startupRuleWorkspace.folders};
const ruleTreeOrders = startupRuleWorkspace.tree_order ?? {};
const ruleTreeSortUndo = {};
const ruleTreeSortOptions = t.table(() => ([
  ['name-asc', t('名称升序')], ['name-desc', t('名称降序')],
  ['modified-asc', t('修改时间升序')], ['modified-desc', t('修改时间降序')],
]));
const scriptFileKinds = {python: 'Python', javascript: 'JavaScript'};
const ruleTreeNames = t.table(() => ({
  files: [t('规则'), t('新建规则')],
  values: [t('规则资源'), t('新建规则资源')],
}));
let ruleTreeWidth;

function ruleTreeDivider(area, sidebar) {
  const divider = make('div', '', 'rule-tree-divider');
  divider.tabIndex = 0;
  divider.setAttribute('role', 'separator');
  divider.setAttribute('aria-orientation', 'vertical');
  bindAttribute(divider, 'aria-label', () => t('调整文件树宽度'));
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

function changedRuleDrafts() {
  return [...ruleDrafts].filter(([key, draft]) =>
    JSON.stringify(draft) !== JSON.stringify(startupRuleWorkspace.drafts?.[key]));
}

function ruleDraftCount(part) {
  return [...ruleDrafts.values()].filter(draft => draft.part === part).length;
}

function cacheRuleDraft(key, draft) {
  const part = draft?.part ?? ruleDrafts.get(key)?.part;
  const before = ruleDrafts.has(key);
  if (draft) ruleDrafts.set(key, draft);
  else if (!ruleDrafts.delete(key)) return;
  if (before !== Boolean(draft)) {
    for (const view of ruleViews) {
      if (view.part === part && view.draftCount) view.draftCount.textContent = ruleDraftCount(part) || '';
    }
  }
  send({type: 'rule_draft', key, draft});
}

function reconcileRuleDrafts(view) {
  const {part, data} = view;
  const oldPart = {files: 'script_rules', values: 'scripts'}[part];
  if (oldPart && !data?.error && Array.isArray(data?.[part])) {
    if (ruleFolders[oldPart].length) {
      saveRuleFolders(view, [...ruleFolders[part], ...ruleFolders[oldPart]]);
      saveRuleFolders({part: oldPart}, []);
    }
    for (const [key, draft] of [...ruleDrafts]) {
      if (draft.part !== oldPart) continue;
      const origin = draft.previous;
      const {id, name, group, text} = draft.entry;
      const base = origin?.name.trim().replace(/\p{Cc}/gu, '') || t('脚本规则');
      const stored = origin && data[part].findLast(entry => part === 'values' ? entry.id === id :
        entry.text === origin.text && (entry.group || '') === (origin.group || '') &&
        (entry.name === base || (entry.name.startsWith(base + ' ') && /^\d+$/.test(entry.name.slice(base.length + 1)))));
      const entry = part === 'values' ? {...draft.entry} : {
        name: stored && name === origin?.name ? stored.name : name,
        group,
        text,
        enabled: stored?.enabled ?? false,
      };
      let nextKey = stored && ruleTextKey(part, stored);
      if (!nextKey || ruleDrafts.has(nextKey)) {
        const original = entry.name;
        for (let suffix = 1; ruleNameTaken(view, entry.name, entry.group); suffix++) {
          entry.name = original + t('（旧草稿 ') + suffix + '）';
        }
        if (part === 'values' && stored) entry.id = ruleId();
        nextKey = JSON.stringify([part, ruleId(), 'draft']);
        cacheRuleDraft(nextKey, {part, previous: null, entry});
      } else {
        cacheRuleDraft(nextKey, {part, previous: stored, entry: {...stored, ...entry}});
      }
      cacheRuleDraft(key, null);
    }
  }
  const saved = new Map((data?.[part] ?? []).map(entry => [ruleTextKey(part, entry), entry]));
  for (const [key, draft] of [...ruleDrafts]) {
    if (draft.part !== part || key === ruleComparison?.key) continue;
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
    if (draft.part !== part || (draft.script && !view.entryDocument)) continue;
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

function storedRuleText(view, key) {
  return view.data?.[view.part]?.find(entry => ruleTextKey(view.part, entry) === key);
}

function ruleDraftConflict(draft, stored) {
  return Boolean(draft?.previous && JSON.stringify(draft.previous) !== JSON.stringify(stored));
}

function showRuleDraftConflict(view) {
  if (view.navigation) return;
  const stored = storedRuleText(view, view.selected);
  const conflict = ruleDraftConflict(ruleDrafts.get(view.selected), stored);
  const state = !conflict ? '' : stored ? 'changed' : 'deleted';
  if (state === (view.ruleConflictState ?? '')) return;
  view.ruleConflictState = state;
  view.conflict.replaceChildren();
  if (state === 'deleted') {
    view.conflict.textContent = t('已保存的条目已删除，当前草稿已保留。');
  } else if (state === 'changed') {
    view.conflict.append(t('已保存版本已变更，当前草稿已保留。 '),
      workspaceButton(() => t('查看差异'), () => openRuleComparison(view, view.selected)));
  }
}

function ruleDiffLines(diff, before, after) {
  if (typeof diff !== 'string') {
    // shortcut: highlight the changed range above the diff limit, switch to a scalable line diff if needed.
    const left = before.split('\n');
    const right = after.split('\n');
    let head = 0, tail = 0;
    const shared = Math.min(left.length, right.length);
    while (head < shared && left[head] === right[head]) head++;
    while (head + tail < shared && left[left.length - 1 - tail] === right[right.length - 1 - tail]) tail++;
    return [left, right].map(lines => {
      const end = lines.length - tail;
      return {includes: line => line > head && line <= end, count: end - head};
    });
  }
  const removed = new Set(), added = new Set();
  let left = 1, right = 1;
  for (const line of diff.split('\n')) {
    if (line.startsWith('- ')) removed.add(left++);
    else if (line.startsWith('+ ')) added.add(right++);
    else if (line.startsWith('  ')) { left++; right++; }
  }
  return [removed, added].map(lines => ({includes: line => lines.has(line), count: lines.size}));
}

function redrawRuleDraft(view, key) {
  for (const other of ruleViews) {
    if (other.part !== view.part || !other.target.isConnected || other.cancelTreeRename) continue;
    if (other.selected === key && other.editor.querySelector('[data-rule-source]')) refreshRuleTree(other, key, true);
    else drawRules(other);
  }
  drawWorkbenchTabs();
}

function openRuleComparison(view, key) {
  const draft = ruleDrafts.get(key);
  const stored = storedRuleText(view, key);
  if (view.busy || !stored || !ruleDraftConflict(draft, stored)) return;

  const panel = make('div', '', 'rule-diff-panel');
  const status = make('p', '', 'workspace-error');
  status.setAttribute('role', 'status');
  const tools = make('div', '', 'workspace-toolbar');
  const columns = make('div', '', 'rule-diff-columns');
  const summary = make('p', '', 'muted');
  summary.setAttribute('role', 'status');
  panel.append(status, tools, columns, summary);
  const left = make('section', '', 'rule-diff-saved');
  const right = make('section', '', 'rule-diff-draft');
  columns.append(left, right);
  const before = ruleArea(left, t('已保存版本'), stored.text, 14);
  const after = ruleArea(right, t('当前草稿'), draft.entry.text, 14);
  before.readOnly = true;
  const markBefore = decorateRuleSource(before, undefined, undefined, '−');
  const markAfter = decorateRuleSource(after, undefined, undefined, '+');
  const submit = byId('shell-confirm');
  let expected = stored, review = false, waiting = false, saving = false, timer, sequence = 0;

  function updateDifferences() {
    clearTimeout(timer);
    const request = ++sequence;
    timer = setTimeout(() => {
      const original = before.value, edited = after.value;
      ruleRequest({type: 'compare_text', before: original, after: edited}, diff => {
        if (request !== sequence || ruleComparison !== comparison) return;
        const [removed, added] = ruleDiffLines(diff, original, edited);
        markBefore(removed);
        markAfter(added);
        const label = typeof diff === 'string' ? t('差异行数') : t('变更范围行数');
        summary.textContent = t`${label}（已保存版本 ${removed.count}，当前草稿 ${added.count}）`;
      });
    }, 120);
  }

  function updateButtons() {
    submit.disabled = !expected || waiting || saving || !confirmation.hidden;
    submit.textContent = review ? t('确认已核对') : t('保存合并结果');
    adopt.disabled = !expected || waiting || saving;
  }

  function finish() {
    cacheRuleDraft(key, null);
    view.error.textContent = '';
    if (ruleComparison === comparison && panel.isConnected) ruleModal.close();
    else redrawRuleDraft(view, key);
  }

  function cancelAdoption() {
    confirmation.hidden = true;
    adopt.hidden = false;
    updateButtons();
  }

  const adopt = workspaceButton(() => t('采用已保存版本'), () => {
    adopt.hidden = true;
    confirmation.hidden = false;
    updateButtons();
    cancel.focus();
  });
  const confirmation = make('span', '', 'workspace-toolbar');
  const cancel = workspaceButton(() => t('取消'), () => { cancelAdoption(); adopt.focus(); });
  confirmation.append(t('放弃当前草稿？'), workspaceButton(() => t('确认采用'), finish), cancel);
  confirmation.hidden = true;
  tools.append(adopt, confirmation);

  const comparison = {
    part: view.part,
    key,
    refreshFailed(error) {
      if (!waiting) return;
      waiting = false;
      status.textContent = t('读取最新版本失败。') + error;
      updateButtons();
    },
    update(latest) {
      if (!ruleModal.open || !panel.isConnected) return;
      const changed = JSON.stringify(latest) !== JSON.stringify(expected);
      if (changed) {
        expected = latest;
        before.value = latest?.text ?? '';
        before.dispatchEvent(new Event('input'));
        review = Boolean(latest);
        status.textContent = latest ? t('已保存版本再次变更，请核对左侧内容。') : t('已保存的条目已删除，当前草稿已保留。');
        cancelAdoption();
        updateDifferences();
      } else if (waiting) {
        status.textContent = t('工作区已更新，请重试。');
      }
      waiting = false;
      updateButtons();
    },
  };

  after.addEventListener('input', () => {
    cacheRuleDraft(key, {...draft, entry: {...draft.entry, text: after.value}});
    updateDifferences();
  });
  const opener = document.activeElement;
  dialog(t('查看差异'), panel, () => {
    if (!expected || waiting || saving || view.busy) return false;
    if (review) {
      review = false;
      status.textContent = '';
      updateButtons();
      after.focus();
      return false;
    }
    const entry = {...expected, text: after.value};
    after.readOnly = true;
    saving = true;
    updateButtons();
    ruleData(view, {type: 'save', part: view.part, previous: expected, entry}, data => {
      updateRuleTreeData(view, data);
      finish();
      report(t('已保存'));
    }, error => {
      after.readOnly = false;
      saving = false;
      if (!error || ruleComparison !== comparison || !panel.isConnected) return;
      waiting = isRuleWorkspaceConflict(error);
      status.textContent = waiting ? t('正在读取最新版本…') : error;
      updateButtons();
    });
    return false;
  }, t('保存合并结果'), {primary: true});
  ruleComparison = comparison;
  const events = new AbortController();
  ruleModal.addEventListener('cancel', event => {
    if (saving && panel.isConnected) event.preventDefault();
  }, {signal: events.signal});
  ruleModal.addEventListener('close', () => {
    if (ruleComparison === comparison) ruleComparison = null;
    clearTimeout(timer);
    events.abort();
    redrawRuleDraft(view, key);
    if (!ruleModal.open) (opener.isConnected ? opener : view.conflict.querySelector('button') ?? view.editor.querySelector('[data-rule-source]'))?.focus({preventScroll: true});
  }, {once: true});
  updateDifferences();
  after.focus();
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
      return defaultRuleFile(context);
    default:
      return newValueEntry(id, group, context.kind);
  }
}

function addRuleText(view, context) {
  if (view.busy || !view.data) return;
  const {part} = view;
  if (!context.copy && !context.url && context.name === undefined) {
    const languages = part === 'values' && context.kind === 'python' ? scriptFileKinds : null;
    const label = (languages ? t('脚本') : ruleTreeNames[part][0]) + t('名称');
    createRuleTreeRow(view, context.group || '', label, (name, kind) => {
      if (!name) return t('请输入名称');
      if (ruleNameTaken(view, name, context.group)) return t('当前文件夹已存在同名条目');
      addRuleText(view, {...context, name, kind: kind ?? context.kind});
    }, languages);
    return;
  }
  let entry = newRuleTextEntry(view, context);
  if (context.copy) {
    entry = {...context.copy, name: context.copy.name + t(' 副本')};
    if ('enabled' in entry) entry.enabled = false;
    if (part !== 'files') entry.id = ruleId();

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
  if (view.navigation) openRuleNavigationItem(view, key, entry.name, false);
  const source = view.navigation ? null : selectRuleText(view, key);
  drawRuleTree(view);
  view.items.querySelector('[data-rule-key][aria-pressed="true"]')?.scrollIntoView({block: 'nearest', inline: 'nearest'});
  source?.focus({preventScroll: true});
  if (source && context.url) source.setSelectionRange(source.value.length, source.value.length);
}

function selectRuleText(view, key) {
  const {editor, part} = view;
  const item = ruleTreeEntries(view).get(key);
  view.sourceAction?.remove();
  view.sourceAction = null;
  view.selected = item ? key : null;
  if (view.navigation) return;
  if (view.discardButton) view.discardButton.disabled = !ruleDrafts.has(key);
  showRuleDraftConflict(view);
  editor.ruleSave = null;
  editor.replaceChildren();
  for (const button of view.items.querySelectorAll('[data-rule-key]')) {
    button.setAttribute('aria-pressed', String(button.dataset.ruleKey === view.selected));
  }
  if (!item) {
    editor.append(make('p', t('选择') + ruleTreeNames[part][0] + t('以编辑'), 'muted rule-no-selection'));
    return;
  }
  const {previous, entry} = item;
  const form = make('div', '', 'workspace-editor rule-text-editor');
  const label = ruleTreeNames[part][0] + t('内容');
  const source = ruleArea(form, label, entry.text);
  source.dataset.ruleSource = '';
  source.setAttribute('aria-label', label);
  source.closest('label').firstChild.remove();
  source.closest('label').classList.add('rule-source-field');
  const diagnostics = make('div', '', 'rule-text-diagnostics');

  if (part === 'values') decorateValueSource(view, form, source, entry);
  if (part === 'files') {
    decorateRuleSource(source, undefined, ruleOperations);
    attachRuleLinks(source, view, entry.scriptBindings);
    attachRuleCompletion(source, form, ruleOperations, view.data?.valueCompletions ?? []);
    for (const diagnostic of (view.data?.diagnostics ?? []).filter(item =>
      item.file === previous?.name && (item.group || '') === (previous?.group || ''))) {
      diagnostics.append(workspaceButton(t('第 ') + diagnostic.line + t(' 行 · ') + diagnostic.message, () => focusRuleLine(source, diagnostic.line)));
    }
  } else if (part === 'values') {
    for (const reference of view.data?.valueReferencesById?.[previous?.id] ?? []) {
      const path = reference.group ? reference.group + '/' + reference.file : reference.file;
      diagnostics.append(workspaceButton(path + ':' + reference.line, () => openRuleSource(reference)));
    }
  }
  if (diagnostics.childElementCount) {
    if (part !== 'values') {
      diagnostics.classList.add('rule-text-errors');
      diagnostics.setAttribute('role', 'alert');
    }
    form.append(diagnostics);
  }
  const header = make('header', '', 'rule-editor-header');
  const path = make('div', '', 'rule-editor-path');
  const name = make('strong', entry.name, 'rule-editor-name');
  const location = make('span', entry.group ? entry.group.split('/').join(' / ') : t('根目录'), 'muted rule-editor-location');
  const separator = make('span', '/', 'muted');
  separator.setAttribute('aria-hidden', 'true');
  name.title = name.textContent;
  location.title = location.textContent;
  path.append(location, separator, name);
  header.append(path);
  if (part === 'files') header.append(ruleSnippetToolbar(view, source));
  source.addEventListener('input', () => {
    const current = ruleTreeEntries(view).get(key);
    if (!current) return;
    const entry = {...current.entry, text: source.value};
    const stored = storedRuleText(view, key);
    const dirty = !stored || !sameRuleText(stored, entry);
    cacheRuleDraft(key, dirty ? {...current, part, entry} : null);
    if (view.discardButton) view.discardButton.disabled = !dirty;
    ruleRowDraft(view, key, dirty);
    showRuleDraftConflict(view);
    drawWorkbenchTabs();
  });
  source.addEventListener('keydown', event => {
    if ((!event.ctrlKey && !event.metaKey) || event.altKey || event.isComposing) return;
    if (['z', 'y'].includes(event.key.toLowerCase())) {
      event.preventDefault();
      event.stopPropagation();
      document.execCommand(event.shiftKey || event.key.toLowerCase() === 'y' ? 'redo' : 'undo');
      return;
    }
    if (event.key.toLowerCase() !== 's') return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat && !event.isComposing) saveRuleText(view, key);
  });
  editor.append(header, form);
  editor.ruleSave = () => saveRuleText(view, key);
  return source;
}

function updateRuleTreeData(view, data) {
  view.data = {valueCompletions: view.data?.valueCompletions, ...data};
}

function discardRuleDraft(view, key) {
  cacheRuleDraft(key, null);
  redrawRuleDraft(view, key);
}

function saveRuleText(view, key, onSaved) {
  const item = ruleTreeEntries(view).get(key);
  if (view.busy || !item) return;
  const stored = storedRuleText(view, key);
  if (ruleDraftConflict(item, stored)) {
    if (stored) openRuleComparison(view, key);
    else showRuleDraftConflict(view);
    return;
  }
  const {part} = view;
  const entry = item.entry;
  if (!ruleDrafts.has(key) && entry.enabled === item.previous?.enabled) return;
  const source = view.editor.querySelector('[data-rule-source]');

  const focused = document.activeElement === source;
  let storedKey = ruleTextKey(part, entry);
  if (item.script) {
    const form = make('div', '', 'workspace-editor');
    const name = networkInput(form, () => t('规则名称'), entry.name);
    name.required = true;
    const folder = networkInput(form, () => t('存放路径'), entry.group || '',
      Object.fromEntries([...ruleFolderPaths(view)].map(path => [path, path || t('根目录')])));
    dialog(t('保存规则'), form, () => {
      if (!name.value.trim() || view.busy) return false;
      const file = {...entry, name: name.value.trim(), group: folder.value};
      storedKey = ruleTextKey(part, file);
      source.readOnly = true;
      ruleData(view, {type: 'save_template_draft', file, script: item.script}, data => {
        updateRuleTreeData(view, data);
        saved();
        for (const sidebar of ruleViews) if (sidebar.navigation === 'values') loadRules(sidebar);
      }, () => { source.readOnly = false; });
    }, t('保存'), {primary: true});
    name.focus();
    return;
  }
  function saved() {
    cacheRuleDraft(key, null);
    remapRuleTreeOrder(view, new Map([[key, storedKey]]));
    if (view.selected === key) {
      const next = selectRuleText(view, storedKey);
      if (next && source) {
        if (focused) next.focus({preventScroll: true});
        next.setSelectionRange(source.selectionStart, source.selectionEnd, source.selectionDirection);
        next.scrollTop = source.scrollTop;
        next.scrollLeft = source.scrollLeft;
      }
    }
    drawRules(view);
    if (view.entryDocument || view.navigation) updateRuleNavigation(view, new Map([[key, storedKey]]));
    report(t('已保存'));
    onSaved?.();
  }
  if (!item.previous && ruleTreeOrders[part]?.includes(key)) {
    if (ruleNameTaken(view, entry.name, entry.group, key) || ruleTreeEntries(view).has(storedKey)) {
      view.error.textContent = t('当前文件夹已有同名条目');
      return;
    }
    const order = flattenRuleTree(ruleTreeNodes(view).children).map(node => node.key === key ? storedKey : node.key);
    writeRuleTree(view, placeNewRuleEntries(part, [...view.data[part]], order, [entry]), saved);
  } else {
    if (source) source.readOnly = true;

    ruleData(view, {type: 'save', part, previous: item.previous, entry}, data => {
      updateRuleTreeData(view, data);
      saved();
    }, () => {
      if (source) source.readOnly = false;

    });
  }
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
  const stored = storedRuleText(view, key);
  if (!stored) {
    view.error.textContent = t('列表已更新，请重试');
    refreshOpenRuleViews();
    return;
  }
  ruleData(view, {type: 'save', part, previous: stored, entry: {...stored, ...changes}}, data => {
    const draft = ruleDrafts.get(key);
    if (changes.group !== undefined) rememberRuleFolders(view, item.previous.group, changes.group);
    updateRuleTreeData(view, data);
    const previous = data[part].find(item => ruleTextIdentity(part, item) === data.selected);
    const nextKey = ruleTextKey(part, previous);
    remapRuleTreeOrder(view, new Map([[key, nextKey]]));
    if (draft) {
      if (key !== nextKey) cacheRuleDraft(key, null);
      const base = ruleDraftConflict(draft, stored) ? {...draft.previous, ...changes} : previous;
      cacheRuleDraft(nextKey, {part, previous: base, entry: {...draft.entry, ...changes}});
    }
    if (view.selected === key && nextKey !== key) {
      const source = selectRuleText(view, nextKey);
      if (source) source.setSelectionRange(0, 0);
    }
    const focused = document.activeElement.dataset.ruleKey === key;
    drawRules(view);
    if (view.entryDocument || view.navigation) updateRuleNavigation(view, new Map([[key, nextKey]]));
    if (focused) focusRuleTreeRow(view, nextKey);
  }, undefined, {listOperation: true});
}

function ruleRowDraft(view, key, dirty) {
  const row = view.ruleRows?.get(key);
  if (!row) return;
  row.marker.classList.toggle('rule-row-draft-visible', dirty);
  if (row.checkbox) {
    row.checkbox.disabled = dirty;
    row.checkbox.title = dirty ? t('保存后可更改启用状态') : row.checkbox.getAttribute('aria-label');
  }
}

function ruleRowDelete(view, title, remove) {
  const actions = make('span', '', 'rule-row-delete');
  function close() {
    actions.replaceChildren(open);
    view.closeRuleDelete = null;
  }
  const open = workspaceButton('', () => {
    if (view.busy) return;
    view.closeRuleDelete?.();
    view.closeRuleDelete = close;
    actions.replaceChildren(yes, no);
    no.focus();
  });
  const no = workspaceButton('', () => { close(); open.focus(); });
  const yes = workspaceButton('', () => {
    if (view.busy) return;
    close();
    open.focus();
    remove();
  });
  for (const [button, glyph, label] of [
    [open, '\ue872', t('删除「') + title + '」'],
    [yes, '\ue5ca', t('永久删除「') + title + '」'],
    [no, '\ue5cd', t('取消删除')],
  ]) {
    button.classList.add('icon-button');
    button.title = label;
    button.setAttribute('aria-label', label);
    const icon = make('i', glyph);
    icon.setAttribute('aria-hidden', 'true');
    button.append(icon);
  }
  actions.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || !no.isConnected) return;
    event.preventDefault();
    event.stopPropagation();
    no.click();
  });
  actions.append(open);
  return {actions, open};
}

function ruleFolderPaths(view, entries = ruleTreeEntries(view), folders = ruleFolders[view.part]) {
  const paths = new Set(['']);
  function add(path) {
    if (paths.has(path)) return;
    add(ruleParentPath(path));
    paths.add(path);
  }
  for (const {entry} of entries.values()) add(entry.group || '');
  for (const folder of folders) add(folder);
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

function ruleFolderKey(path) {
  return JSON.stringify(['folder', path]);
}

function ruleParentPath(path) {
  return path.slice(0, Math.max(0, path.lastIndexOf('/')));
}

function inRuleFolder(path, folder) {
  return path === folder || path.startsWith(folder + '/');
}

function ruleTreeNodes(view, entries = ruleTreeEntries(view), folders, order = ruleTreeOrders[view.part]) {
  const nodes = new Map([...entries].map(([key, {entry}]) => [key, {key, group: entry.group || ''}]));
  for (const path of ruleFolderPaths(view, entries, folders)) {
    if (path) nodes.set(ruleFolderKey(path), {key: ruleFolderKey(path), group: ruleParentPath(path), path});
  }
  const children = new Map();
  for (const key of new Set([...(order ?? []), ...nodes.keys()])) {
    const node = nodes.get(key);
    if (!node) continue;
    if (!children.has(node.group)) children.set(node.group, []);
    children.get(node.group).push(node);
  }
  return {nodes, children};
}

function flattenRuleTree(children, folder = '') {
  return (children.get(folder) ?? []).flatMap(node => [node, ...(node.path ? flattenRuleTree(children, node.path) : [])]);
}

function saveRuleTreeOrder(view, order) {
  delete ruleTreeSortUndo[view.part];
  ruleTreeOrders[view.part] = order;
  send({type: 'rule_tree_order', part: view.part, order});
}

function sortedRuleTreeOrder(view, mode) {
  const entries = ruleTreeEntries(view);
  const {children} = ruleTreeNodes(view, entries);
  const modified = view.data.modified ?? {};
  const byTime = mode.startsWith('modified-');
  const direction = mode.endsWith('-desc') ? -1 : 1;
  const names = new Intl.Collator('zh-CN', {numeric: true});
  const dates = new Map();
  const name = node => node.path?.split('/').at(-1) ?? entries.get(node.key).entry.name;

  function sort(group) {
    const siblings = children.get(group) ?? [];
    let latest = '';
    for (const node of siblings) {
      let date = '';
      if (node.path) date = sort(node.path);
      else if (byTime) {
        const id = ruleTextIdentity(view.part, entries.get(node.key).entry);
        if (Object.hasOwn(modified, id)) date = modified[id];
      }
      dates.set(node.key, date);
      if (date > latest) latest = date;
    }
    siblings.sort((left, right) => {
      if (Boolean(left.path) !== Boolean(right.path)) return left.path ? -1 : 1;
      if (byTime) {
        const first = dates.get(left.key);
        const second = dates.get(right.key);
        if (Boolean(first) !== Boolean(second)) return first ? -1 : 1;
        return first.localeCompare(second) * direction;
      }
      return names.compare(name(left), name(right)) * direction;
    });
    return latest;
  }
  sort('');
  return flattenRuleTree(children).map(node => node.key);
}

function applyRuleTreeSort(view, mode) {
  const previous = flattenRuleTree(ruleTreeNodes(view).children).map(node => node.key);
  const next = sortedRuleTreeOrder(view, mode);
  if (previous.every((key, index) => key === next[index])) return;
  saveRuleTreeOrder(view, next);
  ruleTreeSortUndo[view.part] = previous;
  drawRuleTree(view);
  view.actions.querySelector('[data-rule-sort]')?.focus({preventScroll: true});
}

function remapRuleTreeOrder(view, keys) {
  if (view.ruleSelection) {
    view.ruleSelection = new Set([...view.ruleSelection].map(key => keys.get(key) ?? key));
    view.ruleAnchor = keys.get(view.ruleAnchor) ?? view.ruleAnchor;
  }
  const order = ruleTreeOrders[view.part];
  if (order?.some(key => keys.has(key) && keys.get(key) !== key)) {
    saveRuleTreeOrder(view, order.map(key => keys.get(key) ?? key));
  }
}

function writeRuleTree(view, entries, done) {
  const expected = view.data[view.part];
  if (JSON.stringify(entries) === JSON.stringify(expected)) return done();
  submitRuleTree(view, {type: 'save_tree', expected, entries}, done);
}

function submitRuleTree(view, action, done) {
  const source = view.editor.querySelector('[data-rule-source]');

  if (source) source.readOnly = true;

  ruleData(view, {...action, part: view.part}, data => {
    updateRuleTreeData(view, data);
    done();
  }, () => {
    if (source) source.readOnly = false;
  }, {listOperation: true});
}

function refreshRuleTree(view, key = view.selected, keepPosition = false) {
  const before = view.editor.querySelector('[data-rule-source]');
  const focused = document.activeElement === before;
  const source = selectRuleText(view, key);
  if (before && source && (keepPosition || source.value === before.value)) {
    if (focused) source.focus({preventScroll: true});
    source.setSelectionRange(before.selectionStart, before.selectionEnd, before.selectionDirection);
    source.scrollTop = before.scrollTop;
    source.scrollLeft = before.scrollLeft;
  }
  drawRules(view);
}

function ruleTreeSelectionRoots(children, keys) {
  const selected = new Set(keys);
  const roots = [];
  function visit(group) {
    for (const node of children.get(group) ?? []) {
      if (selected.has(node.key)) roots.push(node);
      else if (node.path) visit(node.path);
    }
  }
  visit('');
  return roots;
}

function moveRuleTreeNode(view, key, group, target, after = false, rename) {
  return moveRuleTreeNodes(view, [key], group, target, after, rename);
}

function moveRuleTreeNodes(view, keys, group, target, after = false, rename) {
  if (view.busy) return;
  const {part} = view;
  const entries = ruleTreeEntries(view);
  const {nodes, children} = ruleTreeNodes(view, entries);
  const movingNodes = ruleTreeSelectionRoots(children, keys);
  if (!movingNodes.length || movingNodes.some(node => node.key === target)) return;
  const nodeKeys = new Set(movingNodes.map(node => node.key));
  const destinationsByPath = new Map();
  const folderNames = new Set();
  const entryNames = new Set();
  for (const node of movingNodes) {
    if (node.path) {
      if (inRuleFolder(group, node.path)) return t('不能将文件夹移入自身或其子文件夹');
      const name = rename ?? node.path.split('/').at(-1);
      const destination = (group ? group + '/' : '') + name;
      if (folderNames.has(name) || (destination !== node.path && nodes.has(ruleFolderKey(destination)))) return t('目标位置已有同名文件夹');
      folderNames.add(name);
      destinationsByPath.set(node.path, destination);
    } else {
      const {name} = entries.get(node.key).entry;
      if (entryNames.has(name) || ruleNameTaken(view, name, group, node.key)) return t('目标位置已有同名条目');
      entryNames.add(name);
    }
  }
  const mapPath = path => {
    for (let parent = path; parent; parent = ruleParentPath(parent)) {
      const destination = destinationsByPath.get(parent);
      if (destination) return destination + path.slice(parent.length);
    }
    return path;
  };
  const folders = [...ruleFolderPaths(view, entries)].filter(Boolean);
  const movedEntries = new Map([...entries].filter(([id, {entry}]) =>
    nodeKeys.has(id) || [...destinationsByPath.keys()].some(path => inRuleFolder(entry.group || '', path))));
  const moveEntry = (id, entry) => ({...entry, group: nodeKeys.has(id) ? group : mapPath(entry.group || '')});
  const keyChanges = new Map([...movedEntries].map(([id, item]) =>
    [id, item.previous ? ruleTextKey(part, moveEntry(id, item.previous)) : id]));
  for (const folder of folders) keyChanges.set(ruleFolderKey(folder), ruleFolderKey(mapPath(folder)));
  const original = children.get(group)?.indexOf(movingNodes[0]);
  for (const node of movingNodes) {
    const siblings = children.get(node.group);
    siblings.splice(siblings.indexOf(node), 1);
  }
  const destinations = children.get(group) ?? [];
  children.set(group, destinations);
  const index = rename ? original : target ? destinations.findIndex(item => item.key === target) + Number(after) : destinations.length;
  if (index < 0) return;
  destinations.splice(index, 0, ...movingNodes);
  const ordered = flattenRuleTree(children).map(item => keyChanges.get(item.key) ?? item.key);
  const current = view.data[part];
  const currentByKey = new Map(current.map(entry => [ruleTextKey(part, entry), entry]));
  const positions = new Map(current.map((entry, index) => [entry, index]));
  const moving = current.filter(entry => movedEntries.has(ruleTextKey(part, entry)));
  const movedKeys = new Set(moving.map(entry => keyChanges.get(ruleTextKey(part, entry))));
  let saved = current;
  if (!rename && moving.length) {
    const first = ordered.findIndex(id => movedKeys.has(id));
    const next = ordered.slice(first + 1).find(id => !movedKeys.has(id) && currentByKey.has(id));
    const previous = ordered.slice(0, first).findLast(id => !movedKeys.has(id) && currentByKey.has(id));
    saved = current.filter(entry => !movedEntries.has(ruleTextKey(part, entry)));
    const anchor = saved.findIndex(entry => ruleTextKey(part, entry) === (next ?? previous));
    const byNewKey = new Map(moving.map(entry => [keyChanges.get(ruleTextKey(part, entry)), entry]));
    const movingInOrder = movingNodes.length === 1 ? moving : ordered.filter(key => byNewKey.has(key)).map(key => byNewKey.get(key));
    saved.splice(anchor < 0 ? saved.length : anchor + Number(!next), 0, ...movingInOrder);
  }
  const order = saved.map(entry => {
    const id = ruleTextKey(part, entry);
    const nextGroup = movedEntries.has(id) ? moveEntry(id, entry).group : null;
    return [positions.get(entry), nextGroup === (entry.group || '') ? null : nextGroup];
  });
  function moved() {
    const stored = new Map(view.data[part].map(entry => [ruleTextKey(part, entry), entry]));
    for (const [id, item] of movedEntries) {
      if (!ruleDrafts.has(id)) continue;
      const updated = keyChanges.get(id);
      if (updated !== id) cacheRuleDraft(id, null);
      const previous = item.previous && (JSON.stringify(currentByKey.get(id)) === JSON.stringify(item.previous)
        ? stored.get(updated) : moveEntry(id, item.previous));
      cacheRuleDraft(updated, {...item, part, previous, entry: moveEntry(id, item.entry)});
    }
    saveRuleFolders(view, folders.map(mapPath));
    saveRuleTreeOrder(view, ordered);
    if (view.ruleSelection) {
      view.ruleSelection = new Set([...view.ruleSelection].map(key => keyChanges.get(key) ?? key));
      view.ruleAnchor = keyChanges.get(view.ruleAnchor) ?? view.ruleAnchor;
    }
    view.closedGroups = new Set([...view.closedGroups].map(mapPath));
    openRuleTreePath(view, group);
    const focused = view.items.contains(document.activeElement);
    refreshRuleTree(view, keyChanges.get(view.selected) ?? view.selected);
    if (focused) focusRuleTreeRow(view, keyChanges.get(keys[0]) ?? keys[0]);
  }
  if (order.every(([previous, group], index) => previous === index && group === null)) moved();
  else submitRuleTree(view, {type: 'reorder_tree', expected: view.data.treeRevision, order}, moved);
}

function saveRuleFolder(view, path) {
  const {part} = view;
  const current = view.data[part];
  const saved = new Map(current.map(entry => [ruleTextKey(part, entry), entry]));
  const drafts = [...ruleDrafts].filter(([, draft]) => draft.part === part && inRuleFolder(draft.entry.group || '', path));
  const keys = new Map();
  for (const [key, {previous, entry}] of drafts) {
    if (previous && JSON.stringify(previous) !== JSON.stringify(saved.get(key))) return t('条目已变更，请刷新后保存');
    const next = ruleTextKey(part, entry);
    if (next !== key && saved.has(next) || ruleNameTaken(view, entry.name, entry.group, key)) return t('当前文件夹已有同名条目');
    saved.set(key, entry);
    keys.set(key, next);
  }
  if (!drafts.length) return;
  const {children} = ruleTreeNodes(view);
  const unsaved = new Set(drafts.filter(([, draft]) => !draft.previous).map(([key]) => key));
  const entries = placeNewRuleEntries(part, current.map(entry => saved.get(ruleTextKey(part, entry))),
    flattenRuleTree(children).map(node => keys.get(node.key) ?? node.key),
    [...saved].filter(([key]) => unsaved.has(key)).map(([, entry]) => entry));
  writeRuleTree(view, entries, () => {
    for (const [key] of drafts) cacheRuleDraft(key, null);
    remapRuleTreeOrder(view, keys);
    refreshRuleTree(view, keys.get(view.selected) ?? view.selected);
    report(t('已保存'));
  });
}

function placeNewRuleEntries(part, entries, order, added) {
  const pending = new Map(added.map(entry => [ruleTextKey(part, entry), entry]));
  let index = entries.length;
  for (const key of order.toReversed()) {
    if (pending.has(key)) {
      entries.splice(index, 0, pending.get(key));
      pending.delete(key);
    } else {
      const anchor = entries.findIndex(entry => ruleTextKey(part, entry) === key);
      if (anchor >= 0) index = anchor;
    }
  }
  return entries.concat([...pending.values()]);
}

function deleteRuleTreeNode(view, key) {
  deleteRuleTreeNodes(view, [key]);
}

function deleteRuleTreeNodes(view, keys) {
  if (view.busy) return;
  const {part} = view;
  const entries = ruleTreeEntries(view);
  const {nodes, children} = ruleTreeNodes(view, entries);
  const removed = new Set(keys.filter(key => nodes.has(key)));
  if (!removed.size) return;
  const directories = [...removed].map(key => nodes.get(key).path).filter(Boolean);
  const withinRemoved = path => directories.some(directory => inRuleFolder(path, directory));
  const paths = [...ruleFolderPaths(view, entries)];
  for (const path of paths) if (withinRemoved(path)) removed.add(ruleFolderKey(path));
  for (const [key, {entry}] of entries) if (withinRemoved(entry.group || '')) removed.add(key);
  const order = flattenRuleTree(children).map(item => item.key);
  const positions = view.data[part].flatMap((entry, index) => removed.has(ruleTextKey(part, entry)) ? [index] : []);
  function deleted() {
    for (const key of removed) cacheRuleDraft(key, null);
    saveRuleFolders(view, paths.filter(path => !removed.has(ruleFolderKey(path))));
    saveRuleTreeOrder(view, order.filter(key => !removed.has(key)));
    for (const key of removed) view.ruleSelection?.delete(key);
    const focused = view.items.contains(document.activeElement);
    refreshRuleTree(view, removed.has(view.selected) ? null : view.selected);
    if (view.entryDocument || view.navigation) updateRuleNavigation(view, undefined, removed);
    if (focused) (view.items.querySelector('[data-rule-key][aria-pressed="true"]') ?? view.search).focus({preventScroll: true});
    report(t('已删除'));
  }
  if (positions.length) submitRuleTree(view, {type: 'delete_tree', expected: view.data.treeRevision, positions}, deleted);
  else deleted();
}

function createRuleTreeRow(view, group, label, apply, languages) {
  view.treePrompt?.remove();
  const trigger = document.activeElement;
  const form = make('form', '', 'rule-tree-create');
  const row = make('div', '', 'rule-tree-create-row');
  const input = make('input');
  input.type = 'text';
  input.placeholder = label;
  input.setAttribute('aria-label', label);
  row.append(input);
  const language = languages && selectOptions(Object.entries(languages), 'python');
  if (language) {
    bindAttribute(language, 'aria-label', () => t('语言'));
    row.append(language);
  }
  const submit = make('button');
  submit.type = 'submit';
  const cancel = workspaceButton('', () => {
    view.treeCreation = null;
    drawRuleTree(view);
    const toolbarButton = [...view.actions.children].find(button => button.textContent === trigger?.textContent);
    const folder = [...view.items.querySelectorAll('[data-folder]')].find(row => row.dataset.folder === group);
    (toolbarButton ?? folder ?? view.actions.firstElementChild)?.focus({preventScroll: true});
  });
  for (const [button, glyph, name] of [[submit, '\ue5ca', t('新建')], [cancel, '\ue5cd', t('取消')]]) {
    button.className = 'icon-button';
    button.title = name;
    button.setAttribute('aria-label', name);
    const icon = make('i', glyph);
    icon.setAttribute('aria-hidden', 'true');
    button.append(icon);
  }
  row.append(submit, cancel);
  const error = make('div', '', 'rule-tree-create-error');
  error.setAttribute('role', 'alert');
  form.append(row, error);
  const creation = {group, form};
  form.addEventListener('submit', event => {
    event.preventDefault();
    event.stopPropagation();
    if (view.busy) return;
    view.treeCreation = null;
    const message = apply(input.value.trim(), language?.value);
    if (!message) return;
    view.treeCreation = creation;
    input.setAttribute('aria-invalid', 'true');
    error.textContent = message;
    form.scrollIntoView({block: 'nearest'});
    input.focus({preventScroll: true});
  });
  input.addEventListener('input', () => {
    input.removeAttribute('aria-invalid');
    error.textContent = '';
  });
  form.addEventListener('keydown', event => {
    if (event.isComposing || event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    cancel.click();
  });
  view.treeCreation = creation;
  openRuleTreePath(view, group);
  drawRuleTree(view);
  form.scrollIntoView({block: 'nearest'});
  input.focus({preventScroll: true});
}

function ruleTreePrompt(view, label, value, apply, choices, submitLabel = t('确定'), preview) {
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
  for (const text of preview ?? []) form.append(make('p', text, 'script-template-prompt-preview'));
  const buttons = make('div', '', 'workspace-toolbar');
  const submit = make('button', submitLabel);
  submit.type = 'submit';
  const cancel = workspaceButton(() => t('取消'), () => form.remove());
  buttons.append(submit, cancel);
  form.append(buttons);
  form.addEventListener('submit', event => {
    event.preventDefault();
    if (view.busy) return;
    const next = choices ? control.value : control?.value.trim();
    const error = apply(next);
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
  view.items.before(form);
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
    if (view.refreshAfterRename) {
      view.refreshAfterRename = false;
      refreshOpenRuleViews();
    }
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
  if (view.busy || !view.data) return;
  function apply(name) {
    if (!name || /[\\\/]/.test(name) || name === '.' || name === '..') return t('请输入有效的文件夹名称');
    const next = parent ? parent + '/' + name : name;
    if (next === path) return;
    if (ruleFolderPaths(view).has(next)) return t('同名文件夹已存在');
    if (path) return moveRuleTreeNode(view, ruleFolderKey(path), parent, undefined, false, name);
    else {
      saveRuleFolders(view, [...ruleFolders[view.part], next]);
      view.search.value = '';
      openRuleTreePath(view, next);
      drawRuleTree(view);
      [...view.items.querySelectorAll('summary')].find(item => item.dataset.folder === next)?.focus();
    }
  }
  if (anchor) renameRuleTreeRow(view, anchor, t('重命名文件夹'), path.split('/').at(-1), apply);
  else createRuleTreeRow(view, parent, t('文件夹名称'), apply);
}

function renameRuleText(view, key, entry, anchor) {
  renameRuleTreeRow(view, anchor, t('重命名'), entry.name, name => {
    if (!name) return t('请输入名称');
    if (name === entry.name) return;
    if (ruleNameTaken(view, name, entry.group, key)) return t('此目录已有同名条目');
    changeRuleText(view, key, {name});
  });
}

let closeRuleTreeMenu;

function ruleTreeMenu(view, event, options, anchor = event?.currentTarget) {
  event?.preventDefault();
  event?.stopPropagation();
  const trigger = anchor.matches('button[aria-haspopup="menu"]') ? anchor : null;
  const toggleOff = trigger?.getAttribute('aria-expanded') === 'true';
  closeRuleTreeMenu?.();
  if (view.busy || toggleOff) return;
  const folder = anchor.matches('summary[data-folder]') ? anchor : null;
  const owner = view.target.closest('dialog') ?? document.body;
  const listeners = new AbortController();
  const {signal} = listeners;
  const levels = [];
  let timer;
  function trim(depth) {
    clearTimeout(timer);
    while (levels.length > depth) {
      const {menu, parent} = levels.pop();
      parent?.setAttribute('aria-expanded', 'false');
      menu.remove();
    }
  }
  function close(focus = false) {
    listeners.abort();
    trim(0);
    folder?.removeAttribute('data-rule-menu-open');
    trigger?.setAttribute('aria-expanded', 'false');
    closeRuleTreeMenu = null;
    if (focus && anchor.isConnected) anchor.focus({preventScroll: true});
  }
  closeRuleTreeMenu = close;
  folder?.setAttribute('data-rule-menu-open', '');
  trigger?.setAttribute('aria-expanded', 'true');

  function draw(choices, parent = null) {
    const depth = levels.length;
    const menu = make('div', '', 'menu-items capture-tab-menu rule-tree-menu');
    menu.setAttribute('role', 'menu');
    levels.push({menu, parent});
    parent?.setAttribute('aria-expanded', 'true');
    const buttons = [];
    for (const choice of choices) {
      if (!choice) { menu.append(make('hr')); continue; }
      const [label, action, disabled, icon, shortcut] = choice;
      const nested = Array.isArray(action);
      const button = workspaceButton(label, () => {
        if (nested) expand();
        else { close(true); action(); }
      });
      function expand() {
        trim(depth + 1);
        if (nested && !button.disabled) draw(action, button);
        else if (document.activeElement === document.body) menu.focus({preventScroll: true});
      }
      button.addEventListener('pointerenter', event => {
        if (event.pointerType === 'touch') return;
        clearTimeout(timer);
        if ((nested || levels[depth + 1]) && levels[depth + 1]?.parent !== button) timer = setTimeout(expand, 150);
      });
      if (icon) {
        const glyph = make('i', icon, 'menu-action-icon');
        glyph.setAttribute('aria-hidden', 'true');
        button.append(glyph);
      }
      if (nested) {
        button.setAttribute('aria-haspopup', 'menu');
        button.setAttribute('aria-expanded', 'false');
        const arrow = make('span', '›', 'rule-menu-arrow');
        arrow.setAttribute('aria-hidden', 'true');
        button.append(arrow);
      }
      if (shortcut) button.append(make('kbd', shortcut, 'menu-shortcut'));
      button.setAttribute('role', 'menuitem');
      button.disabled = Boolean(disabled);
      menu.append(button);
      if (!button.disabled) buttons.push(button);
    }
    owner.append(menu);
    menu.style.left = menu.style.top = '0px';
    const bounds = (parent ?? anchor).getBoundingClientRect();
    const pointer = !parent && event?.type === 'contextmenu';
    let x = (pointer && event.clientX) || bounds.left;
    let y = (pointer && event.clientY) || bounds.bottom;
    if (parent) {
      const edge = levels[depth - 1].menu.getBoundingClientRect();
      x = edge.right + menu.offsetWidth <= innerWidth - 4 ? edge.right : edge.left - menu.offsetWidth;
      y = bounds.top - menu.clientTop - 4;
    } else if (!pointer) {
      const below = innerHeight - bounds.bottom - 4;
      const above = bounds.top - 4;
      const flip = menu.offsetHeight > below && above > below;
      menu.style.maxHeight = Math.max(0, flip ? above : below) + 'px';
      if (flip) y = bounds.top - menu.offsetHeight;
    }
    const origin = menu.getBoundingClientRect();
    menu.style.left = Math.max(4, Math.min(x, innerWidth - origin.width - 4)) - origin.left + 'px';
    menu.style.top = Math.max(4, Math.min(y, innerHeight - origin.height - 4)) - origin.top + 'px';
    menu.tabIndex = -1;
    (buttons[0] ?? menu).focus({preventScroll: true});
    menu.addEventListener('pointerenter', () => clearTimeout(timer));
    menu.addEventListener('pointerleave', () => clearTimeout(timer));
    menu.addEventListener('scroll', () => trim(depth + 1));
    menu.addEventListener('keydown', event => {
      clearTimeout(timer);
      const key = event.key;
      if (key === 'Escape' || key === 'ArrowLeft' || key === 'Tab') {
        if (parent && key !== 'Tab') {
          trim(depth);
          parent.focus({preventScroll: true});
        } else close(true);
      } else if (key === 'ArrowRight') {
        if (event.target.hasAttribute('aria-haspopup')) event.target.click();
      } else if (key === 'ArrowUp' || key === 'ArrowDown') {
        trim(depth + 1);
        const index = buttons.indexOf(document.activeElement) + (key === 'ArrowUp' ? -1 : 1);
        buttons[(index + buttons.length) % buttons.length]?.focus();
      } else return;
      if (key !== 'Tab') event.preventDefault();
      event.stopPropagation();
    });
  }
  draw(options);
  document.addEventListener('pointerdown', event => {
    if (!levels.some(({menu}) => menu.contains(event.target)) && !trigger?.contains(event.target)) close();
  }, {signal});
  (view.items ?? view.target).addEventListener('scroll', () => close(), {signal, capture: true});
  window.addEventListener('resize', () => close(), {signal});
}

function ruleMenuButton(view, label, choices) {
  const menu = workspaceButton(label + ' ▾', event => ruleTreeMenu(view, event, choices));
  menu.setAttribute('aria-haspopup', 'menu');
  return menu;
}

function referencedRuleValue(values, bindings, name, script) {
  if (script && bindings?.[name]) return values.find(entry => entry.id === bindings[name]);
  const candidates = values.filter(entry => Object.hasOwn(scriptFileKinds, entry.kind) === script);
  for (const test of [
    entry => '/' + (entry.group ? entry.group + '/' : '') + entry.name === name,
    entry => !entry.group && entry.name === name,
    entry => entry.group && entry.group.replaceAll('/', '.') + '.' + entry.name === name,
    entry => entry.name === name,
  ]) {
    const matches = candidates.filter(test);
    if (matches.length) return matches.length === 1 ? matches[0] : null;
  }
  return null;
}

function attachRuleLinks(source, view, bindings) {
  let hover, point, listeners;
  function clear() {
    hover?.node.classList.remove('link');
    source.classList.remove('rule-link');
    hover = null;
  }
  function update(event) {
    clear();
    if (!(event.ctrlKey || event.metaKey) || !point || !source.isConnected) return;
    for (const node of source.parentElement.querySelectorAll('.rule-operand')) {
      const rect = node.getBoundingClientRect();
      if (point.x < rect.left || point.x >= rect.right || point.y < rect.top || point.y >= rect.bottom) continue;
      const name = node.textContent.match(/^\{(.+)\}$/)?.[1];
      if (!name) return;
      const script = node.previousSibling.textContent.endsWith('Script://');
      const entry = referencedRuleValue(view.data?.valueCompletions ?? [], bindings, name, script);
      if (!entry?.id) return;
      hover = {node, entry};
      node.classList.add('link');
      source.classList.add('rule-link');
      return;
    }
  }
  function leave() {
    listeners?.abort();
    point = null;
    clear();
  }
  source.addEventListener('mouseenter', () => {
    listeners?.abort();
    listeners = new AbortController();
    const {signal} = listeners;
    window.addEventListener('keydown', update, {signal});
    window.addEventListener('keyup', update, {signal});
    window.addEventListener('blur', leave, {signal});
  });
  source.addEventListener('mousemove', event => { point = event; update(event); });
  source.addEventListener('mouseleave', leave);
  source.addEventListener('scroll', clear);
  source.addEventListener('mousedown', event => {
    if (event.button || !(event.ctrlKey || event.metaKey)) return;
    point = event;
    update(event);
    if (!hover) return;
    event.preventDefault();
    const {entry} = hover;
    leave();
    openRuleNavigationItem({navigation: 'values', part: 'values'}, ruleTextKey('values', entry), entry.name, false);
  });
}

function insertRuleSnippet(source, snippet) {
  const end = source.selectionEnd;
  const before = source.value[end - 1];
  const after = source.value[end];
  const left = before && !/\s/.test(before) ? ' ' : '';
  const right = after && !/\s/.test(after) ? ' ' : '';
  source.focus();
  source.setSelectionRange(end, end);
  const text = left + snippet + right;
  if (!document.execCommand('insertText', false, text)) {
    source.setRangeText(text, end, end, 'end');
    source.dispatchEvent(new Event('input', {bubbles: true}));
  }
  if (!/^(include|exclude)Filter:/.test(snippet)) return;
  const fields = [...text.matchAll(/\b(name|value|pattern|keyword|path|METHOD)\b/g)];
  if (!fields.length) return;
  const listeners = new AbortController();
  const {signal} = listeners;
  const length = source.value.length;
  function next() {
    const field = fields.shift();
    const start = end + source.value.length - length + (field?.index ?? text.length);
    source.setSelectionRange(start, start + (field?.[0].length ?? 0));
    if (!field) listeners.abort();
  }
  source.addEventListener('keydown', event => {
    if (event.key === 'Escape' || event.key.startsWith('Arrow') || event.ctrlKey || event.metaKey) listeners.abort();
    if (event.key !== 'Tab' || event.shiftKey || signal.aborted) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    next();
  }, {capture: true, signal});
  for (const type of ['blur', 'mousedown']) source.addEventListener(type, () => listeners.abort(), {signal});
  next();
}

function ruleSnippetToolbar(view, source) {
  const toolbar = make('div', '', 'workspace-toolbar rule-snippets');
  toolbar.setAttribute('role', 'group');
  bindAttribute(toolbar, 'aria-label', () => t('插入规则语法'));
  const insert = text => {
    if (!view.busy) insertRuleSnippet(source, text);
  };
  const button = (label, text) => workspaceButton(label, () => insert(text));
  const menu = (label, choices) => ruleMenuButton(view, label,
    choices.map(([name, text]) => [name, () => insert(text)]));
  const filters = [
    [t('请求方法'), [...['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'].map(m => [m, 'm:' + m]),
      [t('自定义方法'), 'm:METHOD'], [t('正则匹配'), 'm:/pattern/i'], [t('取反匹配'), 'm:!METHOD']]],
    [t('请求头'), [[t('存在'), 'reqH:name'], [t('不存在'), 'reqH:!name'], [t('包含'), 'reqH:name=value'],
      [t('不包含'), 'reqH:name!=value'], [t('完全匹配（正则）'), 'reqH:name=/^value$/'], [t('正则匹配'), 'reqH:name=/pattern/i'],
      [t('User-Agent 包含'), 'reqH:user-agent=value'], [t('Content-Type 包含'), 'reqH:content-type=value'],
      [t('Cookie 包含'), 'reqH:cookie=value'], [t('Authorization 存在'), 'reqH:authorization']]],
    [t('请求体'), [[t('包含'), 'b:keyword'], [t('不包含'), 'b:!keyword'], [t('正则匹配'), 'b:/pattern/i'], [t('正则不匹配'), 'b:!/pattern/i']]],
    ['URL', [[t('正则匹配'), '/pattern/i'], [t('正则不匹配'), '!/pattern/i'], [t('路径通配符'), '*/path/*'], [t('路径通配符取反'), '!*/path/*']]],
  ];
  const group = (prefix, title) => [[title, () => {}, true], ...filters.map(([label, items]) =>
    [label, items.map(([name, operand]) => [name, () => insert(prefix + 'Filter://' + operand)])])];
  const after = (label, text) => {
    const item = button(label, text);
    bindAttribute(item, 'title', () => t('仅修改抓包展示内容，不影响实际通信'));
    return item;
  };
  toolbar.append(
    button(t('替换请求'), 'reqBody://{new-request-body}'),
    button(t('替换响应'), 'resBody://{new-response-body}'),
    button(t('重定向 URL'), 'https://test.example.com/'),
    menu(t('修改请求'), [
      [t('设置请求头'), 'reqHeaders://x-debug=1'],
      [t('设置查询参数'), 'urlParams://scene=test'],
      [t('改写请求方法'), 'method://PATCH'],
      [t('替换正文片段'), 'reqReplace://old=new'],
      [t('合并 JSON 字段'), 'reqMerge://{request-patch.json}'],
    ]),
    menu(t('修改响应'), [
      [t('设置响应头'), 'resHeaders://content-type=application/json'],
      [t('修改响应状态码'), 'replaceStatus://403'],
      [t('替换正文片段'), 'resReplace://old=new'],
      [t('合并 JSON 字段'), 'resMerge://{response-patch.json}'],
    ]),
    button(t('修改请求脚本'), 'reqScript://{A.check}'),
    button(t('修改响应脚本'), 'resScript://{A.format}'),
    after(t('请求后脚本'), 'afterReqScript://{A.check}'),
    after(t('响应后脚本'), 'afterResScript://{A.format}'),
    button(t('指向 IP'), 'host://127.0.0.1'),
    button(t('本地文件响应'), navigator.userAgent.includes('Windows')
      ? 'file://D:\\mock_data\\response.json' : 'file:///Users/me/mock_data/response.json'),
    menu(t('延迟'), [
      [t('请求延迟'), 'reqDelay://1000'],
      [t('响应延迟'), 'resDelay://2000'],
    ]),
    ruleMenuButton(view, t('条件过滤'), [
      ...group('include', t('包含过滤 · 满足任一即可')), null,
      ...group('exclude', t('排除过滤 · 命中任一即排除')),
    ]),
    menu(t('直接返回'), ['200', '400', '401', '403', '404', '429', '500', '503'].map(code => [code, 'statusCode://' + code])),
    menu(t('更多'), [
      [t('排除指定方法'), 'excludeFilter://m:OPTIONS'],
      [t('替换请求头片段'), 'headerReplace://req.accept:html=plain'],
      [t('替换响应头片段'), 'headerReplace://res.content-type:html=plain'],
      [t('删除请求头'), 'delete://reqHeaders.x-debug'],
      [t('删除响应头'), 'delete://resHeaders.x-debug'],
      [t('优先匹配'), 'lineProps://important'],
    ]),
  );
  return toolbar;
}

function ruleCompletionPrefix(text, caret) {
  const lines = text.slice(0, caret).split('\n');
  const line = lines.pop();
  const reference = line.match(/^(.*\s)([A-Za-z]+):\/\/\{([^{}]*)$/);
  const match = reference ?? line.match(/^(.*\s)([A-Za-z]+)$/);
  if (!match || !match[1].trim() ||
    /(?:^|\s)#/.test(match[1].replace(/(:\/\/)\{[^{}]*\}(?=\s|$)/g, '$1{}'))) return null;
  let embedded = false;
  for (const preceding of lines) {
    const trimmed = preceding.trim();
    if (embedded ? trimmed === '```' : trimmed.startsWith('```')) embedded = !embedded;
  }
  if (embedded || line.trimStart().startsWith('```')) return null;
  if (reference) {
    const [, , operation, prefix] = reference;
    const suffix = text.slice(caret).match(/^[^{}\r\n]*\}(?=\s|$)/)?.[0] ?? '';
    return {line, row: lines.length, start: caret - prefix.length - 1,
      end: caret + suffix.length, prefix: prefix.toLowerCase(), operation};
  }
  const suffix = text.slice(caret).match(/^[A-Za-z]+(?=\s|$)/)?.[0] ?? '';
  if (!suffix && text[caret] && !/\s/.test(text[caret])) return null;
  return {line, row: lines.length, start: caret - match[2].length,
    end: caret + suffix.length, prefix: match[2].toLowerCase()};
}

function ruleValueChoices(values, {operation, prefix}) {
  const script = operation.endsWith('Script');
  let folder = '';
  for (const {group} of values) {
    if (!group) continue;
    let path = '';
    for (const segment of group.toLowerCase().split('/')) {
      path += segment + '.';
      if (!prefix.startsWith(path)) break;
      if (path.length > folder.length) folder = path;
    }
  }
  const names = values.filter(({kind}) => Object.hasOwn(scriptFileKinds, kind) === script).map(({group, name}) => ({
    group,
    qualified: group ? group.replaceAll('/', '.') + '.' + name : name,
    absolute: '/' + (group ? group + '/' : '') + name,
  }));
  const qualifiedCounts = new Map();
  const absoluteCounts = new Map();
  for (const {qualified, absolute} of names) {
    qualifiedCounts.set(qualified, (qualifiedCounts.get(qualified) ?? 0) + 1);
    absoluteCounts.set(absolute, (absoluteCounts.get(absolute) ?? 0) + 1);
  }
  const absoluteSearch = prefix.startsWith('/');
  return names.flatMap(({group, qualified, absolute}) => {
    const key = absoluteSearch ? absolute : qualified;
    if (!key.toLowerCase().startsWith(prefix)) return [];
    if (folder && (!group || !(group.replaceAll('/', '.').toLowerCase() + '.').startsWith(folder))) return [];
    const useAbsolute = absoluteSearch || qualified.startsWith('/') || (group && qualifiedCounts.get(qualified) > 1);
    const name = useAbsolute ? absolute : qualified;
    if ((useAbsolute && absoluteCounts.get(absolute) !== 1) ||
      (!group && absoluteCounts.get(absolute) > 1 && qualifiedCounts.get(qualified) > 1) ||
      /[{}\r\n]/.test(name)) return [];
    return ['{' + name + '}'];
  });
}

function attachRuleCompletion(source, form, operations, values) {
  const menu = make('div', '', 'menu-items rule-completion');
  menu.hidden = true;
  menu.id = 'rule-completion-' + ruleId();
  menu.setAttribute('role', 'listbox');
  bindAttribute(menu, 'aria-label', () => t('规则补全'));
  source.setAttribute('aria-controls', menu.id);
  source.setAttribute('aria-autocomplete', 'list');
  const measure = make('span', '', 'rule-completion-measure');
  measure.setAttribute('aria-hidden', 'true');
  source.parentElement.append(measure);
  form.append(menu);
  let match;
  let choices = [];
  let index = 0;
  function close() {
    menu.hidden = true;
    source.removeAttribute('aria-activedescendant');
  }
  function displayActive() {
    const rows = [...menu.children];
    rows.forEach((row, item) => row.setAttribute('aria-selected', String(item === index)));
    const active = rows[index];
    source.setAttribute('aria-activedescendant', active.id);
    if (active.offsetTop < menu.scrollTop) menu.scrollTop = active.offsetTop;
    else if (active.offsetTop + active.offsetHeight > menu.scrollTop + menu.clientHeight) {
      menu.scrollTop = active.offsetTop + active.offsetHeight - menu.clientHeight;
    }
  }
  function position() {
    if (menu.hidden) return;
    measure.textContent = match.line;
    const style = getComputedStyle(source);
    const bounds = source.getBoundingClientRect();
    const left = bounds.left + parseFloat(style.paddingLeft) + measure.getBoundingClientRect().width - source.scrollLeft;
    const lineHeight = parseFloat(style.lineHeight);
    const top = bounds.top + parseFloat(style.paddingTop) + match.row * lineHeight - source.scrollTop;
    if (top + lineHeight < bounds.top || top > bounds.bottom || left < bounds.left || left > bounds.right) {
      close();
      return;
    }
    menu.style.left = menu.style.top = '0px';
    const origin = menu.getBoundingClientRect();
    const below = top + lineHeight + origin.height <= innerHeight - 4;
    menu.style.left = Math.max(4, Math.min(left, innerWidth - origin.width - 4)) - origin.left + 'px';
    menu.style.top = Math.max(4, below ? top + lineHeight : top - origin.height) - origin.top + 'px';
  }
  function accept() {
    const replacement = choices[index];
    const range = match;
    close();
    source.setRangeText(replacement, range.start, range.end, 'end');
    source.dispatchEvent(new Event('input', {bubbles: true}));
  }
  function update(event) {
    if (event?.isComposing || source.readOnly || document.activeElement !== source ||
      source.selectionStart !== source.selectionEnd) return close();
    match = ruleCompletionPrefix(source.value, source.selectionStart);
    choices = [];
    if (match?.operation) {
      if (operations.includes(match.operation) && !['includeFilter', 'excludeFilter', 'lineProps'].includes(match.operation)) {
        choices = ruleValueChoices(values, match);
      }
    } else if (match) {
      choices = operations.filter(name => name.toLowerCase().startsWith(match.prefix)).map(name => name + '://');
    }
    if (!choices.length) return close();
    index = 0;
    menu.replaceChildren(...choices.map((name, item) => {
      const option = workspaceButton(name, () => { index = item; accept(); });
      option.id = menu.id + '-' + item;
      option.tabIndex = -1;
      option.setAttribute('role', 'option');
      return option;
    }));
    menu.scrollTop = 0;
    menu.hidden = false;
    position();
    if (!menu.hidden) displayActive();
  }
  menu.addEventListener('pointerdown', event => event.preventDefault());
  source.addEventListener('input', update);
  source.addEventListener('compositionend', update);
  source.addEventListener('click', update);
  source.addEventListener('blur', close);
  source.addEventListener('scroll', position);
  source.addEventListener('keydown', event => {
    if (menu.hidden || event.isComposing || event.ctrlKey || event.metaKey || event.altKey) return;
    if (['ArrowDown', 'ArrowUp', 'Enter', 'Escape'].includes(event.key) || event.key === 'Tab' && !event.shiftKey) {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') close();
      else if (event.key === 'Enter' || event.key === 'Tab') accept();
      else {
        index = (index + choices.length + (event.key === 'ArrowDown' ? 1 : -1)) % choices.length;
        displayActive();
      }
    } else if (['ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown'].includes(event.key)) {
      close();
    }
  });
}

function ruleTreeMoveActions(view, node) {
  const siblings = ruleTreeNodes(view).children.get(node.group) ?? [];
  const index = siblings.findIndex(item => item.key === node.key);
  const folders = [...ruleFolderPaths(view)].filter(path => !node.path || !inRuleFolder(path, node.path));
  return [
    [t('上移'), () => moveRuleTreeNode(view, node.key, node.group, siblings[index - 1].key), index <= 0],
    [t('下移'), () => moveRuleTreeNode(view, node.key, node.group, siblings[index + 1].key, true), index >= siblings.length - 1],
    [t('移动到…'), () => ruleTreePrompt(view, t('移动到'), node.group,
      group => group === node.group ? undefined : moveRuleTreeNode(view, node.key, group),
      folders.map(path => [path, path || t('根目录')]))],
  ];
}

function visibleRuleTreeRows(view) {
  return [...view.items.querySelectorAll('[data-rule-select]')].filter(row =>
    !row.closest('.rule-tree-children')?.closest('details:not([open])'));
}

function focusRuleTreeRow(view, key) {
  const row = visibleRuleTreeRows(view).find(control => control.dataset.ruleSelect === key);
  if (row) row.focus();
}

function paintRuleTreeSelection(view) {
  const selection = view.ruleSelection;
  for (const row of view.items.querySelectorAll('[data-rule-select]')) {
    const key = row.dataset.ruleSelect;
    const selected = selection?.has(key) === true && (selection.size > 1 || key !== view.selected);
    row.toggleAttribute('data-rule-selected', selected);
    if (selected) row.setAttribute('aria-description', t('已选入批量操作'));
    else row.removeAttribute('aria-description');
  }
}

function selectRuleTreeRow(view, key, event, anchor = view.selected) {
  const previous = view.ruleSelection ?? new Set(anchor ? [anchor] : []);
  if (event.shiftKey) {
    const keys = visibleRuleTreeRows(view).map(row => row.dataset.ruleSelect);
    const from = keys.indexOf(view.ruleAnchor ?? anchor);
    const to = keys.indexOf(key);
    view.ruleAnchor = keys[from] ?? key;
    view.ruleSelection = new Set(keys.slice(Math.min(from < 0 ? to : from, to), Math.max(from, to) + 1));
  } else {
    view.ruleAnchor = key;
    view.ruleSelection = event.ctrlKey || event.metaKey ? new Set(previous) : new Set();
    if (view.ruleSelection.has(key)) view.ruleSelection.delete(key);
    else view.ruleSelection.add(key);
    if (!event.ctrlKey && !event.metaKey) {
      const entry = ruleTreeEntries(view).get(key)?.entry;
      if (entry && view.navigation && event.detail < 2) {
        view.selected = key;
        openRuleNavigationItem(view, key, entry.name, true);
      } else if (entry && !view.navigation && view.selected !== key) selectRuleText(view, key);
    }
  }
  paintRuleTreeSelection(view);
}

function showRuleTreeBatchMenu(view, event, anchor, key, tree) {
  const keys = [...(view.ruleSelection ?? [])];
  if (keys.length < 2 || !keys.includes(key)) return false;
  const roots = ruleTreeSelectionRoots(tree.children, keys);
  const folders = [...ruleFolderPaths(view)].filter(path =>
    !roots.some(node => node.path && inRuleFolder(path, node.path)));
  ruleTreeMenu(view, event, [
    [t('移动 ') + keys.length + t(' 项…'), () => ruleTreePrompt(view, t('移动到'), '',
      folder => moveRuleTreeNodes(view, keys, folder), folders.map(path => [path, path || t('根目录')]), t('移动'))],
    null,
    [t('删除 ') + keys.length + t(' 项…'), () => dialog(t('删除所选条目'),
      make('p', t('永久删除所选 ') + keys.length + t(' 项及其中的文件夹内容？')),
      () => deleteRuleTreeNodes(view, keys), t('删除'), {danger: true})],
  ], anchor);
  return true;
}

function attachRuleTreeDrag(view, tree) {
  const {items} = view;
  view.cancelRuleTreeDrag?.();
  let drag;
  let mark;
  let expand;
  let frame;
  let suppressClick = false;
  function clearMark() {
    clearTimeout(expand);
    mark?.element.removeAttribute('data-rule-drop');
    mark = null;
  }
  function destination(x, y) {
    const hit = document.elementFromPoint(x, y);
    if (!items.contains(hit)) return;
    const element = hit.closest('[data-tree-node]');
    const node = tree.nodes.get(element?.dataset.treeNode);
    if (!node) return {element: items, group: ''};
    if (drag.keys.includes(node.key)) return;
    const {top, height} = element.getBoundingClientRect();
    const offset = (y - top) / height;
    const inside = node.path && offset >= 0.25 && offset <= 0.75;
    const group = inside ? node.path : node.group;
    if (drag.roots.some(source => source.path && inRuleFolder(group, source.path))) return;
    return {element, group, inside, after: offset > 0.5, target: inside ? undefined : node.key};
  }
  function paint() {
    if (drag.preview) {
      drag.preview.style.left = Math.min(drag.x + 12, innerWidth - drag.preview.offsetWidth - 4) + 'px';
      drag.preview.style.top = Math.min(drag.y + 12, innerHeight - drag.preview.offsetHeight - 4) + 'px';
    }
    const place = destination(drag.x, drag.y);
    if (!place?.element) return clearMark();
    const side = place.element === items ? 'root' : place.inside ? 'inside' : place.after ? 'after' : 'before';
    if (mark?.element === place.element && mark.side === side) return;
    clearMark();
    mark = {...place, side};
    mark.element.dataset.ruleDrop = side;
    if (place.inside) {
      const folder = mark.element.parentElement;
      if (!folder.open) expand = setTimeout(() => { folder.open = true; paint(); }, 400);
    }
  }
  function scroll() {
    frame = null;
    const {top, bottom, left, right} = items.getBoundingClientRect();
    if (drag.x < left || drag.x >= right || drag.y < top || drag.y >= bottom) return;
    const step = drag.y < top + 24 ? -8 : drag.y > bottom - 24 ? 8 : 0;
    const before = items.scrollTop;
    items.scrollTop += step;
    if (items.scrollTop === before) return;
    paint();
    frame = requestAnimationFrame(scroll);
  }
  function stop() {
    if (!drag) return;
    const {id, active, preview, rows} = drag;
    drag = null;
    preview?.remove();
    for (const row of rows ?? []) row.removeAttribute('data-rule-dragged');
    cancelAnimationFrame(frame);
    frame = null;
    clearMark();
    items.classList.remove('rule-tree-dragging');
    if (active && items.hasPointerCapture(id)) items.releasePointerCapture(id);
  }
  view.cancelRuleTreeDrag = stop;
  // WebView handles OS drops separately. Pointer capture keeps this move inside the list.
  items.onpointerdown = event => {
    suppressClick = false;
    const handle = event.target.closest('[data-rule-drag]');
    if (event.button !== 0 || event.shiftKey || event.ctrlKey || event.metaKey || view.busy || !handle ||
        (handle.matches('summary') && event.target.closest('button, input'))) return;
    const source = tree.nodes.get(handle.closest('[data-tree-node]').dataset.treeNode);
    const selection = view.ruleSelection;
    const keys = selection?.has(source.key) ? [source.key, ...[...selection].filter(key => key !== source.key)] : [source.key];
    drag = {keys, roots: ruleTreeSelectionRoots(tree.children, keys), id: event.pointerId,
      x: event.clientX, y: event.clientY, active: false};
  };
  items.onpointermove = event => {
    if (!drag || event.pointerId !== drag.id) return;
    if (!event.buttons || view.busy) return stop();
    if (!drag.active) {
      if (Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5) return;
      drag.active = true;
      suppressClick = true;
      closeRuleTreeMenu?.();
      items.setPointerCapture(drag.id);
      items.classList.add('rule-tree-dragging');
      if (drag.keys.length > 1) {
        drag.rows = visibleRuleTreeRows(view).filter(row => drag.keys.includes(row.dataset.ruleSelect));
        for (const row of drag.rows) row.setAttribute('data-rule-dragged', '');
        drag.preview = make('div', t('移动 ') + drag.keys.length + t(' 项'), 'workbench-tab-drag-preview');
        drag.preview.setAttribute('aria-hidden', 'true');
        (view.target.closest('dialog') ?? document.body).append(drag.preview);
      }
    }
    drag.x = event.clientX;
    drag.y = event.clientY;
    paint();
    if (!frame) frame = requestAnimationFrame(scroll);
  };
  items.onpointerup = event => {
    if (!drag || event.pointerId !== drag.id) return;
    const {keys} = drag;
    const place = drag.active && destination(event.clientX, event.clientY);
    stop();
    if (!place) return;
    const error = moveRuleTreeNodes(view, keys, place.group, place.target, place.after);
    if (error) view.error.textContent = error;
  };
  items.onpointerleave = () => { if (drag && !drag.active) stop(); };
  items.onpointercancel = items.onlostpointercapture = stop;
  items.onselectstart = event => { if (drag) event.preventDefault(); };
  items.onmousedown = event => { if (event.shiftKey && event.target.closest('[data-rule-select]')) event.preventDefault(); };
  view.stopRuleTreeClick?.abort();
  view.stopRuleTreeClick = new AbortController();
  items.addEventListener('click', event => {
    if (suppressClick && event.detail) {
      event.preventDefault();
      event.stopPropagation();
      suppressClick = false;
    }
  }, {capture: true, signal: view.stopRuleTreeClick.signal});
}

function drawRuleTree(view) {
  const {part, items, actions} = view;
  const entries = ruleTreeEntries(view);
  const query = view.search.value.trim().toLowerCase();
  const isRule = part === 'files';
  const enabledRules = isRule && new Set((view.data?.files ?? [])
    .filter(entry => entry.enabled !== false).map(entry => ruleTextKey(part, entry)));
  const selected = entries.get(view.selected)?.entry;
  const activeGroup = selected?.group || '';
  const editorName = view.editor.querySelector('.rule-editor-name');
  const editorLocation = view.editor.querySelector('.rule-editor-location');
  if (selected && editorName && editorName.textContent !== selected.name) {
    editorName.textContent = editorName.title = selected.name;
  }
  if (selected && editorLocation) {
    editorLocation.textContent = editorLocation.title = activeGroup ? activeGroup.split('/').join(' / ') : t('根目录');
  }
  closeRuleTreeMenu?.();
  view.closeRuleDelete?.();
  view.cancelTreeRename?.();
  view.ruleRows = new Map();
  const newFolder = () => nameRuleFolder(view, '');
  if (part === 'values') {
    actions.replaceChildren(...valueCreateButtons(view, activeGroup), workspaceButton(() => t('新建文件夹'), newFolder));
  } else {
    actions.replaceChildren(ruleMenuButton(view, t('新建'), [
      [ruleTreeNames[part][1], () => addRuleText(view, {group: activeGroup})],
      [t('新建文件夹'), newFolder],
    ]));
  }
  const sort = workspaceButton(() => t('排序 ▾'), () => ruleTreePrompt(view, t('排序方式'), 'name-asc',
    mode => applyRuleTreeSort(view, mode), ruleTreeSortOptions, t('应用排序')));
  sort.dataset.ruleSort = '';
  sort.disabled = !view.data || Boolean(view.data.error);
  actions.prepend(sort);
  if (ruleTreeSortUndo[part]) {
    actions.append(workspaceButton(() => t('撤销排序'), () => {
      saveRuleTreeOrder(view, ruleTreeSortUndo[part]);
      drawRuleTree(view);
      view.actions.querySelector('[data-rule-sort]')?.focus({preventScroll: true});
    }));
  }
  if (view.busy && !view.data) return;
  const tree = ruleTreeNodes(view, entries);
  if (view.ruleSelection) view.ruleSelection = new Set([...view.ruleSelection].filter(key => tree.nodes.has(key)));
  if (view.treeCreation?.group && !tree.nodes.has(ruleFolderKey(view.treeCreation.group))) view.treeCreation = null;
  const creation = view.treeCreation;
  const focused = creation?.form.contains(document.activeElement) ? document.activeElement : null;
  const scroll = items.scrollTop;
  items.replaceChildren();
  attachRuleTreeDrag(view, tree);
  items.onkeydown = event => {
    if (view.busy || !event.target.matches('[data-rule-select]')) return;
    const key = event.target.dataset.ruleSelect;
    if (event.key === 'Escape' && items.classList.contains('rule-tree-dragging')) {
      view.cancelRuleTreeDrag();
    } else if (event.key === 'Escape' && view.ruleSelection?.size > 1) {
      view.ruleSelection.clear();
      paintRuleTreeSelection(view);
    } else if (event.shiftKey && ['ArrowUp', 'ArrowDown'].includes(event.key)) {
      const rows = visibleRuleTreeRows(view);
      const next = rows[rows.indexOf(event.target) + (event.key === 'ArrowUp' ? -1 : 1)];
      if (next) {
        selectRuleTreeRow(view, next.dataset.ruleSelect, event, key);
        next.focus();
      }
    } else if ((event.ctrlKey || event.metaKey) && event.key === ' ') {
      selectRuleTreeRow(view, key, event);
    } else if (event.key === ' ' && !event.altKey && !event.shiftKey && view.ruleRows.get(key)?.checkbox) {
      if (!event.repeat) view.ruleRows.get(key).checkbox.click();
    } else return;
    event.preventDefault();
    event.stopPropagation();
  };

  function drawFolder(node) {
    const {path, key, group: parent} = node;
    const folder = make('details', '', 'rule-tree-folder rule-tree-directory');
    const name = path.split('/').at(-1);
    const summary = make('summary');
    const label = make('span', name, 'rule-tree-folder-name');
    label.title = name;
    summary.append(label);
    summary.dataset.folder = path;
    summary.dataset.treeNode = key;
    summary.dataset.ruleSelect = key;
    summary.dataset.ruleDrag = '';
    summary.addEventListener('click', event => {
      if (view.busy || event.target.closest('button, input')) return;
      if (!event.shiftKey && !event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      selectRuleTreeRow(view, key, event);
    });
    const {actions: deletion, open} = ruleRowDelete(view, name + t('及其所有内容'), () => deleteRuleTreeNode(view, key));
    deletion.addEventListener('click', event => event.stopPropagation());
    summary.append(deletion);
    folder.append(summary);
    const children = make('div', '', 'rule-tree-children');
    if (drawChildren(children, path)) folder.append(children);
    else if (query && !path.toLowerCase().includes(query)) return;
    folder.open = Boolean(query) || !view.closedGroups.has(path);
    folder.addEventListener('toggle', () => {
      if (query || !folder.isConnected) return;
      if (folder.open) view.closedGroups.delete(path);
      else view.closedGroups.add(path);
    });
    summary.addEventListener('contextmenu', event => {
      if (showRuleTreeBatchMenu(view, event, summary, key, tree)) return;
      const create = part === 'values' ? [
        [t('普通内容'), () => addRuleText(view, {group: path})],
        [t('脚本'), () => addRuleText(view, {group: path, kind: 'python'})],
      ] : [[ruleTreeNames[part][0], () => addRuleText(view, {group: path})]];
      const dirty = [...ruleDrafts.values()].some(draft => draft.part === part && inRuleFolder(draft.entry.group || '', path));
      ruleTreeMenu(view, event, [
        [t('操作'), ruleTreeMoveActions(view, node)],
        [t('保存'), () => {
          const error = saveRuleFolder(view, path);
          if (error) view.error.textContent = error;
        }, !dirty],
        [t('新建'), [...create, [t('文件夹'), () => nameRuleFolder(view, path)]]],
        [t('重命名'), () => nameRuleFolder(view, parent, path, summary)],
        [t('删除'), () => open.click()],
        [t('导入'), () => openRuleTransfer({view, folder: path})],
        [t('导出'), () => exportRules(part === 'values', path)],
      ]);
    });
    return folder;
  }

  function drawEntry(node) {
    const {key} = node;
    const {entry, previous} = entries.get(key);
    if (query && !entry.name.toLowerCase().includes(query) && !node.group.toLowerCase().includes(query)) return;
    const row = make('div', '', 'rule-workspace-row');
    row.dataset.treeNode = key;
    const marker = make('span', '*', 'rule-row-draft');
    bindAttribute(marker, 'title', () => t('未保存'));
    marker.setAttribute('role', 'img');
    bindAttribute(marker, 'aria-label', () => t('未保存'));
    let checkbox;
    if (isRule) {
      checkbox = make('input');
      checkbox.type = 'checkbox';
      const enabledBefore = enabledRules.has(key);
      checkbox.checked = enabledBefore;
      checkbox.setAttribute('aria-label', t('启用 ') + entry.name);
      checkbox.addEventListener('change', () => {
        const enabled = checkbox.checked;
        checkbox.checked = enabledBefore;
        if (!ruleDrafts.has(key)) changeRuleText(view, key, {enabled});
      });
      row.append(checkbox);
    }
    view.ruleRows.set(key, {marker, checkbox});
    ruleRowDraft(view, key, !previous || !sameRuleText(previous, entry));
    const button = workspaceButton('', event => {
      if (view.busy) return;
      button.focus({preventScroll: true});
      selectRuleTreeRow(view, key, event);
    });
    for (const type of ['click', 'dblclick']) row.addEventListener(type, event => {
      if (event.target !== row || button.disabled) return;
      button.dispatchEvent(new MouseEvent(type, event));
    });
    if (part === 'values') button.append(valueKindIcon(entry));
    button.append(make('span', entry.name, 'rule-row-title'), marker);
    button.dataset.ruleKey = key;
    button.dataset.ruleSelect = key;
    button.setAttribute('aria-pressed', String(key === view.selected));
    button.title = entry.name;
    button.dataset.ruleDrag = '';
    button.addEventListener('dblclick', event => {
      if (event.shiftKey || event.ctrlKey || event.metaKey) return;
      if (view.busy) return;
      if (view.navigation) openRuleNavigationItem(view, key, entry.name, false);
      else saveRuleText(view, key);
    });
    const {actions: deletion, open} = ruleRowDelete(view, entry.name, () => deleteRuleTreeNode(view, key));
    row.addEventListener('contextmenu', event => {
      if (showRuleTreeBatchMenu(view, event, button, key, tree)) return;
      const current = ruleTreeEntries(view).get(key)?.entry;
      if (!current) return;
      ruleTreeMenu(view, event, [
        [t('重命名…'), () => renameRuleText(view, key, current, button)],
        [t('创建副本'), () => addRuleText(view, {copy: current})],
        [t('复制内容'), () => copyText(current.text)],
        ...ruleTreeMoveActions(view, node),
        [t('删除'), () => open.click()],
      ], button);
    });
    row.append(button, deletion);
    return row;
  }

  function drawChildren(container, group) {
    let visible = false;
    for (const node of tree.children.get(group) ?? []) {
      const row = node.path ? drawFolder(node) : drawEntry(node);
      if (!row) continue;
      container.append(row);
      visible = true;
    }
    if (creation?.group === group) {
      container.append(creation.form);
      visible = true;
    }
    return visible;
  }
  const hasRows = drawChildren(items, '');
  paintRuleTreeSelection(view);
  if (view.navigation) syncNavigationSelection();
  if (!hasRows) {
    const empty = query ? t('没有符合搜索条件的条目') : t('暂无') + ruleTreeNames[part][0];
    items.append(make('p', empty, 'muted workspace-empty'));
  }
  items.scrollTop = scroll;
  focused?.focus({preventScroll: true});
  if (!view.selected && !view.editor.firstChild) selectRuleText(view, null);
  view.editor.querySelector('.rule-no-selection')?.toggleAttribute('hidden', !hasRows);
}
