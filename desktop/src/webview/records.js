function initializeRecords({send, dialog, openTab}) {
  let nextRequest = 0;
  let editor;

  function element(tag, text) {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    return node;
  }

  const drafts = new Map();
  const requests = new Map();
  const workspaces = new Map();
  const types = {http: 'HTTP', rawHTTP: 'HTTP 报文', websocket: 'WebSocket', grpc: 'gRPC', protobuf: 'Protobuf'};
  let preferences = {};
  let loaded = false;
  let preparing = false;
  let nextMethodsList = 0;

  function prepare(reload = false) {
    if (loaded && !reload || preparing) return;
    preparing = true;
    requestWorkspace(null, {type: 'composer_state'}, (data, error) => {
      preparing = false;
      if (error) return;
      loaded = true;
      preferences = data;
      for (const draft of data.requests ?? []) {
        if (!drafts.has(draft.id) && types[draft.kind]) store(draft);
      }
      renderWorkbenchTabs();
    });
  }

  function store(draft, extra = {}) {
    const state = {draft, notice: '', response: null, events: [], ...extra};
    drafts.set(draft.id, state);
    return state;
  }

  function open({raw = false, row = null, saved = null, collectionId = null, kind = 'http'} = {}) {
    if (raw || kind === 'raw') kind = 'rawHTTP';
    if (saved) kind = saved.kind ?? kind;
    const existing = collectionId && [...drafts.values()].find(state => state.draft.collectionEntryID === collectionId);
    if (existing) { activate(existing); return existing.draft.id; }
    const draft = {
      id: networkId(), name: row ? (row.method + ' ' + row.url) : '未命名',
      kind, url: row?.url ?? '', method: row?.method || 'GET',
      protocolVersion: ['HTTP/2', 'HTTP/3'].includes(row?.protocol?.replace(/\.0$/, '')) ? row.protocol.replace(/\.0$/, '') : 'HTTP/1.1',
      headers: '', authorizationType: '无', authorizationUser: '', authorizationSecret: '', authorizationLocation: 'header',
      bodyMode: '文本', body: kind === 'rawHTTP' ? 'GET / HTTP/1.1\r\nUser-Agent: recho/0.1.0\r\n\r\n' : kind === 'grpc' ? '{}' : '',
      bodyFields: [], bodyMIME: '', bodyFile: '', scriptEnabled: false, scriptLanguage: 'python',
      pythonScript: 'def onRequest(context, request):\n    return request\n\ndef onResponse(context, response):\n    return response\n',
      beforeScript: '', afterScript: '', timeout: 30, verifyTLS: true, autoSaveHistory: true,
      followRedirects: !row && !saved, useCookies: !row && !saved,
      ...saved,
    };
    if (saved) draft.id = networkId();
    if (collectionId) draft.collectionEntryID = collectionId;
    const state = store(draft, {volatile: Boolean(row?.incognito)});
    if (row && kind === 'http') {
      state.loading = ++nextRequest;
      requests.set(state.loading, state);
      state.notice = '正在读取请求';
      send({type: 'load_request', request: state.loading, id: row.id});
    }
    activate(state);
    if (!row) persist(state);
    return draft.id;
  }

  function activate(state) {
    byId('shell-dialog').close();
    if (openTab) {
      openTab(state.draft.id);
    } else {
      if (editor !== state && editor) flush(editor);
      if (page !== 'collections') navigate('capture', true);
      editor = state;
      drawComposer(state);
      renderWorkbenchTabs();
    }
    refreshPreferences();
  }

  function refreshPreferences() {
    requestWorkspace(null, {type: 'composer_state'}, (data, error) => {
      if (error) return;
      Object.assign(preferences, {folders: data.folders, collection_folders: data.collection_folders, environments: data.environments, environment: data.environment});
      drawEnvironments();
    });
  }

  function entries() {
    return Array.from(drafts.values(), ({draft}) => ({id: draft.id, title: draft.name || '未命名', kind: draft.kind}));
  }

  function mount(id, target) {
    const state = drafts.get(id);
    if (!state) return false;
    if (!state.panel) drawComposer(state, target);
    else if (state.panel.parentElement !== target) target.replaceChildren(state.panel);
    return true;
  }

  function unmount(nextPanel) {
    if (!editor || editor.panel === nextPanel) return;
    editor.controls?.disposeSplit?.();
    editor.responseView?.disposeTree?.();
    editor.panel.remove();
    delete editor.panel;
    delete editor.controls;
    editor = null;
  }

  function persist(state) {
    if (state.volatile || state.loading) return;
    clearTimeout(state.saveTimer);
    state.saveTimer = setTimeout(() => flush(state), 250);
  }

  function flush(state, retry = false) {
    if (state.volatile || (!state.saveTimer && !(retry && state.saveError))) {
      return state.pendingSave ?? Promise.resolve();
    }
    clearTimeout(state.saveTimer);
    state.saveTimer = null;
    const previous = state.pendingSave ?? Promise.resolve();
    const saving = previous.catch(() => {}).then(() => {
      if (!drafts.has(state.draft.id) || state.volatile) return;
      return new Promise((resolve, reject) => {
        requestWorkspace(null, {type: 'put_draft', draft: state.draft}, (_, error) => {
          if (error) reject(new Error(error));
          else resolve();
        });
      });
    });
    state.pendingSave = saving;
    function settle(error) {
      if (state.pendingSave !== saving) return;
      state.pendingSave = null;
      state.saveError = error;
      if (error) report(error.message, true);
    }
    saving.then(() => settle(null), settle);
    return saving;
  }

  async function flushPending() {
    await Promise.all([...drafts.values()].map(state => flush(state, true)));
    while ([...drafts.values()].some(state => state.saveTimer || state.pendingSave)) {
      await Promise.all([...drafts.values()].map(state => flush(state)));
    }
  }

  function closeDraft(state) {
    if (!state?.dirty) { removeDraft(state); return; }
    const choice = make('div', '', 'workspace-toolbar');
    choice.append(workspaceButton('保存 API', () => saveApi(state, true)), workspaceButton('不保存', () => {
      byId('shell-dialog').close();
      removeDraft(state);
    }));
    dialog('保存对「' + state.draft.name + '」的更改？', choice);
  }

  function removeDraft(state) {
    if (!state) return;
    clearTimeout(state.saveTimer);
    clearTimeout(state.grpcTimer);
    state.controls?.disposeSplit?.();
    state.responseView?.disposeTree?.();
    if (state.socket) socket(state, {type: 'disconnect'});
    if (state.grpc) grpcCall(state, 'cancel');
    if (state.sending) cancelRequest(state);
    drafts.delete(state.draft.id);
    if (!state.volatile) requestWorkspace(null, {type: 'close_draft', id: state.draft.id}, (_, error) => {
      if (error) report(error, true);
    });
    if (openTab) {
      state.panel?.remove();
      delete state.panel;
      delete state.controls;
    } else if (editor === state) {
      unmount();
      const next = [...drafts.values()].at(-1);
      if (next) activate(next);
      else navigate(page, true);
    }
    renderWorkbenchTabs();
  }

  function closeActive() {
    if (!editor?.panel?.isConnected || byId('workspace-page').hidden) return false;
    closeDraft(editor);
    return true;
  }

  function close(id) {
    const state = drafts.get(id);
    if (!state) return false;
    closeDraft(state);
    return true;
  }

  function collectionChanged(id, name, previousName) {
    for (const state of drafts.values()) {
      if (state.draft.collectionEntryID !== id) continue;
      if (name === undefined) {
        delete state.draft.collectionEntryID;
        state.folder = undefined;
      } else if (state.draft.name === previousName) {
        state.draft.name = name;
        if (state.controls?.name) state.controls.name.value = name;
      }
    }
    renderWorkbenchTabs();
  }

  function saveActive() {
    if (!editor?.panel?.isConnected || byId('workspace-page').hidden) return false;
    saveApi(editor);
    return true;
  }

  function save(id) {
    const state = drafts.get(id);
    if (!state) return false;
    saveApi(state);
    return true;
  }

  function saveApi(state, close = false, newCopy = false) {
    if (state.draft.kind === 'protobuf') {
      saveSpecification(state);
      return;
    }
    const panel = make('fieldset', '', 'workspace-editor');
    const name = networkInput(panel, '名称', state.draft.name);
    name.required = true;
    const originalFolder = preferences.collection_folders?.[state.draft.collectionEntryID];
    const folders = networkInput(panel, '保存至', state.folder || originalFolder || preferences.folders?.[0], Object.fromEntries((preferences.folders ?? ['我的集合']).map(folder => [folder, folder])));
    const status = make('p', '', 'workspace-error');
    const save = workspaceButton('保存', () => {
      if (!name.reportValidity()) return;
      panel.disabled = true;
      clearTimeout(state.saveTimer);
      state.saveTimer = null;
      requestWorkspace(panel, {type: 'save_api', draft: state.draft, folder: folders.value, name: name.value, new_copy: newCopy}, (data, error) => {
        panel.disabled = false;
        status.textContent = error ?? '';
        if (error) return;
        state.draft = data.draft;
        state.folder = data.folder;
        state.volatile = false;
        state.dirty = false;
        byId('shell-dialog').close();
        if (close) removeDraft(state);
        else if (state.panel) drawComposer(state);
        renderWorkbenchTabs();
        collections.refresh();
        report('API 已保存');
      });
    });
    panel.append(save, status);
    dialog(newCopy ? '另存 API' : '保存 API', panel);
  }

  function importText(text, state) {
    requestWorkspace(null, {type: 'parse_request', text}, (data, error) => {
      if (error) { report(error, true); return; }
      if (state) {
        if (drafts.get(state.draft.id) !== state) return;
        const original = state.draft;
        state.draft = {...data.draft, id: original.id};
        if (original.collectionEntryID) state.draft.collectionEntryID = original.collectionEntryID;
        state.dirty = true;
        if (state.panel) drawComposer(state);
        renderWorkbenchTabs();
        persist(state);
      } else open({saved: data.draft});
    });
  }

  function openRequestImport(state) {
    const panel = make('fieldset', '', 'workspace-editor');
    const input = ruleArea(panel, 'cURL 命令或 Recho 请求 JSON', '', 8);
    dialog('导入请求', panel, () => {
      if (!input.value.trim()) return false;
      importText(input.value, state);
    }, '导入');
  }

  function bound(state, parent, label, key, kind = 'text') {
    const current = state.draft[key];
    const control = kind === 'lines' ? ruleArea(parent, label, current ?? '', 8) : networkInput(parent, label, current, kind);
    control.addEventListener('input', () => {
      if (kind === 'number' && !Number.isFinite(control.valueAsNumber)) return;
      state.draft[key] = kind === 'checkbox' ? control.checked : kind === 'number' ? control.valueAsNumber : control.value;
      if (key === 'body' && state.draft.bodyIncomplete) {
        state.draft.bodyIncomplete = false;
        state.notice = '';
        refreshComposerStatus(state);
      }
      state.dirty = true;
      persist(state);
      if (key === 'name') renderWorkbenchTabs();
    });
    return control;
  }

  function drawEnvironment(select) {
    select.replaceChildren(...[['', '无环境'], ...(preferences.environments ?? []).map(env => [env.id, env.name])].map(([value, label]) => {
      const option = make('option', label);
      option.value = value;
      return option;
    }));
    select.value = preferences.environment ?? '';
  }

  function drawEnvironments() {
    for (const state of drafts.values()) {
      if (state.controls?.environment) drawEnvironment(state.controls.environment);
    }
  }

  function drawComposer(state, target = state.panel?.parentElement) {
    const {draft} = state;
    if (drafts.get(draft.id) !== state) return;
    state.controls?.disposeSplit?.();
    const root = make('section', '', 'composer-workspace workspace-editor');
    const toolbar = make('header', '', 'workspace-toolbar');
    state.panel = root;
    const controls = state.controls = {};
    controls.name = bound(state, toolbar, '请求名称', 'name');
    const environment = controls.environment = networkInput(toolbar, '环境', '', {'': '无环境'});
    drawEnvironment(environment);
    environment.addEventListener('change', () => requestWorkspace(null, {type: 'select_environment', id: environment.value}, (data, error) => {
      if (error) report(error, true);
      else preferences.environment = data.environment;
      drawEnvironments();
    }));
    toolbar.append(workspaceButton('管理环境', () => navigate('environments')), workspaceButton('保存 API', () => saveApi(state)));
    const actions = make('details', '', 'composer-action-menu');
    actions.append(make('summary', '请求操作'));
    const actionItems = make('div', '', 'menu-items');
    actionItems.append(workspaceButton('复制请求 JSON', () => copyText(JSON.stringify(draft, null, 2))),
      workspaceButton('导入请求', () => openRequestImport(state)), workspaceButton('另存 API', () => saveApi(state, false, true)));
    if (draft.kind === 'http') actionItems.append(workspaceButton('复制为 cURL', () =>
      requestWorkspace(null, {type: 'copy_curl', draft}, (data, error) => {
        if (error) report(error, true);
        else copyText(data.text);
      })));
    actions.append(actionItems);
    toolbar.append(actions);
    root.append(toolbar);

    const status = controls.status = make('p', '', 'composer-status');
    status.setAttribute('role', 'status');
    const results = draft.kind !== 'protobuf' ? controls.results = make('section', '', 'composer-results') : null;
    if (draft.kind === 'websocket' || draft.kind === 'grpc') drawProtocol(state, root);
    else if (draft.kind === 'protobuf') {
      bound(state, root, 'Protobuf 规范', 'body', 'lines').rows = 16;
    } else {
      drawHttp(state, root, results);
    }

    root.append(status);
    if (results) drawResponse(state);
    if (results && draft.kind !== 'http') root.append(results);
    refreshComposerStatus(state);
    if (!openTab && editor === state) showWorkbenchPanel(root);
    else target?.replaceChildren(root);
  }

  function drawHttp(state, root, results) {
    const urlbar = make('div', '', 'workspace-toolbar composer-urlbar');
    const raw = state.draft.kind === 'rawHTTP';
    const httpMethods = make('datalist');
    if (!raw) {
      const method = bound(state, urlbar, '方法', 'method');
      httpMethods.id = 'composer-methods-' + ++nextMethodsList;
      for (const name of ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS', 'CONNECT', 'TRACE']) {
        const option = make('option');
        option.value = name;
        httpMethods.append(option);
      }
      method.setAttribute('list', httpMethods.id);
      method.parentElement.classList.add('composer-method');
    }
    const url = state.controls.url = bound(state, urlbar, raw ? '服务器 URL' : '请求 URL', 'url');
    url.placeholder = 'https://example.com/';
    const sendButton = state.controls.send = workspaceButton('发送', () => transmit(state));
    sendButton.classList.add('button-primary');
    const cancel = state.controls.cancel = workspaceButton('取消发送', () => cancelRequest(state));
    url.addEventListener('keydown', event => { if (event.key === 'Enter' && !event.isComposing) transmit(state); });
    if (!raw) {
      url.addEventListener('paste', event => {
        if (importUrlCurl(state, event.clipboardData?.getData('text/plain') ?? '')) event.preventDefault();
      });
      url.addEventListener('input', () => {
        state.curlImport = null;
        delete state.draft.queryFields;
        updateComposerCounts(state);
        refreshComposerStatus(state);
      });
    }
    urlbar.append(sendButton, cancel);
    root.append(urlbar);
    if (raw) {
      bound(state, root, 'HTTP/1.1 报文', 'body', 'lines').rows = 12;
      drawHttpSettings(state, root, true);
      drawScripts(state, root);
      return;
    }
    root.classList.add('composer-http');
    root.append(httpMethods);
    const split = make('div', '', 'composer-split');
    const request = make('section', '', 'composer-request');
    request.id = `composer-request-${state.draft.id}`;
    const divider = make('div', '', 'pane-divider composer-divider');
    const handle = make('div', '', 'pane-resize');
    handle.setAttribute('role', 'separator');
    handle.setAttribute('aria-label', '调整请求和响应区域大小');
    handle.setAttribute('aria-controls', request.id);
    handle.setAttribute('aria-valuemin', 28);
    handle.setAttribute('aria-valuemax', 72);
    handle.tabIndex = 0;
    divider.append(handle);
    split.append(request, divider, results);
    root.append(split);
    const stacked = () => getComputedStyle(split).getPropertyValue('--composer-stacked').trim() === '1';
    const updateOrientation = () => {
      const orientation = stacked() ? 'horizontal' : 'vertical';
      if (handle.getAttribute('aria-orientation') !== orientation) handle.setAttribute('aria-orientation', orientation);
    };
    const observer = new ResizeObserver(updateOrientation);
    observer.observe(request);
    state.controls.disposeSplit = () => observer.disconnect();
    const position = value => {
      split.style.setProperty('--composer-request-share', `${value}%`);
      handle.setAttribute('aria-valuenow', Math.round(value));
    };
    position(state.requestShare ?? 50);
    handle.addEventListener('focus', () => position(state.requestShare ?? 50));
    let total;
    resizeWith(handle, () => {
      const vertical = stacked();
      total = vertical ? split.clientHeight : split.clientWidth;
      return request.getBoundingClientRect()[vertical ? 'height' : 'width'];
    }, size => {
      if (!total) return;
      state.requestShare = Math.min(72, Math.max(28, size / total * 100));
      position(state.requestShare);
      return total * state.requestShare / 100;
    }, 1, () => stacked() ? 'y' : 'x');
    handle.addEventListener('dblclick', () => position(state.requestShare = 50));

    const choice = workspaceTabList('请求编辑器');
    const panel = make('div', '', 'workspace-editor composer-request-content');
    const tabs = {'参数': drawParameters, '请求体': drawBody, '请求头': drawHeaders, '脚本': drawScripts,
      '授权': drawAuthorization, '文档': (state, panel) => bound(state, panel, '请求说明', 'description', 'lines'),
      '设置': drawHttpSettings};
    state.controls.requestTabs = {};
    function display(name) {
      state.draft.editorTab = name;
      for (const [key, tab] of Object.entries(state.controls.requestTabs)) selectWorkspaceTab(tab, panel, key === name);
      panel.replaceChildren();
      tabs[name](state, panel);
      panel.scrollTop = 0;
      persist(state);
    }
    for (const name of Object.keys(tabs)) {
      const tab = state.controls.requestTabs[name] = workspaceTab(name, panel, () => display(name));
      choice.append(tab);
    }
    request.append(choice, panel);
    updateComposerCounts(state);
    display(tabs[state.draft.editorTab] ? state.draft.editorTab : '参数');
  }

  function importUrlCurl(state, text) {
    if (!/^\s*curl(?:\.exe)?(?:\s|$)/.test(text)) return false;
    if (state.loading) return true;
    const pending = state.curlImport = {};
    refreshComposerStatus(state);
    requestWorkspace(null, {type: 'parse_curl', text}, (fields, error) => {
      if (!drafts.has(state.draft.id) || state.curlImport !== pending) return;
      state.curlImport = null;
      refreshComposerStatus(state);
      if (error) { report(error, true); return; }
      Object.assign(state.draft, fields);
      delete state.draft.queryFields;
      delete state.draft.headerFields;
      state.dirty = true;
      if (state.panel) {
        const focused = document.activeElement === state.controls.url;
        drawComposer(state);
        if (focused) state.controls.url.focus();
      }
      persist(state);
    });
    return true;
  }

  function queryString(url) {
    const base = url.split('#', 1)[0];
    const start = base.indexOf('?');
    return start < 0 ? '' : base.slice(start + 1);
  }

  function updateComposerCounts(state) {
    const tabs = state.controls.requestTabs;
    if (!tabs) return;
    for (const [label, count] of [
      ['参数', queryString(state.draft.url).split('&').filter(Boolean).length],
      ['请求头', detailHeaderFields(state.draft.headers ?? '').length],
    ]) {
      tabs[label].replaceChildren(label);
      if (count) tabs[label].append(make('span', ` (${count})`, 'composer-tab-count'));
    }
  }

  function serializeFields(entries, separator, format) {
    return entries.filter(entry => entry.enabled !== false && (entry.name || entry.value || entry.raw)).map(entry =>
      entry.raw && entry.originalName === entry.name && entry.originalValue === entry.value ? entry.raw : format(entry),
    ).join(separator);
  }

  function editableFields(panel, label, entries, update) {
    const [table, rows] = workspaceTable(['启用', '名称', '值', '']);
    table.classList.add('composer-fields');
    table.setAttribute('aria-label', label);
    const add = workspaceButton(`添加${label}`, () => {
      const entry = {name: '', value: '', enabled: true};
      entries.push(entry);
      update(entries);
      appendRow(entry).focus();
    });
    function appendRow(entry) {
      const row = rows.insertRow();
      const enabled = make('input');
      const name = make('input');
      const value = make('input');
      enabled.type = 'checkbox';
      enabled.checked = entry.enabled !== false;
      name.value = entry.name;
      value.value = entry.value;
      for (const [field, accessibleName] of [[enabled, `启用${label}`], [name, `${label}名称`], [value, `${label}值`]]) {
        field.setAttribute('aria-label', accessibleName);
        row.insertCell().append(field);
      }
      const remove = workspaceIconButton(`删除${label}`, '\ue872', () => {
        entries.splice(entries.indexOf(entry), 1);
        const next = row.nextElementSibling ?? row.previousElementSibling;
        row.remove();
        update(entries);
        (next?.querySelector('input[type="checkbox"]') ?? add).focus();
      });
      row.insertCell().append(remove);
      row.addEventListener('input', () => {
        Object.assign(entry, {name: name.value, value: value.value, enabled: enabled.checked});
        update(entries);
      });
      return name;
    }
    function draw(next) {
      entries = next;
      rows.replaceChildren();
      for (const entry of entries) appendRow(entry);
    }
    draw(entries);
    panel.append(table, add);
    return draw;
  }

  function drawParameters(state, panel) {
    const {draft} = state;
    const url = state.controls.url;
    const parse = () => queryString(draft.url).split('&').filter(Boolean).map(raw => {
      const [name, value] = new URLSearchParams(raw).entries().next().value ?? [raw, ''];
      return {name, value, raw, originalName: name, originalValue: value, enabled: true};
    });
    const serialize = entries => serializeFields(entries, '&', entry => new URLSearchParams([[entry.name, entry.value]]).toString());
    const entries = Array.isArray(draft.queryFields) && serialize(draft.queryFields) === queryString(draft.url) ? draft.queryFields : parse();
    const draw = editableFields(panel, '参数', entries, fields => {
      const hash = draft.url.indexOf('#');
      const suffix = hash < 0 ? '' : draft.url.slice(hash);
      const query = serialize(fields);
      draft.url = draft.url.split('#', 1)[0].split('?', 1)[0] + (query ? '?' + query : '') + suffix;
      url.value = draft.url;
      draft.queryFields = fields;
      state.dirty = true;
      updateComposerCounts(state);
      persist(state);
    });
    const table = panel.firstElementChild;
    url.oninput = () => { if (table.isConnected) draw(parse()); };
  }

  function drawHeaders(state, panel) {
    const {draft} = state;
    const source = (draft.headers ?? '').split(/\r?\n/).filter(Boolean).join('\r\n');
    const serialize = entries => serializeFields(entries, '\r\n', entry => `${entry.name}: ${entry.value}`);
    const entries = Array.isArray(draft.headerFields) && serialize(draft.headerFields) === source ? draft.headerFields
      : source.split('\r\n').filter(Boolean).map(raw => {
        const [[name, value]] = detailHeaderFields(raw);
        return {name, value, raw, originalName: name, originalValue: value, enabled: true};
      });
    editableFields(panel, '请求头', entries, fields => {
      draft.headers = serialize(fields);
      draft.headerFields = fields;
      state.dirty = true;
      updateComposerCounts(state);
      persist(state);
    });
  }

  function drawBody(state, panel) {
    const type = bound(state, panel, '正文类型', 'bodyMode', {'文本': '文本', JSON: 'JSON', XML: 'XML', Base64: 'Base64', '表单 URL 编码': '表单 URL 编码', Multipart: 'Multipart', '文件': '文件'});
    const body = make('div', '', 'workspace-editor');
    panel.append(body);
    function show() {
      body.replaceChildren();
      if (['表单 URL 编码', 'Multipart'].includes(type.value)) {
        const items = state.draft.bodyFields ??= [];
        function draw() {
          body.replaceChildren();
          for (const [index, item] of items.entries()) {
            const row = make('div', '', 'workspace-toolbar');
            const enabled = networkInput(row, '启用', item.enabled !== false, 'checkbox');
            const name = networkInput(row, '名称', item.name);
            const value = networkInput(row, '值或本地文件路径', item.value);
            const kind = type.value === 'Multipart' && networkInput(row, '文件', item.isFile, 'checkbox');
            row.addEventListener('input', () => {
              Object.assign(item, {enabled: enabled.checked, name: name.value, value: value.value, isFile: !!kind?.checked});
              state.dirty = true;
              persist(state);
            });
            row.append(workspaceButton('删除', () => { items.splice(index, 1); state.dirty = true; persist(state); draw(); }));
            body.append(row);
          }
          body.append(workspaceButton('添加字段', () => { items.push({name: '', value: '', enabled: true}); draw(); }));
        }
        draw();
      } else if (type.value === '文件') {
        bound(state, body, '本地文件路径', 'bodyFile');
        bound(state, body, 'MIME 类型', 'bodyMIME');
      } else {
        bound(state, body, '请求正文', 'body', 'lines');
        const mime = bound(state, body, 'MIME 类型', 'bodyMIME');
        mime.placeholder = {JSON: 'application/json', XML: 'application/xml'}[type.value] ?? '';
      }
    }
    type.addEventListener('change', show);
    show();
  }

  function drawAuthorization(state, panel) {
    const type = bound(state, panel, '授权类型', 'authorizationType', {'无': '无', Inherit: '继承集合授权', Basic: 'Basic', Digest: 'Digest', Bearer: 'Bearer', 'API Key': 'API Key'});
    const user = bound(state, panel, '用户名', 'authorizationUser');
    const password = bound(state, panel, '密码或令牌', 'authorizationSecret', 'password');
    const location = bound(state, panel, '添加到', 'authorizationLocation', {header: '请求头', query: '查询参数'});
    function show() {
      const apiKey = type.value === 'API Key';
      user.parentElement.hidden = !['Basic', 'Digest', 'API Key'].includes(type.value);
      user.parentElement.firstChild.textContent = apiKey ? 'API Key 名称' : '用户名';
      password.parentElement.hidden = ['无', 'Inherit'].includes(type.value);
      location.parentElement.hidden = !apiKey;
    }
    type.addEventListener('change', show);
    show();
  }

  function drawScripts(state, panel) {
    const options = make('div', '', 'workspace-toolbar composer-script-options');
    bound(state, options, '启用请求脚本', 'scriptEnabled', 'checkbox');
    const language = bound(state, options, '语言', 'scriptLanguage', {python: 'Python', javascript: 'JavaScript'});
    const stages = networkInput(options, '执行阶段', state.scriptStage ?? 'beforeScript', {beforeScript: '请求前', afterScript: '响应后'});
    const script = make('div', '', 'composer-script-editor');
    const file = make('input');
    file.type = 'file';
    file.hidden = true;
    const field = () => language.value === 'javascript' ? stages.value : 'pythonScript';
    const nativeAction = type => requestWorkspace(null, {type, draft: state.draft, field: field()}, (_, error) => {
      if (error) report(error, true);
    });
    const tools = make('div', '', 'workspace-toolbar composer-script-tools');
    tools.append(
      workspaceIconButton('脚本语法帮助', '\ue887', openScriptHelp),
      workspaceIconButton('用 VS Code 打开脚本', '\ue86f', () => nativeAction('open_script_in_vscode')),
      workspaceIconButton('导入脚本文件', '\ue2c6', () => file.click()),
      workspaceIconButton('复制脚本源码', '\ue14d', () => copyText(state.draft[field()] ?? '')),
      workspaceIconButton('保存脚本文件', '\ue2c4', () => nativeAction('save_script')),
    );
    panel.append(options, tools, script, file);
    function show() {
      stages.parentElement.hidden = language.value !== 'javascript';
      script.replaceChildren();
      const labels = {pythonScript: 'Python 请求与响应脚本', beforeScript: '请求前 JavaScript', afterScript: '响应后 JavaScript'};
      const source = bound(state, script, labels[field()], field(), 'lines');
      source.spellcheck = false;
      decorateRuleSource(source, language.value);
    }
    language.addEventListener('change', show);
    stages.addEventListener('change', () => { state.scriptStage = stages.value; show(); });
    file.addEventListener('change', async () => {
      const selected = file.files[0];
      const target = field();
      file.value = '';
      if (!selected) return;
      try {
        if (selected.size > 128 * 1024) throw new Error('脚本文件超过 128 KiB');
        const source = await selected.text();
        const draft = {...state.draft, [target]: source};
        if (!fitsWebview({type: 'send_request', draft})) throw new Error('导入后请求超过 512 KiB 传输上限');
        if (!drafts.has(state.draft.id)) return;
        state.draft[target] = source;
        state.dirty = true;
        persist(state);
        show();
      } catch (error) { report(error.message, true); }
    });
    file.accept = '.py,.js,.txt';
    show();
    const actions = make('div', '', 'workspace-toolbar');
    actions.append(workspaceButton('复制分享脚本', () => requestWorkspace(null, {type: 'copy_script', draft: state.draft}, (data, error) => {
      if (error) report(error, true);
      else copyText(data.text);
    })), workspaceButton('导入分享脚本', () => openSharedScript(state)));
    panel.append(actions);
  }

  function openSharedScript(state) {
    const form = make('div', '', 'workspace-editor');
    const source = ruleArea(form, '分享内容', '');
    const summary = make('pre', '', 'rule-preview');
    const status = make('p', '', 'workspace-error');
    let fields;
    const preview = workspaceButton('预览', () => requestWorkspace(form, {
      type: 'preview_script', text: source.value, target: state.draft.name,
    }, (data, error) => {
      fields = data?.fields;
      summary.textContent = data?.summary ?? '';
      status.textContent = error ?? '';
      apply.disabled = !fields;
    }));
    const apply = workspaceButton('导入脚本', () => {
      if (!fields) return;
      Object.assign(state.draft, fields);
      state.dirty = true;
      persist(state);
      byId('shell-dialog').close();
      if (state.panel) drawComposer(state);
    });
    apply.disabled = true;
    source.addEventListener('input', () => {
      fields = null;
      apply.disabled = true;
      summary.textContent = '';
    });
    form.append(status, summary, preview, apply);
    dialog('导入分享脚本', form);
  }

  function drawHttpSettings(state, panel, raw) {
    if (raw === true) {
      bound(state, panel, '校验 TLS 证书', 'verifyTLS', 'checkbox');
      bound(state, panel, '自动归档到历史', 'autoSaveHistory', 'checkbox');
      const timeout = bound(state, panel, '超时（秒）', 'timeout', 'number');
      timeout.min = .05;
      timeout.max = 3600;
      timeout.step = .05;
    } else {
      const settings = make('section', '', 'workspace-editor composer-http-settings');
      panel.append(settings);
      const protocol = bound(state, settings, '协议', 'protocolVersion', {AUTO: '自动', 'HTTP/1.1': 'HTTP/1.1', 'HTTP/2': 'HTTP/2', 'HTTP/3': 'HTTP/3'});
      if (!protocol.value) protocol.value = 'AUTO';
      const redirects = make('fieldset', '', 'composer-redirects');
      const directions = make('div', '', 'workspace-toolbar');
      redirects.append(make('legend', '最大重定向次数'), directions);
      const buttons = Array.from({length: 11}, (_, limit) => {
        const button = workspaceButton(String(limit), () => {
          state.draft.redirectLimit = limit;
          state.dirty = true;
          for (const [value, control] of buttons.entries()) control.setAttribute('aria-pressed', value === limit);
          persist(state);
        });
        button.setAttribute('aria-pressed', limit === (state.draft.redirectLimit ?? (state.draft.followRedirects ? 10 : 0)));
        if (!limit) button.title = '不跟随重定向';
        directions.append(button);
        return button;
      });
      settings.append(redirects);
      const proxy = bound(state, settings, '上游代理', 'proxyMode', {inherit: '跟随 Recho', direct: '直连'});
      if (!proxy.value) proxy.value = 'inherit';
      const timeout = bound(state, settings, '总超时（秒）', 'requestTimeout', 'number');
      timeout.min = 0;
      timeout.max = 3600;
      timeout.step = 'any';
      timeout.value ||= 0;
      timeout.title = '0 使用代理默认值';
      const autoSave = bound(state, settings, '自动保存到历史记录', 'autoSaveHistory', 'checkbox');
      autoSave.checked = state.draft.autoSaveHistory !== false;
      bound(state, settings, '在本次运行中保存和发送 Cookie', 'useCookies', 'checkbox');
      settings.append(workspaceButton('管理当前源 Cookie', () => openCookieJar(state)));
      bound(state, settings, '添加 X-Recho-Request-ID 请求标识', 'includeRequestID', 'checkbox');
      const verify = bound(state, settings, '校验 TLS 证书', 'verifyTLS', 'checkbox');
      verify.checked = state.draft.verifyTLS !== false;
      bound(state, settings, '空查询参数省略等号', 'omitEmptyQueryEquals', 'checkbox');
    }
  }

  function openCookieJar(state) {
    const panel = make('section', '', 'workspace-editor');
    const status = make('p', '', 'muted');
    status.setAttribute('role', 'status');
    const content = make('div');
    const controls = make('div', '', 'workspace-toolbar');
    const refresh = workspaceButton('刷新', () => load());
    const clear = workspaceButton('清空此源 Cookie', () => load(true));
    let origin;
    clear.disabled = true;
    controls.append(refresh, clear);
    panel.append(status, content, controls);

    function load(remove = false) {
      refresh.disabled = clear.disabled = true;
      status.textContent = remove ? '正在清空此源 Cookie…' : '正在读取 Cookie…';
      requestWorkspace(panel, {type: 'cookie_jar', url: remove ? origin : state.draft.url, clear: remove}, (data, error) => {
        if (!panel.closest('dialog')?.open) return;
        refresh.disabled = false;
        content.replaceChildren();
        if (error) {
          status.textContent = error;
          return;
        }
        origin = data.origin;
        const cookies = data.cookies ?? [];
        status.textContent = origin + (cookies.length ? '' : ' · 暂无 Cookie');
        clear.disabled = !cookies.length;
        if (!cookies.length) return;
        const [table, rows] = workspaceTable(['名称', '值', '域名', '路径', '属性']);
        for (const cookie of cookies) {
          const row = rows.insertRow();
          row.insertCell().textContent = cookie.name;
          const value = make('details');
          value.append(make('summary', '查看值'), make('pre', cookie.value, 'composer-response-text'));
          row.insertCell().append(value);
          row.insertCell().textContent = cookie.domain ?? '';
          row.insertCell().textContent = cookie.path;
          row.insertCell().textContent = [cookie.secure && 'Secure', cookie.httpOnly && 'HttpOnly'].filter(Boolean).join(' · ');
        }
        content.append(table);
      });
    }
    dialog('当前源 Cookie', panel);
    panel.closest('dialog').addEventListener('close', () => content.replaceChildren(), {once: true});
    load();
  }

  function transmit(state) {
    if (state.sending || state.loading || state.curlImport || state.volatile || !state.draft.url.trim()) return;
    if (state.draft.kind === 'http' && importUrlCurl(state, state.draft.url)) return;
    const message = {type: 'send_request', request: ++nextRequest, draft: state.draft};
    if (!fitsWebview(message)) {
      state.notice = '请求超过 512 KiB 传输上限。HTTP 编辑器可使用文件正文。';
      state.failed = true;
      refreshComposerStatus(state);
      return;
    }
    state.sending = message.request;
    requests.set(state.sending, state);
    state.notice = '正在发送请求';
    state.response = null;
    state.progress = null;
    state.failed = false;
    refreshComposerStatus(state);
    drawResponse(state);
    send(message);
  }

  function cancelRequest(state) {
    send({type: 'cancel_request', request: state.sending});
  }

  function drawResponse(state) {
    const root = state.controls?.results;
    if (!root) return;
    const focusTab = root.contains(document.activeElement) && document.activeElement.matches('.view-tab');
    const view = state.responseView ??= {phase: 'response', query: '', bodyFormat: null, wrap: true};
    view.disposeTree?.();
    view.disposeTree = null;
    root.replaceChildren();
    const response = state.response;
    if (!response && !state.progress && !state.events.length) {
      if (state.draft.kind === 'http') {
        root.setAttribute('aria-label', '响应');
        root.append(make('p', state.sending ? '正在等待响应…' : '尚未收到响应', 'workspace-empty muted'));
      }
      return;
    }
    const header = make('div', '', 'workspace-view-header');
    const tabs = workspaceTabList('响应详情');
    const tools = view.toolbar = make('div', '', 'composer-response-tools');
    const body = view.content = make('div', '', 'detail-content composer-response-content');
    header.append(tabs);
    if (response) {
      const metrics = make('p', '', 'detail-response-metrics composer-metrics');
      metrics.setAttribute('aria-label', '响应状态');
      for (const value of [response.protocol, response.status, `${response.duration} ms`,
        response.body_bytes != null ? formatCaptureSize(response.body_bytes) : '']) {
        if (value) metrics.append(make('span', String(value)));
      }
      header.append(metrics);
    }
    const cookies = (response?.headers || '').split(/\r?\n/)
      .filter(line => /^set-cookie:/i.test(line)).map(line => line.slice(line.indexOf(':') + 1).trim());
    const times = response?.timestamps ?? [];
    const performance = response && [
      ...['请求阶段', '等待响应', '接收响应'].map((label, i) => label + '　' + detailElapsed(times[i], times[i + 1])),
      '总耗时　' + response.duration + ' ms',
    ].join('\n');
    const choices = response ? {
      '响应体': response.body, '响应头': response.headers, '测试': (response.tests ?? []).map(test => typeof test === 'string' ? test : JSON.stringify(test)).join('\n'),
      '性能': performance,
      ...(cookies.length ? {'Set-Cookie': cookies.join('\n')} : {}),
      '控制台': (response.logs ?? []).join('\n'),
      ...(state.progress ? {'事件流': state.progress.body} : {}),
    } : state.progress ? {'事件流': state.progress.body} : {'消息': state.events.join('\n\n')};
    let tab = state.draft.responseTab;
    if (!(tab in choices)) tab = Object.keys(choices)[0];
    for (const key of Object.keys(choices)) {
      const button = workspaceTab(key, body, () => {
        state.draft.responseTab = key;
        persist(state);
        drawResponse(state);
      }, tab === key);
      if (key === '响应头') {
        const count = detailHeaderFields(response.headers ?? '').length;
        if (count) button.append(make('span', ` (${count})`, 'composer-tab-count'));
      }
      tabs.append(button);
    }
    body.tabIndex = 0;
    root.append(header, tools, body);
    if (tab === '响应体') {
      if (view.response !== response) {
        const limited = response.body_truncated ?? response.truncated;
        view.response = response;
        view.result = {
          body: response.body,
          body_kind: response.body_encoding === 'base64' ? 'base64' : 'text',
          limited,
          notice: limited ? (response.downloadable === false ? '响应体不完整。' : '预览已截断，可保存完整响应体。') : '',
        };
      }
      detail.renderBodyView(view, body, view.result, {
        redraw: () => { drawResponse(state); return view.toolbar; },
        copy: copyText,
        copyLabel: view.result.limited ? '复制响应体预览' : null,
        save: () => requestWorkspace(null, {type: 'save_response', id: state.draft.id}, (_, error) => {
          if (error) report(error, true);
        }),
        saveLabel: '保存响应体',
        canSave: response.downloadable !== false,
        allowWrap: true,
      });
    } else {
      const value = choices[tab] || '';
      const fields = tab === '响应头' ? detailHeaderFields(value) : [];
      if (fields.length) {
        if (response.truncated && response.body_truncated === false) body.append(make('p', '响应头预览已截断。'));
        const [table, rows] = workspaceTable(['名称', '值']);
        for (const [name, value] of fields) {
          const row = rows.insertRow();
          row.insertCell().textContent = name;
          row.insertCell().textContent = value;
        }
        body.append(table);
      } else body.append(make('pre', value || '—', 'composer-response-text'));
      const copy = workspaceIconButton('复制', '\ue14d', () => copyText(value));
      copy.disabled = !value;
      tools.append(copy);
    }
    if (focusTab) tabs.querySelector('[aria-selected="true"]').focus({preventScroll: true});
  }

  function refreshComposerStatus(state) {
    const controls = state.controls;
    if (!controls?.status) return;
    controls.status.textContent = state.notice ?? '';
    controls.status.classList.toggle('workspace-error', Boolean(state.failed));
    if (controls.send) controls.send.disabled = !!(state.loading || state.sending || state.curlImport || state.volatile || state.draft.bodyIncomplete);
    if (controls.cancel) controls.cancel.hidden = !state.sending;
    if (controls.connect) {
      const connected = state.socket === 'connected';
      controls.connect.textContent = state.socket ? '断开' : '连接';
      controls.connect.classList.toggle('button-primary', !state.socket);
      controls.socketSend.disabled = !connected;
      controls.socketSend.classList.toggle('button-primary', connected);
    }
    if (controls.grpcStart) controls.grpcStart.disabled = !!state.grpc || !state.schema || !state.draft.grpcMethod;
    for (const control of controls.grpcStream ?? []) control.hidden = !state.grpc?.streaming;
    if (controls.grpcCancel) controls.grpcCancel.hidden = !state.grpc;
  }

  function drawProtocol(state, root) {
    const {draft, controls} = state;
    bound(state, root, draft.kind === 'grpc' ? 'gRPC 服务 URL' : 'WebSocket URL', 'url');
    bound(state, root, draft.kind === 'grpc' ? '元信息（每行一条）' : '请求头', 'headers', 'lines').rows = 4;
    const timeout = bound(state, root, '超时（秒）', 'timeout', 'number');
    timeout.min = .05;
    timeout.max = 3600;
    timeout.step = .05;
    const actions = make('div', '', 'workspace-toolbar');
    if (draft.kind === 'websocket') {
      bound(state, root, '子协议', 'subprotocols');
      const proxy = bound(state, root, '通过 HTTP 代理连接', 'websocketUseProxy', 'checkbox');
      const address = bound(state, root, 'HTTP 代理 URL', 'websocketProxyURL');
      address.placeholder = '留空时使用当前代理';
      function showProxy() { address.parentElement.hidden = !proxy.checked; }
      proxy.addEventListener('change', showProxy);
      showProxy();
      const ping = bound(state, root, 'Ping 间隔（秒）', 'pingInterval', 'number');
      ping.value ||= 30;
      ping.min = 0;
      ping.max = 3600;
      const mode = bound(state, root, '消息类型', 'websocketMode', {Text: '文本', JSON: 'JSON', XML: 'XML', Base64: 'Base64', Hex: 'Hex'});
      mode.value = draft.websocketMode || 'Text';
      bound(state, root, '消息内容', 'body', 'lines').rows = 5;
      controls.connect = workspaceButton('连接', () => {
        if (state.socket) socket(state, {type: 'disconnect'});
        else {
          state.socket = 'connecting';
          state.notice = '正在连接';
          state.events = [];
          drawResponse(state);
          refreshComposerStatus(state);
          socket(state, {type: 'connect', draft});
        }
      });
      controls.socketSend = workspaceButton('发送消息', () => socket(state, {type: 'send', draft}));
      actions.append(controls.connect, controls.socketSend);
    } else {
      bound(state, root, '校验 TLS 证书', 'verifyTLS', 'checkbox');
      bound(state, root, '入口规范文件名（可选）', 'protoRoot');
      controls.grpcMethod = networkInput(root, '调用方法', '', {'': '请选择'});
      drawGrpcMethods(state);
      controls.grpcMethod.addEventListener('change', () => {
        state.draft.grpcMethod = controls.grpcMethod.value;
        persist(state);
        refreshComposerStatus(state);
      });
      const body = bound(state, root, '请求消息 JSON', 'body', 'lines');
      root.append(workspaceButton('填入消息模板', () => {
        const method = state.schema?.services?.flatMap(service => service.methods).find(method => method.path === draft.grpcMethod);
        if (!method) return;
        body.value = JSON.stringify(method.template, null, 2);
        body.dispatchEvent(new Event('input'));
      }));
      const load = reflection => {
        draft.useReflection = reflection;
        state.schema = null;
        protocolRequest(state, {type: 'grpc_schema', draft}, data => {
          state.schema = data;
          state.notice = '服务定义已加载';
          drawGrpcMethods(state);
        });
      };
      controls.grpcStart = workspaceButton('发起调用', () => protocolRequest(state, {type: 'grpc_start', draft, descriptor: state.schema.descriptorSet}, data => {
        state.grpc = {id: data.id, streaming: data.method?.clientStreaming, after: 0};
        state.events = [];
        state.notice = '调用中';
        pollGrpc(state);
      }));
      controls.grpcStream = [workspaceButton('发送消息', () => grpcCall(state, 'send')), workspaceButton('结束请求流', () => grpcCall(state, 'finish'))];
      controls.grpcCancel = workspaceButton('取消调用', () => grpcCall(state, 'cancel'));
      controls.grpcStart.classList.add('button-primary');
      actions.append(workspaceButton('加载本地规范', () => load(false)), workspaceButton('服务反射', () => load(true)),
        controls.grpcStart, ...controls.grpcStream, controls.grpcCancel);
    }
    root.append(actions);
  }

  function drawGrpcMethods(state) {
    const select = state.controls?.grpcMethod;
    if (!select) return;
    const services = state.schema?.services ?? [];
    const options = [['', '请选择'], ...services.flatMap(service => service.methods.map(method => [method.path, method.path]))];
    select.replaceChildren(...options.map(([value, label]) => {
      const option = make('option', label);
      option.value = value;
      return option;
    }));
    select.value = state.draft.grpcMethod ?? '';
    if (!select.value) select.selectedIndex = 0;
  }

  function protocolRequest(state, action, done) {
    requestWorkspace(null, action, (data, error) => {
      state.failed = Boolean(error);
      state.notice = error ?? '';
      if (!error) done?.(data);
      refreshComposerStatus(state);
    });
  }

  function grpcCall(state, action) {
    const rpc = state.grpc;
    if (rpc) protocolRequest(state, {type: 'grpc_call', id: rpc.id, action, draft: action === 'send' ? state.draft : null}, () => {
      if (action === 'finish') rpc.streaming = false;
    });
  }

  function pollGrpc(state) {
    const rpc = state.grpc;
    if (!rpc || !drafts.has(state.draft.id)) return;
    requestWorkspace(null, {type: 'grpc_call', action: 'events', id: rpc.id, after: rpc.after}, (data, error) => {
      if (!drafts.has(state.draft.id)) return;
      if (error || data.completed) {
        state.grpc = null;
        const failedCode = (data?.code ?? 0) !== 0;
        const status = data?.events?.findLast(event => event.kind === 'status')?.value;
        state.notice = error || (failedCode ? ['gRPC ' + data.code, status?.message].filter(Boolean).join(' · ') : '调用已结束');
        state.failed = Boolean(error || failedCode);
      }
      for (const event of data?.events ?? []) appendEvent(state, event.kind, JSON.stringify(event.value, null, 2));
      rpc.after = data?.sequence ?? rpc.after;
      refreshComposerStatus(state);
      drawResponse(state);
      if (state.grpc) state.grpcTimer = setTimeout(() => pollGrpc(state), 300);
    });
  }

  function socket(state, action) {
    send({type: 'composer_socket', id: state.draft.id, action});
  }

  function appendEvent(state, label, value) {
    state.events.push(label + '\n' + value);
    if (state.events.length > 100) state.events.shift();
  }

  function saveSpecification(state) {
    requestWorkspace(null, {type: 'save_spec', id: state.draft.specificationID, name: state.draft.name, source: state.draft.body}, (data, error) => {
      if (error) { state.notice = error; state.failed = true; }
      else {
        state.draft.specificationID = data.spec.id;
        state.draft.name = data.spec.name;
        state.dirty = false;
        persist(state);
        state.notice = '规范已保存';
        state.failed = false;
        if (state.controls?.name) state.controls.name.value = state.draft.name;
        renderWorkbenchTabs();
      }
      refreshComposerStatus(state);
    });
  }

  function requestWorkspace(panel, action, callback) {
    const request = ++nextRequest;
    const command = {type: 'record_workspace', request, action};
    if (!fitsWebview(command)) {
      callback(null, '请求编辑内容超过 WebView 单次传输上限');
      return;
    }
    workspaces.set(request, {panel, callback});
    send(command);
  }
  function fitsWebview(message) {
    return new TextEncoder().encode(JSON.stringify(message)).length <= 512 * 1024;
  }
  function field(panel, labelText, input) {
    const label = element("label");
    label.append(element("span", labelText), input);
    panel.append(label);
  }

  function openProto() {
    const panel = element("div");
    panel.className = "workspace-editor";
    const select = element("select");
    const name = element("input");
    const source = element("textarea");
    source.rows = 12;
    source.spellcheck = false;
    const save = element("button", "校验并保存");
    save.type = "button";
    const status = element("p");
    status.setAttribute("role", "status");
    field(panel, "规范", select);
    field(panel, "名称", name);
    field(panel, "源码", source);
    panel.append(save, status);
    let id = null;

    function show(spec) {
      id = spec?.id ?? null;
      name.value = spec?.name ?? "service.proto";
      source.value = spec?.source ?? 'syntax = "proto3";\n';
    }

    function apply(action, callback) {
      save.disabled = true;
      select.disabled = true;
      name.readOnly = true;
      source.readOnly = true;
      status.textContent = "正在读取";
      requestWorkspace(panel, action, (data, error) => {
        save.disabled = false;
        select.disabled = false;
        name.readOnly = false;
        source.readOnly = false;
        status.textContent = error ?? "";
        if (data) callback(data);
        else select.value = id ?? "";
      });
    }

    function options(specs) {
      const fresh = element("option", "新建 Protobuf");
      fresh.value = "";
      select.replaceChildren(fresh);
      for (const spec of specs) {
        const option = element("option", spec.name);
        option.value = spec.id;
        select.append(option);
      }
      select.value = id ?? "";
    }

    select.addEventListener("change", () => {
      if (!select.value) {
        status.textContent = "";
        show(null);
      } else {
        apply({type: "read_spec", id: select.value}, ({spec}) => show(spec));
      }
    });
    save.addEventListener("click", () => {
      apply({type: "save_spec", id, name: name.value, source: source.value}, data => {
        show(data.spec);
        options(data.specs);
        status.textContent = "规范已保存";
      });
      status.textContent = "正在校验规范";
    });
    show(null);
    dialog("Protobuf 规范", panel);
    apply({type: "list_specs"}, ({specs}) => options(specs));
  }

  function openComparison(rows = []) {
    const panel = element("div");
    panel.className = "workspace-editor";
    const status = element("p");
    status.setAttribute("role", "status");
    const columns = element("div");
    columns.style.display = "grid";
    columns.style.gridTemplateColumns = "repeat(2,minmax(0,1fr))";
    columns.style.gap = "12px";
    panel.append(status, columns);

    function display({entries, pair}) {
      columns.replaceChildren();
      status.textContent = entries.length ? "" : "暂无对比记录";
      if (!entries.length) return;
      const pairIds = pair.map(item => item.id);
      for (const [index, side] of ["左侧", "右侧"].entries()) {
        const column = element("div");
        const select = element("select");
        select.setAttribute("aria-label", side);
        select.style.maxWidth = "100%";
        const item = pair[index];
        if (!item) {
          const empty = element("option", "请选择记录");
          empty.value = "";
          select.append(empty);
        }
        for (const entry of entries) {
          const option = element("option", `${entry.method} ${entry.url}`);
          option.value = entry.id;
          option.disabled = pairIds[1 - index] === entry.id;
          select.append(option);
        }
        select.value = item?.id ?? "";
        select.addEventListener("change", () => {
          const ids = [select.value, pairIds[1 - index]].filter(Boolean);
          if (index === 1) ids.reverse();
          if (ids.length === 2) load(ids, false);
        });
        field(column, side, select);
        if (item) {
          const title = element("h3", `${item.method} ${item.url}`);
          title.style.overflowWrap = "anywhere";
          column.append(title);
          for (const [label, message] of [["请求", item.request], [`响应 ${item.status || ""}`, item.response]]) {
            const content = element("pre", [message.headers, message.body].filter(Boolean).join("\n\n") || "—");
            content.style.whiteSpace = "pre-wrap";
            content.style.overflowWrap = "anywhere";
            column.append(element("h4", label), content);
            if (message.truncated) column.append(element("p", "报文不完整或已截断"));
          }
        }
        columns.append(column);
      }
    }

    function load(ids, add) {
      status.textContent = "正在读取对比报文";
      requestWorkspace(panel, {type: "comparison", ids, add}, (data, error) => {
        if (error) status.textContent = error;
        else display(data);
      });
    }

    dialog("对比池", panel);
    const ids = rows.map(row => row.id);
    load(ids, ids.length > 0);
  }

  function receive(message) {
    if (message.type === 'composer_changed') {
      const draft = message.draft;
      if (draft) {
        const existing = drafts.get(draft.id);
        const state = existing ?? store(draft);
        // shortcut: pending local edits take precedence until remote and local drafts can be merged.
        if (!state.loading && !state.saveTimer && !state.pendingSave && !state.saveError) {
          state.draft = draft;
          if (!existing || !openTab) activate(state);
          else {
            if (state.panel) drawComposer(state);
            renderWorkbenchTabs();
          }
        }
      } else {
        collections.refresh();
        refreshPreferences();
      }
      return;
    }
    if (message.type === "record_workspace") {
      const pending = workspaces.get(message.request);
      workspaces.delete(message.request);
      if (pending && (!pending.panel || pending.panel.isConnected)) pending.callback(message.data, message.error);
      return;
    }
    if (message.type === 'composer_socket') {
      const state = drafts.get(message.id);
      if (!state) return;
      if (message.event === 'connected') {
        state.socket = 'connected';
        state.notice = '已连接';
        state.failed = false;
      } else if (message.event === 'closed' || message.event === 'error') {
        if (state.socket === 'connecting' || message.event === 'closed') state.socket = null;
        state.notice = message.text;
        state.failed = message.event === 'error';
      }
      appendEvent(state, message.event, message.text);
      drawResponse(state);
      refreshComposerStatus(state);
      return;
    }
    if (message.type === 'request_progress') {
      const state = requests.get(message.request);
      if (state?.sending !== message.request) return;
      state.progress = message.progress;
      state.notice = [state.progress.status, '正在接收事件流', state.progress.truncated && '仅显示近期内容'].filter(Boolean).join(' · ');
      drawResponse(state);
      refreshComposerStatus(state);
      return;
    }
    const state = requests.get(message.request);
    requests.delete(message.request);
    if (!state || !drafts.has(state.draft.id)) return;
    if (message.type === "request_draft") {
      state.loading = null;
      const draft = message.draft;
      state.draft.headers = draft?.headers ?? '';
      state.draft.body = draft?.body ?? '';
      state.draft.bodyMode = draft?.base64 ? 'Base64' : '文本';
      state.draft.bodyIncomplete = Boolean(draft?.notice || message.error);
      state.notice = state.volatile ? '无痕草稿仅在当前会话保留，请先另存 API。' : message.error ?? draft?.notice ?? '';
      state.failed = Boolean(message.error);
      if (state.panel) drawComposer(state);
      persist(state);
    } else if (message.type === "request_result") {
      state.sending = null;
      state.response = message.response;
      const response = state.response;
      const failure = message.error || response?.error;
      state.failed = Boolean(failure);
      state.notice = failure ?? '';
      drawResponse(state);
    }
    refreshComposerStatus(state);
  }

  return {open, entries, mount, close, save, openProto, openComparison, receive, prepare,
    saveActive, closeActive, importText, flushPending, collectionChanged, unmount};
}
