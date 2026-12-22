const workspaceCatalogNames = t.table(() => ({
  collections: t('集合'), environments: t('环境变量'), rules: t('规则'), library: t('流量库'),
}));
const workspaceToolNames = t.table(() => ({
  ssl: t('SSL 配置'), upstream_tls: t('上游 TLS 证书'), access: t('访问控制'), upstream: t('二级代理'), gateway: t('网关'),
  mirror: t('镜像'), reverse: t('反向代理'), mcp: 'MCP', tokens: t('访问令牌'),
  network_condition: t('网络环境'), report_server: t('报告服务器'),
  certificate: t('安装 CA 证书'), 'export-ca': t('导出 CA 证书'), highlights: t('自动高亮'),
  rewrite: t('重写'), breakpoint: t('断点'), script: t('脚本'), 'new-request': t('新建 API 请求'),
  'new-raw': t('新建原始请求'), bookmark: t('加入书签'), 'import-har': t('导入 HAR'), 'export-har': t('导出 HAR'),
}));
const networkModes = t.table(() => ({ intercept: t('拦截'), bypass: t('绕行'), allow: t('允许'), deny: t('禁止'), blockRequest: t('屏蔽请求'), blockResponse: t('屏蔽响应'), suspendRequest: t('暂停请求'), suspendResponse: t('暂停响应') }));
const mirrorPolicies = t.table(() => ({ preserve: t('保留原值'), original: t('使用原始连接地址'), target: t('使用镜像地址') }));
const gatewayModes = t.table(() => ({
  allow: t('仅允许'), bypass: t('绕行'), blockRequest: t('屏蔽出站请求'), blockResponse: t('屏蔽入站响应'),
  suspendRequest: t('挂起出站请求'), suspendResponse: t('挂起入站响应'),
}));
const gatewayTypes = t.table(() => ({domain: t('域名'), ip: 'IP / CIDR', http: 'HTTP', websocket: 'WebSocket'}));
const networkSections = t.table(() => ({
  ssl: {
    list: 'sslProfiles', active: 'activeSSLProfile', defaults: {mode: 'intercept', patterns: ['*'], hideBypassed: false},
    fields: [['mode', t('模式'), {intercept: t('拦截匹配流量'), bypass: t('绕行匹配流量')}], ['hideBypassed', t('不显示绕行流量'), 'checkbox'], ['patterns', t('域名或域名:端口（每行一项）'), 'lines']],
  },
  upstream_tls: {
    list: 'upstreamTlsProfiles', enabled: 'upstreamTlsEnabled', defaults: {enabled: true},
    fields: [['origin', t('HTTPS 源')], ['clientCertificate', t('客户端证书链 PEM 路径')], ['privateKey', t('客户端私钥 PEM 路径')], ['serverCa', t('服务端 CA PEM 路径')]],
  },
  access: {
    list: 'accessProfiles', active: 'activeAccessProfile', enabled: 'accessEnabled', defaults: {mode: 'allow', patterns: ['127.0.0.1']},
    fields: [['mode', t('模式'), {allow: t('仅允许匹配客户端'), deny: t('禁止匹配客户端')}], ['patterns', t('IP 地址 / CIDR（每行一项）'), 'lines']],
  },
  upstream: {
    list: 'upstreamProfiles', active: 'activeUpstreamProfile', enabled: 'upstreamEnabled', defaults: {host: '127.0.0.1', port: 8080, mode: 'bypass', patterns: []},
    fields: [['host', t('HTTP 代理服务器地址')], ['port', t('端口'), 'number'], ['username', t('用户名（可选）')], ['password', t('密码（可选）'), 'password'], ['mode', t('模式'), {allow: t('仅代理匹配域名'), bypass: t('不代理匹配域名')}], ['patterns', t('域名或域名:端口（每行一项）'), 'lines']],
  },
  gateway: {
    list: 'gateways', enabled: 'gatewayEnabled', defaults: {enabled: true, layer: 'l7', mode: 'allow', patterns: [], showBlocked: false, matchers: []},
    fields: [['enabled', t('启用此网关'), 'checkbox'], ['folder', t('分组')], ['layer', t('控制层'), {l4: t('网络层（L4）'), l7: t('应用层（L7）')}], ['mode', t('行为'), gatewayModes], ['showBlocked', t('在抓包列表显示被屏蔽的流量'), 'checkbox']],
  },
  mirror: {
    list: 'mirrors', enabled: 'mirrorEnabled', defaults: {enabled: true, host: '', target: '', hostPolicy: 'preserve', sniPolicy: 'preserve', cnPolicy: 'preserve'},
    fields: [['enabled', t('启用此镜像'), 'checkbox'], ['folder', t('分组')], ['host', t('原始域名或 IP')], ['target', t('镜像域名或 IP')]],
  },
  reverse: {
    list: 'reverseProxies', enabled: 'reverseEnabled', defaults: {enabled: true, listenHost: '127.0.0.1', port: 8081, target: 'http://127.0.0.1:8080', preserveHost: false},
    fields: [['enabled', t('启用此反向代理'), 'checkbox'], ['listenHost', t('监听 IP')], ['port', t('端口'), 'number'], ['target', t('目标 HTTP / HTTPS URL')], ['preserveHost', t('保留原 Host'), 'checkbox']],
  },
}));
const workspaceCatalogs = new Map();
const workspaceDocumentRequests = new Map();
let workspaceDocumentRequest = 0;
let activeNetworkTool;
let activeAccessTokens;

function openHighlightEditor({conditions = {}, color = '蓝色', onSave}) {
  const colors = ['红色', '黄色', '绿色', '蓝色', '青色', '划线'];
  const choices = {
    Method: 'GET POST PUT PATCH DELETE HEAD OPTIONS CONNECT TRACE'.split(' '),
    Status: '100 101 102 103 200 201 202 203 204 205 206 207 208 226 300 301 302 303 304 305 306 307 308 400 401 402 403 404 405 406 407 408 409 410 411 412 413 414 415 416 417 418 421 422 423 424 425 426 428 429 431 444 451 494 495 496 497 499 500 501 502 503 504 505 506 507 508 510 511 521 522 523 524 525 526 527'.split(' '),
    Interceptor: [t('镜像'), t('网关'), t('重写'), t('断点'), t('脚本')],
  };
  const root = make('div', '', 'workspace-highlight');
  const toolbar = make('div', '', 'workspace-toolbar workspace-network-options');
  const colorControl = networkInput(toolbar, t('高亮'), color, Object.fromEntries(colors.map(choice => [choice, t(choice)])));
  const combination = networkInput(toolbar, t('匹配'), conditions.any ? 'any' : 'all', {all: t('全部条件 (AND)'), any: t('任一条件 (OR)')});
  const list = make('div', '', 'workspace-highlight-list');
  const rows = new Map();
  const add = workspaceButton(t('添加条件'), () => append());

  function append(item = {}) {
    const row = make('div', '', 'workspace-highlight-row');
    const enabled = conditionToggle('enabled', t('启用'), item.enabled ?? true);
    const sensitive = conditionToggle('sensitive', t('区分大小写'), item.sensitive ?? false);
    const deep = conditionToggle('deep', t('深入'), item.deep ?? false);
    const field = selectOptions(conditionFields.filter(([key]) => key !== 'Highlight'), item.field ?? 'All');
    field.setAttribute('aria-label', t('字段'));
    const value = make('input');
    value.placeholder = t('匹配内容');
    value.setAttribute('aria-label', t('匹配内容'));
    value.maxLength = 1000;
    value.value = item.value ?? '';
    const operator = selectOptions(conditionOperators, item.operator ?? 'Contains');
    operator.setAttribute('aria-label', t('匹配方式'));
    const selected = make('select');
    selected.multiple = true;
    selected.size = 3;
    selected.setAttribute('aria-label', t('匹配值，可多选'));
    function updateField(wanted = []) {
      const values = choices[field.value];
      value.hidden = Boolean(values);
      selected.hidden = !values;
      sensitive.hidden = Boolean(values);
      deep.firstElementChild.disabled = field.value !== 'All';
      for (const option of operator.options) option.disabled = Boolean(values) && !['Contains', 'NotContains'].includes(option.value);
      if (operator.selectedOptions[0]?.disabled) operator.value = operator.value.startsWith('Not') ? 'NotContains' : 'Contains';
      selected.replaceChildren();
      for (const choice of values ?? []) {
        const option = make('option', t(choice));
        option.value = choice;
        option.selected = wanted.includes(choice);
        selected.append(option);
      }
    }
    field.addEventListener('change', () => updateField());
    updateField(item.values ?? (item.value ? [item.value] : []));
    const remove = workspaceButton('×', () => {
      row.remove();
      rows.delete(row);
      add.disabled = false;
      if (!rows.size) append();
    });
    remove.setAttribute('aria-label', t('删除条件'));
    row.append(enabled, field, operator, value, selected, sensitive, deep, remove);
    list.append(row);
    rows.set(row, () => ({
      field: field.value, operator: operator.value,
      value: value.hidden ? '' : value.value,
      ...(!selected.hidden ? {values: Array.from(selected.selectedOptions, option => option.value)} : {}),
      enabled: enabled.firstElementChild.checked,
      sensitive: !sensitive.hidden && sensitive.firstElementChild.checked,
      deep: !deep.firstElementChild.disabled && deep.firstElementChild.checked,
    }));
    add.disabled = rows.size >= 32;
  }

  for (const item of conditions.items?.length ? conditions.items : [{}]) append(item);
  root.append(toolbar, list, add);
  dialog(t('自动高亮'), root, () => {
    const items = Array.from(rows.values(), read => read());
    onSave({any: combination.value === 'any', items}, colorControl.value);
  }, t('应用'));
}

function workspaceButton(name, action) {
  const control = make('button', name);
  control.type = 'button';
  control.addEventListener('click', action);
  return control;
}

function workspaceIconButton(label, icon, action) {
  const button = workspaceButton('', action);
  button.className = 'icon-button';
  bindAttribute(button, 'title', label);
  bindAttribute(button, 'aria-label', label);
  const glyph = make('i', icon);
  glyph.setAttribute('aria-hidden', 'true');
  button.append(glyph);
  return button;
}

let workspaceTabId = 0;
function workspaceTabList(label) {
  const list = make('div', '', 'view-tabs');
  list.setAttribute('role', 'tablist');
  bindAttribute(list, 'aria-label', label);
  list.addEventListener('keydown', handleViewTabKey);
  return list;
}

function selectWorkspaceTab(tab, panel, selected) {
  tab.setAttribute('aria-selected', selected);
  tab.tabIndex = selected ? 0 : -1;
  if (selected) panel.setAttribute('aria-labelledby', tab.id);
}

function workspaceTab(label, panel, action, selected = false) {
  const tab = workspaceButton(label, action);
  tab.className = 'view-tab';
  tab.id = 'workspace-tab-' + ++workspaceTabId;
  tab.setAttribute('role', 'tab');
  panel.id ||= tab.id + '-panel';
  panel.setAttribute('role', 'tabpanel');
  tab.setAttribute('aria-controls', panel.id);
  selectWorkspaceTab(tab, panel, selected);
  return tab;
}

function workspaceTable(names) {
  const table = make('table', '', 'workspace-table');
  const header = table.createTHead().insertRow();
  for (const name of names) {
    const cell = make('th', name);
    cell.scope = 'col';
    header.append(cell);
  }
  return [table, table.createTBody()];
}

function loadWorkspaceCatalog(view, offset) {
  view.offset = offset;
  view.previous.disabled = view.next.disabled = true;
  view.state.textContent = t('正在读取…');
  send({type: 'catalog', kind: view.kind, offset});
}

function workspaceCatalog(kind) {
  const view = workspaceCatalogs.get(kind);
  if (view?.target.isConnected) return view;
}

function renderWorkspaceCatalog(kind, target, title = workspaceCatalogNames[kind], category = '') {
  const state = make('span', '', 'muted');
  const view = {kind, target, state, category, offset: 0, editor: make('section', '', 'workspace-catalog-editor')};
  const previous = workspaceButton(t('上一页'), () => loadWorkspaceCatalog(view, Math.max(0, view.offset - 200)));
  const next = workspaceButton(t('下一页'), () => loadWorkspaceCatalog(view, view.offset + 200));
  const toolbar = make('header', '', 'workspace-toolbar');
  toolbar.append(make('h2', title), workspaceButton(t('刷新'), () => loadWorkspaceCatalog(view, view.offset)), state);
  if (kind === 'collections') {
    const create = workspaceButton(t('新建集合'), () => collections.create());
    create.classList.add('collection-create-fallback');
    toolbar.append(create);
  }
  if (kind === 'environments') toolbar.append(workspaceButton(t('新建环境'), () => editWorkspaceCatalog(view, null)));
  if (kind === 'rules') {
    const categories = selectOptions([['', t('全部')], ['rewrite', t('重写')], ['breakpoint', t('断点')], ['script', t('脚本')]], category);
    categories.setAttribute('aria-label', t('规则类型'));
    categories.addEventListener('change', () => { view.category = categories.value; drawWorkspaceCatalog(view); });
    toolbar.append(categories);
  }
  const [table, body] = workspaceTable([t('名称'), t('目录'), t('详情'), t('状态')]);
  const footer = make('footer', '', 'workspace-toolbar');
  footer.append(previous, next);
  target.replaceChildren(toolbar, table, footer, view.editor);
  if (kind === 'collections') {
    view.savedApi = make('section');
    toolbar.after(view.savedApi);
    collections.renderSavedApi(view);
  }
  Object.assign(view, {previous, next, body});
  workspaceCatalogs.set(kind, view);
  loadWorkspaceCatalog(view, 0);
}

function inspectWorkspaceCatalog(view, id) {
  if (view.saving) return;
  view.editId = id;
  view.form = null;
  view.editor.replaceChildren(make('p', t('正在读取…'), 'muted'));
  requestWorkspaceCatalog(view, {type: 'catalog_detail', kind: view.kind, id});
}

function requestWorkspaceCatalog(view, action) {
  if (view.tabKey) {
    action.request = ++workspaceDocumentRequest;
    workspaceDocumentRequests.set(action.request, view);
  }
  send(action);
}

function drawWorkspaceCatalog(view) {
  view.body.replaceChildren();
  for (const item of view.items ?? []) {
    if (view.category && !item.categories?.includes(view.category)) continue;
    const row = view.body.insertRow();
    if (view.kind === 'library') row.insertCell().textContent = item.name || item.id;
    else {
      const label = item.name || item.id;
      const name = view.kind === 'collections' ? collections.folderButton(label, item.id)
        : workspaceButton(label, () => inspectWorkspaceCatalog(view, item.id));
      name.className = 'workspace-row-name';
      row.insertCell().append(name);
    }
    const active = view.kind === 'rules' ? (item.active ? t('已启用') : t('已停用')) : (item.active ? t('当前') : '');
    const description = item.categories?.length ? item.categories.map(category => workspaceToolNames[category]).join('、') : item.description;
    for (const value of [item.group, description, active]) row.insertCell().textContent = value;
  }
}

function editWorkspaceCatalog(view, original, parentId = '') {
  if (view.saving) return;
  view.editId = original?.id ?? null;
  const form = make('fieldset', '', 'workspace-editor');
  view.form = form;
  const name = networkInput(form, t('名称'), original?.name);
  name.required = true;
  name.maxLength = 512;
  const parent = view.kind === 'collections' && !original ? networkInput(form, t('父集合'), parentId,
    Object.fromEntries([['', t('无')], ...collections.folders().map(folder => [folder.id, folder.id])])) : null;
  const readCollection = view.kind === 'collections' ? collectionSettingsFields(form, original?.settings ?? {}) : null;
  const enabled = view.kind === 'rules' ? networkInput(form, t('启用规则'), original?.enabled, 'checkbox') : null;
  const readRuleDefinition = enabled ? ruleDefinitionFields(form, original) : null;
  const environment = view.kind === 'environments';
  const variables = new Map();
  const readVariables = () => [...variables.values()].map(read => read()).filter(item => item.name || item.value || item.id);
  if (environment) {
    const fixed = original?.id === 'global';
    form.classList.add('environment-sheet');
    form.addEventListener('keydown', event => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat && !event.isComposing) view.save();
      }
    });
    name.readOnly = fixed;
    name.parentElement.remove();
    name.placeholder = t('环境名称');
    name.setAttribute('aria-label', t('环境名称'));
    const header = make('header', '', 'workspace-toolbar');
    const list = make('div', '', 'workspace-environment-variables');
    const save = workspaceIconButton(t('保存 (') + shortcutLabel('S') + ')', '\ue161', () => view.save());
    const update = () => {
      view.target.dataset.dirty = String(!original || name.value !== original.name ||
        JSON.stringify(readVariables()) !== baseline);
      save.disabled = view.target.dataset.dirty !== 'true';
      drawWorkbenchTabs();
    };
    function appendVariable(variable = {}) {
      const row = make('div', '', 'workspace-environment-variable');
      const enabled = networkInput(row, t('启用'), variable.enabled ?? true, 'checkbox');
      const key = networkInput(row, t('名称'), variable.name);
      const value = networkInput(row, t('值'), variable.value);
      for (const [field, title] of [[enabled, t('启用')], [key, t('名称')], [value, t('值')]]) {
        field.setAttribute('aria-label', title);
        field.placeholder = title + ' ' + (variables.size + 1);
      }
      const remove = workspaceIconButton(t('删除变量'), '\ue872', () => {
        variables.delete(row);
        row.remove();
        if (!list.children.length) appendVariable();
        form.dispatchEvent(new Event('input', {bubbles: true}));
      });
      row.replaceChildren(enabled, key, value, remove);
      variables.set(row, () => ({id: variable.id, name: key.value, value: value.value, enabled: enabled.checked}));
      list.append(row);
      row.addEventListener('input', () => {
        if (row === list.lastElementChild && (key.value || value.value)) appendVariable();
      });
      return key;
    }
    const clear = () => {
      list.replaceChildren();
      variables.clear();
      appendVariable().focus();
      form.dispatchEvent(new Event('input', {bubbles: true}));
    };
    const more = workspaceIconButton(t('更多'), '\ue5d3', event => ruleTreeMenu(view, event, [
      [t('重置'), () => editWorkspaceCatalog(view, original), false, '\ue5d5'],
      [t('清除'), clear, false, '\ue16c'], null,
      [t('删除'), () => collections.remove(original.name, 'remove_environment', original.id), fixed || !original, '\ue872'],
    ]));
    more.setAttribute('aria-haspopup', 'menu');
    header.append(name, save, more);
    const tools = make('div', '', 'workspace-toolbar');
    tools.append(make('span', t('变量')), workspaceIconButton(t('添加变量'), '\ue145', () => appendVariable().focus()),
      workspaceIconButton(t('清除变量'), '\ue872', clear));
    form.append(header, tools, list);
    for (const item of original?.variables ?? []) appendVariable(item);
    appendVariable();
    const baseline = JSON.stringify(readVariables());
    form.addEventListener('input', update);
    update();
  }
  if (original?.requests?.length) {
    const [table, body] = workspaceTable([t('已保存请求'), t('方法'), 'URL']);
    for (const request of original.requests) {
      const row = body.insertRow();
      row.insertCell().append(collections.requestItem(request, false));
      for (const value of [request.method, request.url]) row.insertCell().textContent = value ?? '';
    }
    form.append(table);
  }
  const error = make('p', '', 'workspace-error');
  error.setAttribute('role', 'alert');
  view.editError = error;
  const actions = make('footer', '', 'workspace-toolbar');
  view.save = () => {
    if (view.saving) return;
    const invalid = form.querySelector('input:invalid');
    if (invalid) { invalid.reportValidity(); return; }
    const entry = {name: name.value};
    if (parent) entry.parent = parent.value.trim();
    if (readCollection) entry.settings = readCollection();
    if (enabled) Object.assign(entry, {enabled: enabled.checked}, readRuleDefinition());
    if (environment) entry.variables = readVariables();
    view.saving = form.disabled = true;
    error.textContent = '';
    const expected = enabled ? original.revision : original ? {...original} : undefined;
    if (expected && !enabled) delete expected.requests;
    if (view.tabKey) pinWorkbenchTab(view.tabKey);
    requestWorkspaceCatalog(view, {type: 'save_catalog_item', kind: view.kind, id: original?.id, entry, expected});
  };
  if (environment) {
    form.append(error);
    view.editor.replaceChildren(form);
    if (!original) name.focus();
    return;
  }
  actions.append(workspaceButton(t('保存'), view.save), workspaceButton(t('取消'), () => {
    if (view.tabKey) {
      if (original) inspectWorkspaceCatalog(view, original.id);
      else closeWorkbenchTab(view.tabKey);
      return;
    }
    view.editId = null;
    view.form = null;
    view.editor.replaceChildren();
  }));
  form.append(error, actions);
  view.editor.replaceChildren(make('h3', original ? t('编辑') : t('新建')), form);
  if (!view.tabKey || selectedTab() === view.tabKey) name.focus();
}

function collectionSettingsFields(form, settings) {
  const description = ruleArea(form, t('集合说明'), settings.description ?? '', 4);
  const headers = ruleArea(form, t('公共 HTTP 请求头（每行 名称: 值）'), settings.headers ?? '', 3);
  const parameters = ruleArea(form, t('公共 HTTP 查询参数（每行 名称=值）'), settings.parameters ?? '', 3);
  const readAuth = collectionAuthorizationFields(form, settings);
  return () => ({...settings, description: description.value, headers: headers.value, parameters: parameters.value, ...readAuth()});
}

function collectionAuthorizationFields(form, settings) {
  const auth = networkInput(form, () => t('公共 HTTP 授权'), settings.authorizationType ?? 'Inherit',
    {Inherit: () => t('继承父集合'), '无': () => t('无'), Basic: 'Basic', Bearer: 'Bearer', Digest: 'Digest', 'API Key': 'API Key'});
  const user = networkInput(form, () => t('用户名'), settings.authorizationUser);
  const secret = networkInput(form, () => t('密码或令牌'), settings.authorizationSecret, 'password');
  const location = networkInput(form, () => t('添加到'), settings.authorizationLocation ?? 'header', {header: () => t('请求头'), query: () => t('查询参数')});
  function updateAuth() {
    const apiKey = auth.value === 'API Key';
    user.parentElement.hidden = !apiKey && !['Basic', 'Digest'].includes(auth.value);
    user.parentElement.firstChild.textContent = apiKey ? t('API Key 名称') : t('用户名');
    secret.parentElement.hidden = ['无', 'Inherit'].includes(auth.value);
    location.parentElement.hidden = !apiKey;
  }
  auth.addEventListener('change', updateAuth);
  updateAuth();
  return () => ({
    authorizationType: auth.value, authorizationUser: user.parentElement.hidden ? '' : user.value,
    authorizationSecret: secret.parentElement.hidden ? '' : secret.value,
    authorizationLocation: location.parentElement.hidden ? '' : location.value});
}

function ruleDefinitionFields(form, rule) {
  const match = rule.match ?? {};
  const url = networkInput(form, t('匹配 URL'), match.url);
  const method = networkInput(form, t('匹配方法'), match.method);
  const exclusions = networkInput(form, t('排除 URL（每行一项）'), match.exclude, 'lines');
  url.required = true;
  const actions = [
    ['request', t('请求动作')], ['response', t('响应动作')], ['mock', t('模拟响应')],
  ].map(([key, name]) => {
    const label = make('label', `${name}（JSON）`);
    const field = make('textarea');
    field.value = rule[key] ?? '';
    field.placeholder = t('留空时清除');
    field.spellcheck = false;
    label.append(field);
    form.append(label);
    return [key, field];
  });

  return () => {
    const next = {};
    if (url.value !== match.url || method.value !== match.method || exclusions.value !== (match.exclude ?? []).join('\n')) {
      next.match = {
        ...match,
        url: url.value,
        method: method.value,
        exclude: exclusions.value.split('\n').map(line => line.trim()).filter(Boolean),
      };
    }
    for (const [key, field] of actions) {
      if (field.value !== (rule[key] ?? '')) next[key] = field.value;
    }
    return next;
  };
}

function renderWorkspace(name, target = byId('workspace-page')) {
  if (name === 'rules') return renderRules(target);
  renderWorkspaceCatalog(name, target);
}

function loadNetworkTool(view) {
  delete view.conditionDraft;
  view.waiting = true;
  renderNetworkTool(view);
  send({type: 'tool_settings', kind: view.kind});
}

function patchNetworkTool(view, settings) {
  const expected = Object.fromEntries(Object.keys(settings).map(key => [key, view.settings[key] ?? null]));
  view.waiting = view.saving = true;
  renderNetworkTool(view);
  send({type: 'save_tool_settings', kind: view.kind, settings, expected});
}

function networkInput(parent, label, value, kind = 'text') {
  const control = typeof kind === 'object'
    ? selectOptions(Object.entries(kind), value)
    : make(kind === 'lines' ? 'textarea' : 'input');
  if (control.tagName === 'INPUT') control.type = kind;
  if (kind === 'checkbox') control.checked = Boolean(value);
  else if (kind === 'lines') control.value = (value ?? []).join('\n');
  else if (typeof kind === 'string') control.value = value ?? '';
  if (kind === 'password') control.autocomplete = 'off';
  if (kind === 'number') { control.min = 1; control.max = 65535; control.required = true; }
  const field = make('label', label);
  field.append(control);
  parent.append(field);
  return control;
}

function networkId() {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('');
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join('-');
}

function cancelNetworkEditor(view) {
  if (view.waiting) return;
  if (view.editor.dirty && !view.editor.confirmDiscard) view.editor.confirmDiscard = true;
  else if (!view.editor.confirmDiscard) view.editor = null;
  renderNetworkTool(view);
}

function guardNetworkDialog(event) {
  const view = activeNetworkTool;
  if (!view?.root.isConnected || !view.editor) return;
  if (event.type === 'submit' && event.submitter?.value !== 'cancel') return;
  if (event.type === 'keydown') {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 's') {
      event.preventDefault();
      if (!view.waiting && !view.editor.confirmDiscard) view.editor.save.click();
    }
    return;
  }
  event.preventDefault();
  cancelNetworkEditor(view);
}

function captureNetworkDraft(kind, capture) {
  if (!capture) return {};
  const url = new URL(capture.url);
  const name = `${workspaceToolNames[kind]} ${url.host}`;
  if (kind === 'mirror') return {name, host: url.host};
  if (capture.method === 'CONNECT') return {name, layer: 'l4', matchers: [{type: 'domain', pattern: url.hostname, ports: url.port}]};
  const type = url.protocol.startsWith('ws') || capture.protocol === 'WebSocket' ? 'websocket' : 'http';
  return {name, matchers: [{type, pattern: capture.url, method: capture.method ?? '*'}]};
}

function editNetworkProfile(view, entry, capture) {
  const schema = networkSections[view.kind];
  const draft = entry ?? {id: networkId(), name: t`新建${workspaceToolNames[view.kind]}`, ...schema.defaults, ...captureNetworkDraft(view.kind, capture)};
  const form = make('fieldset', '', 'workspace-editor');
  const fields = [['name', t('名称')], ...schema.fields].map(([key, label, kind]) => [key, kind, networkInput(form, label, draft[key], kind)]);
  const field = key => fields.find(([name]) => name === key)[2];
  if (view.kind === 'upstream_tls') {
    field('origin').required = true;
    field('origin').placeholder = 'https://example.com:8443';
    form.append(make('p', t('按 HTTPS 源的域名和端口匹配。客户端证书与未加密私钥须成对填写。服务端 CA 可单独配置，作为系统信任的补充。'), 'muted'));
  }
  if (view.kind === 'mirror') {
    field('host').required = field('target').required = true;
    field('host').placeholder = '*.example.com:8080';
    field('target').placeholder = 'localhost:3000';
    form.append(make('p', t('原始地址支持 * 和 ?。省略原始端口时匹配 HTTP 80 或 HTTPS 443，省略镜像端口时沿用请求端口。'), 'muted'));
    const options = make('details', '', 'workspace-mirror-options');
    options.append(make('summary', t('Host 与 TLS 设置')));
    for (const [key, label] of [['hostPolicy', t('Host 头部')], ['sniPolicy', 'SNI'], ['cnPolicy', t('证书 CN')]]) {
      fields.push([key, mirrorPolicies, networkInput(options, label, draft[key], mirrorPolicies)]);
    }
    form.append(options);
  }
  const matchers = [];
  if (view.kind === 'gateway') {
    const layer = field('layer');
    const mode = field('mode');
    const blockRequest = Array.from(mode.options).find(option => option.value === 'blockRequest');
    const showBlocked = field('showBlocked');
    const list = make('div', '', 'workspace-matchers');
    list.append(make('strong', t('匹配任一条件')));
    const matcherToolbar = make('div', '', 'workspace-toolbar');
    const type = networkInput(matcherToolbar, t('条件类型'), 'domain', gatewayTypes);
    const l4Modes = ['allow', 'bypass', 'blockRequest'];
    const l4Types = ['domain', 'ip'];
    function updateLayer() {
      const l4 = layer.value === 'l4';
      for (const option of mode.options) option.disabled = l4 && !l4Modes.includes(option.value);
      if (mode.selectedOptions[0]?.disabled) mode.value = 'allow';
      blockRequest.textContent = l4 ? t('屏蔽') : gatewayModes.blockRequest;
      showBlocked.parentElement.hidden = !mode.value.startsWith('block');
      for (const {element, kind} of matchers) {
        element.classList.toggle('workspace-matcher-invalid', l4 && !l4Types.includes(kind));
      }
      for (const option of type.options) option.disabled = l4 && !l4Types.includes(option.value);
      if (type.selectedOptions[0]?.disabled) type.value = 'domain';
    }
    function addMatcher(matcher) {
      const kind = matcher.type;
      const element = make('div', '', 'workspace-matcher');
      const heading = make('div', '', 'workspace-toolbar');
      const remove = workspaceButton(t('移除'), () => {
        view.editor.dirty = true;
        element.remove();
      });
      remove.setAttribute('aria-label', t`移除${gatewayTypes[kind]}条件`);
      heading.append(make('strong', gatewayTypes[kind]), remove);
      element.append(heading);
      const pattern = networkInput(element, ['http', 'websocket'].includes(kind) ? t('匹配 URL') : gatewayTypes[kind], matcher.pattern);
      pattern.required = true;
      pattern.placeholder = {domain: '*.example.com', ip: '192.0.2.0/24', http: 'https://example.com/*', websocket: 'wss://example.com/*'}[kind];
      const ports = networkInput(element, t('端口范围（可选）'), matcher.ports);
      ports.placeholder = '80, 443, 8000-8099';
      const method = kind === 'http' ? networkInput(element, t('请求方法'), matcher.method ?? '*') : null;
      if (method) method.placeholder = '*';
      list.append(element);
      matchers.push({element, kind, pattern, ports, method});
      updateLayer();
      return pattern;
    }
    if (draft.patterns?.length) {
      fields.push(['patterns', 'lines', networkInput(form, t('已有通配规则（每行一项）'), draft.patterns, 'lines')]);
    }
    for (const matcher of draft.matchers ?? []) addMatcher(matcher);
    matcherToolbar.append(workspaceButton(t('添加条件'), () => {
      view.editor.dirty = true;
      addMatcher({type: type.value}).focus();
    }));
    form.append(list, matcherToolbar);
    layer.addEventListener('change', updateLayer);
    mode.addEventListener('change', updateLayer);
    updateLayer();
  }
  const error = make('p', '', 'workspace-error');
  error.setAttribute('role', 'alert');
  const actions = make('footer', '', 'workspace-toolbar');
  const save = workspaceButton(t('保存配置'), () => {
    const value = {...draft};
    for (const [key, kind, field] of fields) {
      if (!field.reportValidity()) return;
      if (kind === 'checkbox') value[key] = field.checked;
      else if (kind === 'number') value[key] = Number(field.value);
      else if (kind === 'lines') value[key] = field.value.split('\n').map(line => line.trim()).filter(Boolean);
      else if (['username', 'password', 'folder'].includes(key) && field.value === '') delete value[key];
      else value[key] = kind === 'password' ? field.value : field.value.trim();
    }
    if (!value.name.trim()) { error.textContent = t('请输入配置名称'); return; }
    if (view.kind === 'gateway') {
      if (form.querySelector('.workspace-matcher-invalid')) {
        error.textContent = t('网络层仅支持域名和 IP 条件，请移除标记的条件。');
        return;
      }
      value.matchers = [];
      for (const {element, kind, pattern, ports, method} of matchers) {
        if (!form.contains(element)) continue;
        if (!pattern.reportValidity()) return;
        value.matchers.push({type: kind, pattern: pattern.value.trim(), ports: ports.value.trim(), method: method?.value.trim() || '*'});
      }
      if (!value.matchers.length && !value.patterns?.length && (!entry || entry.matchers?.length || entry.patterns?.length)) {
        error.textContent = t('请至少添加一个匹配条件。');
        return;
      }
    }
    const entries = [...(view.settings[schema.list] ?? [])];
    const index = entries.findIndex(profile => profile.id === value.id);
    if (entry && (index < 0 || JSON.stringify(entries[index]) !== JSON.stringify(entry))) {
      error.textContent = t('此配置已被修改或删除。请保留草稿，再打开当前配置。');
      return;
    }
    if (index < 0) entries.push(value);
    else entries[index] = value;
    patchNetworkTool(view, {[schema.list]: entries});
  });
  actions.append(save, workspaceButton(t('取消'), () => cancelNetworkEditor(view)),
    workspaceButton(t('刷新配置列表'), () => loadNetworkTool(view)));
  form.append(error, actions);
  view.editor = {form, error, save, dirty: Boolean(capture)};
  form.addEventListener('input', () => { view.editor.dirty = true; });
  renderNetworkTool(view);
}

function networkSummary(entry) {
  if (entry.origin) return entry.origin;
  if (entry.target && entry.listenHost) return `${entry.listenHost}:${entry.port} → ${entry.target}`;
  if (entry.target) return `${entry.host} → ${entry.target}`;
  if (entry.host) return `${entry.host}:${entry.port}`;
  return [...(entry.patterns ?? []), ...(entry.matchers ?? []).map(matcher => matcher.pattern)].join(', ');
}

function renderNetworkProfiles(view, target) {
  const schema = networkSections[view.kind];
  const stored = view.settings;
  const entries = stored[schema.list] ?? [];
  const options = make('div', '', 'workspace-toolbar workspace-network-options');
  const toggle = networkInput(options, view.kind === 'ssl' ? t('SSL 代理') : t`启用${workspaceToolNames[view.kind]}`, schema.enabled ? stored[schema.enabled] : status?.intercept_tls, 'checkbox');
  toggle.addEventListener('change', () => {
    if (schema.enabled) patchNetworkTool(view, {[schema.enabled]: toggle.checked});
    else { send({type: 'tls', enabled: toggle.checked}); loadNetworkTool(view); }
  });
  if (view.kind === 'ssl') {
    const ignore = networkInput(options, t('忽略服务器证书错误'), stored.ignoreServerCertificateErrors, 'checkbox');
    ignore.disabled = !toggle.checked;
    ignore.addEventListener('change', () => patchNetworkTool(view, {ignoreServerCertificateErrors: ignore.checked}));
    options.append(make('p', t('允许证书过期、域名不匹配或证书不受信任的连接，可能无法确认服务器身份。'), 'muted'));
  }
  if (schema.active) {
    const active = networkInput(options, t('当前配置'), stored[schema.active] ?? '', Object.fromEntries([['', t('默认配置')], ...entries.map(entry => [entry.id, entry.name])]));
    active.addEventListener('change', () => patchNetworkTool(view, {[schema.active]: active.value || null}));
  }
  const search = make('input');
  search.type = 'search';
  search.setAttribute('aria-label', t('搜索配置名称或地址'));
  search.placeholder = t('搜索配置名称或地址');
  search.value = view.search ?? '';
  const ruleList = ['mirror', 'gateway'].includes(view.kind);
  if (ruleList) {
    for (const [label, importing] of [[t('导入规则'), true], [t('导出规则'), false]]) {
      options.append(workspaceButton(label, () => {
        view.waiting = true;
        renderNetworkTool(view);
        ruleRequest({type: 'transfer_network_rules', feature: view.kind, import: importing}, (data, error) => {
          if (!view.root.isConnected || !view.root.closest('dialog')?.open) return;
          view.waiting = false;
          view.error = error;
          if (data?.count !== undefined) {
            report(t`已导入 ${data.count} 条规则，导入的规则已停用`);
            loadNetworkTool(view);
            return;
          }
          if (data?.name) report(t`已导出 ${data.name}`);
          renderNetworkTool(view);
        });
      }));
    }
  }
  const columns = view.kind === 'mirror' ? [t('原始地址'), t('镜像地址')] :
    view.kind === 'gateway' ? [t('匹配条件'), t('控制层 / 行为')] :
    view.kind === 'upstream_tls' ? [t('HTTPS 源'), t('证书用途')] : [t('地址或匹配条件'), t('模式')];
  const [table, body] = workspaceTable([schema.active ? t('当前') : t('启用'), t('名称'), ...(ruleList ? [t('分组')] : []), ...columns]);
  const actions = make('footer', '', 'workspace-toolbar');
  const replace = (list, extra = {}) => patchNetworkTool(view, {[schema.list]: list, ...extra});
  const menu = make('div', '', 'network-row-menu');
  menu.hidden = true;
  function commands() {
    const selected = entries.findIndex(entry => entry.id === view.selected);
    const entry = entries[selected];
    const shift = (distance) => {
      const list = [...entries];
      [list[selected], list[selected + distance]] = [list[selected + distance], list[selected]];
      replace(list);
    };
    const copy = () => {
      const duplicate = {...entry, id: networkId(), name: t`${entry.name} 副本`};
      if (!schema.active) duplicate.enabled = false;
      const list = [...entries];
      list.splice(selected + 1, 0, duplicate);
      replace(list);
    };
    const remove = () => {
      view.deleting = entry;
      renderNetworkTool(view);
    };
    return [
      [ruleList ? t('新建规则') : t('新建配置'), () => editNetworkProfile(view), false], [t('编辑'), () => editNetworkProfile(view, entry), !entry],
      [t('复制'), copy, !entry], [t('上移'), () => shift(-1), selected <= 0],
      [t('下移'), () => shift(1), !entry || selected === entries.length - 1], [t('删除'), remove, !entry],
    ];
  }
  function renderActions() {
    actions.replaceChildren(...commands().map(([label, run, disabled]) => {
      const control = workspaceButton(label, run);
      control.disabled = view.waiting || disabled;
      return control;
    }));
  }
  function select(row, profile) {
    body.querySelector('.workspace-row-selected')?.classList.remove('workspace-row-selected');
    view.selected = profile.id;
    row.classList.add('workspace-row-selected');
    renderActions();
  }
  function openMenu(x, y) {
    menu.replaceChildren();
    for (const [label, run, disabled] of commands().slice(ruleList ? 0 : 1)) {
      const button = workspaceButton(label, () => { menu.hidden = true; run(); });
      button.disabled = disabled;
      menu.append(button);
    }
    menu.hidden = false;
    menu.style.left = Math.max(4, Math.min(x, window.innerWidth - menu.offsetWidth - 4)) + 'px';
    menu.style.top = Math.max(4, Math.min(y, window.innerHeight - menu.offsetHeight - 4)) + 'px';
    menu.firstElementChild.focus();
  }
  function renderRows() {
    const query = search.value.toLowerCase();
    body.replaceChildren();
    for (const profile of entries) {
      const summary = networkSummary(profile);
      if (!`${profile.name} ${profile.folder ?? ''} ${summary}`.toLowerCase().includes(query)) continue;
      const row = body.insertRow();
      row.classList.toggle('workspace-row-selected', profile.id === view.selected);
      row.addEventListener('click', event => {
        if (view.waiting || event.target === control || profile.id === view.selected) return;
        select(row, profile);
      });
      const control = make('input');
      control.setAttribute('aria-label', profile.name);
      control.type = schema.active ? 'radio' : 'checkbox';
      control.name = `network-profile-${view.kind}`;
      control.checked = schema.active ? stored[schema.active] === profile.id : profile.enabled !== false;
      control.disabled = view.waiting;
      control.addEventListener('change', () => {
        if (schema.active) patchNetworkTool(view, {[schema.active]: profile.id});
        else replace(entries.map(item => item.id === profile.id ? {...item, enabled: control.checked} : item));
      });
      row.insertCell().append(control);
      const title = workspaceButton(profile.name, () => select(row, profile));
      title.className = 'workspace-row-name';
      title.disabled = view.waiting;
      row.insertCell().append(title);
      if (ruleList) row.insertCell().textContent = profile.folder ?? '';
      row.insertCell().textContent = view.kind === 'mirror' ? profile.host : summary;
      row.insertCell().textContent = view.kind === 'mirror' ? profile.target : view.kind === 'gateway'
        ? `${profile.layer.toUpperCase()} · ${profile.layer === 'l4' && profile.mode === 'blockRequest' ? t('屏蔽') : gatewayModes[profile.mode]}`
        : view.kind === 'upstream_tls'
          ? [profile.clientCertificate && t('客户端身份'), profile.serverCa && t('服务端 CA')].filter(Boolean).join(' · ')
          : networkModes[profile.mode] ?? '';
      row.addEventListener('dblclick', () => { if (!view.waiting) editNetworkProfile(view, profile); });
      row.addEventListener('contextmenu', event => {
        if (view.waiting) return;
        event.preventDefault();
        select(row, profile);
        const rect = title.getBoundingClientRect();
        openMenu(event.clientX || rect.left, event.clientY || rect.bottom);
      });
    }
  }
  search.addEventListener('input', () => { view.search = search.value; renderRows(); });
  renderRows();
  renderActions();
  const controls = make('fieldset', '', 'workspace-network-fields');
  controls.disabled = view.waiting;
  controls.append(options, search, table, actions, menu);
  target.append(controls);
  menu.addEventListener('focusout', event => {
    if (!menu.contains(event.relatedTarget)) menu.hidden = true;
  });
  menu.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      event.stopPropagation();
      event.preventDefault();
      menu.hidden = true;
      search.focus();
    }
  });
  if (view.deleting) {
    const pending = view.deleting;
    const confirmation = make('div', '', 'workspace-toolbar');
    confirmation.append(make('p', t`确定删除「${pending.name}」？`), workspaceButton(t('取消'), () => { view.deleting = null; renderNetworkTool(view); }), workspaceButton(t('删除配置'), () => {
      view.deleting = null;
      const extra = schema.active && stored[schema.active] === pending.id ? {[schema.active]: null} : {};
      replace(entries.filter(item => item.id !== pending.id), extra);
    }));
    target.append(confirmation);
  }
}

function renderNetworkCondition(view, section) {
  const settings = view.conditionDraft ?? view.settings.networkCondition;
  const fields = make('fieldset', '', 'workspace-editor');
  fields.disabled = view.waiting;
  const enabled = networkInput(fields, t('启用网络环境'), settings.enabled, 'checkbox');
  const pattern = networkInput(fields, t('域名或 IP（可带端口）'), settings.pattern);
  pattern.required = true;
  pattern.spellcheck = false;
  pattern.placeholder = '*.example.com:443';
  const preset = networkInput(fields, t('预设'), settings.preset, {
    offline: t('离线'), weak: t('弱网'), slower: t('较慢'), faster: t('较快'),
    '2g': '2G', '3g': '3G', '4g': '4G', '5g': '5G', wifi: 'Wi-Fi',
  });
  const save = workspaceButton(t('应用'), () => {
    if (!pattern.value.trim()) {
      pattern.value = '';
      pattern.reportValidity();
      return;
    }
    view.conditionDraft = {enabled: enabled.checked, pattern: pattern.value.trim(), preset: preset.value};
    patchNetworkTool(view, {networkCondition: view.conditionDraft});
  });
  pattern.addEventListener('keydown', event => {
    if (event.key === 'Enter') { event.preventDefault(); save.click(); }
  });
  const actions = make('footer', '', 'workspace-toolbar');
  actions.append(save);
  fields.append(make('p', t('可用 * 匹配任意字符，? 匹配单个字符。输入 * 即匹配全部域名。'), 'muted'),
    make('p', t('对经过代理的新请求或新建隧道生效。带宽采用预设范围的中值，丢包以 TCP 重传延迟模拟。'), 'muted'),
    actions);
  section.append(fields);
}

function renderReportServer(view, section) {
  const settings = view.settings.reportServer;
  const fields = make('fieldset', '', 'workspace-editor');
  fields.disabled = view.waiting;
  const enabled = networkInput(fields, t('启用报告服务器'), settings.enabled, 'checkbox');
  const endpoint = networkInput(fields, t('上报地址'), settings.endpoint, 'url');
  endpoint.placeholder = 'https://reports.example.com/har';
  const host = networkInput(fields, t('捕获域名或通配符'), settings.hostPattern);
  host.placeholder = '*.example.com';
  const bodies = networkInput(fields, t('包含完整请求和响应正文'), settings.includeBodies, 'checkbox');
  const submit = () => {
    endpoint.required = host.required = enabled.checked;
    if (![endpoint, host].every(input => input.reportValidity())) return;
    patchNetworkTool(view, {reportServer: {
      enabled: enabled.checked, endpoint: endpoint.value.trim(), hostPattern: host.value.trim(), includeBodies: bodies.checked,
    }});
  };
  fields.append(make('p', t('启用后，新捕获且已归档的匹配请求会以 HAR 发送到指定地址。报告包含请求 URL、头部和 Cookie。无痕抓包不会发送。'), 'muted'));
  fields.append(workspaceButton(t('应用'), submit));
  section.append(fields);
}

function renderNetworkTool(view) {
  const root = view.root;
  root.replaceChildren();
  const section = make('section', '', 'workspace-tool-section');
  const toolbar = make('header', '', 'workspace-toolbar');
  const refresh = workspaceButton(t('刷新配置'), () => loadNetworkTool(view));
  refresh.disabled = view.waiting;
  toolbar.append(make('h3', workspaceToolNames[view.kind]), refresh);
  if (view.waiting) toolbar.append(make('span', t('正在读取…'), 'muted'));
  section.append(toolbar);
  if (view.error && !view.editor) section.append(make('p', view.error, 'workspace-error'));
  if (view.editor) {
    view.editor.form.disabled = view.waiting || view.editor.confirmDiscard;
    view.editor.error.textContent = view.error ?? '';
    section.append(view.editor.form);
    if (view.editor.confirmDiscard) {
      const confirm = make('div', '', 'workspace-toolbar');
      confirm.append(make('p', t('放弃未保存的修改？')),
        workspaceButton(t('继续编辑'), () => { view.editor.confirmDiscard = false; renderNetworkTool(view); }),
        workspaceButton(t('放弃修改'), () => { view.editor = null; renderNetworkTool(view); }));
      section.append(confirm);
    }
  } else if (view.settings) {
    if (view.kind === 'network_condition') renderNetworkCondition(view, section);
    else if (view.kind === 'report_server') renderReportServer(view, section);
    else renderNetworkProfiles(view, section);
  }
  const nav = make('nav', '', 'workspace-network-nav');
  nav.setAttribute('aria-label', t('网络配置'));
  for (const key of [...Object.keys(networkSections), 'network_condition', 'report_server']) {
    const control = workspaceButton(workspaceToolNames[key], () => openTool(key));
    if (key === view.kind) control.setAttribute('aria-current', 'page');
    control.disabled = Boolean(view.editor || view.deleting || view.waiting);
    nav.append(control);
  }
  root.append(nav, section);
}

function openAccessTokens(back) {
  const root = make('div', '', 'workspace-token-list');
  const view = {root, waiting: true, tokens: [], back};
  activeAccessTokens = view;
  dialog(t('管理访问令牌'), root);
  root.append(make('p', t('正在读取…'), 'muted'));
  send({type: 'access_tokens'});
}

function renderAccessTokens(view) {
  const root = view.root;
  root.replaceChildren();
  if (view.error) {
    const error = make('p', view.error, 'workspace-error');
    error.setAttribute('role', 'alert');
    root.append(error);
  }
  if (view.editor) {
    view.editor.control.disabled = view.waiting;
    root.append(view.editor.control);
    return;
  }
  const entries = make('div', '', 'workspace-token-entries');
  if (!view.tokens.length) entries.append(make('p', t('暂无访问令牌'), 'muted'));
  for (const token of view.tokens) {
    const row = make('section', '', 'workspace-token-row');
    const metadata = make('div');
    metadata.append(make('strong', token.name), make('code', token.masked), make('span', token.last_used_at ? t`最近访问  ${token.last_used_at}` : t('无访问记录'), 'muted'));
    const rename = workspaceButton(t('重命名'), () => editAccessToken(view, token, false));
    const copy = workspaceButton(t('复制'), () => {
      view.copyPending = true;
      view.waiting = true;
      view.error = '';
      renderAccessTokens(view);
      send({type: 'copy_access_token', id: token.id});
    });
    const revoke = workspaceButton(t('删除'), () => editAccessToken(view, token, true));
    rename.disabled = copy.disabled = revoke.disabled = view.waiting;
    row.append(metadata, rename, copy, revoke);
    entries.append(row);
  }
  const create = workspaceButton(t('新建令牌'), () => editAccessToken(view, null, false));
  create.disabled = view.waiting;
  const actions = make('footer', '', 'workspace-toolbar');
  actions.append(create);
  if (view.back) actions.append(workspaceButton(t('返回'), () => view.back(view.created)));
  root.append(entries, actions);
}

function editAccessToken(view, token, revoke) {
  const control = make('fieldset', '', 'workspace-editor');
  control.append(make('strong', revoke ? t('删除访问令牌') : token ? t('重命名访问令牌') : t('新建访问令牌')));
  const input = revoke ? null : networkInput(control, t('令牌名称'), token?.name);
  if (input) input.required = true;
  if (revoke) control.append(make('p', t`删除「${token.name}」后，使用它的客户端将立即失去访问权限。`));
  const submit = workspaceButton(revoke ? t('删除') : t('完成'), () => {
    const name = input?.value.trim();
    if (input && (!name || [...name].length > 100 || /\p{Cc}/u.test(name))) {
      view.error = t('令牌名称必须为 1 到 100 个字符，且不能包含控制字符');
      renderAccessTokens(view);
      input.focus();
      return;
    }
    view.waiting = true;
    view.error = '';
    renderAccessTokens(view);
    if (revoke) send({type: 'revoke_access_token', id: token.id});
    else if (token) send({type: 'rename_access_token', id: token.id, name});
    else send({type: 'create_access_token', name});
  });
  const actions = make('footer', '', 'workspace-toolbar');
  actions.append(workspaceButton(t('取消'), () => { view.editor = null; view.error = ''; renderAccessTokens(view); }), submit);
  control.append(actions);
  view.editor = {control, creating: !token};
  view.error = '';
  renderAccessTokens(view);
  input?.focus();
}

function openTool(kind, title, capture) {
  title ||= workspaceToolNames[kind] ?? workspaceCatalogNames[kind] ?? t('调试工具');
  if (kind === 'tokens') return openAccessTokens();
  if (kind === 'mcp') return mcp.open();
  if (kind === 'proxy_terminal') return openProxyTerminal();
  if (kind === 'codec') return openCodec();
  if (['network_condition', 'report_server'].includes(kind) || networkSections[kind]) {
    const root = make('div', '', 'workspace-network');
    const view = {kind, root, capture};
    activeNetworkTool = view;
    dialog(capture ? t`添加${workspaceToolNames[kind]}规则` : t('网络配置'), root);
    for (const event of ['submit', 'cancel', 'keydown']) byId('shell-dialog').addEventListener(event, guardNetworkDialog);
    loadNetworkTool(view);
    return;
  }
  if (kind === 'certificate') return certificates.open();
  if (kind === 'export-ca') return certificates.open('exports');
  if (kind === 'new-request') return records.open();
  if (kind === 'new-raw') return records.open({raw: true});
  if (kind === 'import-har') return send({type: 'import_har'});
  if (kind === 'import-rules') return openRuleTransfer();
  if (kind === 'export-rules' || kind === 'export-values') return exportRules(kind === 'export-values');
  if (kind === 'breakpoint-queue') return openBreakpointQueue();
  if (kind === 'rule-workspace') return openRulesTab();
  if (kind in ruleFeatures) return openRulesTab(kind === 'breakpoint' ? {category: kind} : {part: 'files'});
  if (kind === 'bookmarks' || kind === 'library') {
    const root = make('div', '', 'workspace-dialog-list');
    dialog(title, root);
    renderWorkspaceCatalog(kind === 'bookmarks' || kind === 'library' ? 'library' : 'rules', root, title, ['rewrite', 'breakpoint', 'script'].includes(kind) ? kind : '');
    return;
  }
  dialog(title, make('p', t('请在完整工作台中打开此功能。'), 'muted'));
}

function openProxyTerminal() {
  if (!status?.port) return report(t('代理尚未启动'), true);
  const view = make('div', '', 'workspace-editor');
  const shell = networkInput(view, 'Shell', 'posix', {posix: 'Bash / Zsh', powershell: 'PowerShell'});
  const command = networkInput(view, t('命令'), [], 'lines');
  command.readOnly = true;
  function render() {
    const proxy = 'http://127.0.0.1:' + status.port;
    const entries = [['http_proxy', proxy], ['https_proxy', proxy],
      ['CURL_CA_BUNDLE', status.ca_path], ['REQUESTS_CA_BUNDLE', status.ca_path], ['NODE_EXTRA_CA_CERTS', status.ca_path]];
    const windows = shell.value === 'powershell';
    command.value = entries.map(([name, value]) => windows
      ? "$env:" + name + " = '" + String(value).replaceAll("'", "''") + "'"
      : "export " + name + "='" + String(value).replaceAll("'", "'\"'\"'") + "'").join('\n');
  }
  shell.addEventListener('change', render);
  render();
  view.append(make('p', t('在专用终端运行。关闭该终端即可清除这些环境变量。'), 'muted'),
    workspaceButton(t('打开代理终端'), () => send({type: 'proxy_terminal', port: status.port})),
    workspaceButton(t('复制命令'), () => copyText(command.value)));
  dialog(t('代理终端'), view);
}

function openCodec() {
  const view = make('div', '', 'workspace-editor');
  const mode = networkInput(view, t('操作'), 'json', {
    json: t('JSON 格式化'), urlEncode: t('URL 编码'), urlDecode: t('URL 解码'),
    base64Encode: t('Base64 编码'), base64Decode: t('Base64 解码'),
    hexEncode: t('Hex 编码'), hexDecode: t('Hex 解码'),
  });
  const input = networkInput(view, t('输入'), [], 'lines');
  const output = networkInput(view, t('结果'), [], 'lines');
  output.readOnly = true;
  const error = make('p', '', 'workspace-error');
  error.setAttribute('role', 'alert');
  const encode = value => new TextEncoder().encode(value);
  const decode = value => new TextDecoder('utf-8', {fatal: true}).decode(value);
  function decodeHex(value) {
    const hex = value.replace(/\s/g, '');
    if (!/^(?:[a-f0-9]{2})*$/i.test(hex)) throw new Error(t('Hex 需要成对的十六进制数字'));
    return decode(Uint8Array.from(hex.match(/../g) ?? [], pair => Number.parseInt(pair, 16)));
  }
  const operations = {
    json: formatExactJson, urlEncode: encodeURIComponent, urlDecode: decodeURIComponent,
    base64Encode: value => btoa(Array.from(encode(value), byte => String.fromCharCode(byte)).join('')),
    base64Decode: value => decode(Uint8Array.from(atob(value), char => char.charCodeAt(0))),
    hexEncode: value => Array.from(encode(value), byte => byte.toString(16).padStart(2, '0')).join(' '),
    hexDecode: decodeHex,
  };
  view.append(error, workspaceButton(t('运行'), () => {
    output.value = '';
    error.textContent = '';
    try { output.value = operations[mode.value](input.value); }
    catch (reason) { error.textContent = reason.message; }
  }), workspaceButton(t('复制结果'), () => copyText(output.value)));
  dialog(t('编码与格式化'), view);
}

function receiveWorkspace(message) {
  if (receiveRules(message)) return;
  if (message.type === 'catalog') {
    const view = workspaceCatalog(message.kind);
    if (!view) return;
    const {items, error, has_more: hasMore} = message;
    view.state.textContent = error ?? (items.length ? `${view.offset + 1}–${view.offset + items.length}` : t('暂无记录'));
    view.state.classList.toggle('workspace-error', Boolean(error));
    view.previous.disabled = view.offset === 0;
    view.next.disabled = !hasMore;
    view.items = items;
    drawWorkspaceCatalog(view);
  } else if (message.type === 'catalog_detail') {
    if (message.request != null) {
      const view = workspaceDocumentRequests.get(message.request);
      workspaceDocumentRequests.delete(message.request);
      if (message.saved && !message.error) collections.refresh();
      if (!view?.target.isConnected) return;
      if (message.saved) {
        view.saving = false;
        view.form.disabled = false;
        if (message.error) {
          view.editError.textContent = message.error;
          return;
        }
        saveEnvironmentDocument(view, message.entry);
        report(t('环境变量已保存'));
      }
      if (message.error) view.editor.replaceChildren(make('p', message.error, 'workspace-error'));
      else editWorkspaceCatalog(view, message.entry);
      return;
    }
    const view = workspaceCatalog(message.kind);
    if (!view) return;
    if (message.saved && view.saving) {
      view.saving = false;
      view.form.disabled = false;
      if (message.error) {
        view.editError.textContent = message.error;
      } else {
        view.form = null;
        view.editId = null;
        view.editor.replaceChildren();
        loadWorkspaceCatalog(view, view.offset);
        if (['collections', 'environments'].includes(view.kind)) collections.refresh();
      }
    } else if (!message.saved && view.editId === message.id) {
      if (message.error) view.editor.replaceChildren(make('p', message.error, 'workspace-error'));
      else editWorkspaceCatalog(view, message.entry);
    }
  } else if (message.type === 'tool_settings') {
    const view = activeNetworkTool;
    if (!view || view.kind !== message.kind || !view.root.isConnected) return;
    view.waiting = false;
    view.error = message.error;
    if (!message.error) {
      if (view.saving) view.editor = null;
      delete view.conditionDraft;
      view.settings = message.settings;
    }
    view.saving = false;
    if (!message.error && view.capture) {
      const capture = view.capture;
      view.capture = null;
      editNetworkProfile(view, null, capture);
      return;
    }
    renderNetworkTool(view);
  } else if (message.type === 'access_tokens' || message.type === 'access_token_copy') {
    const view = activeAccessTokens;
    if (!view || !view.root.isConnected || !byId('shell-dialog').open) return;
    if (message.type === 'access_token_copy' && !view.copyPending) return;
    view.waiting = false;
    view.error = message.error;
    if (message.type === 'access_tokens' && !message.error) {
      if (view.editor?.creating) {
        view.created = message.tokens.find(token => !view.tokens.some(previous => previous.id === token.id))?.id;
      }
      view.editor = null;
      view.tokens = message.tokens;
    }
    if (message.type === 'access_token_copy') {
      view.copyPending = false;
      if (message.token && !message.error) copyText(message.token);
    }
    renderAccessTokens(view);
  }
}
