function valueCreateButtons(view, group) {
  return [
    workspaceButton(() => t('新建普通内容'), () => addRuleText(view, {group})),
    workspaceButton(() => t('新建脚本'), () => addRuleText(view, {group, kind: 'python'})),
  ];
}

function newValueEntry(id, group, kind = 'text') {
  const script = Object.hasOwn(scriptFileKinds, kind);
  const text = kind === 'python'
    ? 'def onRequest(context, request):\n    return request\n\n\ndef onResponse(context, response):\n    return response\n\n\ndef afterRequest(context, request):\n    return request\n\n\ndef afterResponse(context, response):\n    return response\n'
    : '';
  return {id, group, kind, text, name: script ? t('新建脚本') : t('新建普通内容')};
}

function valueKindIcon(entry) {
  const script = Object.hasOwn(scriptFileKinds, entry.kind);
  const icon = make('i', script ? '\ue86f' : '\ue873', 'rule-value-kind');
  const label = script ? t('脚本') : t('普通内容');
  icon.title = label;
  icon.setAttribute('role', 'img');
  icon.setAttribute('aria-label', label);
  return icon;
}

const valueJsonReasons = t.table(() => ({
  'expected value': t('此处需要一个 JSON 值'),
  'key must be a string': t('属性名必须用双引号括起来'),
  'trailing comma': t('末尾多了一个逗号'),
  'trailing characters': t('JSON 值之后有多余字符'),
  'expected `:`': t('属性名后缺少冒号'),
  'expected `,` or `}`': t('此处应为逗号或右花括号'),
  'expected `,` or `]`': t('此处应为逗号或右方括号'),
  'invalid escape': t('无效的转义字符'),
  'invalid number': t('无效的数字'),
}));

function decorateValueSource(view, form, source, entry) {
  if (Object.hasOwn(scriptFileKinds, entry.kind)) {
    decorateRuleSource(source, entry.kind);
    const field = source.closest('label');
    const split = make('div', '', 'rule-value-script-split');
    const consolePanel = make('section', '', 'rule-script-console rule-value-script-console');
    bindAttribute(consolePanel, 'aria-label', () => t('脚本控制台'));
    consolePanel.append(make('strong', () => t('脚本控制台')));
    appendScriptLogs(consolePanel, {value_id: entry.id});
    field.replaceWith(split);
    split.append(field, consolePanel);
    return;
  }
  decorateRuleSource(source, 'text');
  const editor = source.closest('.rule-plain-editor');

  const toolbar = make('div', '', 'workspace-toolbar rule-value-toolbar');
  const language = selectOptions([['text', 'TXT'], ['json', 'JSON']], entry.kind || 'text');
  bindAttribute(language, 'aria-label', () => t('普通内容语言'));
  const diagnostic = make('div', '', 'rule-value-diagnostic');
  diagnostic.setAttribute('role', 'alert');
  let formatRequest = 0;
  const format = workspaceButton(() => t('格式化'), () => {
    if (view.busy) return;
    const text = source.value;
    const request = ++formatRequest;
    try {
      source.value = formatExactJson(text);
      source.dispatchEvent(new Event('input', {bubbles: true}));
      source.focus();
    } catch (error) {
      ruleRequest({type: 'value_json_error', text}, (details, IPCError) => {
        if (request !== formatRequest || !source.isConnected) return;
        const {line = 1, column = 1, reason = IPCError || error.message} = details ?? {};
        const message = valueJsonReasons[reason] ?? (reason.startsWith('EOF while parsing') ? t('JSON 内容未结束') : reason);
        const rows = text.split('\n');
        const offset = Math.min(text.length, rows.slice(0, line - 1).reduce((sum, row) => sum + row.length + 1, 0) + column - 1);
        diagnostic.textContent = t`第 ${line} 行，第 ${column} 列 · ${message}`;
        source.setAttribute('aria-invalid', 'true');
        source.focus();
        source.setSelectionRange(offset, offset + 1);
        source.scrollTop = Math.max(0, line - 3) * parseFloat(getComputedStyle(source).lineHeight);
      });
    }
  });
  function updateLanguage() {
    format.disabled = language.value !== 'json';
    editor.classList.toggle('rule-value-text', language.value === 'text');
  }
  language.addEventListener('change', () => {
    const key = view.selected;
    const current = ruleTreeEntries(view).get(key);
    if (!current) return;
    cacheRuleDraft(key, {...current, part: view.part, entry: {...current.entry, kind: language.value}});
    updateLanguage();
    source.dispatchEvent(new Event('input', {bubbles: true}));
  });
  source.addEventListener('input', () => {
    formatRequest++;
    source.removeAttribute('aria-invalid');
    diagnostic.textContent = '';
  });
  updateLanguage();
  toolbar.append(language, format);
  form.prepend(toolbar, diagnostic);
}
