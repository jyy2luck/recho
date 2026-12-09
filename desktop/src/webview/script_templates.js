const pythonScriptStarter = {
  request: `from recho import *

def onRequest(context, request):
    # 打印请求 URL
    # print(context.url)

    # 设置查询参数和请求头
    # request.queries["preview"] = "1"
    # request.headers["X-Debug"] = "1"

    # 替换正文，或从本地文件读取正文
    # request.body = "Hello, Recho"
    # request.body.textFromFile("~/Desktop/body.json")

    # 解析并修改 JSON 正文
    # request.body.jsonify()
    # request.body["preview"] = True

    return request
`,
  response: `from recho import *

def onResponse(context, response):
    # 打印状态码和原请求 URL
    # print(response.code, response.request.url)

    # 设置响应状态码和响应头
    # response.code = 201
    # response.headers["X-Debug"] = "1"

    # 解析并修改 JSON 正文
    # response.body.jsonify()
    # response.body["preview"] = True

    return response
`,
};

const builtInScriptTemplates = [
  ['request', 'Python 请求示例', 'reqScript'],
  ['response', 'Python 响应示例', 'resScript'],
].map(([phase, name, operation]) => ({
  id: 'builtin-' + phase, name,
  content: {
    line: `api.example.com/search ${operation}://{${name}}`,
    script_name: name, kind: 'python', text: pythonScriptStarter[phase],
  },
}));
let scriptTemplates = startupRuleWorkspace.templates ?? {groups: [], entries: []};

function useScriptTemplate(view, {name, content}) {
  const reserved = [...ruleDrafts.values()].filter(draft =>
    ['files', 'values'].includes(draft.part) && !draft.entry.group).map(draft => draft.entry.name);
  ruleData(view, {type: 'use_script_template', name, content, reserved}, ({file}) => {
    view.selections.set(view.part, view.selected);
    view.selections.set('files', ruleTextKey('files', file));
    renderRules(view.target, {selections: view.selections, changed: true});
    report('已加载模板');
  });
}

function saveScriptTemplates(view, library, selected = view.selected) {
  ruleData(view, {type: 'save_script_templates', library}, () => {
    scriptTemplates = library;
    view.selected = selected;
    if (view.part === 'templates') drawRules(view);
    report('已更新模板');
  });
}

function openScriptTemplateMenu(view, event) {
  const options = [['内置模板', () => {}, true]];
  for (const entry of builtInScriptTemplates) options.push([entry.name, () => useScriptTemplate(view, entry)]);
  if (scriptTemplates.entries.length) options.push(['本地模板', () => {}, true]);
  for (const entry of scriptTemplates.entries) {
    const label = entry.group ? entry.group + ' / ' + entry.name : entry.name;
    options.push([label, () => useScriptTemplate(view, entry)]);
  }
  if (view.part === 'files') {
    options.push(['将当前规则保存为模板…', () => saveCurrentScriptTemplate(view), !view.selected]);
  }
  if (view.part !== 'templates') options.push(['管理模板', () => switchRuleTab(view, 'templates')]);
  ruleTreeMenu(view, event, options);
}

function saveCurrentScriptTemplate(view) {
  const source = view.editor.querySelector('[data-rule-source]');
  const item = ruleTreeEntries(view).get(view.selected);
  if (!source || !item) return;
  const start = source.value.slice(0, source.selectionStart).lastIndexOf('\n') + 1;
  const end = source.value.indexOf('\n', source.selectionStart);
  const line = source.value.slice(start, end < 0 ? undefined : end).trim();
  const {name, group = ''} = item.entry;
  ruleData(view, {type: 'capture_script_template', name, group, line}, content => {
    ruleTreePrompt(view, '模板名称', item.entry.name, name => {
      if (!name) return '请输入名称';
      if (scriptTemplates.entries.some(entry => !entry.group && entry.name === name)) return '顶层已有同名模板';
      const entry = {id: ruleId(), name, group: '', content};
      saveScriptTemplates(view, {...scriptTemplates, entries: [...scriptTemplates.entries, entry]});
    }, undefined, '保存', undefined, [content.line, content.script_name + ' (' + scriptFileKinds[content.kind] + ')']);
  });
}

function nameTemplateGroup(view, previous = '') {
  ruleTreePrompt(view, '分组名称', previous, name => {
    if (!name) return '请输入分组名称';
    if (name === previous) return;
    if (scriptTemplates.groups.includes(name)) return '已有同名分组';
    const {groups, entries} = scriptTemplates;
    saveScriptTemplates(view, previous ? {
      groups: groups.map(group => group === previous ? name : group),
      entries: entries.map(entry => entry.group === previous ? {...entry, group: name} : entry),
    } : {groups: [...groups, name], entries});
  });
}

function changeLocalTemplate(view, entry, changes) {
  const next = {...entry, ...changes};
  if (!next.name) return '请输入名称';
  if (scriptTemplates.entries.some(item => item.id !== entry.id && item.group === next.group && item.name === next.name)) {
    return '该位置已有同名模板';
  }
  const entries = scriptTemplates.entries.map(item => item.id === entry.id ? next : item);
  if (changes.group) view.closedGroups.delete(changes.group);
  saveScriptTemplates(view, {...scriptTemplates, entries});
}

function drawScriptTemplates(view) {
  const {actions, items, editor, search} = view;
  const {groups, entries} = scriptTemplates;
  const query = search.value.trim().toLowerCase();
  const matches = entry => !query || entry.name.toLowerCase().includes(query) || entry.group?.toLowerCase().includes(query);
  const builtIn = builtInScriptTemplates.filter(matches);
  const local = entries.filter(matches);
  const selected = [...builtIn, ...local].find(entry => entry.id === view.selected);
  const topLevel = local.filter(entry => !entry.group);
  const visibleGroups = groups.filter(group => !query || group.toLowerCase().includes(query) || local.some(entry => entry.group === group));
  const hasMatches = builtIn.length > 0 || topLevel.length > 0 || visibleGroups.length > 0;
  const scroll = items.scrollTop;
  actions.replaceChildren(workspaceButton('新建分组', () => nameTemplateGroup(view)));
  items.replaceChildren();
  editor.replaceChildren();
  function rows(container, entries) {
    for (const entry of entries) {
      const row = make('div', '', 'rule-workspace-row');
      const button = workspaceButton('', () => {
        view.selected = entry.id;
        drawScriptTemplates(view);
        [...items.querySelectorAll('button')].find(control => control.dataset.template === entry.id)?.focus();
      });
      button.dataset.template = entry.id;
      button.setAttribute('aria-pressed', String(entry.id === view.selected));
      button.append(make('span', entry.name, 'rule-row-title'));
      row.append(button);
      container.append(row);
    }
  }
  if (builtIn.length) {
    items.append(make('div', '内置模板', 'script-template-heading muted'));
    rows(items, builtIn);
  }
  if (!query || topLevel.length || visibleGroups.length) items.append(make('div', '本地模板', 'script-template-heading muted'));
  rows(items, topLevel);
  for (const group of visibleGroups) {
    const members = entries.filter(entry => entry.group === group);
    const folder = make('details', '', 'rule-tree-folder script-template-group');
    folder.open = Boolean(query) || !view.closedGroups.has(group);
    const summary = make('summary', '');
    summary.append(make('span', group));
    const menu = workspaceButton('…', event => ruleTreeMenu(view, event, [
      ['重命名分组…', () => nameTemplateGroup(view, group)],
      ['删除分组…', () => ruleTreePrompt(view, '删除「' + group + '」？组内模板会移到顶层。', null, () => {
        const names = new Set(entries.filter(entry => !entry.group).map(entry => entry.name));
        if (members.some(entry => names.has(entry.name))) {
          view.error.textContent = '顶层已有同名模板，请先重命名';
          return;
        }
        saveScriptTemplates(view, {groups: groups.filter(name => name !== group),
          entries: entries.map(entry => entry.group === group ? {...entry, group: ''} : entry)});
      }, undefined, '删除分组')],
    ]));
    menu.setAttribute('aria-label', '分组操作 ' + group);
    summary.append(menu);
    folder.append(summary);
    folder.addEventListener('toggle', () => {
      if (query) return;
      if (folder.open) view.closedGroups.delete(group);
      else view.closedGroups.add(group);
    });
    rows(folder, members.filter(matches));
    items.append(folder);
  }
  if (!hasMatches) items.append(make('p', '没有匹配的模板', 'script-template-heading muted'));
  items.scrollTop = scroll;
  if (!selected) {
    if (hasMatches) editor.append(make('p', '选择模板以预览', 'muted'));
    return;
  }
  const toolbar = make('div', '', 'workspace-toolbar script-template-preview-tools');
  toolbar.append(make('strong', selected.name), workspaceButton('使用模板', () => useScriptTemplate(view, selected)));
  if (selected.group !== undefined) {
    toolbar.append(
      workspaceButton('重命名', () => ruleTreePrompt(view, '模板名称', selected.name,
        name => changeLocalTemplate(view, selected, {name}))),
      workspaceButton('移动到…', () => ruleTreePrompt(view, '移动到', selected.group,
        group => changeLocalTemplate(view, selected, {group}), [['', '顶层'], ...groups.map(group => [group, group])])),
      workspaceButton('删除', () => ruleTreePrompt(view, '删除模板「' + selected.name + '」？', null, () =>
        saveScriptTemplates(view, {groups, entries: entries.filter(entry => entry !== selected)}, null), undefined, '删除')),
    );
  }
  const {content} = selected;
  const preview = make('div', '', 'workspace-editor rule-text-editor script-template-preview');
  const rule = ruleArea(preview, '规则', content.line, 1);
  const script = ruleArea(preview, '脚本 (' + scriptFileKinds[content.kind] + ')', content.text);
  rule.readOnly = script.readOnly = true;
  decorateRuleSource(rule, undefined, scriptRuleOperations);
  decorateRuleSource(script, content.kind);
  editor.append(toolbar, preview);
}
