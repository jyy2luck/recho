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
  const requestHistory = new Map();
  const collectionResponses = new Map();
  const workspaces = new Map();
  const types = {http: 'HTTP', get rawHTTP() { return t('HTTP 报文'); }, websocket: 'WebSocket', grpc: 'gRPC', protobuf: 'Protobuf'};
  let preferences = {};
  let loaded = false;
  let preparing = false;
  const httpMethods = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS', 'CONNECT', 'TRACE'];

  function requestHost(url, fallback = t('未命名')) {
    try { return new URL(url).hostname || fallback; }
    catch { return fallback; }
  }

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
    const state = {draft, originalDraft: structuredClone(draft), dirty: draft.unsavedChanges === true, notice: '', response: null, events: [], ...extra};
    drafts.set(draft.id, state);
    return state;
  }

  function openCollection(collectionId, preview) {
    const state = [...drafts.values()].find(state => state.draft.collectionEntryID === collectionId);
    if (!state) return;
    if (!preview) pin(state.draft.id);
    if (state.draft.kind === 'http' && state.draft.editorTab !== '参数') {
      state.draft.editorTab = '参数';
      if (state.panel) drawComposer(state);
    }
    activate(state);
    return state.draft.id;
  }

  function open({raw = false, row = null, saved = null, collectionId = null, kind = 'http', preview = false} = {}) {
    if (raw || kind === 'raw') kind = 'rawHTTP';
    if (saved) kind = saved.kind ?? kind;
    const existing = collectionId && openCollection(collectionId, preview);
    if (existing) return existing;
    const draft = {
      id: networkId(), name: requestHost(row?.url, row?.host || undefined),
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
    if (collectionId) {
      draft.collectionEntryID = collectionId;
      if (kind === 'http') draft.editorTab = '参数';
    }
    const cached = collectionResponses.get(collectionId);
    const state = store(draft, {
      defaultName: !saved && !row ? draft.name : null,
      volatile: Boolean(row?.incognito), preview: Boolean(collectionId && preview),
      ...(cached && {response: cached.response, progress: cached.progress, responseDownloadId: 'collection:' + collectionId}),
    });
    if (row && kind === 'http') {
      state.loading = ++nextRequest;
      requests.set(state.loading, state);
      state.notice = t('正在读取请求');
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
    return Array.from(drafts.values(), ({draft, dirty, preview}) => ({
      id: draft.id, title: draft.name || t('未命名'), kind: draft.kind,
      collectionId: draft.collectionEntryID, preview, method: draft.method, url: draft.url,
      unsaved: dirty || (draft.kind === 'protobuf' ? !draft.specificationID : !draft.collectionEntryID),
    }));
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
    editor.controls?.closeHistoryMenu?.();
    editor.responseView?.disposeTree?.();
    editor.panel.remove();
    delete editor.panel;
    delete editor.controls;
    editor = null;
  }

  function persist(state) {
    if (state.volatile || state.loading || state.preview || state.savingApi) return;
    clearTimeout(state.saveTimer);
    state.saveTimer = setTimeout(() => flush(state), 250);
  }

  function markDirty(state) {
    state.preview = false;
    state.dirty = true;
    state.editRevision = (state.editRevision ?? 0) + 1;
    state.draft.unsavedChanges = true;
    drawWorkbenchTabs();
    persist(state);
  }

  function pin(id) {
    const state = drafts.get(id);
    if (!state?.preview) return false;
    state.preview = false;
    persist(state);
    drawWorkbenchTabs();
    return true;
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
    if (state?.draft.kind !== 'protobuf' || !state.dirty) { removeDraft(state); return; }
    const choice = make('div', '', 'workspace-toolbar');
    choice.append(workspaceButton(() => t('保存'), () => saveSpecification(state, true)), workspaceButton(() => t('不保存'), () => {
      byId('shell-dialog').close();
      removeDraft(state);
    }));
    dialog(t('保存对「') + state.draft.name + t('」的更改？'), choice);
  }

  function removeDraft(state) {
    if (!state) return;
    clearTimeout(state.saveTimer);
    clearTimeout(state.grpcTimer);
    state.controls?.disposeSplit?.();
    state.controls?.closeHistoryMenu?.();
    state.responseView?.disposeTree?.();
    if (state.socket) socket(state, {type: 'disconnect'});
    if (state.grpc) grpcCall(state, 'cancel');
    if (state.sending) cancelRequest(state);
    drafts.delete(state.draft.id);
    if (!state.volatile && (!state.preview || state.sending || state.response) || state.savingApi) {
      const close = () => requestWorkspace(null, {type: 'close_draft', id: state.draft.id}, (_, error) => {
        if (error) report(error, true);
      });
      if (state.savingApi) state.savingApi.then(close);
      else close();
    }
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

  function collectionMoved(id, folder) {
    for (const state of drafts.values()) {
      if (state.draft.collectionEntryID === id) state.folder = folder;
    }
    if (preferences.collection_folders) preferences.collection_folders[id] = folder;
  }

  function collectionChanged(id, name, previousName) {
    if (name === undefined) collectionResponses.delete(id);
    for (const state of drafts.values()) {
      if (state.draft.collectionEntryID !== id) continue;
      if (name === undefined) {
        if (state.preview) { removeDraft(state); continue; }
        if (state.response && state.responseDownloadId === 'collection:' + id) {
          state.response.downloadable = false;
          drawResponse(state);
        }
        delete state.draft.collectionEntryID;
        delete state.originalDraft.collectionEntryID;
        state.folder = undefined;
      } else if (state.draft.name === previousName) {
        state.draft.name = name;
        if (state.controls?.name) state.controls.name.value = name;
      }
      if (name !== undefined && state.originalDraft.name === previousName) state.originalDraft.name = name;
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

  function commitApi(state, {folder, name, newCopy = false}, done) {
    const draft = structuredClone(state.draft);
    const revision = state.editRevision;
    const action = {type: 'save_api', draft, folder, name, new_copy: newCopy};
    const pending = flush(state).catch(() => {});
    state.savingApi = pending.then(() => new Promise(resolve => {
      requestWorkspace(null, action, (data, error) => resolve({data, error}));
    })).then(({data, error}) => {
      state.savingApi = null;
      done?.(error);
      if (drafts.get(draft.id) === state) {
        if (!error) {
          const edited = state.editRevision !== revision;
          state.originalDraft = structuredClone(data.draft);
          state.folder = data.folder;
          state.volatile = false;
          state.preview = false;
          state.dirty = edited;
          if (edited) {
            state.draft.collectionEntryID = data.draft.collectionEntryID;
            if (state.draft.name === draft.name) state.draft.name = data.draft.name;
            persist(state);
          } else {
            Object.assign(state.draft, data.draft);
            delete state.draft.unsavedChanges;
          }
          if (state.controls?.name && state.controls.name.value !== state.draft.name) {
            state.controls.name.value = state.draft.name;
          }
          renderWorkbenchTabs();
        } else if (state.dirty) {
          persist(state);
        }
        refreshComposerStatus(state);
      }
      if (!error) {
        collections.revealSavedApi(data.draft.collectionEntryID, data.folder);
        report(t('API 已保存'));
      } else if (!done) {
        report(error, true);
      }
    });
    refreshComposerStatus(state);
  }

  function saveApi(state, newCopy = false) {
    if (state.savingApi) return;
    if (state.draft.kind === 'protobuf') {
      saveSpecification(state);
      return;
    }
    if (state.draft.collectionEntryID && !newCopy) {
      commitApi(state, {name: state.draft.name});
      return;
    }
    const panel = make('fieldset', '', 'workspace-editor composer-save-api');
    const name = networkInput(panel, () => t('名称'), state.draft.name);
    name.required = true;
    name.autofocus = true;
    const heading = make('div', '', 'workspace-toolbar');
    const destination = make('span', '', 'composer-save-destination');
    destination.setAttribute('aria-live', 'polite');
    const folderActions = make('div', '', 'workspace-toolbar');
    const goBack = workspaceIconButton(() => t('返回上一级'), '\ue5c4', () => {
      const previous = currentFolder;
      navigateFolder(parentOf(previous), previous);
    });
    const addCollection = workspaceIconButton(() => t('新建文件夹'), '\ue2cc', () => {
      creator.hidden = false;
      folderName.focus();
    });
    folderActions.append(goBack, addCollection);
    heading.append(destination, folderActions);
    const folders = make('div', '', 'composer-save-folders');
    folders.tabIndex = -1;
    folders.setAttribute('role', 'group');
    bindAttribute(folders, 'aria-label', () => t('保存位置的子文件夹'));
    const creator = make('div', '', 'workspace-toolbar composer-save-create');
    creator.hidden = true;
    const folderName = networkInput(creator, () => t('名称'), '');
    const status = make('p', '', 'workspace-error');
    status.setAttribute('role', 'status');
    status.hidden = true;
    const modal = byId('shell-dialog');
    const submit = byId('shell-confirm');
    let paths = preferences.folders ?? [];
    let currentFolder = state.folder || preferences.collection_folders?.[state.draft.collectionEntryID];
    let browsed = false;
    let busy = false;
    function setStatus(text, error = false) {
      status.textContent = text;
      status.hidden = !text;
      status.classList.toggle('workspace-error', error);
    }
    function updateSubmit() {
      submit.disabled = busy || !paths.includes(currentFolder) || !name.value.trim();
    }
    function setBusy(next) {
      busy = panel.disabled = next;
      for (const control of modal.querySelectorAll('[data-dialog-close]')) control.disabled = next;
      updateSubmit();
    }
    function parentOf(path) {
      const parent = path.slice(0, Math.max(0, path.lastIndexOf('/')));
      return paths.includes(parent) ? parent : '';
    }
    function showFolders() {
      const location = currentFolder ? currentFolder.split('/').join(' / ') : '';
      destination.title = destination.textContent = location ? t('保存至 ') + location : t('选择集合');
      addCollection.title = currentFolder ? t('新建文件夹') : t('新建集合');
      addCollection.setAttribute('aria-label', addCollection.title);
      goBack.disabled = !currentFolder;
      folders.replaceChildren();
      for (const path of paths) {
        if (parentOf(path) !== currentFolder) continue;
        const label = currentFolder ? path.slice(currentFolder.length + 1) : path;
        const row = workspaceButton('', () => navigateFolder(path));
        row.title = label;
        row.dataset.path = path;
        const folderIcon = make('i', '\ue2c7');
        const chevron = make('i', '\ue5cc');
        for (const icon of [folderIcon, chevron]) icon.setAttribute('aria-hidden', 'true');
        row.append(folderIcon, make('span', label), chevron);
        folders.append(row);
      }
      if (!folders.childElementCount) folders.append(make('p', currentFolder ? t('没有子文件夹') : t('暂无集合'), 'muted'));
      updateSubmit();
    }
    function navigateFolder(path, focusPath) {
      browsed = true;
      currentFolder = path;
      showFolders();
      const next = [...folders.querySelectorAll('button')].find(row => row.dataset.path === focusPath);
      (next ?? folders.querySelector('button') ?? folders).focus();
    }
    function usePaths(next, selected) {
      paths = next;
      currentFolder = paths.includes(selected) ? selected : '';
      showFolders();
    }
    function createCollection() {
      if (busy || !folderName.value.trim()) { folderName.focus(); return; }
      setBusy(true);
      setStatus(currentFolder ? t('正在创建文件夹…') : t('正在创建集合…'));
      requestWorkspace(null, {type: 'create_collection', name: folderName.value, parent: currentFolder}, (data, error) => {
        if (!error) {
          preferences.folders = data.folders;
          collections.refresh();
          const view = workspaceCatalog('collections');
          if (view) loadWorkspaceCatalog(view, view.offset);
        }
        if (!panel.isConnected || !modal.open) return;
        setBusy(false);
        setStatus(error ?? '', Boolean(error));
        if (error) { folderName.focus(); return; }
        paths = data.folders;
        folderName.value = '';
        creator.hidden = true;
        navigateFolder(data.folder);
      });
    }
    creator.append(workspaceButton(() => t('新建'), createCollection), workspaceButton(() => t('取消新建'), () => {
      creator.hidden = true;
      addCollection.focus();
    }));
    folderName.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); createCollection(); }
    });
    name.addEventListener('input', updateSubmit);
    panel.append(heading, folders, creator, status);
    dialog(newCopy ? t('另存 API') : t('保存 API'), panel, () => {
      if (busy || !name.value.trim() || !paths.includes(currentFolder)) return false;
      pin(state.draft.id);
      setBusy(true);
      setStatus(t('正在保存…'));
      commitApi(state, {folder: currentFolder, name: name.value, newCopy}, error => {
        if (panel.isConnected && modal.open) {
          setBusy(false);
          setStatus(error ?? '', Boolean(error));
          if (!error) modal.close();
        } else if (error) report(error, true);
      });
      return false;
    }, t('保存'), {primary: true});
    const dialogListeners = new AbortController();
    modal.addEventListener('cancel', event => { if (busy && panel.isConnected) event.preventDefault(); }, {signal: dialogListeners.signal});
    modal.addEventListener('close', () => { if (!modal.open || !panel.isConnected) dialogListeners.abort(); }, {signal: dialogListeners.signal});
    usePaths(paths, currentFolder);
    requestWorkspace(panel, {type: 'composer_state'}, (data, error) => {
      if (!modal.open || busy) return;
      if (error) setStatus(error, true);
      else usePaths(preferences.folders = data.folders,
        browsed ? currentFolder : data.collection_folders?.[state.draft.collectionEntryID] ?? currentFolder);
    });
    name.select();
  }

  function replaceDraft(state, draft, dirty = true, record = null) {
    const {id, collectionEntryID} = state.draft;
    if (drafts.get(id) !== state) return;
    state.historySelection = record;
    state.draft = {...draft, id};
    if (collectionEntryID) state.draft.collectionEntryID = collectionEntryID;
    state.curlImport = null;
    state.notice = '';
    state.failed = false;
    if (record) updateHistoryResponse(state, record);
    if (dirty) markDirty(state);
    else {
      state.dirty = false;
      delete state.draft.unsavedChanges;
      persist(state);
      renderWorkbenchTabs();
    }
    if (state.panel) {
      drawComposer(state);
      (record ? state.controls.url : state.controls.actions)?.focus({preventScroll: true});
    }
  }

  function resetRequest(state) {
    if (state.originalDraft.unsavedChanges && state.draft.collectionEntryID) {
      collections.read(state.draft.collectionEntryID, ({request}) => replaceDraft(state, request, false));
    } else {
      replaceDraft(state, structuredClone(state.originalDraft), state.originalDraft.unsavedChanges === true);
    }
  }

  function importText(text, state) {
    requestWorkspace(null, {type: 'parse_request', text}, (data, error) => {
      if (error) { report(error, true); return; }
      if (state) replaceDraft(state, data.draft);
      else open({saved: data.draft});
    });
  }

  function openRequestImport(state, format = 'json') {
    const panel = make('fieldset', '', 'workspace-editor');
    const raw = format === 'raw';
    const title = raw ? t('导入报文') : format === 'curl' ? t('导入 cURL') : t('导入请求 JSON');
    const input = ruleArea(panel, raw ? t('HTTP/1.x 请求报文') : format === 'curl' ? t('cURL 命令') : t('Recho 请求 JSON'), '', 8);
    const address = raw ? networkInput(panel, () => t('服务器 URL（可选）'), '') : null;
    if (address) address.placeholder = 'https://example.com';
    const status = make('p', '', 'workspace-error');
    status.setAttribute('role', 'status');
    panel.append(status);
    let waiting = false;
    dialog(title, panel, () => {
      if (waiting || !input.value.trim()) return false;
      waiting = true;
      status.textContent = t('正在导入…');
      const modal = byId('shell-dialog');
      requestWorkspace(panel, {type: 'parse_request', text: input.value, format, url: address?.value}, (data, error) => {
        if (!modal.open) return;
        waiting = false;
        status.textContent = error ?? '';
        if (error) return;
        modal.close();
        replaceDraft(state, data.draft);
      });
      return false;
    }, t('导入'));
  }

  function saveComposerResponse(state) {
    requestWorkspace(null, {type: 'save_response', id: state.responseDownloadId ?? state.draft.id}, (_, error) => {
      if (error) report(error, true);
    });
  }

  function clearRequest(state) {
    dialog(t('清除请求内容'), make('p', () => t('清除 URL、参数、请求头、请求体和授权？')), () => {
      const draft = {...state.draft, method: 'GET', url: '', headers: '', bodyMode: '文本', body: '', bodyFields: [],
        bodyFile: '', bodyMIME: '', bodyIncomplete: false, authorizationType: '无', authorizationUser: '', authorizationSecret: ''};
      delete draft.queryFields;
      delete draft.headerFields;
      byId('shell-dialog').addEventListener('close', () => replaceDraft(state, draft), {once: true});
    }, t('清除'), {danger: true});
  }

  function showRequestCode(state) {
    const draft = structuredClone(state.draft);
    const panel = make('section', '', 'request-code');
    const toolbar = make('div', '', 'workspace-toolbar');
    const client = networkInput(toolbar, () => t('客户端'), 'python-httpx', {});
    client.disabled = true;
    const status = make('p', () => t('正在读取客户端…'));
    status.setAttribute('role', 'status');
    const code = make('pre', '', 'request-code-preview');
    code.tabIndex = 0;
    bindAttribute(code, 'aria-label', () => t('生成代码预览'));
    const wrap = workspaceIconButton(() => t('自动换行'), '\ue25b', () => {
      const wrapped = code.toggleAttribute('data-wrap');
      wrap.setAttribute('aria-pressed', String(wrapped));
    });
    wrap.setAttribute('aria-pressed', 'false');
    let generation;
    let revision = 0;
    const download = workspaceIconButton(() => t('下载代码'), '\ue2c4', () =>
      requestWorkspace(null, {type: 'save_request_code', generation}, (_, error) => {
        if (error) report(error, true);
      }));
    toolbar.append(wrap, download);
    panel.append(toolbar, status, code);
    dialog(t('生成代码'), panel, () => {
      requestWorkspace(null, {type: 'copy_request_code', generation}, (_, error) => {
        if (error) report(error, true);
      });
      return false;
    }, t('复制'), {primary: true});
    const copy = byId('shell-confirm');
    copy.disabled = download.disabled = true;

    function showSource(text, extension) {
      const lines = text.split('\n');
      const rows = document.createDocumentFragment();
      code.style.setProperty('--request-code-digits', String(lines.length).length + 'ch');
      const syntax = extension === 'py' ? scriptSyntax.python
        : extension === 'js' || extension === 'mjs' ? scriptSyntax.javascript
        : generatedRequestSyntax;
      let delimiter = '';
      for (const line of lines) {
        const row = make('span', '', 'request-code-line');
        const content = make('span');
        delimiter = highlightScriptLine(line, syntax, delimiter, content);
        row.append(content);
        rows.append(row);
      }
      code.replaceChildren(rows);
      code.scrollTop = code.scrollLeft = 0;
    }

    function generate() {
      const current = ++revision;
      const format = client.value;
      generation = undefined;
      code.replaceChildren();
      status.classList.remove('workspace-error');
      status.textContent = t('正在生成代码…');
      copy.disabled = download.disabled = true;
      requestWorkspace(panel, {type: 'request_code', draft, format}, (data, error) => {
        if (current !== revision) return;
        status.classList.toggle('workspace-error', Boolean(error));
        status.textContent = error ?? '';
        if (error) return;
        showSource(data.text, client.selectedOptions[0].dataset.extension);
        generation = data.generation;
        copy.disabled = download.disabled = false;
      });
    }
    client.addEventListener('change', generate);
    requestWorkspace(panel, {type: 'request_code_formats'}, (formats, error) => {
      if (error) {
        status.textContent = error;
        status.classList.add('workspace-error');
        return;
      }
      for (const [id, title, extension] of formats) {
        const option = make('option', title);
        option.value = id;
        option.dataset.extension = extension;
        client.append(option);
      }
      client.value = 'python-httpx';
      client.disabled = false;
      client.focus();
      generate();
    });
  }

  const generatedRequestSyntax = {
    keywords: new Set('as await boolean byte case catch class const def defer else enum extends final for foreach from func fun if import interface let new null package print private public require return static string switch throw try type use val var void while'.split(' ')),
    tokens: /(?<comment>\/\/.*|#.*)|(?<block>\/\*)|(?<string>["']|\x60)|(?<number>\b(?:0x[\da-f]+|\d+(?:\.\d+)?)\b)|(?<word>[\p{ID_Start}_][\p{ID_Continue}_]*)/giu,
  };

  function openRequestActions(state, event) {
    const {draft} = state;
    const busy = Boolean(state.loading || state.sending || state.curlImport || state.savingApi);
    const http = draft.kind === 'http' || draft.kind === 'rawHTTP';
    const noExport = busy || draft.kind !== 'http' || !draft.url.trim();
    const options = http ? [
      [t('下载'), () => saveComposerResponse(state), !state.response?.downloadable || busy, '\ue2c4'],
      [t('重置'), () => resetRequest(state), !state.dirty || busy, '\ue5d5'],
      [t('清除'), () => clearRequest(state), busy, '\ue16c'],
      [t('导入报文'), () => openRequestImport(state, 'raw'), busy, '\ue2c3'],
      [t('导入 cURL'), () => openRequestImport(state, 'curl'), busy, '\ue890'],
      [t('导出 cURL'), () => requestWorkspace(null, {type: 'copy_curl', draft}, (data, error) => {
        if (error) report(error, true);
        else { copyText(data.text); report(t('已复制 cURL')); }
      }), noExport, '\ue89e'],
      [t('生成代码'), () => showRequestCode(state), noExport, '\ue86f'],
      [t('管理 Cookie'), () => openCookieJar(state), !draft.url.trim(), '\uea15'],
      null,
    ] : [];
    options.push(
      [t('复制请求 JSON'), () => copyText(JSON.stringify(draft, null, 2)), false, '\ue14d'],
      [t('导入请求 JSON'), () => openRequestImport(state), busy, '\ue2c6'],
      [t('另存 API'), () => saveApi(state, true), busy, '\ue161'],
    );
    ruleTreeMenu({target: state.panel, items: state.panel}, event, options);
  }

  function bound(state, parent, label, key, kind = 'text') {
    const current = state.draft[key];
    const control = kind === 'lines' ? ruleArea(parent, label, current ?? '', 8) : networkInput(parent, label, current, kind);
    control.addEventListener('input', () => {
      if (kind === 'number' && !Number.isFinite(control.valueAsNumber)) return;
      const previousUrl = state.draft.url;
      state.draft[key] = kind === 'checkbox' ? control.checked : kind === 'number' ? control.valueAsNumber : control.value;
      if (key === 'body' && state.draft.bodyIncomplete) {
        state.draft.bodyIncomplete = false;
        state.notice = '';
        refreshComposerStatus(state);
      }
      if (key === 'name') state.defaultName = null;
      if (key === 'url') updateDefaultName(state, previousUrl);
      markDirty(state);
    });
    return control;
  }

  function updateDefaultName(state, previousUrl) {
    const {draft, controls} = state;
    if (draft.collectionEntryID || draft.name !== requestHost(previousUrl)) return;
    draft.name = requestHost(draft.url);
    state.defaultName = requestHost(draft.url, '') ? null : draft.name;
    if (controls?.name) controls.name.value = draft.name;
  }

  function drawEnvironment(select) {
    select.replaceChildren(...[['', t('无环境')], ...(preferences.environments ?? []).filter(env => env.id !== 'global').map(env => [env.id, env.name])].map(([value, label]) => {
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

  function updateEnvironments(environments, active) {
    preferences.environments = environments;
    preferences.environment = active;
    drawEnvironments();
  }

  function mountHistoryMenu(state, toolbar, layout) {
    const {controls} = state;
    const list = controls.historyList = make('div', '', 'menu-items capture-tab-menu composer-history-list');
    list.id = 'composer-history-' + state.draft.id;
    list.setAttribute('role', 'menu');
    bindAttribute(list, 'aria-label', () => t('请求记录'));
    list.tabIndex = -1;
    let listeners;
    const button = controls.historyButton = workspaceIconButton(() => t('请求记录'), '\ue889', () => {
      if (list.hidden) open();
      else close(true);
    });
    button.setAttribute('aria-haspopup', 'menu');
    button.setAttribute('aria-controls', list.id);
    const choices = () => [...list.querySelectorAll('button')];
    function close(restoreFocus = false) {
      list.hidden = true;
      button.setAttribute('aria-expanded', 'false');
      listeners?.abort();
      if (controls.historyActions === closeRuleTreeMenu) closeRuleTreeMenu?.();
      controls.historyActions = null;
      if (restoreFocus) button.focus({preventScroll: true});
    }
    controls.positionHistoryMenu = () => {
      const {right, top, bottom} = button.getBoundingClientRect();
      const below = innerHeight - bottom - 8;
      const above = top - 8;
      list.style.maxHeight = Math.max(0, Math.min(360, Math.max(below, above))) + 'px';
      const flip = list.offsetHeight > below && above > below;
      list.style.left = Math.max(4, Math.min(right - list.offsetWidth, innerWidth - list.offsetWidth - 4)) + 'px';
      list.style.top = (flip ? top - list.offsetHeight - 4 : bottom + 4) + 'px';
    };
    function open(last = false) {
      closeRuleTreeMenu?.();
      list.hidden = false;
      button.setAttribute('aria-expanded', 'true');
      drawRequestHistory(state);
      const items = choices();
      const selected = items.find(item => item.getAttribute('aria-current') === 'true');
      (last ? items.at(-1) ?? list : selected ?? items[0] ?? list).focus({preventScroll: true});
      listeners = new AbortController();
      const {signal} = listeners;
      const outside = event => {
        if (!list.contains(event.target) && !button.contains(event.target) && !event.target.closest?.('.rule-tree-menu')) close();
      };
      document.addEventListener('pointerdown', outside, {signal, capture: true});
      document.addEventListener('focusin', outside, {signal});
      document.addEventListener('scroll', event => {
        if (!list.contains(event.target)) close();
      }, {signal, capture: true});
      window.addEventListener('resize', () => close(), {signal});
    }
    button.addEventListener('keydown', event => {
      if (list.hidden && ['ArrowUp', 'ArrowDown'].includes(event.key)) {
        event.preventDefault();
        open(event.key === 'ArrowUp');
      }
    });
    list.addEventListener('keydown', event => {
      if (event.key === 'Escape' || event.key === 'Tab') {
        if (event.key === 'Escape') {
          event.preventDefault();
          event.stopPropagation();
        }
        close(true);
      } else if (['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) {
        event.preventDefault();
        const items = choices();
        const index = items.indexOf(document.activeElement);
        const offset = event.key === 'ArrowUp' ? -1 : 1;
        const next = event.key === 'Home' ? items[0] : event.key === 'End' ? items.at(-1)
          : items[(index + offset + items.length) % items.length];
        next?.focus();
      }
    });
    controls.closeHistoryMenu = close;
    close();
    toolbar.append(button);
    layout.append(list);
  }

  function drawRequestHistory(state) {
    const list = state.controls?.historyList;
    if (!list || list.hidden) return;
    const focus = list.contains(document.activeElement) && document.activeElement.dataset.request;
    list.replaceChildren();
    if (!requestHistory.size) list.append(make('p', () => t('暂无请求记录'), 'workspace-empty muted'));
    for (const record of [...requestHistory.values()].reverse()) {
      const {draft, response, id} = record;
      const url = response?.request?.url || draft.url;
      const method = response?.request?.method || draft.method;
      const status = record.pending ? t('发送中') : record.error ? t('失败') : String(response?.status || '—');
      const duration = response?.duration == null ? '—' : response.duration + ' ms';
      const size = response?.body_bytes == null ? '—' : formatCaptureSize(response.body_bytes);
      const button = workspaceButton('', () => {
        state.controls.closeHistoryMenu();
        restoreHistoryRequest(state, record);
      });
      button.disabled = Boolean(state.sending || state.loading || state.curlImport);
      button.dataset.request = id;
      button.title = [method + ' ' + url, record.time.toLocaleString(), record.error || [status, duration, size].join(' · ')].join('\n');
      button.setAttribute('aria-label', button.title);
      button.setAttribute('role', 'menuitem');
      button.tabIndex = -1;
      if (state.historySelection === record) button.setAttribute('aria-current', 'true');
      button.setAttribute('aria-keyshortcuts', 'Shift+F10');
      const code = make('span', status);
      if (record.error || response?.status >= 400) code.dataset.statusTone = 'error';
      else if (response?.status >= 300) code.dataset.statusTone = 'redirect';
      else if (response?.status) code.dataset.statusTone = 'success';
      button.append(code, make('span', url, 'composer-history-address'), make('span', duration), make('span', size));
      button.addEventListener('contextmenu', event => openHistoryActions(state, record, event));
      button.addEventListener('keydown', event => {
        if (event.key === 'ContextMenu' || event.shiftKey && event.key === 'F10') {
          openHistoryActions(state, record, event);
        }
      });
      list.append(button);
      if (focus === String(id)) button.focus({preventScroll: true});
    }
    state.controls.positionHistoryMenu();
  }

  function restoreHistoryRequest(state, record, focusResponse = false) {
    if (state.sending || state.loading || state.curlImport) return;
    const draft = structuredClone(record.draft);
    delete draft.collectionEntryID;
    if (focusResponse) draft.responseTab = '响应体';
    replaceDraft(state, draft, true, record);
    const results = state.controls?.results;
    if (focusResponse) (results?.querySelector('[aria-selected="true"]') ?? results)?.focus({preventScroll: true});
  }

  function updateHistoryResponse(state, record) {
    state.response = record.response && {...record.response, downloadable: false};
    state.progress = record.progress;
    state.notice = record.error || (record.pending ? t('正在等待响应…') : '');
    state.failed = Boolean(record.error);
  }

  function appendReadOnlyFields(panel, fields, empty) {
    if (!fields.length) { panel.append(make('p', empty, 'workspace-empty muted')); return; }
    const [table, rows] = workspaceTable([t('名称'), t('值')]);
    for (const [name, value] of fields) {
      const row = rows.insertRow();
      row.insertCell().textContent = name;
      row.insertCell().textContent = value;
    }
    panel.append(table);
  }

  function refreshRequestHistory(record) {
    for (const state of drafts.values()) {
      drawRequestHistory(state);
      if (state.historySelection !== record) continue;
      updateHistoryResponse(state, record);
      drawResponse(state);
      refreshComposerStatus(state);
    }
  }

  function openHistoryActions(state, record, event) {
    const draft = structuredClone(record.draft);
    delete draft.collectionEntryID;
    const sent = record.response?.request;
    const copyDraft = sent?.complete && sent.method && sent.url ? {
      kind: 'http', method: sent.method, url: sent.url, protocolVersion: record.response.protocol,
      headers: sent.headers, bodyMode: '文本', body: sent.body,
    } : draft;
    const options = [
      [t('还原'), () => replaceDraft(state, draft), !!(state.sending || state.loading)],
      null,
      [t('在新标签页打开'), () => {
        const id = open({saved: draft});
        const tab = drafts.get(id);
        tab.historySelection = record;
        updateHistoryResponse(tab, record);
        drawResponse(tab);
        refreshComposerStatus(tab);
      }],
      [t('查看响应'), () => restoreHistoryRequest(state, record, true), !!(state.sending || state.loading || state.curlImport)],
      [t('添加到对比池'), () => requestWorkspace(null, {
        type: 'compare_composer_request',
        capture: record.response?.request_id,
        snapshot: {
          id: record.id,
          method: sent?.method || draft.method,
          url: sent?.url || draft.url,
          requestHeaders: (sent?.headers ?? draft.headers ?? '').slice(0, 16384),
          requestBody: (sent?.body ?? draft.body ?? '').slice(0, 16384),
          requestBodyComplete: !!sent?.complete && sent.headers.length <= 16384 && sent.body.length <= 16384,
          responseHeaders: (record.response?.headers ?? '').slice(0, 16384),
          responseBody: (record.response?.body ?? record.error ?? '').slice(0, 16384),
          responseBodyComplete: !!record.response && !record.response.truncated
            && record.response.headers.length <= 16384 && record.response.body.length <= 16384,
          status: record.response?.status ?? 0,
        },
      }, (_, error) => report(error ?? t('已添加到对比池'), !!error)), record.pending],
      null,
      [t('复制 URL'), () => copyText(record.response?.request?.url || draft.url)],
      [t('复制 cURL'), () => requestWorkspace(null, {type: 'copy_curl', draft: copyDraft}, (data, error) => {
        if (error) report(error, true);
        else { copyText(data.text); report(t('已复制 cURL')); }
      })],
      null,
      [t('删除'), () => dialog(t('删除请求记录'), make('p', () => t('删除这次发送的请求记录？')), () => {
        requestHistory.delete(record.request);
        for (const current of drafts.values()) {
          if (current.historySelection === record) current.historySelection = null;
          drawRequestHistory(current);
        }
        report(t('已删除请求记录'));
      }, t('删除'), {danger: true})],
    ];
    const commands = options.map(option => {
      if (!option) return null;
      const [label, action, disabled] = option;
      return [label, () => { state.controls.closeHistoryMenu(true); action(); }, disabled];
    });
    ruleTreeMenu({target: state.panel, items: state.controls.historyList}, event, commands);
    state.controls.historyActions = closeRuleTreeMenu;
  }

  function drawComposer(state, target = state.panel?.parentElement) {
    const {draft} = state;
    if (drafts.get(draft.id) !== state) return;
    state.controls?.disposeSplit?.();
    state.controls?.closeHistoryMenu?.();
    const root = make('section', '', 'composer-workspace workspace-editor');
    const toolbar = make('header', '', 'workspace-toolbar');
    state.panel = root;
    const controls = state.controls = {};
    controls.name = bound(state, toolbar, '', 'name');
    bindAttribute(controls.name, 'aria-label', () => t('请求名称'));
    bindAttribute(controls.name, 'placeholder', () => t('请求名称'));
    const isHttp = draft.kind === 'http' || draft.kind === 'rawHTTP';
    if (isHttp) {
      const layout = make('div', '', 'composer-history-layout');
      layout.append(root);
      state.panel = layout;
      mountHistoryMenu(state, toolbar, layout);
    }
    const environment = controls.environment = networkInput(toolbar, () => t('环境'), '', {'': () => t('无环境')});
    drawEnvironment(environment);
    environment.addEventListener('change', () => requestWorkspace(null, {type: 'select_environment', id: environment.value}, (data, error) => {
      if (error) report(error, true);
      else {
        preferences.environment = data.environment;
        collections.refresh();
      }
      drawEnvironments();
    }));
    if (isHttp) toolbar.append(workspaceButton(() => t('请求变量'), () => {
      requestWorkspace(null, {type: 'inspect_variables', draft}, (data, error) => {
        if (error) return report(error, true);
        const panel = make('div');
        function group(label, items, warning = false) {
          if (!items.length) return;
          panel.append(make('strong', label), make('p', items.join(', '), warning ? 'workspace-error' : ''));
        }
        group(t('缺少环境变量'), data.missing, true);
        group(t('未知动态变量'), data.unknown, true);
        group(t('环境变量'), data.resolved.map(key => key + ' · ' + data.sources[key]));
        group(t('发送时生成'), data.dynamic);
        group(t('可用动态变量（每次引用独立生成）'), data.builtins.map(key => '{{' + key + '}}'));
        group(t('最近一次外部调用的临时变量（仅该次有效）'), data.temporary);
        if (data.missing.length) panel.append(workspaceButton(() => t('管理环境'), () => {
          byId('shell-dialog').close();
          showNavigation('environments', true);
        }));
        dialog(t('请求变量'), panel);
      });
    }));
    controls.saveApi = workspaceButton(() => t('保存'), () => saveApi(state));
    controls.actions = workspaceButton(() => t('请求操作'), event => openRequestActions(state, event));
    controls.actions.setAttribute('aria-haspopup', 'menu');
    toolbar.append(workspaceButton(() => t('管理环境'), () => showNavigation('environments', true)), controls.saveApi, controls.actions);
    root.append(toolbar);

    const status = controls.status = make('p', '', 'composer-status');
    status.setAttribute('role', 'status');
    const results = draft.kind !== 'protobuf' ? controls.results = make('section', '', 'composer-results') : null;
    if (draft.kind === 'websocket' || draft.kind === 'grpc') drawProtocol(state, root);
    else if (draft.kind === 'protobuf') {
      bound(state, root, () => t('Protobuf 规范'), 'body', 'lines').rows = 16;
    } else {
      drawHttp(state, root, results);
    }

    root.append(status);
    if (results) drawResponse(state);
    if (results && !isHttp) root.append(results);
    refreshComposerStatus(state);
    if (!openTab && editor === state) showWorkbenchPanel(state.panel);
    else target?.replaceChildren(state.panel);
  }

  function appendMethod(state, parent) {
    const select = selectOptions([]);
    select.classList.add('composer-method');
    bindAttribute(select, 'aria-label', () => t('方法'));
    function refresh() {
      const method = state.draft.method;
      const methods = method && !httpMethods.includes(method) ? [...httpMethods, method] : httpMethods;
      select.replaceChildren(...methods.map(name => make('option', name)), make('option', () => t('自定义')));
      select.lastElementChild.value = '';
      select.value = method || 'GET';
    }
    select.addEventListener('change', () => {
      if (select.value) {
        state.draft.method = select.value;
        markDirty(state);
        refresh();
        return;
      }
      refresh();
      const form = make('div', '', 'workspace-editor');
      const input = networkInput(form, () => t('方法'), state.draft.method);
      input.required = true;
      input.addEventListener('input', () => input.setCustomValidity(''));
      dialog(t('自定义方法'), form, () => {
        const method = input.value.trim();
        if (!/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(method)) {
          input.setCustomValidity(t('请输入有效的 HTTP 方法'));
          input.reportValidity();
          return false;
        }
        state.draft.method = method;
        markDirty(state);
        refresh();
      });
      input.select();
    });
    refresh();
    parent.append(select);
  }

  function drawHttp(state, root, results) {
    const urlbar = make('div', '', 'workspace-toolbar composer-urlbar');
    const raw = state.draft.kind === 'rawHTTP';
    if (!raw) appendMethod(state, urlbar);
    const url = state.controls.url = bound(state, urlbar, '', 'url');
    bindAttribute(url, 'aria-label', () => raw ? t('服务器 URL') : t('请求 URL'));
    url.placeholder = 'https://example.com/';
    const sendButton = state.controls.send = workspaceButton(() => t('发送'), () => transmit(state));
    sendButton.classList.add('button-primary');
    const cancel = state.controls.cancel = workspaceButton(() => t('取消发送'), () => cancelRequest(state));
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
    const importError = state.controls.importError = make('div', '', 'workspace-error');
    importError.setAttribute('role', 'alert');
    importError.hidden = true;
    url.addEventListener('input', () => importError.hidden = true);
    root.append(urlbar, importError);
    root.classList.add('composer-http');
    const request = appendComposerSplit(state, root, results, `composer-request-${state.draft.id}`);
    const choice = workspaceTabList(() => t('请求编辑器'));
    const panel = make('div', '', 'workspace-editor composer-request-content');
    const tabs = raw
      ? {'请求': drawRawRequest, '脚本': drawScripts, '授权': drawRawAuthorization, '文档': drawDocumentation,
        '设置': (state, panel) => drawHttpSettings(state, panel, true)}
      : {'参数': drawParameters, '请求体': drawBody, '请求头': drawHeaders, '脚本': drawScripts,
        '授权': drawAuthorization, '文档': drawDocumentation, '设置': drawHttpSettings};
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
      const tab = state.controls.requestTabs[name] = workspaceTab(() => t(name), panel, () => display(name));
      choice.append(tab);
    }
    request.append(choice, panel);
    updateComposerCounts(state);
    display(tabs[state.draft.editorTab] ? state.draft.editorTab : raw ? '请求' : '参数');

    function drawRawAuthorization() {
      panel.append(workspaceButton(() => t('编辑 Authorization 请求头'), () => {
        display('请求');
        const source = panel.querySelector('textarea');
        const headers = source.value.split('\n\n', 1)[0];
        const authorization = /\nAuthorization:[^\n]*/i.exec(headers);
        const start = authorization ? authorization.index + 1 : source.value.indexOf('\n') + 1;
        source.focus();
        source.setSelectionRange(start, authorization ? authorization.index + authorization[0].length : start);
      }));
    }
  }

  function drawRawRequest(state, panel) {
    const editor = make('section', '', 'composer-raw-request rule-text-editor');
    panel.append(editor);
    const source = bound(state, editor, () => t('HTTP/1.1 报文'), 'body', 'lines');
    decorateRuleSource(source, 'http');
  }

  function appendComposerSplit(state, root, results, requestId) {
    const split = make('div', '', 'composer-split');
    const request = make('section', '', 'composer-request');
    request.id = requestId;
    const divider = make('div', '', 'pane-divider composer-divider');
    const handle = make('div', '', 'pane-resize');
    handle.setAttribute('role', 'separator');
    bindAttribute(handle, 'aria-label', () => t('调整请求和响应区域大小'));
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
    return request;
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
      if (error) {
        const alert = state.controls?.importError;
        if (alert) {
          alert.textContent = error;
          alert.hidden = false;
        } else report(error, true);
        return;
      }
      const previousUrl = state.draft.url;
      Object.assign(state.draft, fields);
      delete state.draft.queryFields;
      delete state.draft.headerFields;
      updateDefaultName(state, previousUrl);
      markDirty(state);
      if (state.panel) {
        const focused = document.activeElement === state.controls.url;
        drawComposer(state);
        if (focused) state.controls.url.focus();
      }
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
    if (!tabs || state.draft.kind !== 'http') return;
    for (const [label, count] of [
      ['参数', queryString(state.draft.url).split('&').filter(Boolean).length],
      ['请求头', detailHeaderFields(state.draft.headers ?? '').length],
    ]) {
      tabs[label].replaceChildren(t(label));
      if (count) tabs[label].append(make('span', ` (${count})`, 'composer-tab-count'));
    }
  }

  function serializeFields(entries, separator, format) {
    return entries.filter(entry => entry.enabled !== false && (entry.name || entry.value || entry.raw)).map(entry =>
      entry.raw && entry.originalName === entry.name && entry.originalValue === entry.value ? entry.raw : format(entry),
    ).join(separator);
  }

  function editableFields(panel, label, entries, update) {
    const [table, rows] = workspaceTable([() => t('启用'), () => t('名称'), () => t('值'), '']);
    table.classList.add('composer-fields');
    bindAttribute(table, 'aria-label', () => t(label));
    if (label === '参数') table.tHead.hidden = true;
    function appendRow(entry = {name: '', value: '', enabled: true}, blank = true) {
      const row = rows.insertRow();
      const enabled = make('input');
      const name = make('input');
      const value = make('input');
      enabled.type = 'checkbox';
      enabled.checked = entry.enabled !== false;
      enabled.disabled = blank;
      name.value = entry.name;
      value.value = entry.value;
      if (blank) {
        bindAttribute(name, 'placeholder', () => t('名称'));
        bindAttribute(value, 'placeholder', () => t('值'));
      }
      for (const [field, accessibleName] of [[enabled, () => t`启用${t(label)}`], [name, () => t`${t(label)}名称`], [value, () => t`${t(label)}值`]]) {
        bindAttribute(field, 'aria-label', accessibleName);
        row.insertCell().append(field);
      }
      const remove = workspaceIconButton(() => t`删除${t(label)}`, '\ue872', () => {
        entries.splice(entries.indexOf(entry), 1);
        const next = row.nextElementSibling;
        row.remove();
        update(entries);
        next?.querySelector('input:not([type="checkbox"])')?.focus();
      });
      remove.disabled = blank;
      row.insertCell().append(remove);
      row.addEventListener('input', () => {
        if (blank) {
          if (!name.value && !value.value) return;
          blank = false;
          enabled.disabled = false;
          remove.disabled = false;
          entries.push(entry);
          appendRow();
        }
        Object.assign(entry, {name: name.value, value: value.value, enabled: enabled.checked});
        update(entries);
      });
    }
    function draw(next) {
      entries = next;
      rows.replaceChildren();
      for (const entry of entries) appendRow(entry, false);
      appendRow();
    }
    draw(entries);
    panel.append(table);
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
      updateComposerCounts(state);
      markDirty(state);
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
      updateComposerCounts(state);
      markDirty(state);
    });
  }

  function drawBody(state, panel) {
    const type = bound(state, panel, () => t('正文类型'), 'bodyMode', {'文本': () => t('文本'), JSON: 'JSON', XML: 'XML', Base64: 'Base64', '表单 URL 编码': () => t('表单 URL 编码'), Multipart: 'Multipart', '文件': () => t('文件')});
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
            const enabled = networkInput(row, () => t('启用'), item.enabled !== false, 'checkbox');
            const name = networkInput(row, () => t('名称'), item.name);
            const value = networkInput(row, () => t('值或本地文件路径'), item.value);
            const kind = type.value === 'Multipart' && networkInput(row, () => t('文件'), item.isFile, 'checkbox');
            row.addEventListener('input', () => {
              Object.assign(item, {enabled: enabled.checked, name: name.value, value: value.value, isFile: !!kind?.checked});
              markDirty(state);
            });
            row.append(workspaceButton(() => t('删除'), () => { items.splice(index, 1); markDirty(state); draw(); }));
            body.append(row);
          }
          body.append(workspaceButton(() => t('添加字段'), () => { items.push({name: '', value: '', enabled: true}); draw(); }));
        }
        draw();
      } else if (type.value === '文件') {
        bound(state, body, () => t('本地文件路径'), 'bodyFile');
        bound(state, body, () => t('MIME 类型'), 'bodyMIME');
      } else {
        bound(state, body, () => t('请求正文'), 'body', 'lines');
        const mime = bound(state, body, () => t('MIME 类型'), 'bodyMIME');
        mime.placeholder = {JSON: 'application/json', XML: 'application/xml'}[type.value] ?? '';
      }
    }
    type.addEventListener('change', show);
    show();
  }

  function drawAuthorization(state, panel) {
    const type = bound(state, panel, () => t('授权类型'), 'authorizationType', {'无': () => t('无'), Inherit: () => t('继承集合授权'), Basic: 'Basic', Digest: 'Digest', Bearer: 'Bearer', 'API Key': 'API Key'});
    const user = bound(state, panel, () => t('用户名'), 'authorizationUser');
    const password = bound(state, panel, () => t('密码或令牌'), 'authorizationSecret', 'password');
    const location = bound(state, panel, () => t('添加到'), 'authorizationLocation', {header: () => t('请求头'), query: () => t('查询参数')});
    function show() {
      const apiKey = type.value === 'API Key';
      user.parentElement.hidden = !['Basic', 'Digest', 'API Key'].includes(type.value);
      user.parentElement.firstChild.textContent = apiKey ? t('API Key 名称') : t('用户名');
      password.parentElement.hidden = ['无', 'Inherit'].includes(type.value);
      location.parentElement.hidden = !apiKey;
    }
    type.addEventListener('change', show);
    show();
  }

  function drawScripts(state, panel) {
    const options = make('div', '', 'workspace-toolbar composer-script-options');
    bound(state, options, () => t('启用请求脚本'), 'scriptEnabled', 'checkbox');
    const language = bound(state, options, () => t('语言'), 'scriptLanguage', {python: 'Python', javascript: 'JavaScript'});
    const stages = networkInput(options, () => t('执行阶段'), state.scriptStage ?? 'beforeScript', {beforeScript: () => t('请求前'), afterScript: () => t('响应后')});
    const script = make('div', '', 'composer-script-editor');
    const file = make('input');
    file.type = 'file';
    file.hidden = true;
    const field = () => language.value === 'javascript' ? stages.value : 'pythonScript';
    function applySource(target, source) {
      if (!drafts.has(state.draft.id)) return;
      const scriptLanguage = target === 'pythonScript' ? 'python' : 'javascript';
      const draft = {...state.draft, [target]: source, scriptLanguage};
      if (!fitsWebview({type: 'send_request', draft})) return report(t('导入后请求超过 512 KiB 传输上限'), true);
      Object.assign(state.draft, draft);
      language.value = scriptLanguage;
      if (scriptLanguage === 'javascript') state.scriptStage = stages.value = target;
      markDirty(state);
      show();
    }
    const nativeAction = type => requestWorkspace(null, {type, draft: state.draft, field: field()}, (_, error) => {
      if (error) report(error, true);
    });
    const tools = make('div', '', 'workspace-toolbar composer-script-tools');
    const templates = workspaceIconButton(() => t('导入模板'), '\ue24d', event => {
      const target = field();
      const isPython = target === 'pythonScript';
      const isAfter = target === 'afterScript';
      const defaultSource = isPython
        ? pythonScriptStarter.request + '\n' + pythonScriptStarter.response.replace('from recho import *\n\n', '')
        : isAfter ? "test('响应成功', () => assert(response.status >= 200 && response.status < 300));\n"
          : "console.log(request.method, request.url);\n// request.headers['x-example'] = 'Recho';\n";
      const minimalSource = isPython
        ? 'def onRequest(context, request):\n    return request\n\ndef onResponse(context, response):\n    return response\n'
        : isAfter ? '// 在接收响应后执行。\n' : '// 在发送请求前执行。\n';
      const phase = isAfter ? 'resScript://' : 'reqScript://';
      const local = scriptTemplates.entries
        .filter(({content}) => content.kind === language.value && (isPython || content.line.includes(phase)))
        .map(entry => [entry.group ? entry.group + ' / ' + entry.name : entry.name,
          () => applySource(target, entry.content.text)]);
      ruleTreeMenu({target: panel, items: panel}, event, [
        [t('默认模板'), () => applySource(target, defaultSource)],
        [t('极简模板'), () => applySource(target, minimalSource)],
        [t('我的模板'), local, !local.length],
        [t('模板仓库'), () => openRulesTab({part: 'templates'})],
        [t('保存为模板'), () => saveComposerTemplate(state.draft[target], language.value, isAfter), !state.draft[target]?.trim()],
      ]);
    });
    templates.setAttribute('aria-haspopup', 'menu');
    tools.append(
      workspaceIconButton(() => t('脚本语法帮助'), '\ue887', openScriptHelp),
      workspaceIconButton(() => t('用 VS Code 打开脚本'), '\ue86f', () => nativeAction('open_script_in_vscode')),
      templates,
      workspaceIconButton(() => t('导入脚本文件'), '\ue2c6', () => file.click()),
      workspaceIconButton(() => t('复制脚本源码'), '\ue14d', () => copyText(state.draft[field()] ?? '')),
      workspaceIconButton(() => t('保存脚本文件'), '\ue2c4', () => nativeAction('save_script')),
    );
    options.append(tools);
    panel.append(options, script, file);
    function show() {
      stages.parentElement.hidden = language.value !== 'javascript';
      script.replaceChildren();
      const labels = {pythonScript: () => t('Python 请求与响应脚本'), beforeScript: () => t('请求前 JavaScript'), afterScript: () => t('响应后 JavaScript')};
      const source = bound(state, script, labels[field()], field(), 'lines');
      source.spellcheck = false;
      decorateRuleSource(source, language.value);
    }
    language.addEventListener('change', show);
    stages.addEventListener('change', () => { state.scriptStage = stages.value; show(); });
    file.addEventListener('change', async () => {
      const selected = file.files[0];
      const target = selected && (/\.py$/i.test(selected.name) ? 'pythonScript'
        : /\.js$/i.test(selected.name) ? stages.value : field());
      file.value = '';
      if (!selected) return;
      try {
        if (selected.size > 128 * 1024) throw new Error(t('脚本文件超过 128 KiB'));
        applySource(target, await selected.text());
      } catch (error) { report(error.message, true); }
    });
    file.accept = '.py,.js,.txt';
    show();
    const actions = make('div', '', 'workspace-toolbar');
    actions.append(workspaceButton(() => t('复制分享脚本'), () => requestWorkspace(null, {type: 'copy_script', draft: state.draft}, (data, error) => {
      if (error) report(error, true);
      else copyText(data.text);
    })), workspaceButton(() => t('导入分享脚本'), () => openSharedScript(state)));
    panel.append(actions);
  }

  function saveComposerTemplate(source, kind, isAfter) {
    const form = make('div', '', 'workspace-editor');
    const name = networkInput(form, () => t('模板名称'), '');
    name.required = true;
    name.autofocus = true;
    let saving = false;
    dialog(t('保存为模板'), form, () => {
      if (saving) return false;
      const label = name.value.trim();
      const scriptName = label.replace(/[{}]/g, '-');
      if (!scriptName || scriptTemplates.entries.some(entry => !entry.group && entry.name === label)) {
        name.setCustomValidity(scriptName ? t('顶层已有同名模板') : t('请输入名称'));
        name.reportValidity();
        return false;
      }
      saving = true;
      const operation = isAfter ? 'resScript' : 'reqScript';
      const content = {kind, text: source, script_name: scriptName, line: `example.com ${operation}://{${scriptName}}`};
      const entry = {id: ruleId(), name: label, group: '', content};
      const library = {...scriptTemplates, entries: [...scriptTemplates.entries, entry]};
      ruleRequest({type: 'save_script_templates', library}, (_, error) => {
        saving = false;
        if (error) return report(error, true);
        scriptTemplates = library;
        if (form.isConnected) byId('shell-dialog').close();
        report(t('已保存模板'));
      });
      return false;
    }, t('保存'));
    name.addEventListener('input', () => name.setCustomValidity(''));
  }

  function openSharedScript(state) {
    const form = make('div', '', 'workspace-editor');
    const source = ruleArea(form, t('分享内容'), '');
    const summary = make('pre', '', 'rule-preview');
    const status = make('p', '', 'workspace-error');
    let fields;
    const preview = workspaceButton(() => t('预览'), () => requestWorkspace(form, {
      type: 'preview_script', text: source.value, target: state.draft.name,
    }, (data, error) => {
      fields = data?.fields;
      summary.textContent = data?.summary ?? '';
      status.textContent = error ?? '';
      apply.disabled = !fields;
    }));
    const apply = workspaceButton(() => t('导入脚本'), () => {
      if (!fields) return;
      Object.assign(state.draft, fields);
      markDirty(state);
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
    dialog(t('导入分享脚本'), form);
  }

  function drawDocumentation(state, panel) {
    const editor = make('section', '', 'composer-documentation rule-text-editor');
    const toolbar = make('header', '', 'workspace-toolbar composer-documentation-tools');
    const search = make('div', '', 'workspace-toolbar composer-documentation-search');
    const input = make('input');
    input.type = 'search';
    bindAttribute(input, 'placeholder', () => t('搜索文档'));
    bindAttribute(input, 'aria-label', () => t('搜索文档'));
    const status = make('span', '', 'muted');
    status.setAttribute('role', 'status');
    const source = bound(state, editor, () => t('API 文档'), 'description', 'lines');
    source.parentElement.firstChild.remove();
    bindAttribute(source, 'aria-label', () => t('API 文档'));
    bindAttribute(source, 'placeholder', () => t('使用 Markdown 编写 API 文档'));
    decorateRuleSource(source, 'text');
    source.wrap = state.documentationWrap ?? 'soft';
    search.hidden = true;
    function find(backward) {
      const query = input.value;
      if (!query) return;
      const {value, selectionStart, selectionEnd} = source;
      const from = backward ? selectionStart - 1 : selectionEnd;
      let match = backward
        ? from >= 0 ? value.lastIndexOf(query, from) : -1
        : value.indexOf(query, from);
      if (match < 0) match = backward ? value.lastIndexOf(query) : value.indexOf(query);
      status.textContent = match < 0 ? t('没有匹配项') : '';
      if (match < 0) return;
      source.focus();
      source.setSelectionRange(match, match + query.length);
      const line = value.slice(0, match).split('\n').length;
      const marker = editor.querySelector(`.rule-source-gutter [data-line="${line}"]`);
      if (marker) source.scrollTop = marker.offsetTop;
    }
    const findButton = workspaceIconButton(() => t('搜索文档'), '\ue8b6', () => {
      search.hidden = !search.hidden;
      findButton.setAttribute('aria-expanded', String(!search.hidden));
      if (!search.hidden) input.focus();
    });
    findButton.setAttribute('aria-expanded', 'false');
    input.addEventListener('input', () => { status.textContent = ''; });
    input.addEventListener('keydown', event => {
      if (event.isComposing) return;
      if (event.key === 'Enter') {
        event.preventDefault();
        find(event.shiftKey);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        findButton.click();
        findButton.focus();
      }
    });
    search.append(input, workspaceIconButton(() => t('上一处'), '\ue5ce', () => find(true)),
      workspaceIconButton(() => t('下一处'), '\ue5cf', () => find(false)), status);
    const wrap = workspaceIconButton(() => t('自动换行'), '\ue25b', () => {
      source.wrap = state.documentationWrap = source.wrap === 'off' ? 'soft' : 'off';
      wrap.setAttribute('aria-pressed', String(source.wrap !== 'off'));
    });
    wrap.setAttribute('aria-pressed', String(source.wrap !== 'off'));
    const preview = workspaceIconButton(() => t('预览 Markdown'), '\ue8f4', () =>
      requestWorkspace(editor, {type: 'render_documentation', source: source.value}, (data, error) => {
        if (error) return report(error, true);
        const content = make('article', '', 'rule-help');
        content.tabIndex = 0;
        content.innerHTML = data.html;
        dialog(t('API 文档预览'), content);
      }));
    const help = workspaceIconButton(() => t('Markdown 帮助'), '\ue887', () => {
      const content = make('article', '', 'rule-help');
      content.append(make('p', () => t('用 # 写标题，用 - 写列表，用 **粗体** 强调文字。')),
        make('p', () => t('在代码上下各放一行三个反引号即可插入代码块。')));
      dialog(t('Markdown 帮助'), content);
    });
    const copy = workspaceIconButton(() => t('复制 Markdown'), '\ue14d', () => copyText(source.value));
    const download = workspaceIconButton(() => t('下载 Markdown'), '\ue2c4', () =>
      requestWorkspace(null, {type: 'save_documentation', source: source.value}, (_, error) => {
        if (error) report(error, true);
      }));
    function updateTools() {
      for (const button of [preview, copy, download]) button.disabled = !source.value;
    }
    updateTools();
    source.addEventListener('input', updateTools);
    toolbar.append(make('span', 'Markdown', 'muted'), findButton, wrap, preview, help, copy, download);
    editor.prepend(toolbar, search);
    panel.append(editor);
  }

  function drawHttpSettings(state, panel, raw) {
    if (raw === true) {
      bound(state, panel, () => t('校验 TLS 证书'), 'verifyTLS', 'checkbox');
      bound(state, panel, () => t('自动存储到历史'), 'autoSaveHistory', 'checkbox');
      const timeout = bound(state, panel, () => t('超时（秒）'), 'timeout', 'number');
      timeout.min = .05;
      timeout.max = 3600;
      timeout.step = .05;
    } else {
      const settings = make('section', '', 'workspace-editor composer-http-settings');
      panel.append(settings);
      const protocol = bound(state, settings, () => t('协议'), 'protocolVersion', {AUTO: () => t('自动'), 'HTTP/1.1': 'HTTP/1.1', 'HTTP/2': 'HTTP/2', 'HTTP/3': 'HTTP/3'});
      if (!protocol.value) protocol.value = 'AUTO';
      const redirects = make('fieldset', '', 'composer-redirects');
      const directions = make('div', '', 'workspace-toolbar');
      redirects.append(make('legend', () => t('最大重定向次数')), directions);
      const buttons = Array.from({length: 11}, (_, limit) => {
        const button = workspaceButton(String(limit), () => {
          state.draft.redirectLimit = limit;
          for (const [value, control] of buttons.entries()) control.setAttribute('aria-pressed', value === limit);
          markDirty(state);
        });
        button.setAttribute('aria-pressed', limit === (state.draft.redirectLimit ?? (state.draft.followRedirects ? 10 : 0)));
        if (!limit) bindAttribute(button, 'title', () => t('不跟随重定向'));
        directions.append(button);
        return button;
      });
      settings.append(redirects);
      const proxy = bound(state, settings, () => t('上游代理'), 'proxyMode', {inherit: () => t('跟随 Recho'), direct: () => t('直连'), custom: () => t('自定义')});
      if (!proxy.value) proxy.value = 'inherit';
      const address = bound(state, settings, () => t('代理地址'), 'httpProxy');
      address.placeholder = 'http://localhost:9090';
      const updateProxy = () => address.parentElement.hidden = proxy.value !== 'custom';
      proxy.addEventListener('input', updateProxy);
      updateProxy();
      const timeout = bound(state, settings, () => t('总超时（秒）'), 'requestTimeout', 'number');
      timeout.min = 0;
      timeout.max = 3600;
      timeout.step = 'any';
      timeout.value ||= 0;
      bindAttribute(timeout, 'title', () => t('0 使用代理默认值'));
      const autoSave = bound(state, settings, () => t('自动保存到历史记录'), 'autoSaveHistory', 'checkbox');
      autoSave.checked = state.draft.autoSaveHistory !== false;
      bound(state, settings, () => t('在本次运行中保存和发送 Cookie'), 'useCookies', 'checkbox');
      settings.append(workspaceButton(() => t('管理当前源 Cookie'), () => openCookieJar(state)));
      bound(state, settings, () => t('添加 X-Recho-Request-ID 请求标识'), 'includeRequestID', 'checkbox');
      const verify = bound(state, settings, () => t('校验 TLS 证书'), 'verifyTLS', 'checkbox');
      verify.checked = state.draft.verifyTLS !== false;
      bound(state, settings, () => t('空查询参数省略等号'), 'omitEmptyQueryEquals', 'checkbox');
    }
  }

  function openCookieJar(state) {
    const panel = make('section', '', 'workspace-editor');
    const status = make('p', '', 'muted');
    status.setAttribute('role', 'status');
    const content = make('div');
    const controls = make('div', '', 'workspace-toolbar');
    const refresh = workspaceButton(() => t('刷新'), () => load());
    const clear = workspaceButton(() => t('清空此源 Cookie'), () => load(true));
    let origin;
    clear.disabled = true;
    controls.append(refresh, clear);
    panel.append(status, content, controls);

    function load(remove = false) {
      refresh.disabled = clear.disabled = true;
      status.textContent = remove ? t('正在清空此源 Cookie…') : t('正在读取 Cookie…');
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
        status.textContent = origin + (cookies.length ? '' : t(' · 暂无 Cookie'));
        clear.disabled = !cookies.length;
        if (!cookies.length) return;
        const [table, rows] = workspaceTable([t('名称'), t('值'), t('域名'), t('路径'), t('属性')]);
        for (const cookie of cookies) {
          const row = rows.insertRow();
          row.insertCell().textContent = cookie.name;
          const value = make('details');
          value.append(make('summary', () => t('查看值')), make('pre', cookie.value, 'composer-response-text'));
          row.insertCell().append(value);
          row.insertCell().textContent = cookie.domain ?? '';
          row.insertCell().textContent = cookie.path;
          row.insertCell().textContent = [cookie.secure && 'Secure', cookie.httpOnly && 'HttpOnly'].filter(Boolean).join(' · ');
        }
        content.append(table);
      });
    }
    dialog(t('当前源 Cookie'), panel);
    panel.closest('dialog').addEventListener('close', () => content.replaceChildren(), {once: true});
    load();
  }

  function transmit(state) {
    if (state.sending || state.loading || state.curlImport || state.volatile || !state.draft.url.trim()) return;
    if (state.draft.kind === 'http' && importUrlCurl(state, state.draft.url)) return;
    state.historySelection = null;
    const draft = structuredClone(state.draft);
    const message = {type: 'send_request', request: ++nextRequest, draft};
    const record = {id: networkId(), request: message.request, draft, time: new Date(), pending: true};
    requestHistory.set(record.request, record);
    if (!fitsWebview(message)) {
      state.notice = t('请求超过 512 KiB 传输上限。HTTP 编辑器可使用文件正文。');
      state.failed = true;
      record.pending = false;
      record.error = state.notice;
      refreshComposerStatus(state);
      refreshRequestHistory(record);
      return;
    }
    state.sending = message.request;
    state.responseDownloadId = draft.collectionEntryID ? 'collection:' + draft.collectionEntryID : draft.id;
    requests.set(state.sending, state);
    state.notice = t('正在发送请求');
    state.response = null;
    state.progress = null;
    state.failed = false;
    refreshComposerStatus(state);
    drawResponse(state);
    refreshRequestHistory(record);
    send(message);
  }

  function cancelRequest(state) {
    send({type: 'cancel_request', request: state.sending});
  }

  function drawPerformance(body, response) {
    const content = make('div', '', 'composer-performance');
    const metadata = make('dl');
    const [started, uploaded, received, finished] = (response.timestamps ?? []).map(time => Date.parse(time));
    for (const [label, value] of [
      [t('请求 ID'), response.request_id],
      [t('协议'), response.protocol],
      [t('请求时间'), Number.isFinite(started) ? new Date(started).toLocaleString() : null],
    ]) {
      const row = make('dd', value || '—');
      if (label === t('请求 ID') && value) row.append(workspaceIconButton(() => t('复制请求 ID'), '\ue14d', () => copyText(value)));
      metadata.append(make('dt', label), row);
    }
    const summary = (label, value) => {
      const heading = make('h3', label);
      heading.append(make('span', value));
      return heading;
    };
    const waterfall = make('dl', '', 'composer-waterfall');
    const total = Math.max(1, response.duration, finished - started || 0);
    for (const [label, from, to] of [
      [t('DNS 解析')], [t('Socket 连接')], [t('TLS 握手')],
      [t('请求阶段'), started, uploaded], [t('等待响应'), uploaded, received], [t('接收响应'), received, finished],
    ]) {
      const duration = to - from;
      const measured = duration >= 0 && from >= started;
      const track = make('span', '', 'composer-waterfall-track');
      track.setAttribute('aria-hidden', 'true');
      if (measured) {
        const bar = make('span');
        bar.style.insetInlineStart = (from - started) / total * 100 + '%';
        bar.style.inlineSize = duration / total * 100 + '%';
        track.append(bar);
      }
      const row = make('dd');
      row.append(track, make('span', measured ? `${duration} ms` : '—'));
      waterfall.append(make('dt', label), row);
    }
    const size = bytes => bytes == null ? '—' : formatCaptureSize(bytes);
    const add = (a, b) => a == null || b == null ? null : a + b;
    const upload = add(response.request_header_bytes, response.request_body_bytes);
    const download = add(response.header_bytes, response.body_bytes);
    const traffic = make('dl', '', 'composer-traffic-size');
    for (const [label, bytes] of [
      [t('上传'), upload], [t('请求头文本'), response.request_header_bytes], [t('请求体'), response.request_body_bytes],
      [t('下载'), download], [t('响应头文本'), response.header_bytes], [t('响应体（传输）'), response.body_bytes],
      [t('响应体（解码）'), response.decoded_body_bytes],
    ]) traffic.append(make('dt', label), make('dd', size(bytes)));
    content.append(metadata, summary(t('用时'), `${response.duration} ms`), waterfall,
      summary(t('报文流量'), size(add(upload, download))), traffic);
    body.append(content);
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
      if (state.draft.kind === 'http' || state.draft.kind === 'rawHTTP') {
        bindAttribute(root, 'aria-label', () => t('响应'));
        root.append(make('p', () => state.sending || state.historySelection?.pending ? t('正在等待响应…') : t('尚未收到响应'), 'workspace-empty muted'));
      }
      return;
    }
    const header = make('div', '', 'workspace-view-header');
    const tabs = workspaceTabList(() => t('响应详情'));
    const tools = view.toolbar = make('div', '', 'composer-response-tools');
    const body = view.content = make('div', '', 'detail-content composer-response-content');
    header.append(tabs);
    if (response) {
      const metrics = make('p', '', 'detail-response-metrics composer-metrics');
      bindAttribute(metrics, 'aria-label', () => t('响应状态'));
      for (const value of [response.protocol, response.status, `${response.duration} ms`,
        response.body_bytes != null ? formatCaptureSize(response.body_bytes) : '']) {
        if (value) metrics.append(make('span', String(value)));
      }
      header.append(metrics);
    }
    const cookies = (response?.headers || '').split(/\r?\n/)
      .filter(line => /^set-cookie:/i.test(line)).map(line => line.slice(line.indexOf(':') + 1).trim());
    const choices = response ? {
      '响应头': response.headers, '响应体': response.body,
      '测试': (response.tests ?? []).map(test => typeof test === 'string' ? test : JSON.stringify(test)).join('\n'),
      '性能': '',
      '控制台': (response.logs ?? []).join('\n'),
      ...(cookies.length ? {'Set-Cookie': cookies.join('\n')} : {}),
      ...(state.progress ? {'事件流': state.progress.body} : {}),
    } : state.progress ? {'事件流': state.progress.body} : {'消息': state.events.join('\n\n')};
    let tab = state.draft.responseTab;
    if (!Object.hasOwn(choices, tab)) tab = response ? '响应体' : Object.keys(choices)[0];
    for (const key of Object.keys(choices)) {
      const button = workspaceTab(t(key), body, () => {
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
          notice: limited ? (response.downloadable === false ? t('响应体不完整。') : t('预览已截断，可保存完整响应体。')) : '',
        };
      }
      detail.renderBodyView(view, body, view.result, {
        redraw: () => { drawResponse(state); return view.toolbar; },
        copy: copyText,
        copyLabel: view.result.limited ? t('复制响应体预览') : null,
        save: () => saveComposerResponse(state),
        saveLabel: t('保存响应体'),
        canSave: response.downloadable !== false,
        allowWrap: true,
      });
    } else if (tab === '性能') {
      drawPerformance(body, response);
    } else {
      const value = choices[tab] || '';
      if (tab === '响应头') {
        if (response.truncated && response.body_truncated === false) body.append(make('p', () => t('响应头预览已截断。')));
        appendReadOnlyFields(body, detailHeaderFields(value), t('没有响应头'));
      } else body.append(make('pre', value || '—', 'composer-response-text'));
      const copy = workspaceIconButton(() => t('复制'), '\ue14d', () => copyText(value));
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
    controls.saveApi.disabled = Boolean(state.savingApi);
    if (controls.send) controls.send.disabled = !!(state.loading || state.sending || state.curlImport || state.volatile || state.draft.bodyIncomplete);
    if (controls.cancel) controls.cancel.hidden = !state.sending;
    if (controls.connect) {
      const connected = state.socket === 'connected';
      controls.connect.textContent = state.socket ? t('断开') : t('连接');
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
    bound(state, root, draft.kind === 'grpc' ? t('gRPC 服务 URL') : 'WebSocket URL', 'url');
    bound(state, root, draft.kind === 'grpc' ? t('元信息（每行一条）') : t('请求头'), 'headers', 'lines').rows = 4;
    const timeout = bound(state, root, () => t('超时（秒）'), 'timeout', 'number');
    timeout.min = .05;
    timeout.max = 3600;
    timeout.step = .05;
    const actions = make('div', '', 'workspace-toolbar');
    if (draft.kind === 'websocket') {
      bound(state, root, () => t('子协议'), 'subprotocols');
      const proxy = bound(state, root, () => t('通过 HTTP 代理连接'), 'websocketUseProxy', 'checkbox');
      const address = bound(state, root, () => t('HTTP 代理 URL'), 'websocketProxyURL');
      bindAttribute(address, 'placeholder', () => t('留空时使用当前代理'));
      function showProxy() { address.parentElement.hidden = !proxy.checked; }
      proxy.addEventListener('change', showProxy);
      showProxy();
      const ping = bound(state, root, () => t('Ping 间隔（秒）'), 'pingInterval', 'number');
      ping.value ||= 30;
      ping.min = 0;
      ping.max = 3600;
      const mode = bound(state, root, () => t('消息类型'), 'websocketMode', {Text: () => t('文本'), JSON: 'JSON', XML: 'XML', Base64: 'Base64', Hex: 'Hex'});
      mode.value = draft.websocketMode || 'Text';
      bound(state, root, () => t('消息内容'), 'body', 'lines').rows = 5;
      controls.connect = workspaceButton(() => t('连接'), () => {
        if (state.socket) socket(state, {type: 'disconnect'});
        else {
          state.socket = 'connecting';
          state.notice = t('正在连接');
          state.events = [];
          drawResponse(state);
          refreshComposerStatus(state);
          socket(state, {type: 'connect', draft});
        }
      });
      controls.socketSend = workspaceButton(() => t('发送消息'), () => socket(state, {type: 'send', draft}));
      actions.append(controls.connect, controls.socketSend);
    } else {
      bound(state, root, () => t('校验 TLS 证书'), 'verifyTLS', 'checkbox');
      bound(state, root, () => t('入口规范文件名（可选）'), 'protoRoot');
      controls.grpcMethod = networkInput(root, () => t('调用方法'), '', {'': () => t('请选择')});
      drawGrpcMethods(state);
      controls.grpcMethod.addEventListener('change', () => {
        state.draft.grpcMethod = controls.grpcMethod.value;
        if (!pin(state.draft.id)) persist(state);
        refreshComposerStatus(state);
      });
      const body = bound(state, root, () => t('请求消息 JSON'), 'body', 'lines');
      root.append(workspaceButton(() => t('填入消息模板'), () => {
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
          state.notice = t('服务定义已加载');
          drawGrpcMethods(state);
        });
      };
      controls.grpcStart = workspaceButton(() => t('发起调用'), () => protocolRequest(state, {type: 'grpc_start', draft, descriptor: state.schema.descriptorSet}, data => {
        state.grpc = {id: data.id, streaming: data.method?.clientStreaming, after: 0};
        state.events = [];
        state.notice = t('调用中');
        pollGrpc(state);
      }));
      controls.grpcStream = [workspaceButton(() => t('发送消息'), () => grpcCall(state, 'send')), workspaceButton(() => t('结束请求流'), () => grpcCall(state, 'finish'))];
      controls.grpcCancel = workspaceButton(() => t('取消调用'), () => grpcCall(state, 'cancel'));
      controls.grpcStart.classList.add('button-primary');
      actions.append(workspaceButton(() => t('加载本地规范'), () => load(false)), workspaceButton(() => t('服务反射'), () => load(true)),
        controls.grpcStart, ...controls.grpcStream, controls.grpcCancel);
    }
    root.append(actions);
  }

  function drawGrpcMethods(state) {
    const select = state.controls?.grpcMethod;
    if (!select) return;
    const services = state.schema?.services ?? [];
    const options = [['', t('请选择')], ...services.flatMap(service => service.methods.map(method => [method.path, method.path]))];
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
        state.notice = error || (failedCode ? ['gRPC ' + data.code, status?.message].filter(Boolean).join(' · ') : t('调用已结束'));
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

  function saveSpecification(state, close = false) {
    requestWorkspace(null, {type: 'save_spec', id: state.draft.specificationID, name: state.draft.name, source: state.draft.body}, (data, error) => {
      if (error) { state.notice = error; state.failed = true; }
      else {
        state.draft.specificationID = data.spec.id;
        state.draft.name = data.spec.name;
        state.dirty = false;
        delete state.draft.unsavedChanges;
        if (close) { byId('shell-dialog').close(); removeDraft(state); return; }
        persist(state);
        state.notice = t('规范已保存');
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
      callback(null, t('请求编辑内容超过 WebView 单次传输上限'));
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
    const save = element("button", t("校验并保存"));
    save.type = "button";
    const status = element("p");
    status.setAttribute("role", "status");
    field(panel, t("规范"), select);
    field(panel, t("名称"), name);
    field(panel, t("源码"), source);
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
      status.textContent = t("正在读取");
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
      const fresh = element("option", t("新建 Protobuf"));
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
        status.textContent = t("规范已保存");
      });
      status.textContent = t("正在校验规范");
    });
    show(null);
    dialog(t("Protobuf 规范"), panel);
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
      status.textContent = entries.length ? "" : t("暂无对比记录");
      if (!entries.length) return;
      const pairIds = pair.map(item => item.id);
      for (const [index, side] of [t("左侧"), t("右侧")].entries()) {
        const column = element("div");
        const select = element("select");
        select.setAttribute("aria-label", side);
        select.style.maxWidth = "100%";
        const item = pair[index];
        if (!item) {
          const empty = element("option", t("请选择记录"));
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
          for (const [label, message] of [[t("请求"), item.request], [t`响应 ${item.status || ""}`, item.response]]) {
            const content = element("pre", [message.headers, message.body].filter(Boolean).join("\n\n") || "—");
            content.style.whiteSpace = "pre-wrap";
            content.style.overflowWrap = "anywhere";
            column.append(element("h4", label), content);
            if (message.truncated) column.append(element("p", t("报文不完整或已截断")));
          }
        }
        columns.append(column);
      }
    }

    function load(ids, add) {
      status.textContent = t("正在读取对比报文");
      requestWorkspace(panel, {type: "comparison", ids, add}, (data, error) => {
        if (error) status.textContent = error;
        else display(data);
      });
    }

    dialog(t("对比池"), panel);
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
          state.originalDraft = structuredClone(draft);
          state.dirty = draft.unsavedChanges === true;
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
        state.notice = t('已连接');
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
      const record = requestHistory.get(message.request);
      if (record) {
        record.progress = message.progress;
        refreshRequestHistory(record);
      }
      state.notice = [state.progress.status, t('正在接收事件流'), state.progress.truncated && t('仅显示近期内容')].filter(Boolean).join(' · ');
      drawResponse(state);
      refreshComposerStatus(state);
      return;
    }
    const state = requests.get(message.request);
    requests.delete(message.request);
    if (message.type === 'request_result') {
      const record = requestHistory.get(message.request);
      if (record) {
        record.pending = false;
        record.response = message.response;
        record.error = message.error || message.response?.error;
        refreshRequestHistory(record);
      }
    }
    if (!state || !drafts.has(state.draft.id)) return;
    if (message.type === "request_draft") {
      state.loading = null;
      const draft = message.draft;
      state.draft.headers = draft?.headers ?? '';
      state.draft.body = draft?.body ?? '';
      state.draft.bodyMode = draft?.base64 ? 'Base64' : '文本';
      state.draft.bodyIncomplete = Boolean(draft?.notice || message.error);
      state.originalDraft = structuredClone(state.draft);
      state.notice = state.volatile ? t('无痕草稿仅在当前会话保留，请先另存 API。') : message.error ?? draft?.notice ?? '';
      state.failed = Boolean(message.error);
      if (state.panel) drawComposer(state);
      persist(state);
    } else if (message.type === "request_result") {
      state.sending = null;
      state.response = message.response;
      const response = state.response;
      const failure = message.error || response?.error;
      if (response && !failure && state.draft.collectionEntryID) {
        collectionResponses.set(state.draft.collectionEntryID, {response, progress: state.progress});
      }
      state.failed = Boolean(failure);
      state.notice = failure ?? '';
      drawResponse(state);
    }
    refreshComposerStatus(state);
  }

  function refreshLanguage() {
    for (const state of drafts.values()) {
      if (state.defaultName && state.draft.name === state.defaultName && !state.draft.collectionEntryID) {
        state.draft.name = state.defaultName = t('未命名');
        if (state.controls?.name) state.controls.name.value = state.draft.name;
      }
      if (state.controls) updateComposerCounts(state);
    }
    drawEnvironments();
  }
  return {refreshLanguage, open, openCollection, pin, entries, mount, close, save, openProto, openComparison, receive, prepare,
    saveActive, closeActive, importText, flushPending, collectionChanged, collectionMoved, updateEnvironments, unmount};
}
