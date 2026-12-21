function initializeLibrary() {
  let request = 0;
  const pending = new Map();
  let model;
  let view;

  function sendAction(action, callback, file = false) {
    const id = ++request;
    pending.set(id, callback);
    send(file
      ? { type: 'library_file', request: id, export: action.export }
      : { type: 'library', request: id, action });
  }

  function current() {
    return view?.root.isConnected && !view.root.closest('[hidden]') ? view : null;
  }

  function setModel(data) {
    model = data;
    if (current()) render();
  }

  function refresh() {
    sendAction({ type: 'list' }, setModel);
  }

  function open(compare = false, id = '') {
    const root = make('section', '', 'library-workspace');
    view = { root, compare, id, folder: '', preview: null };
    showWorkbenchPanel(root);
    render();
    refresh();
    if (id && !compare) openPreview(id);
  }

  function openPreview(id) {
    const active = view;
    active.id = id;
    active.preview = null;
    render();
    sendAction({ type: 'preview', id }, data => {
      if (current() !== active || active.id !== id) return;
      active.preview = data;
      render();
    });
  }

  function edit(title, submit, item) {
    const panel = make('div', '', 'workspace-editor');
    const name = make('input');
    name.value = item?.name ?? '';
    name.required = true;
    const titleLabel = make('label', t('名称'));
    titleLabel.append(name);
    panel.append(titleLabel);
    const folder = make('input');
    if (item) {
      folder.value = item.folder ?? '';
      const folderLabel = make('label', t('文件夹'));
      folderLabel.append(folder);
      panel.append(folderLabel);
    } else name.placeholder = t('使用 / 建立层级');
    dialog(title, panel, () => {
      if (!name.value.trim()) return false;
      submit(name.value, folder.value);
    }, t('保存'));
  }

  function confirm(title, description, action) {
    dialog(title, make('p', description), () => sendAction(action, setModel));
  }

  function render(focusTab = false) {
    const { root, compare, folder, id, preview } = view;
    focusTab ||= root.contains(document.activeElement) && document.activeElement.getAttribute('role') === 'tab';
    const controls = make('div', '', 'library-toolbar');
    const returnButton = workspaceButton(t('返回抓包'), () => navigate('capture', true));
    controls.append(returnButton, make('h2', t('书签与对比池')), workspaceButton(t('刷新书签库'), refresh));
    const tablist = make('div', '', 'view-tabs');
    tablist.setAttribute('role', 'tablist');
    tablist.setAttribute('aria-label', t('书签与对比池'));
    const content = make('div', '', 'library-content');
    content.id = 'library-view-content';
    content.setAttribute('role', 'tabpanel');
    content.tabIndex = 0;
    const tabs = [['bookmarks', t('书签'), false], ['pool', t('对比池'), true]].map(([key, label, showPool]) => {
      const tab = workspaceButton(label, () => { view.compare = showPool; render(true); });
      tab.className = 'view-tab';
      tab.id = 'library-tab-' + key;
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-controls', content.id);
      tab.setAttribute('aria-selected', compare === showPool);
      tab.tabIndex = compare === showPool ? 0 : -1;
      return tab;
    });
    const selected = tabs[Number(compare)];
    content.setAttribute('aria-labelledby', selected.id);
    tablist.append(...tabs);
    tablist.addEventListener('keydown', handleViewTabKey);
    root.replaceChildren(controls, tablist, content);
    if (focusTab) selected.focus({preventScroll: true});
    if (!model) return content.append(make('p', t('正在读取书签库…'), 'muted'));
    for (const [label, save] of [[t('导入书签库'), false], [t('导出书签库'), true]]) {
      controls.append(workspaceButton(label, () => sendAction({ export: save }, data => {
        if (!data?.written) return;
        report(save ? t('已导出书签库') : t('已导入书签库'));
        if (!save) refresh();
      }, true)));
    }
    if (!compare) {
      const folders = selectOptions([['', t('全部文件夹')], ...model.folders.map(name => [name, name])], folder);
      folders.setAttribute('aria-label', t('文件夹'));
      folders.addEventListener('change', () => { view.folder = folders.value; render(); });
      const remove = workspaceButton(t('删除文件夹'), () => confirm(t('删除文件夹'), t`删除「${folder}」和其中的书签？`, { type: 'remove_folder', name: folder }));
      remove.disabled = !folder;
      controls.append(folders, workspaceButton(t('新建文件夹'), () => edit(t('新建文件夹'), name => sendAction({ type: 'add_folder', name }, setModel))), remove);
    }
    const list = make('aside', '', 'library-entries');
    const detail = make('div', '', 'library-preview');
    content.append(list, detail);
    for (const item of compare ? model.pool : model.bookmarks) {
      if (!compare && folder && item.folder !== folder && !item.folder?.startsWith(folder + '/')) continue;
      const row = make('div', '', 'library-item');
      if (compare) {
        const toggle = make('input');
        toggle.type = 'checkbox';
        toggle.setAttribute('aria-label', t`对比 ${item.name}`);
        toggle.checked = model.pair?.includes(item.id) ?? false;
        toggle.addEventListener('change', () => sendAction({ type: 'toggle_pair', id: item.id }, setModel));
        row.append(toggle);
      }
      const name = workspaceButton(item.name || item.id, () => {
        if (compare) { view.id = item.id; render(); }
        else openPreview(item.id);
      });
      name.title = item.name;
      name.setAttribute('aria-pressed', item.id === id);
      const menu = make('details', '', 'library-item-menu');
      const summary = make('summary', '⋯');
      summary.setAttribute('aria-label', t`${item.name} 的操作`);
      const choices = make('div', '', 'menu-items');
      const replay = () => sendAction({ type: 'replay', id: item.id, compare }, saved => records.open({ saved }));
      choices.append(workspaceButton(t('编辑请求'), replay));
      if (!compare) {
        choices.append(workspaceButton(t('重命名或移动'), () => edit(t('编辑书签'), (name, folder) =>
          sendAction({ type: 'edit', id: item.id, name, folder }, setModel), item)));
        choices.append(workspaceButton(t('加入对比池'), () => sendAction({ type: 'add_to_pool', id: item.id }, setModel)));
        if (id === item.id) detail.append(make('h3', item.name), workspaceButton(t('编辑请求'), replay));
      }
      choices.append(workspaceButton(compare ? t('移出对比池') : t('删除书签'), () => confirm(
        compare ? t('移出对比池') : t('删除书签'), item.name, { type: 'remove', id: item.id, compare })));
      menu.append(summary, choices);
      row.append(name, menu);
      if (!compare && item.folder) row.append(make('small', item.folder, 'muted'));
      list.append(row);
    }
    const hasEntries = list.childElementCount > 0;
    if (!hasEntries) {
      const empty = compare ? t('暂无对比记录') : folder ? t('此文件夹暂无书签') : t('暂无书签');
      list.append(make('p', empty, 'muted workspace-empty'));
    }
    const output = compare ? model.diff : preview;
    if (output) {
      if (output.partial) detail.append(make('p', t('包含不完整正文，仅显示已保存内容。'), 'library-partial'));
      if (compare && output.text == null) {
        detail.append(make('p', t('报文超过逐行对比上限，可分别查看两份报文。'), 'muted'));
        for (const [label, key] of [[t('第一份报文'), 'before'], [t('第二份报文'), 'after']]) {
          const section = make('details');
          section.append(make('summary', label), make('pre', output[key]));
          detail.append(section);
        }
      } else if (compare) {
        const text = make('pre');
        const lines = document.createDocumentFragment();
        for (const line of output.text.split('\n')) lines.append(make('span', line + '\n', line[0] === '+' ? 'diff-added' : line[0] === '-' ? 'diff-removed' : ''));
        text.append(lines);
        detail.append(text);
      } else detail.append(make('pre', output.text));
    } else if (hasEntries) detail.append(make('p', compare ? t('选择两条记录逐行对比。') : t('选择书签查看已保存的请求和响应。'), 'muted'));
  }

  function receive(message) {
    if (message.type === 'library_changed') return refresh();
    const callback = pending.get(message.request);
    pending.delete(message.request);
    if (!callback) return;
    if (message.error) return report(message.error, true);
    callback(message.data);
  }

  return { open, refresh, receive };
}
