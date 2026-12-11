function initializeCollections() {
  let sequence = 0;
  let index;
  let lastSavedApi;
  const pending = new Map();
  const collapsed = new Set();

  function request(action, callback = refresh) {
    const id = ++sequence;
    pending.set(id, callback);
    send({ type: 'collection', request: id, action });
  }

  function refresh() {
    request({ type: 'list' }, data => {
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
    });
  }

  function receive(message) {
    const callback = pending.get(message.request);
    pending.delete(message.request);
    if (!callback) return;
    if (message.error) return report(message.error, true);
    callback(message.data);
  }

  function read(id, callback) { request({ type: 'open', id }, callback); }

  function open(id) {
    read(id, data => records.open({ saved: data.request, collectionId: id }));
  }

  function revealSavedApi(id, folder) {
    lastSavedApi = id;
    const path = folder.split('/');
    while (path.length) {
      collapsed.delete(path.join('/'));
      path.pop();
    }
    refresh();
  }

  function renderSavedApi(view) {
    if (!view?.savedApi) return;
    const folder = lastSavedApi && index?.folders.find(folder => folder.requests.some(request => request.id === lastSavedApi));
    view.savedApi.replaceChildren();
    view.savedApi.hidden = !folder;
    if (!folder) return;
    const item = folder.requests.find(request => request.id === lastSavedApi);
    const [table, body] = workspaceTable(['最近保存的 API', '方法', 'URL', '保存位置']);
    const row = body.insertRow();
    row.insertCell().append(requestItem(item, false));
    for (const value of [item.method, item.url, folder.id.split('/').join(' / ')]) row.insertCell().textContent = value ?? '';
    view.savedApi.append(table);
  }

  function remove(name, type, id) {
    const folder = type === 'remove_folder';
    const label = folder ? `删除「${name}」及其中的子文件夹和已保存 API？` : `删除「${name}」？`;
    dialog('确认删除', make('p', label), () => {
      if (folder || type === 'remove_request') records.flushPending().then(removeEntry);
      else removeEntry();
    }, '删除');
    function removeEntry() {
      request({ type, id }, data => {
        if (type === 'remove_request') records.collectionChanged(id);
        for (const requestId of data.requestIDs ?? []) records.collectionChanged(requestId);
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

  function importCollection(text) {
    request({type: 'import', text}, data => {
      if (!data) return;
      refresh();
      const view = workspaceCatalog('collections');
      if (view) loadWorkspaceCatalog(view, 0);
      report([`已导入「${data.name}」，共 ${data.requests} 个请求`, ...data.warnings].join('。'));
    });
  }

  function exportCollection(folder) {
    request({type: 'export', id: folder.id}, data => {
      if (data) report(`已导出「${data.name}」`);
    });
  }

  function transferWorkspace(importing) {
    const title = importing ? '导入工作区' : '导出工作区';
    const description = importing
      ? '新增集合、草稿和环境，保留现有条目及当前环境。上限 16 MiB。'
      : '导出集合、草稿、环境和 Protobuf 规范。JSON 文件内含已保存的授权与变量值，上限 16 MiB。';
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
          report(`已导入 ${data.collections} 个集合、${data.requests} 个请求和 ${data.environments} 个环境`);
        } else report(`已导出「${data.name}」`);
      }));
    }, importing ? '选择文件' : '保存文件');
  }

  function rename(item) {
    const input = make('input');
    input.value = item.name ?? '';
    input.required = true;
    input.setAttribute('aria-label', '请求名称');
    dialog('重命名请求', input, () => {
      if (!input.value.trim()) return false;
      request({ type: 'rename', id: item.id, name: input.value }, data => {
        records.collectionChanged(item.id, data.request?.name, item.name);
        refresh();
        const view = workspaceCatalog('collections');
        if (view?.editId) inspectWorkspaceCatalog(view, view.editId);
      });
    }, '保存');
    input.select();
  }

  function requestItem(item, prefix = true) {
    const row = make('div', '', 'sidebar-workspace-row');
    const name = workspaceButton(prefix ? `${item.method ?? ''}  ${item.name ?? item.url}` : item.name || item.url, () => open(item.id));
    name.title = item.name || item.url;
    const menu = make('details', '', 'library-item-menu');
    const toggle = make('summary', '⋯');
    toggle.setAttribute('aria-label', '请求操作');
    const actions = make('div', '', 'menu-items');
    actions.append(workspaceButton('重命名', () => rename(item)),
      workspaceButton('删除 API', () => remove(item.name || item.url, 'remove_request', item.id)));
    menu.append(toggle, actions);
    row.append(name, menu);
    return row;
  }

  function render(sidebar, kind) {
    sidebar.replaceChildren();
    if (!index) return sidebar.append(make('p', '正在读取…', 'muted'));
    const inspect = (id, parent) => {
      const view = workspaceCatalog(kind);
      if (!view) return;
      if (id) inspectWorkspaceCatalog(view, id);
      else editWorkspaceCatalog(view, null, parent);
    };
    if (kind === 'environments') {
      const select = (label, id) => {
        const option = workspaceButton(label, () => request({ type: 'select_environment', id }));
        option.setAttribute('aria-pressed', (index.active ?? null) === id);
        return option;
      };
      const list = make('div', '', 'side-items');
      list.append(select('无环境', null));
      for (const environment of index.environments) {
        const row = make('div', '', 'sidebar-workspace-row');
        const edit = workspaceButton('编辑', () => inspect(environment.id));
        edit.setAttribute('aria-label', `编辑 ${environment.name}`);
        row.append(select(environment.name, environment.id), edit);
        list.append(row);
      }
      list.append(workspaceButton('新建环境变量', () => inspect()));
      sidebar.append(list);
      return;
    }
    const ids = new Set(index.folders.map(folder => folder.id));
    const children = new Map();
    for (const folder of index.folders) {
      const parent = ids.has(folder.parent) ? folder.parent : '';
      if (!children.has(parent)) children.set(parent, []);
      children.get(parent).push(folder);
    }
    function renderFolder(folder) {
      const contents = make('div', '', 'side-items');
      for (const item of folder.requests) contents.append(requestItem(item));
      for (const child of children.get(folder.id) ?? []) contents.append(renderFolder(child));
      const menu = make('details', '', 'library-item-menu');
      const toggle = make('summary', '⋯');
      toggle.setAttribute('aria-label', `「${folder.name}」集合操作`);
      const actions = make('div', '', 'menu-items');
      actions.append(workspaceButton('编辑集合', () => inspect(folder.id)),
        workspaceButton('新建子文件夹', () => inspect(null, folder.id)),
        workspaceButton('导出集合 JSON…', () => exportCollection(folder)));
      if (folder.id !== '我的集合') {
        actions.append(workspaceButton('删除集合', () => remove(folder.name, 'remove_folder', folder.id)));
      }
      menu.append(toggle, actions);
      contents.prepend(menu);
      const group = section(folder.name, contents);
      group.open = !collapsed.has(folder.id);
      group.addEventListener('toggle', () => {
        if (group.open) collapsed.delete(folder.id);
        else collapsed.add(folder.id);
      });
      return group;
    }
    for (const folder of children.get('') ?? []) sidebar.append(renderFolder(folder));
    const controls = make('div', '', 'side-items');
    controls.append(workspaceButton('新建文件夹', () => inspect()),
      workspaceButton('导入集合 JSON…', () => importCollection()),
      workspaceButton('从剪贴板导入', () => action('import-clipboard')),
      workspaceButton('导入工作区…', () => transferWorkspace(true)),
      workspaceButton('导出工作区…', () => transferWorkspace(false)));
    sidebar.append(controls);
  }

  return { render, refresh, receive, open, read, remove, importCollection, requestItem, revealSavedApi, renderSavedApi, folders: () => index?.folders ?? [] };
}
