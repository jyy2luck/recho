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
    editor.panel.remove();
    delete editor.panel;
    delete editor.controls;
    editor = null;
  }

  function renderTabs(root) {
    for (const state of drafts.values()) {
      const tab = make('span', '', 'composer-tab');
      const label = workspaceButton(state.draft.name || '未命名', () => activate(state));
      label.setAttribute('role', 'tab');
      label.setAttribute('aria-selected', String(editor === state && Boolean(state.panel?.isConnected) && !byId('workspace-page').hidden));
      label.title = types[state.draft.kind];
      const close = workspaceButton('×', () => closeDraft(state));
      close.setAttribute('aria-label', '关闭请求 ' + (state.draft.name || '未命名'));
      tab.append(label, close);
      root.append(tab);
    }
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

    if (draft.kind === 'websocket' || draft.kind === 'grpc') drawProtocol(state, root);
    else if (draft.kind === 'protobuf') {
      bound(state, root, 'Protobuf 规范', 'body', 'lines').rows = 16;
    } else {
      drawHttp(state, root);
    }

    const status = controls.status = make('p', '', 'composer-status');
    status.setAttribute('role', 'status');
    root.append(status);
    if (draft.kind !== 'protobuf') {
      const results = controls.results = make('section', '', 'composer-results');
      root.append(results);
      drawResponse(state);
    }
    refreshComposerStatus(state);
    if (!openTab && editor === state) showWorkbenchPanel(root);
    else target?.replaceChildren(root);
  }

  function drawHttp(state, root) {
    const urlbar = make('div', '', 'workspace-toolbar composer-urlbar');
    const raw = state.draft.kind === 'rawHTTP';
    if (!raw) { bound(state, urlbar, '方法', 'method'); bound(state, urlbar, '协议', 'protocolVersion', {AUTO: '自动', 'HTTP/1.1': 'HTTP/1.1', 'HTTP/2': 'HTTP/2', 'HTTP/3': 'HTTP/3'}); }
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
    const choice = make('nav', '', 'workspace-toolbar');
    const panel = make('div', '', 'workspace-editor');
    const tabs = {'参数': drawParameters, '请求体': drawBody, '请求头': (state, panel) => bound(state, panel, '请求头', 'headers', 'lines'),
      '授权': drawAuthorization, '脚本': drawScripts, '设置': drawHttpSettings};
    function display(name) {
      state.draft.editorTab = name;
      for (const button of choice.children) button.setAttribute('aria-pressed', String(button.textContent === name));
      panel.replaceChildren();
      tabs[name](state, panel);
    }
    for (const name of Object.keys(tabs)) choice.append(workspaceButton(name, () => display(name)));
    root.append(choice, panel);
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

  function drawParameters(state, panel) {
    const url = state.panel.querySelector('.composer-urlbar label:last-of-type input');
    const list = make('div', '', 'workspace-editor');
    panel.append(list);
    const parse = () => {
      const address = state.draft.url.split('#')[0];
      const query = address.indexOf('?');
      if (query < 0) return [];
      return address.slice(query + 1).split('&').filter(Boolean).map(raw => {
        const [name, value] = new URLSearchParams(raw).entries().next().value ?? [raw, ''];
        return {name, value, raw, originalName: name, originalValue: value, enabled: true};
      });
    };
    const serialize = entries => entries
      .filter(entry => entry.enabled && (entry.name || entry.value || entry.raw))
      .map(entry => entry.raw && entry.originalName === entry.name && entry.originalValue === entry.value
        ? entry.raw : new URLSearchParams([[entry.name, entry.value]]).toString()).join('&');
    const [base] = state.draft.url.split('#');
    const queryStart = base.indexOf('?');
    const savedQuery = queryStart < 0 ? '' : base.slice(queryStart + 1);
    let entries = Array.isArray(state.draft.queryFields) && serialize(state.draft.queryFields) === savedQuery
      ? state.draft.queryFields : parse();
    function update() {
      const address = state.draft.url;
      const hash = address.indexOf('#');
      const suffix = hash < 0 ? '' : address.slice(hash);
      const query = serialize(entries);
      state.draft.url = address.split('#')[0].split('?')[0] + (query ? '?' + query : '') + suffix;
      url.value = state.draft.url;
      state.draft.queryFields = entries;
      state.dirty = true;
      persist(state);
    }
    function draw() {
      list.replaceChildren();
      for (const [index, entry] of entries.entries()) {
        const row = make('div', '', 'workspace-toolbar');
        const enabled = networkInput(row, '启用', entry.enabled, 'checkbox');
        const name = networkInput(row, '参数名', entry.name);
        const value = networkInput(row, '参数值', entry.value);
        row.addEventListener('input', () => {
          Object.assign(entry, {name: name.value, value: value.value, enabled: enabled.checked});
          update();
        });
        row.append(workspaceButton('删除', () => { entries.splice(index, 1); update(); draw(); }));
        list.append(row);
      }
      list.append(workspaceButton('添加参数', () => { entries.push({name: '', value: '', enabled: true}); draw(); }));
    }
    draw();
    url.oninput = () => {
      if (!list.isConnected) return;
      entries = parse();
      draw();
    };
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
    bound(state, panel, '启用请求脚本', 'scriptEnabled', 'checkbox');
    const language = bound(state, panel, '语言', 'scriptLanguage', {python: 'Python', javascript: 'JavaScript'});
    const python = bound(state, panel, 'Python', 'pythonScript', 'lines');
    const before = bound(state, panel, '请求前 JavaScript', 'beforeScript', 'lines');
    const after = bound(state, panel, '响应后 JavaScript', 'afterScript', 'lines');
    function show() {
      const isPython = language.value === 'python';
      python.parentElement.hidden = !isPython;
      before.parentElement.hidden = isPython;
      after.parentElement.hidden = isPython;
    }
    language.addEventListener('change', show);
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
      bound(state, panel, '跟随重定向', 'followRedirects', 'checkbox');
      bound(state, panel, '在本次运行中保存和发送 Cookie', 'useCookies', 'checkbox');
      panel.append(workspaceButton('管理当前源 Cookie', () => openCookieJar(state)));
      bound(state, panel, '上游代理', 'proxyMode', {inherit: '跟随 Recho', direct: '直连'});
      const timeout = bound(state, panel, '总超时（秒，0 使用代理默认值）', 'requestTimeout', 'number');
      timeout.min = 0;
      timeout.max = 3600;
      timeout.step = 'any';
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
    root.replaceChildren();
    const response = state.response;
    if (!response && !state.progress && !state.events.length) return;
    const nav = make('nav', '', 'workspace-toolbar');
    const body = make('pre', '', 'composer-response-text');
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
      const button = workspaceButton(key, () => { state.draft.responseTab = key; drawResponse(state); });
      button.setAttribute('aria-pressed', String(tab === key));
      nav.append(button);
    }
    const value = choices[tab] || '—';
    body.textContent = value;
    body.tabIndex = 0;
    body.setAttribute('role', 'region');
    body.setAttribute('aria-label', tab);
    if (tab === '响应体') {
      function showJson(format) {
        let output;
        try {
          if (!format) JSON.parse(value);
          output = format ? formatExactJson(value) : value;
        } catch {
          if (format) report('响应不是有效 JSON', true);
          return;
        }
        prepareJsonHighlight(body, output);
        renderMatchSource(body);
      }
      showJson(false);
      nav.append(workspaceButton('格式化 JSON', () => showJson(true)));
    }
    nav.append(workspaceButton('复制', () => copyText(body.textContent)));
    root.append(nav, body);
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
      state.notice = [response?.protocol, response?.status ? response.status : '', response && response.duration + ' ms',
        response?.truncated ? '预览已截断' : '', failure].filter(Boolean).join(' · ');
      drawResponse(state);
    }
    refreshComposerStatus(state);
  }

  return {open, entries, mount, close, save, openProto, openComparison, receive, prepare,
    renderTabs, saveActive, closeActive, importText, flushPending, collectionChanged, unmount};
}
