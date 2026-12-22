const toolboxGroups = t.table(() => ([
  [t('编解码'), [
    ['base64', 'Base64', '\ue873'], ['url', 'URL', '\ue157'], ['jwt', 'JWT', '\ue86f'],
    ['json_escape', t('JSON 转义'), '\ue86f'], ['unicode', 'Unicode', '\ue167'],
  ], openToolboxCodec],
  [t('哈希与加密'), [
    ['hash', 'Hash', '\ue3dc'], ['hmac', 'HMAC', '\ue90d'], ['aes', 'AES', '\ue897'],
  ], openToolboxUtility],
  [t('视图'), [
    ['json', 'JSON', '\ue86f'], ['xml', 'XML', '\ue86f'], ['hex', 'Hex', '\ue24d'],
    ['image', t('图片'), '\ue3f4'], ['color', t('色彩'), '\ue40a'],
  ], null],
  [t('其他'), [
    ['timestamp', t('时间戳'), '\ue889'], ['uuid', 'UUID', '\ue0da'], ['regex', t('正则表达式'), '\ue8b6'],
    ['qr', t('二维码'), '\ue3b4'], ['ip', t('IP 查询'), '\ue8b4'],
  ], null],
]));

function renderToolbox(panel) {
  const heading = make('header', '', 'workspace-toolbar');
  heading.append(make('h2', () => t('工具箱')), workspaceIconButton(() => t('收起工具箱'), '\ue5cd', () => showNavigation()));
  panel.append(heading);
  for (const [index, [, items, open]] of toolboxGroups.entries()) {
    const group = make('details');
    group.open = true;
    const grid = make('div', '', 'toolbox-grid');
    for (const [position, [id, , glyph]] of items.entries()) {
      const activate = open ?? (Object.hasOwn(toolboxCodecs, id) ? openToolboxCodec
        : ['image', 'color', 'qr', 'ip'].includes(id) ? openToolboxMedia : openToolboxUtility);
      const button = workspaceButton('', () => activate(id));
      const icon = make('i', glyph);
      icon.setAttribute('aria-hidden', 'true');
      button.dataset.toolbox = id;
      button.append(icon, make('span', () => toolboxGroups[index][1][position][1]));
      grid.append(button);
    }
    group.append(make('summary', () => toolboxGroups[index][0]), grid);
    panel.append(group);
  }
}

function openToolboxTextTool(title, operations) {
  const view = make('div', '', 'workspace-editor toolbox-dialog');
  const names = Object.keys(operations);
  const mode = names.length > 1 ? networkInput(view, () => t('操作'), names[0], Object.fromEntries(names.map(name => [name, t(name)]))) : null;
  const input = networkInput(view, () => t('输入'), [], 'lines');
  const output = networkInput(view, () => t('结果'), [], 'lines');
  output.readOnly = true;
  input.autofocus = true;
  input.spellcheck = output.spellcheck = false;
  const error = make('p', '', 'workspace-error');
  error.setAttribute('role', 'alert');
  const actions = make('div', '', 'workspace-toolbar');
  const run = workspaceButton(() => t('运行'), async () => {
    output.value = error.textContent = '';
    run.disabled = copy.disabled = true;
    try {
      output.value = await operations[mode?.value ?? names[0]](input.value);
      copy.disabled = !output.value;
    } catch (reason) {
      error.textContent = reason.message;
    } finally {
      run.disabled = false;
    }
  });
  const copy = workspaceButton(() => t('复制结果'), () => copyText(output.value));
  copy.disabled = true;
  actions.append(run, copy);
  view.insertBefore(actions, output.parentElement);
  view.append(error);
  dialog(title, view);
}
