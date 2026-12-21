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
  menu.className = 'menu-items search-preset-menu';
  menu.hidden = true;
  const submenu = document.createElement('div');
  submenu.className = 'menu-items search-preset-submenu';
  submenu.id = 'search-preset-actions';
  submenu.setAttribute('role', 'menu');
  submenu.hidden = true;
  container.append(toggle, menu, submenu);
  document.querySelector('[data-action="conditions"]').before(container);
  let entries = {};
  let loading = false;
  let requested = false;
  let selected;
  let pendingRename;
  let submenuTrigger, hoverTimer;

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
    toggle.title = active ? t`已保存搜索 · ${selected}` : t('已保存搜索');
    toggle.setAttribute('aria-label', toggle.title);
  }

  function close() {
    closeSubmenu();
    menu.hidden = true;
    toggle.setAttribute('aria-expanded', 'false');
  }

  function closeSubmenu(restoreFocus = false) {
    clearTimeout(hoverTimer);
    const trigger = submenuTrigger;
    if (!trigger) return;
    submenuTrigger = undefined;
    submenu.hidden = true;
    trigger.setAttribute('aria-expanded', 'false');
    if (restoreFocus) trigger.focus({preventScroll: true});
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
    entry.placeholder = t('例如「接口错误」');
    entry.setAttribute('aria-label', t('名称'));
    close();
    dialog(previous ? t('重命名已保存搜索') : t('保存搜索条件'), entry, () => {
      const name = entry.value.trim();
      if (!name || [...name].length > 80 || /\p{Cc}/u.test(name)) {
        entry.setCustomValidity(t('搜索名称须为 1 到 80 个字符，且不能包含控制字符。'));
        entry.reportValidity();
        return false;
      }
      if (previous && previous !== name) {
        pendingRename = {previous, name};
        request('rename', {name: previous, next_name: name});
      } else if (!previous) request('save', {name, conditions});
    }, t('保存'));
    entry.addEventListener('input', () => entry.setCustomValidity(''));
    entry.focus();
    entry.select();
  }

  function importPreset() {
    const entry = document.createElement('textarea');
    entry.className = 'search-preset-import';
    entry.rows = 6;
    entry.setAttribute('aria-label', t('搜索条件分享内容'));
    entry.placeholder = t('粘贴分享的搜索条件');
    close();
    dialog(t('导入搜索条件'), entry, () => {
      if (!entry.value.trim()) return false;
      request('import', {text: entry.value.trim()});
    }, t('导入'));
    entry.focus();
  }

  function managePreset(name, trigger) {
    if (trigger === submenuTrigger) return;
    closeSubmenu();
    const actions = [
      menuButton(t('重命名'), () => editName(name)),
      menuButton(t('复制分享内容'), () => {
        close();
        toggle.focus();
        request('copy', {name});
      }),
      menuButton(t('删除已保存搜索…'), () => {
        const confirmation = document.createElement('p');
        confirmation.textContent = t`删除「${name}」？`;
        close();
        dialog(t('删除已保存搜索'), confirmation, () => request('remove', {name}), t('删除'), {danger: true});
      }),
    ];
    for (const action of actions) action.setAttribute('role', 'menuitem');
    submenu.replaceChildren(...actions);
    submenu.setAttribute('aria-labelledby', trigger.id);
    submenuTrigger = trigger;
    trigger.setAttribute('aria-expanded', 'true');
    submenu.hidden = false;

    const row = trigger.parentElement.getBoundingClientRect();
    const bounds = submenu.getBoundingClientRect();
    const parent = menu.getBoundingClientRect();
    const right = parent.right + 4;
    const left = parent.left - bounds.width - 4;
    const x = right + bounds.width <= innerWidth - 4 ? right : left;
    submenu.style.left = `${Math.max(4, Math.min(x, innerWidth - bounds.width - 4))}px`;
    submenu.style.top = `${Math.max(4, Math.min(row.top, innerHeight - bounds.height - 4))}px`;
    actions[0].focus({preventScroll: true});
  }

  function render() {
    closeSubmenu();
    const conditions = getConditions();
    const active = conditions.items.length > 0;
    menu.replaceChildren(
      menuButton(t('保存当前搜索…'), () => editName(), loading || !active),
      menuButton(t('导入搜索条件…'), importPreset, loading),
    );
    if (active) menu.append(menuButton(t('清除搜索条件'), () => {
      selected = undefined;
      applyConditions({any: false, items: []});
      refreshSelection();
      close();
    }));
    let index = 0;
    for (const [name, preset] of Object.entries(entries)) {
      const row = document.createElement('div');
      row.className = 'search-preset-row';
      const choice = menuButton(name, () => {
        selected = name;
        applyConditions(preset);
        refreshSelection();
        close();
      });
      choice.className = 'search-preset-link';
      choice.title = name;
      choice.setAttribute('aria-pressed', selected === name && key(preset) === key(conditions));
      const manage = menuButton('›', event => managePreset(name, event.currentTarget), loading);
      manage.className = 'search-preset-more';
      manage.id = `search-preset-more-${index++}`;
      manage.setAttribute('aria-label', t`管理 ${name}`);
      manage.setAttribute('aria-haspopup', 'menu');
      manage.setAttribute('aria-controls', submenu.id);
      manage.setAttribute('aria-expanded', 'false');
      manage.addEventListener('pointerenter', event => {
        if (!manage.disabled && event.pointerType !== 'touch') hoverTimer = setTimeout(() => managePreset(name, manage), 150);
      });
      manage.addEventListener('pointerleave', () => clearTimeout(hoverTimer));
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
  document.addEventListener('pointerdown', event => {
    if (!container.contains(event.target)) close();
    else if (event.target !== submenuTrigger && !submenu.contains(event.target)) closeSubmenu();
  }, true);
  menu.addEventListener('scroll', () => closeSubmenu(submenu.contains(document.activeElement)));
  window.addEventListener('resize', close);
  container.addEventListener('keydown', event => {
    if (menu.hidden) return;
    if (!submenu.hidden && (event.key === 'Escape' || event.key === 'ArrowLeft')) {
      event.preventDefault();
      event.stopPropagation();
      closeSubmenu(true);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      close();
      toggle.focus();
    } else if (event.key === 'ArrowRight' && event.target.matches('.search-preset-more:enabled')) {
      event.preventDefault();
      event.target.click();
    } else if (submenu.contains(event.target) && ['ArrowUp', 'ArrowDown'].includes(event.key)) {
      event.preventDefault();
      const actions = Array.from(submenu.children);
      const offset = event.key === 'ArrowUp' ? -1 : 1;
      actions[(actions.indexOf(event.target) + offset + actions.length) % actions.length].focus();
    }
  });
  container.addEventListener('focusout', event => {
    if (event.relatedTarget && !container.contains(event.relatedTarget)) close();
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
