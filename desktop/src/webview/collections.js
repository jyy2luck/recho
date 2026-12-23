function collectionTree(folders, query) {
  const ids = new Set(folders.map(folder => folder.id));
  const children = new Map();
  for (const folder of folders) {
    const parent = ids.has(folder.parent) ? folder.parent : '';
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(folder);
  }
  function branch(folder) {
    const matches = !query || folder.id.toLowerCase().includes(query);
    const requests = matches ? folder.requests : folder.requests.filter(item =>
      [item.method, item.name, item.url].join(' ').toLowerCase().includes(query));
    const branches = (children.get(folder.id) ?? []).map(branch);
    const count = folder.requests.length + branches.reduce((sum, child) => sum + child.count, 0);
    const visible = branches.filter(child => child.visible);
    return {folder, requests, count, branches: visible, visible: matches || requests.length > 0 || visible.length > 0};
  }
  return (children.get('') ?? []).map(branch).filter(item => item.visible);
}

function initializeCollections() {
  let sequence = 0;
  let index;
  let lastSavedApi;
  let newestList = 0;
  let searchText = '';
  const pending = new Map();
  const opening = new WeakMap();
  const collapsed = new Set();
  const subscribers = new Set();
  const directoryViews = new WeakMap();
  const modifier = shortcutLabel('');

  function request(action, callback = refresh, onError = error => report(error, true)) {
    const id = ++sequence;
    pending.set(id, {callback, onError});
    send({ type: 'collection', request: id, action });
  }

  function refresh() {
    const list = ++newestList;
    request({ type: 'list' }, data => {
      if (list !== newestList) return;
      index = data;
      for (const sidebar of document.querySelectorAll('.collection-sidebar, #collection-sidebar')) {
        render(sidebar, sidebar.dataset.kind);
      }
      renderSavedApi(workspaceCatalog('collections'));
      const environment = workspaceCatalog('environments');
      if (environment && !environment.saving) {
        for (const item of environment.items ?? []) item.active = item.id === index.active;
        drawWorkspaceCatalog(environment);
      }
      records.updateEnvironments(index.environments, index.active);
      updateEnvironmentDocuments(index.active);
      syncNavigationSelection();
      for (const callback of subscribers) callback(index);
    });
  }

  function receive(message) {
    const reply = pending.get(message.request);
    pending.delete(message.request);
    if (!reply) return;
    if (message.error) return reply.onError(message.error);
    reply.callback(message.data);
  }

  function read(id, callback) { request({ type: 'open', id }, callback); }

  function open(id, preview = false) {
    const group = tabs.groups[tabs.focused];
    const previous = opening.get(group);
    if (previous?.id === id && previous.active === group.active) {
      previous.preview &&= preview;
      return;
    }
    opening.delete(group);
    if (records.openCollection(id, preview)) return;
    const intent = {id, preview, active: group.active};
    opening.set(group, intent);
    function current() {
      if (opening.get(group) !== intent) return false;
      opening.delete(group);
      return group === tabs.groups[tabs.focused] && intent.active === group.active;
    }
    request({type: 'open', id}, data => {
      if (current()) records.open({saved: data.request, collectionId: id, preview: intent.preview});
    }, error => {
      if (current()) report(error, true);
    });
  }

  function previewButton(label, activate) {
    const button = workspaceButton(label, event => {
      if (event.detail < 2) activate(true);
    });
    button.addEventListener('dblclick', () => activate(false));
    return button;
  }

  function expandPath(folder) {
    const path = folder.split('/');
    let changed = false;
    while (path.length) {
      if (collapsed.delete(path.join('/'))) changed = true;
      path.pop();
    }
    return changed;
  }

  function revealSavedApi(id, folder) {
    lastSavedApi = id;
    expandPath(folder);
    refresh();
  }

  function openFolder(id, preview = false) {
    opening.delete(tabs.groups[tabs.focused]);
    const expanded = expandPath(id.slice(0, Math.max(0, id.lastIndexOf('/'))));
    openWorkbenchTab('collection', id, preview);
    if (expanded && !searchText.trim()) drawDirectories();
    if (!preview) focusTab('collection:' + id);
  }

  function folderButton(label, id) {
    return previewButton(label, preview => openFolder(id, preview));
  }

  function renderSavedApi(view) {
    if (!view?.savedApi) return;
    const folder = lastSavedApi && index?.folders.find(folder => folder.requests.some(request => request.id === lastSavedApi));
    view.savedApi.replaceChildren();
    view.savedApi.hidden = !folder;
    if (!folder) return;
    const item = folder.requests.find(request => request.id === lastSavedApi);
    const [table, body] = workspaceTable([t('最近保存的 API'), t('方法'), 'URL', t('保存位置')]);
    table.classList.add('collection-recent-api');
    const row = body.insertRow();
    row.insertCell().append(requestItem(item, false));
    for (const value of [item.method, item.url, folder.id.split('/').join(' / ')]) {
      const cell = row.insertCell();
      cell.textContent = cell.title = value ?? '';
    }
    view.savedApi.append(table);
  }

  function remove(name, type, id) {
    const folder = type === 'remove_folder';
    const label = folder ? t`删除「${name}」及其中的子文件夹和已保存 API？` : t`删除「${name}」？`;
    dialog(folder ? t`删除「${name}」` : t('确认删除'), make('p', label), () => {
      if (folder || type === 'remove_request') records.flushPending().then(removeEntry).catch(error => report(error.message, true));
      else removeEntry();
    }, t('删除'), {danger: true});
    function removeEntry() {
      request({ type, id }, data => {
        if (type === 'remove_request') removeCollectionTabs([id]);
        if (folder) removeCollectionTabs(data.requestIDs ?? [], id);
        if (type === 'remove_environment') removeEnvironmentDocument(id);
        refresh();
        const view = workspaceCatalog(type === 'remove_environment' ? 'environments' : 'collections');
        if (view) {
          loadWorkspaceCatalog(view, 0);
          if (!view.saving) {
            view.editId = null;
            view.form = null;
            view.editor.replaceChildren();
          }
        }
      });
    }
  }

  function importCollection(text, name, onSuccess, onError) {
    request({type: 'import', text, name}, data => {
      if (!data) return;
      onSuccess?.();
      refresh();
      const view = workspaceCatalog('collections');
      if (view) loadWorkspaceCatalog(view, 0);
      report([t`已导入「${data.name}」，共 ${data.requests} 个请求`, ...data.warnings].join('。'));
    }, onError);
  }

  function openCollectionImport() {
    const modal = byId('shell-dialog');
    const panel = make('div', '', 'collection-import');
    const input = make('input');
    input.type = 'file';
    input.accept = '.json,.har,.yaml,.yml';
    input.hidden = true;
    const drop = workspaceButton('', () => input.click());
    drop.className = 'collection-import-drop';
    drop.autofocus = true;
    const glyph = make('i', '\ue2c8');
    glyph.setAttribute('aria-hidden', 'true');
    const instruction = make('strong', () => t('拖拽集合文件到此处'));
    drop.append(glyph, instruction, make('span', () => t('或选择文件'), 'muted'));
    const formats = make('p', () => t('支持 Recho、Postman、Insomnia、Swagger / OpenAPI 和 HAR。单个文件最大 16 MiB。'), 'muted');
    formats.id = 'collection-import-formats';
    const error = make('p', '', 'workspace-error');
    error.id = 'collection-import-error';
    error.setAttribute('role', 'alert');
    drop.setAttribute('aria-describedby', 'collection-import-formats collection-import-error');
    const active = () => panel.isConnected && modal.open;
    const showError = message => {
      if (!active()) return report(message, true);
      drop.disabled = false;
      instruction.textContent = t('拖拽集合文件到此处');
      error.textContent = message;
      drop.focus();
    };
    async function choose(files) {
      if (drop.disabled || !files.length) return;
      if (files.length !== 1) return showError(t('每次可导入一个集合文件'));
      const file = files[0];
      if (file.size > 16 * 1024 * 1024) return showError(t('导入文件超过 16 MiB'));
      drop.disabled = true;
      error.textContent = '';
      instruction.textContent = t`正在导入 ${file.name}…`;
      try {
        const text = new TextDecoder('utf-8', {fatal: true}).decode(await file.arrayBuffer());
        if (!active()) return;
        if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/u.test(text)) return showError(t('请选择 UTF-8 文本格式的集合文件'));
        importCollection(text, file.name, () => { if (active()) modal.close(); }, showError);
      } catch {
        showError(t('无法读取文件，请选择 UTF-8 文本格式的集合文件'));
      }
    }
    input.addEventListener('change', () => {
      choose(input.files);
      input.value = '';
    });
    drop.addEventListener('dragover', event => {
      if (!Array.from(event.dataTransfer.types).includes('Files')) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = drop.disabled ? 'none' : 'copy';
      drop.classList.toggle('drag-over', !drop.disabled);
    });
    drop.addEventListener('dragleave', event => {
      if (!drop.contains(event.relatedTarget)) drop.classList.remove('drag-over');
    });
    drop.addEventListener('drop', event => {
      event.preventDefault();
      drop.classList.remove('drag-over');
      choose(event.dataTransfer.files);
    });
    panel.append(input, drop, formats, error);
    dialog(t('导入集合'), panel);
  }

  function transferWorkspace(importing) {
    const title = importing ? t('导入工作区') : t('导出工作区');
    const description = importing
      ? t('新增集合、草稿和环境，保留现有条目及当前环境。上限 16 MiB。')
      : t('导出集合、草稿、环境和 Protobuf 规范。JSON 文件内含已保存的授权与变量值，上限 16 MiB。');
    dialog(title, make('p', description), () => {
      records.flushPending().then(() => request(importing ? {type: 'import', workspace: true} : {type: 'export_workspace'}, data => {
        if (!data) return;
        if (importing) {
          records.prepare(true);
          refresh();
          for (const kind of ['collections', 'environments']) {
            const view = workspaceCatalog(kind);
            if (view) loadWorkspaceCatalog(view, 0);
          }
          report(t`已导入 ${data.collections} 个集合、${data.requests} 个请求和 ${data.environments} 个环境`);
        } else report(t`已导出「${data.name}」`);
      }));
    }, importing ? t('选择文件') : t('保存文件'));
  }

  function refreshCatalog() {
    refresh();
    const view = workspaceCatalog('collections');
    if (view) loadWorkspaceCatalog(view, view.offset);
  }

  function submitDialog(title, confirm, panel, readAction, saved) {
    const status = make('p', '', 'workspace-error');
    status.setAttribute('role', 'alert');
    panel.append(status);
    const modal = byId('shell-dialog');
    const submit = byId('shell-confirm');
    const active = () => modal.open && panel.isConnected;
    dialog(title, panel, () => {
      if (panel.disabled) return false;
      const action = readAction();
      if (!action) return false;
      status.textContent = '';
      panel.disabled = submit.disabled = true;
      request(action, data => {
        const wasOpen = active();
        if (wasOpen) modal.close();
        saved(data, wasOpen);
      }, error => {
        if (!active()) return report(error, true);
        panel.disabled = submit.disabled = false;
        status.textContent = error;
      });
      return false;
    }, confirm, {primary: true});
  }

  function nameFolder(parent = '', folder) {
    const title = folder ? t('重命名集合') : parent ? t('新建文件夹') : t('新建集合');
    const panel = make('fieldset', '', 'workspace-editor');
    const name = networkInput(panel, () => t('名称'), folder?.name ?? '');
    name.required = true;
    name.maxLength = 512;
    name.autofocus = true;
    submitDialog(title, folder ? t('保存') : t('新建'), panel, () => {
      const value = name.value.trim();
      if (!value || value.includes('/')) {
        name.setCustomValidity(t('请输入名称，名称不能包含 /'));
        name.reportValidity();
        return;
      }
      if (folder && value === folder.name) {
        byId('shell-dialog').close();
        return;
      }
      return folder ? {type: 'rename_folder', id: folder.id, name: value} : {type: 'create_folder', parent, name: value};
    }, (data, wasOpen) => {
      if (folder) collectionPathChanged(folder.id, data.id);
      refreshCatalog();
      if (!folder && wasOpen) openFolder(data.id);
    });
    name.addEventListener('input', () => name.setCustomValidity(''));
    name.select();
  }

  function collectionPathChanged(source, destination) {
    if (source === destination) return;
    const moved = path => path === source || path.startsWith(source + '/');
    for (const path of [...collapsed].filter(moved)) {
      collapsed.delete(path);
      collapsed.add(destination + path.slice(source.length));
    }
    for (const folder of index.folders.filter(folder => moved(folder.id))) {
      const path = destination + folder.id.slice(source.length);
      for (const {id} of folder.requests) records.collectionMoved(id, path);
    }
    updateCollectionTabs(source, destination);
  }

  function canMove(source, parent) {
    if (source.kind === 'request') return Boolean(parent);
    if (parent === source.id || parent.startsWith(source.id + '/')) return false;
    const destination = parent ? parent + '/' + source.label : source.label;
    return destination === source.id || !index.folders.some(folder =>
      folder.id === destination || folder.id.startsWith(destination + '/'));
  }

  function moveEntry(view, source, parent, anchor, after = false) {
    request({type: 'move', kind: source.kind, id: source.id, parent, anchor, after}, data => {
      if (source.kind === 'folder') collectionPathChanged(source.id, data.id);
      else records.collectionMoved(source.id, data.folder);
      expandPath(parent);
      view.focusMovedItem = source.kind + ':' + data.id;
      refreshCatalog();
    });
  }

  function moveCommands(view, source) {
    const siblings = source.kind === 'folder'
      ? index.folders.filter(folder => folder.parent === source.parent)
      : index.folders.find(folder => folder.id === source.parent)?.requests ?? [];
    const position = siblings.findIndex(item => item.id === source.id);
    const parents = [...(source.kind === 'folder' ? [''] : []), ...index.folders.map(folder => folder.id)];
    const choices = parents.filter(parent => canMove(source, parent));
    return [
      [t('上移'), () => moveEntry(view, source, source.parent, siblings[position - 1].id), position <= 0],
      [t('下移'), () => moveEntry(view, source, source.parent, siblings[position + 1].id, true), position >= siblings.length - 1],
      [t('移动到…'), () => ruleTreePrompt(view, t('移动到'), source.parent, parent => {
        if (parent !== source.parent) moveEntry(view, source, parent);
      }, choices.map(path => [path, path.split('/').join(' / ') || t('集合根目录')]), t('移动')),
      !choices.some(path => path !== source.parent)],
    ];
  }

  function duplicateFolder(folder) {
    request({type: 'duplicate_folder', id: folder.id}, data => {
      refreshCatalog();
      openFolder(data.id);
      report(t`已复制「${folder.name}」`);
    });
  }

  function clearFolder(folder, count) {
    const label = t`将删除「${folder.name}」中的 ${count} 个请求和所有子文件夹。`;
    dialog(t`清空「${folder.name}」`, make('p', label), () => {
      records.flushPending().then(() => request({type: 'clear_folder', id: folder.id}, data => {
        removeCollectionTabs(data.requestIDs ?? [], folder.id, false);
        refreshCatalog();
        report(t`已清空「${folder.name}」`);
      })).catch(error => report(error.message, true));
    }, t('清空'), {danger: true});
  }

  function importRequest(folder, format, initial = '', initialError = '') {
    const raw = format === 'raw';
    const curl = format === 'curl';
    const title = raw ? t('从原始报文导入') : curl ? t('从 cURL 导入') : t('粘贴请求');
    const panel = make('fieldset', '', 'workspace-editor');
    const text = ruleArea(panel, raw ? t('HTTP/1.x 请求报文') : curl ? t('cURL 命令') : t('请求 JSON、cURL 或原始报文'), initial, 8);
    text.required = true;
    text.autofocus = true;
    const url = curl ? null : networkInput(panel, () => t('服务器 URL（可选）'), '');
    if (url) url.placeholder = 'https://example.com';
    submitDialog(t`${title}到「${folder.name}」`, t('导入'), panel, () => {
      if (!text.value.trim()) return;
      return {type: 'import_request', id: folder.id, format, text: text.value, url: url?.value};
    }, (data, wasOpen) => importedRequest(folder, data, wasOpen));
    panel.querySelector('[role="alert"]').textContent = initialError;
  }

  function importedRequest(folder, data, activate = true) {
    revealSavedApi(data.id, folder.id);
    report(t`已导入请求到「${folder.name}」`);
    if (activate) records.open({saved: data.request, collectionId: data.id});
  }

  function paste(message) {
    const folder = index?.folders.find(folder => folder.id === message.collection_id);
    if (!folder) return report(t('集合不存在'), true);
    if (!message.text?.trim()) return importRequest(folder, 'auto', '', message.error);
    request({type: 'import_request', id: folder.id, text: message.text, format: 'auto'}, data => importedRequest(folder, data),
      error => importRequest(folder, 'auto', message.text, error));
  }

  function rename(item) {
    const input = make('input');
    input.value = item.name ?? '';
    input.required = true;
    bindAttribute(input, 'aria-label', () => t('请求名称'));
    dialog(t('重命名请求'), input, () => {
      if (!input.value.trim()) return false;
      request({ type: 'rename', id: item.id, name: input.value }, data => {
        records.collectionChanged(item.id, data.request?.name, item.name);
        refresh();
        const view = workspaceCatalog('collections');
        if (view?.editId) inspectWorkspaceCatalog(view, view.editId);
      });
    }, t('保存'));
    input.select();
  }

  function requestItem(item, prefix = true) {
    const row = make('div', '', 'sidebar-workspace-row');
    const name = previewButton(prefix ? `${item.method ?? ''}  ${item.name ?? item.url}` : item.name || item.url, preview => open(item.id, preview));
    name.title = item.name || item.url;
    const menu = make('details', '', 'library-item-menu');
    const toggle = make('summary', '⋯');
    bindAttribute(toggle, 'aria-label', () => t('请求操作'));
    const actions = make('div', '', 'menu-items');
    actions.append(workspaceButton(() => t('固定标签'), () => open(item.id)), workspaceButton(() => t('重命名'), () => rename(item)),
      workspaceButton(() => t('删除 API'), () => remove(item.name || item.url, 'remove_request', item.id)));
    menu.append(toggle, actions);
    row.append(name, menu);
    return row;
  }

  function attachMenu(view, row, anchor, label, choices) {
    const show = (event, target) => ruleTreeMenu(view, event, choices(), target);
    const toggle = workspaceIconButton(label, '\ue5d3', event => show(event, event.currentTarget));
    toggle.classList.add('collection-row-menu');
    toggle.setAttribute('aria-haspopup', 'menu');
    toggle.setAttribute('aria-expanded', 'false');
    toggle.dataset.collectionControl = 'menu:' + anchor.dataset.collectionControl;
    row.append(toggle);
    row.addEventListener('contextmenu', event => show(event, anchor));
    row.addEventListener('keydown', event => {
      if (event.key === 'ContextMenu' || event.shiftKey && event.key === 'F10') return show(event, event.target);
      if (event.altKey || event.shiftKey || event.repeat) return;
      const modified = event.ctrlKey || event.metaKey;
      if (modified ? !/^[ndvr]$/i.test(event.key) : event.key !== 'Delete') return;
      const key = event.key.length === 1 ? event.key.toUpperCase() : event.key;
      const shortcut = modified ? modifier + key : key;
      const entry = choices().find(choice => choice?.[4] === shortcut && !choice[2]);
      if (!entry) return;
      event.preventDefault();
      event.stopPropagation();
      entry[1]();
    });
  }

  function folderCommands(view, folder, count, node) {
    const branch = index.folders.filter(item => item.id === folder.id || item.id.startsWith(folder.id + '/'));
    const parents = new Set(branch.map(item => item.parent));
    const expandable = branch.filter(item => item.requests.length || parents.has(item.id));
    const expand = open => {
      for (const {id} of expandable) {
        if (open) collapsed.delete(id);
        else collapsed.add(id);
      }
      drawDirectories();
    };
    return [
      [t('固定标签'), () => openFolder(folder.id)],
      null,
      [t('新建 HTTP'), () => openCollectionRequest('http', folder.id), false, undefined, modifier + 'N'],
      [t('新建 WebSocket'), () => openCollectionRequest('websocket', folder.id)],
      [t('新建文件夹'), () => nameFolder(folder.id)],
      null,
      [t('从 cURL 导入…'), () => importRequest(folder, 'curl')],
      [t('从原始报文导入…'), () => importRequest(folder, 'raw')],
      [t('导出'), [
        [t('Recho 集合 JSON…'), () => exportCollectionFile(folder.id, 'recho')],
        [t('Postman 集合 JSON…'), () => exportCollectionFile(folder.id, 'postman')],
      ]],
      null,
      [t('复制新建'), () => duplicateFolder(folder), false, undefined, modifier + 'D'],
      [t('粘贴'), () => send({type: 'clipboard_read', collection_id: folder.id}), false, undefined, modifier + 'V'],
      null,
      [t('全部展开'), () => expand(true), Boolean(searchText.trim()) || !expandable.some(item => collapsed.has(item.id))],
      [t('全部折叠'), () => expand(false), Boolean(searchText.trim()) || !expandable.some(item => !collapsed.has(item.id))],
      null,
      ...moveCommands(view, node),
      null,
      [t('重命名'), () => nameFolder(folder.parent, folder), false, undefined, modifier + 'R'],
      [t('清空'), () => clearFolder(folder, count), count === 0 && branch.length === 1],
      [t('删除'), () => remove(folder.name, 'remove_folder', folder.id), false, undefined, 'Delete'],
    ];
  }

  function renderTreeRequest(view, item, parent) {
    const row = make('div', '', 'collection-request-row');
    const name = previewButton('', preview => open(item.id, preview));
    name.className = 'collection-tree-label';
    name.dataset.collectionControl = 'request:' + item.id;
    if (view.target.dataset.request === item.id) name.setAttribute('aria-current', 'page');
    const label = item.name || item.url || t('未命名');
    markCollectionRow(row, name, {kind: 'request', id: item.id, label, parent});
    name.title = item.url && item.url !== label ? label + '\n' + item.url : label;
    const method = {websocket: 'WS', rawHTTP: 'RAW', grpc: 'gRPC'}[item.kind] ?? item.method ?? 'GET';
    const indicator = make('span', method, 'collection-method');
    indicator.title = method;
    name.append(indicator, make('span', label));
    row.append(name);
    attachMenu(view, row, name, label + t('的请求操作'), () => [
      [t('固定标签'), () => open(item.id)],
      [t('复制请求'), () => read(item.id, data => copyText(JSON.stringify(data.request, null, 2)))],
      [t('复制 cURL'), () => request({type: 'copy_curl', id: item.id}, data => {
        if (!data.missing.length) return copyText(data.command);
        const message = t`缺少环境变量 ${data.missing.join(', ')}。复制后请先替换占位符再执行。`;
        dialog(t('复制 cURL'), make('p', message), () => copyText(data.command), t('复制模板'));
      })],
      null,
      ...moveCommands(view, row.collectionNode),
      null,
      [t('重命名'), () => rename(item)],
      [t('删除 API'), () => remove(label, 'remove_request', item.id)],
    ]);
    return row;
  }

  function renderBranch(view, {folder, count, branches, requests}) {
    const group = make('div', '', 'collection-branch');
    const row = make('div', '', 'collection-folder-row');
    const canExpand = Boolean(branches.length || requests.length);
    const searching = Boolean(searchText.trim());
    const expanded = !collapsed.has(folder.id) || searching;
    const toggle = workspaceButton('', () => {
      if (expanded) collapsed.add(folder.id);
      else collapsed.delete(folder.id);
      drawDirectories();
    });
    toggle.className = 'collection-disclosure';
    toggle.title = (expanded ? t('折叠') : t('展开')) + '「' + folder.name + '」';
    toggle.setAttribute('aria-label', toggle.title);
    toggle.dataset.collectionControl = 'expand:' + folder.id;
    toggle.disabled = !canExpand || searching;
    if (canExpand) toggle.setAttribute('aria-expanded', expanded);
    else toggle.dataset.empty = '';
    const name = folderButton('', folder.id);
    const parent = index.folders.some(item => item.id === folder.parent) ? folder.parent : '';
    markCollectionRow(row, name, {kind: 'folder', id: folder.id, label: folder.name, parent});
    name.className = 'collection-tree-label';
    name.dataset.collectionControl = 'folder:' + folder.id;
    name.title = folder.id.split('/').join(' / ');
    if (view.target.dataset.folder === folder.id) name.setAttribute('aria-current', 'page');
    const icon = make('span', '', 'collection-folder-icon');
    icon.setAttribute('aria-hidden', 'true');
    name.append(icon, make('span', folder.name), make('span', '(' + count + ')', 'collection-count'));
    row.append(toggle, name);
    attachMenu(view, row, name, '「' + folder.name + t('」的集合操作'), () => folderCommands(view, folder, count, row.collectionNode));
    group.append(row);
    if (canExpand && expanded) {
      const children = make('div', '', 'collection-children');
      for (const branch of branches) children.append(renderBranch(view, branch));
      for (const item of requests) children.append(renderTreeRequest(view, item, folder.id));
      group.append(children);
    }
    return group;
  }

  function markCollectionRow(row, handle, node) {
    row.dataset.collectionNode = '';
    row.collectionNode = node;
    handle.dataset.collectionDrag = '';
  }

  function attachCollectionDrag(view) {
    const {items} = view;
    let drag, mark, frame, suppressClick;
    function destination(x, y) {
      const hit = document.elementFromPoint(x, y);
      if (!items.contains(hit)) return;
      const row = hit.closest('[data-collection-node]');
      const target = row?.collectionNode;
      const source = drag.row.collectionNode;
      if (!target) return hit === items && canMove(source, '') ? {row: items, parent: '', side: 'inside'} : undefined;
      if (row === drag.row) return;
      const {top, height} = row.getBoundingClientRect();
      const offset = (y - top) / height;
      const inside = target.kind === 'folder' && offset >= 0.25 && offset <= 0.75;
      if (!inside && source.kind !== target.kind) return;
      const parent = inside ? target.id : target.parent;
      if (!canMove(source, parent)) return;
      const after = offset > 0.5;
      return inside ? {row, parent, side: 'inside'}
        : {row, parent, anchor: target.id, after, side: after ? 'after' : 'before'};
    }
    function paint() {
      const {preview, x, y} = drag;
      preview.style.left = Math.min(x + 12, innerWidth - preview.offsetWidth - 4) + 'px';
      preview.style.top = Math.min(y + 12, innerHeight - preview.offsetHeight - 4) + 'px';
      mark?.row.removeAttribute('data-collection-drop');
      mark = destination(x, y);
      if (mark) mark.row.dataset.collectionDrop = mark.side;
    }
    function scroll() {
      frame = undefined;
      const {top, bottom, left, right} = items.getBoundingClientRect();
      const {x, y} = drag;
      if (x < left || x >= right || y < top || y >= bottom) return;
      const before = items.scrollTop;
      items.scrollTop += y < top + 24 ? -8 : y > bottom - 24 ? 8 : 0;
      if (items.scrollTop === before) return;
      paint();
      frame = requestAnimationFrame(scroll);
    }
    function stop() {
      if (!drag) return;
      const {pointer, row, preview} = drag;
      drag = undefined;
      preview?.remove();
      row.removeAttribute('data-collection-dragged');
      mark?.row.removeAttribute('data-collection-drop');
      mark = undefined;
      cancelAnimationFrame(frame);
      frame = undefined;
      if (items.hasPointerCapture(pointer)) items.releasePointerCapture(pointer);
    }
    view.cancelCollectionDrag = stop;
    items.onpointerdown = event => {
      suppressClick = false;
      const handle = event.target.closest('[data-collection-drag]');
      if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || !handle) return;
      drag = {handle, row: handle.closest('[data-collection-node]'), pointer: event.pointerId, x: event.clientX, y: event.clientY};
    };
    items.onpointermove = event => {
      if (!drag || event.pointerId !== drag.pointer) return;
      if (!event.buttons) return stop();
      if (!drag.preview) {
        if (Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5) return;
        suppressClick = true;
        closeRuleTreeMenu?.();
        drag.handle.focus({preventScroll: true});
        items.setPointerCapture(drag.pointer);
        drag.row.dataset.collectionDragged = '';
        drag.preview = make('div', drag.row.collectionNode.label, 'workbench-tab-drag-preview');
        drag.preview.setAttribute('aria-hidden', 'true');
        document.body.append(drag.preview);
      }
      drag.x = event.clientX;
      drag.y = event.clientY;
      paint();
      if (!frame) frame = requestAnimationFrame(scroll);
    };
    items.onpointerup = event => {
      if (!drag || event.pointerId !== drag.pointer) return;
      const source = drag.row.collectionNode;
      const place = drag.preview && destination(event.clientX, event.clientY);
      stop();
      if (place) moveEntry(view, source, place.parent, place.anchor, place.after);
    };
    items.onpointerleave = () => { if (drag && !drag.preview) stop(); };
    items.onpointercancel = items.onlostpointercapture = stop;
    items.onkeydown = event => {
      if (event.key !== 'Escape' || !drag?.preview) return;
      event.preventDefault();
      event.stopPropagation();
      stop();
    };
    items.addEventListener('click', event => {
      if (!suppressClick || !event.detail) return;
      event.preventDefault();
      event.stopPropagation();
    }, true);
  }

  function drawDirectory(view) {
    const {items, search} = view;
    const active = document.activeElement;
    const focus = view.focusMovedItem && (items.contains(active) || active === document.body)
      ? view.focusMovedItem : items.contains(active) ? active.dataset.collectionControl : undefined;
    view.focusMovedItem = undefined;
    view.cancelCollectionDrag();
    const scroll = items.scrollTop;
    if (search.value !== searchText) search.value = searchText;
    items.replaceChildren();
    if (!index) return items.append(make('p', () => t('正在读取…'), 'muted'));
    const branches = collectionTree(index.folders, searchText.trim().toLowerCase());
    for (const branch of branches) items.append(renderBranch(view, branch));
    if (!branches.length) {
      items.append(make('p', searchText ? t('没有匹配的集合或请求') : t('暂无集合'), 'muted'));
      if (searchText) items.append(workspaceButton(() => t('清除搜索'), () => {
        searchText = '';
        drawDirectories();
        search.focus();
      }));
    }
    items.scrollTop = scroll;
    if (focus) items.querySelector('[data-collection-control="' + CSS.escape(focus) + '"]')?.focus({preventScroll: true});
  }

  function drawDirectories() {
    for (const sidebar of document.querySelectorAll('.collection-directory')) drawDirectory(directoryViews.get(sidebar));
  }

  function selectDirectory(sidebar, folder, request) {
    if (sidebar.dataset.folder === folder && sidebar.dataset.request === request) return;
    sidebar.dataset.folder = folder;
    sidebar.dataset.request = request;
    sidebar.querySelector('[aria-current="page"]')?.removeAttribute('aria-current');
    const active = folder ? 'folder:' + folder : request ? 'request:' + request : '';
    if (active) sidebar.querySelector('[data-collection-control="' + CSS.escape(active) + '"]')?.setAttribute('aria-current', 'page');
  }

  function renderDirectory(sidebar) {
    let view = directoryViews.get(sidebar);
    if (!view) {
      sidebar.classList.add('collection-directory');
      const header = make('header', '', 'collection-sidebar-header');
      const search = make('input');
      search.type = 'search';
      bindAttribute(search, 'placeholder', () => t('搜索集合、文件夹和请求'));
      bindAttribute(search, 'aria-label', () => search.placeholder);
      search.addEventListener('input', () => {
        searchText = search.value;
        drawDirectories();
      });
      const items = make('div', '', 'collection-tree');
      items.setAttribute('role', 'group');
      bindAttribute(items, 'aria-label', () => t('集合目录'));
      view = {target: sidebar, items, search};
      attachCollectionDrag(view);
      const more = workspaceIconButton(() => t('更多集合操作'), '\ue5d3', event => ruleTreeMenu(view, event, [
        [t('集合总览'), () => openWorkbenchTab('page', 'collections')],
        [t('从剪贴板导入'), () => action('import-clipboard')],
        [t('导入工作区…'), () => transferWorkspace(true)],
        [t('导出工作区…'), () => transferWorkspace(false)],
      ]));
      more.setAttribute('aria-haspopup', 'menu');
      more.setAttribute('aria-expanded', 'false');
      header.append(make('strong', () => t('集合')), workspaceIconButton(() => t('新建集合'), '\ue2cc', () => nameFolder()),
        workspaceIconButton(() => t('导入集合'), '\ue890', openCollectionImport), more);
      sidebar.replaceChildren(header, search, items);
      directoryViews.set(sidebar, view);
    }
    drawDirectory(view);
  }

  function render(sidebar, kind) {
    if (kind === 'collections') return renderDirectory(sidebar);
    if (kind === 'environments') {
      const focused = sidebar.contains(document.activeElement) ? document.activeElement : null;
      const header = make('header', '', 'collection-sidebar-header');
      const create = workspaceIconButton(() => t('新建环境'), '\ue145', () => openEnvironment());
      header.append(make('strong', () => t('环境变量')), create);
      const list = make('div', '', 'navigation-environments');
      if (!index?.environments.length) {
        list.append(make('p', () => index ? t('暂无环境变量') : t('正在读取…'), 'muted'));
      }
      for (const environment of index?.environments ?? []) {
        const row = make('div', '', 'sidebar-workspace-row');
        const name = previewButton(environment.name, preview => openEnvironment(environment, preview));
        name.dataset.environment = environment.id;
        name.title = environment.name;
        const active = index.active === environment.id;
        const id = environment.id;
        const fixed = id === 'global';
        const activate = () => request({type: 'select_environment', id: active ? null : id});
        name.prepend(make('i', fixed ? '\ue80b' : '\ue1db'));
        row.append(name);
        if (fixed) row.append(make('i', '\ue897'));
        else {
          const select = make('input');
          select.type = 'checkbox';
          select.checked = active;
          select.dataset.environmentChoice = id;
          select.setAttribute('aria-label', t('激活 ') + environment.name);
          select.addEventListener('click', event => {
            event.preventDefault();
            activate();
          });
          row.append(select);
          row.draggable = true;
          row.ondragstart = event => event.dataTransfer.setData('application/x-recho-environment', id);
          row.ondragover = event => {
            if (event.dataTransfer.types.includes('application/x-recho-environment')) event.preventDefault();
          };
          row.ondrop = event => {
            event.preventDefault();
            const from = event.dataTransfer.getData('application/x-recho-environment');
            if (from && from !== id) request({type: 'move_environment', id: from, target: id});
          };
        }
        const rename = () => {
          const form = make('div', '', 'workspace-editor');
          const input = networkInput(form, () => t('名称'), environment.name);
          dialog(t('重命名环境'), form, () => request({type: 'rename_environment', id, name: input.value}, () => {
            const panel = tabPanels.get('item:environments:' + id);
            if (panel) {
              navigationDocuments.get('environments:' + id).title = input.value.trim();
              inspectWorkspaceCatalog(panel.environmentEditor, id);
              drawWorkbenchTabs();
            }
            refresh();
          }));
          input.select();
        };
        row.oncontextmenu = event => ruleTreeMenu({target: sidebar}, event, [
          ...fixed ? [] : [[active ? t('取消激活') : t('激活'), activate], null],
          [t('复制'), () => request({type: 'copy_environment', id})],
          [t('导出'), () => request({type: 'export_environment', id})], null,
          [t('重命名'), rename, fixed || tabPanels.get('item:environments:' + id)?.dataset.dirty === 'true'],
          [t('删除'), () => remove(environment.name, 'remove_environment', id), fixed],
        ], name);
        list.append(row);
      }
      sidebar.replaceChildren(header, list);
      if (focused) {
        const controls = [...list.querySelectorAll('button,input')];
        const replacement = focused.dataset.environment !== undefined
          ? controls.find(button => button.dataset.environment === focused.dataset.environment)
          : focused.dataset.environmentChoice && controls.find(button =>
            button.dataset.environmentChoice === focused.dataset.environmentChoice);
        (replacement ?? create).focus({preventScroll: true});
      }
      return;
    }
  }

  return { render, refresh, receive, open, read, remove, importCollection, requestItem, revealSavedApi, renderSavedApi,
    folderButton, paste, selectDirectory, create: () => nameFolder(), folders: () => index?.folders ?? [],
    folder: id => index?.folders.find(folder => folder.id === id),
    subscribe(callback) {
      subscribers.add(callback);
      return () => subscribers.delete(callback);
    },
    request(action, callback) {
      return callback ? request(action, callback, error => callback(null, error)) : request(action);
    },
  };
}
