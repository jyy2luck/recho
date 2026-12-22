function openCollectionRequest(kind, folderId) {
  collections.request({type: 'create_request', id: folderId, kind}, (entry, error) => {
    if (error) return report(error, true);
    collections.revealSavedApi(entry.id, folderId);
    records.open({saved: entry.request, collectionId: entry.id});
  });
}

function exportCollectionFile(folderId, format) {
  const save = () => collections.request({type: 'export', id: folderId, format}, (data, error) => {
    if (error) return report(error, true);
    if (data) report(t('已导出「') + data.name + '」');
  });
  if (format === 'postman') {
    dialog(t('导出 Postman 集合'), make('p', () => t('将导出 HTTP 请求及其授权和变量值。其他协议、脚本和二进制正文请用 Recho 格式保留。')), save, t('选择保存位置'));
  } else save();
}

function mountCollectionDetail(panel, id) {
  const root = make('div', '', 'collection-document');
  const header = make('header', '', 'collection-document-header');
  const heading = make('h2', id.split('/').at(-1));
  heading.title = id.split('/').join(' / ');
  const save = workspaceButton(() => t('保存集合设置'), saveSettings);
  save.classList.add('button-primary');
  save.disabled = true;
  header.append(heading, save);
  const status = make('p', () => t('正在读取集合…'), 'collection-document-status muted');
  status.setAttribute('role', 'status');
  const tabs = workspaceTabList(() => t('集合设置'));
  root.append(header, tabs, status);
  panel.replaceChildren(root);
  let disposed = false;
  let saving = false;
  let original;
  let readSettings;

  function snapshot(settings) {
    const separator = id.lastIndexOf('/');
    return {id, name: id.slice(separator + 1), parent: separator < 0 ? '' : id.slice(0, separator), settings};
  }

  function saveSettings() {
    if (!original || saving) return;
    saving = save.disabled = true;
    status.textContent = t('正在保存…');
    const settings = readSettings();
    collections.request({type: 'save_settings', id, settings, expected: original}, (data, error) => {
      if (disposed) return;
      saving = false;
      status.textContent = error || t('集合设置已保存');
      status.classList.toggle('workspace-error', Boolean(error));
      if (!error) original = snapshot(data.settings);
      save.disabled = Boolean(!error && JSON.stringify(settings) === JSON.stringify(readSettings()));
    });
  }

  const protocols = [
    ['http', 'HTTP', '\ue163'], ['rawHTTP', 'HTTP 报文', '\ue86f'], ['websocket', 'WebSocket', '\ue157'],
  ];
  const counts = new Map();
  function refreshCounts() {
    const folders = collections.folders().filter(folder => folder.id === id || folder.id.startsWith(id + '/'));
    const requests = folders.flatMap(folder => folder.requests);
    for (const [kind, output] of counts) {
      output.firstChild.data = String(requests.filter(request => (request.kind || 'http') === kind).length);
    }
  }

  function render(data) {
    original = snapshot(data.settings);
    status.textContent = '';
    const settings = data.settings || {};
    const overview = make('section', '', 'collection-document-pane collection-overview');
    const actions = make('div', '', 'collection-actions');
    const apis = make('section');
    const downloads = make('section');
    apis.append(make('h3', () => t('API 请求')));
    downloads.append(make('h3', () => t('生成与导出')));
    function actionRow(name, icon, description, action, plus = false) {
      const button = workspaceButton('', action);
      button.className = 'collection-action';
      const glyph = make('i', icon);
      const mark = make('i', plus ? '\ue145' : '\ue5c8');
      for (const item of [glyph, mark]) item.setAttribute('aria-hidden', 'true');
      const label = make('span');
      label.append(make('span', name), description);
      button.append(glyph, label, mark);
      return button;
    }
    for (const [kind, name, icon] of protocols) {
      const count = make('small', '0', 'muted');
      count.append(make('span', () => t(' 个请求')));
      counts.set(kind, count);
      apis.append(actionRow(() => t('新建 ') + t(name), icon, count, () => openCollectionRequest(kind, id), true));
    }
    for (const [format, title, note, icon] of [
      ['markdown', () => t('生成 Markdown 文档'), () => t('集合说明与请求目录'), '\ue873'],
      ['recho', () => t('导出 Recho 集合'), () => t('保留集合的请求与设置'), '\ue2c4'],
      ['postman', () => t('导出 Postman 集合'), () => t('Postman v2.1 格式'), '\ue2c4'],
    ]) {
      downloads.append(actionRow(title, icon, make('small', note, 'muted'), () => exportCollectionFile(id, format)));
    }
    actions.append(apis, downloads);
    const docs = make('section', '', 'collection-description');
    const toolbar = make('header', '', 'workspace-toolbar');
    const docHeading = make('h3', () => t('集合说明'));
    const preview = make('article', '', 'rule-help collection-description-preview');
    const description = ruleArea(docs, () => t('集合说明'), settings.description ?? '', 8);
    description.parentElement.firstChild.remove();
    bindAttribute(description, 'aria-label', () => t('集合说明'));
    bindAttribute(description, 'placeholder', () => t('使用 Markdown 编写集合说明'));
    let editing = !description.value;
    const toggle = workspaceButton('', () => { editing = !editing; showDescription(); });
    toolbar.append(docHeading, toggle);
    docs.prepend(toolbar);
    docs.append(preview);
    function showDescription() {
      const source = description.value;
      description.parentElement.hidden = !editing;
      preview.hidden = editing;
      toggle.textContent = editing ? t('预览') : t('编辑');
      if (editing) return;
      preview.textContent = source ? t('正在生成预览…') : t('暂无集合说明');
      if (source) collections.request({type: 'preview_description', source}, (result, error) => {
        if (disposed || editing || source !== description.value) return;
        if (error) preview.textContent = error;
        else preview.innerHTML = result.html;
      });
    }
    showDescription();
    overview.append(actions, docs);
    const parameters = make('section', '', 'collection-document-pane');
    const params = ruleArea(parameters, () => t('公共 HTTP 查询参数（每行 名称=值）'), settings.parameters ?? '', 8);
    const headers = make('section', '', 'collection-document-pane');
    const fields = ruleArea(headers, () => t('公共 HTTP 请求头（每行 名称: 值）'), settings.headers ?? '', 8);
    const scripts = make('section', '', 'collection-document-pane');
    const enabled = networkInput(scripts, () => t('启用集合 JavaScript'), settings.scriptEnabled === true, 'checkbox');
    scripts.append(make('p', () => t('普通 HTTP 请求默认使用最近一级启用的集合脚本。启用请求自己的脚本时，以请求脚本为准。'), 'muted'));
    const before = ruleArea(scripts, () => t('请求前'), settings.beforeScript ?? '', 5);
    const after = ruleArea(scripts, () => t('响应后'), settings.afterScript ?? '', 5);
    for (const editor of [before, after]) decorateRuleSource(editor, 'javascript');
    const auth = make('section', '', 'collection-document-pane');
    const readAuth = collectionAuthorizationFields(auth, settings);
    readSettings = () => ({
      description: description.value, parameters: params.value, headers: fields.value,
      scriptEnabled: enabled.checked, beforeScript: before.value, afterScript: after.value,
      ...readAuth(),
    });

    const views = [];
    function select(selected) {
      for (const {tab, section} of views) {
        section.hidden = tab !== selected;
        selectWorkspaceTab(tab, section, tab === selected);
      }
    }
    for (const [label, section] of [[() => t('概览'), overview], [() => t('参数'), parameters], [() => t('请求头'), headers], [() => t('脚本'), scripts], [() => t('授权'), auth]]) {
      const tab = workspaceTab(label, section, () => select(tab));
      views.push({tab, section});
      tabs.append(tab);
      root.append(section);
    }
    select(views[0].tab);
    refreshCounts();
  }
  for (const event of ['input', 'change']) {
    root.addEventListener(event, () => {
      if (readSettings) pinWorkbenchTab('collection:' + id);
      save.disabled = saving || !readSettings;
      if (!saving) {
        status.textContent = '';
        status.classList.remove('workspace-error');
      }
    });
  }
  const unsubscribe = collections.subscribe(refreshCounts);
  function loadDetail() {
    const target = id;
    status.textContent = t('正在读取集合…');
    status.classList.remove('workspace-error');
    collections.request({type: 'detail', id: target}, (data, error) => {
      if (disposed || target !== id) return;
      if (error) {
        status.textContent = error;
        status.classList.add('workspace-error');
      } else render(data);
    });
  }
  panel.renameCollection = target => {
    id = target;
    heading.textContent = id.split('/').at(-1);
    heading.title = id.split('/').join(' / ');
    if (original) {
      original = snapshot(original.settings);
      refreshCounts();
    } else loadDetail();
  };
  loadDetail();
  return () => {
    disposed = true;
    unsubscribe();
  };
}
