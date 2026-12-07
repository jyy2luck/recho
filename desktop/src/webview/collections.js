function initializeCollections() {
  let sequence = 0;
  let index;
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
      const sidebar = byId('collection-sidebar');
      if (sidebar) render(sidebar, sidebar.dataset.kind);
      if (activeCatalog?.kind === 'environments' && activeCatalog.target.isConnected && !activeCatalog.saving) {
        for (const item of activeCatalog.items ?? []) item.active = item.id === index.active;
        drawWorkspaceCatalog(activeCatalog);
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

  function open(id) {
    request({ type: 'open', id }, data => records.open({ saved: data.request, collectionId: id }));
  }

  function remove(name, type, id) {
    dialog('确认删除', make('p', `删除「${name}」？`), () => request({ type, id }, () => {
      if (type === 'remove_request') records.collectionChanged(id);
      refresh();
      if (activeCatalog?.target.isConnected && ['collections', 'environments'].includes(activeCatalog.kind)) {
        activeCatalog.editId = null;
        activeCatalog.editor.replaceChildren();
        loadWorkspaceCatalog(activeCatalog, 0);
      }
    }), '删除');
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
        if (activeCatalog?.editId) inspectWorkspaceCatalog(activeCatalog, activeCatalog.editId);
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
    const actions = make('div', '', 'library-item-actions');
    actions.append(workspaceButton('重命名', () => rename(item)),
      workspaceButton('删除 API', () => remove(item.name || item.url, 'remove_request', item.id)));
    menu.addEventListener('click', event => { if (event.target.closest('button')) menu.open = false; });
    menu.append(toggle, actions);
    row.append(name, menu);
    return row;
  }

  function render(sidebar, kind) {
    sidebar.replaceChildren();
    if (!index) return sidebar.append(make('p', '正在读取…', 'muted'));
    const inspect = id => {
      if (byId('workspace-page').querySelector('.composer-workspace')) navigate(kind, true);
      if (activeCatalog?.kind !== kind || !activeCatalog.target.isConnected || !activeCatalog.target.contains(activeCatalog.editor)) renderWorkspace(kind);
      if (id) inspectWorkspaceCatalog(activeCatalog, id);
      else editWorkspaceCatalog(activeCatalog, null);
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
    for (const folder of index.folders) {
      const contents = make('div', '', 'side-items');
      for (const item of folder.requests) contents.append(requestItem(item));
      if (folder.id !== '我的集合' && !folder.requests.length && !index.folders.some(item => item.parent === folder.id)) {
        contents.append(workspaceButton('删除空集合', () => remove(folder.name, 'remove_folder', folder.id)));
      }
      const group = section(folder.id, contents);
      group.open = !collapsed.has(folder.id);
      group.addEventListener('toggle', () => {
        if (group.open) collapsed.delete(folder.id);
        else collapsed.add(folder.id);
      });
      sidebar.append(group);
    }
    const controls = make('div', '', 'side-items');
    controls.append(workspaceButton('新建文件夹', () => inspect()),
      workspaceButton('导入请求 JSON', () => action('import-clipboard')));
    sidebar.append(controls);
  }

  return { render, refresh, receive, open, remove, requestItem, folders: () => index?.folders ?? [] };
}
