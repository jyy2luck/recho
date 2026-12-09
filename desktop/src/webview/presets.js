function initializePresets({send, getConditions, applyConditions, dialog, report, copyText}) {
  const container = document.createElement('div');
  container.style.cssText = 'position:relative;flex:none';
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.setAttribute('aria-expanded', 'false');
  const icon = document.createElement('i');
  icon.setAttribute('aria-hidden', 'true');
  const caption = document.createElement('span');
  toggle.append(icon, caption);
  const menu = document.createElement('div');
  menu.className = 'menu-items';
  menu.style.cssText = 'z-index:10;inset:100% 0 auto auto;overflow:auto;min-width:200px;max-width:360px';
  menu.hidden = true;
  container.append(toggle, menu);
  document.querySelector('[data-action="conditions"]').before(container);
  let entries = {};
  let loading = false;
  let requested = false;
  let selected;
  let pendingRename;

  function activeGroupKey({any, items}) {
    const keys = [];
    for (const item of items) {
      if (item.group) {
        const group = activeGroupKey(item.group);
        if (group) keys.push(group);
      } else if (item.enabled !== false && (item.values?.length || item.value)) {
        keys.push([
          item.field ?? 'All', item.operator ?? 'Contains', item.values?.length ? item.values : item.value,
          Boolean(item.sensitive), Boolean(item.deep),
        ]);
      }
    }
    return keys.length ? [keys.length > 1 && any, keys] : null;
  }

  function key(conditions) {
    return JSON.stringify(activeGroupKey(groupedConditions(conditions)));
  }

  function refreshSelection() {
    const active = selected && Object.hasOwn(entries, selected) && key(entries[selected]) === key(getConditions());
    icon.textContent = active ? '\ue866' : '\ue867';
    caption.textContent = active ? ` ${[...selected].slice(0, 14).join('')}${[...selected].length > 14 ? '…' : ''}` : '';
    toggle.title = active ? `已保存搜索 · ${selected}` : '已保存搜索';
    toggle.setAttribute('aria-label', toggle.title);
  }

  function close() {
    menu.hidden = true;
    toggle.setAttribute('aria-expanded', 'false');
  }

  function request(action, data) {
    loading = true;
    send({type: 'search_presets', action, ...data});
  }

  function menuButton(label, action, disabled = false) {
    const element = document.createElement('button');
    element.type = 'button';
    element.textContent = label;
    element.disabled = disabled;
    element.addEventListener('click', action);
    return element;
  }

  function editName(previous) {
    const conditions = getConditions();
    const entry = document.createElement('input');
    entry.value = previous ?? '';
    entry.placeholder = '例如「接口错误」';
    entry.setAttribute('aria-label', '名称');
    close();
    dialog(previous ? '重命名已保存搜索' : '保存搜索条件', entry, () => {
      const name = entry.value.trim();
      if (!name || [...name].length > 80 || /\p{Cc}/u.test(name)) {
        entry.setCustomValidity('搜索名称须为 1 到 80 个字符，且不能包含控制字符。');
        entry.reportValidity();
        return false;
      }
      if (previous && previous !== name) {
        pendingRename = {previous, name};
        request('rename', {name: previous, next_name: name});
      } else if (!previous) request('save', {name, conditions});
    }, '保存');
    entry.addEventListener('input', () => entry.setCustomValidity(''));
    entry.focus();
    entry.select();
  }

  function importPreset() {
    const entry = document.createElement('textarea');
    entry.rows = 8;
    entry.setAttribute('aria-label', '搜索条件分享内容');
    entry.placeholder = '粘贴分享的搜索条件';
    close();
    dialog('导入搜索条件', entry, () => {
      if (!entry.value.trim()) return false;
      request('import', {text: entry.value.trim()});
    }, '导入');
    entry.focus();
  }

  function managePreset(name) {
    const actions = document.createElement('div');
    actions.className = 'preference-list';
    actions.append(
      menuButton('重命名', () => editName(name)),
      menuButton('复制分享内容', () => request('copy', {name})),
      menuButton('删除已保存搜索…', () => {
        const confirmation = document.createElement('p');
        confirmation.textContent = `删除「${name}」？`;
        dialog('删除已保存搜索', confirmation, () => request('remove', {name}), '删除');
      }),
    );
    close();
    dialog(name, actions);
  }

  function render() {
    const conditions = getConditions();
    const active = conditions.items.length > 0;
    menu.replaceChildren(
      menuButton('保存当前搜索…', () => editName(), loading || !active),
      menuButton('导入搜索条件…', importPreset, loading),
    );
    if (active) menu.append(menuButton('清除搜索条件', () => {
      selected = undefined;
      applyConditions({any: false, items: []});
      refreshSelection();
      close();
    }));
    if (Object.keys(entries).length) menu.append(document.createElement('hr'));
    for (const [name, preset] of Object.entries(entries)) {
      const row = document.createElement('div');
      row.style.cssText = 'display:flex;gap:4px';
      const choice = menuButton(name, () => {
        selected = name;
        applyConditions(preset);
        refreshSelection();
        close();
      });
      choice.style.cssText = 'min-width:0;overflow:hidden;text-overflow:ellipsis';
      choice.title = name;
      choice.setAttribute('aria-pressed', selected === name && key(preset) === key(conditions));
      const manage = menuButton('…', () => managePreset(name), loading);
      manage.style.cssText = 'width:auto;flex:none';
      manage.setAttribute('aria-label', `管理 ${name}`);
      row.append(choice, manage);
      menu.append(row);
    }
  }

  toggle.addEventListener('click', () => {
    if (!menu.hidden) { close(); return; }
    if (!requested) {
      requested = true;
      request('list');
    }
    render();
    menu.style.maxHeight = `${Math.max(0, innerHeight - toggle.getBoundingClientRect().bottom - 5)}px`;
    menu.hidden = false;
    toggle.setAttribute('aria-expanded', 'true');
  });
  document.addEventListener('pointerdown', event => { if (!menu.hidden && !container.contains(event.target)) close(); }, true);
  window.addEventListener('resize', close);
  container.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !menu.hidden) { close(); toggle.focus(); }
  });
  refreshSelection();

  return {
    receive(message) {
      if (message.type !== 'search_presets') return;
      loading = false;
      if (message.entries) entries = message.entries;
      if (message.error) report(message.error, true);
      else if (pendingRename && pendingRename.previous === selected) selected = pendingRename.name;
      pendingRename = undefined;
      if (message.copy) copyText(message.copy);
      refreshSelection();
      if (!menu.hidden) render();
    },
    refreshSelection,
  };
}
