function createTabLayout() {
  const groups = [{tabs: [], active: null}];
  let focused = 0;

  function groupOf(id) {
    return groups.findIndex(group => group.tabs.includes(id));
  }

  function focus(index) {
    if (!groups[index]) return false;
    focused = index;
    return true;
  }

  function select(id) {
    if (!focus(groupOf(id))) return false;
    groups[focused].active = id;
    return true;
  }

  function open(id, index = focused, {activate = true} = {}) {
    if (groupOf(id) < 0) {
      const group = groups[index];
      if (!group) return false;
      group.tabs.push(id);
      group.active ??= id;
    }
    if (activate) select(id);
    return true;
  }

  function take(id, index) {
    const group = groups[index];
    const position = group.tabs.indexOf(id);
    group.tabs.splice(position, 1);
    if (group.active === id) group.active = group.tabs[position] ?? group.tabs.at(-1) ?? null;
  }

  function mergeEmpty() {
    if (groups.length === 1) return;
    const empty = groups.findIndex(group => group.tabs.length === 0);
    if (empty < 0) return;
    groups.splice(empty, 1);
    focused = 0;
  }

  function close(id) {
    const index = groupOf(id);
    if (index < 0) return false;
    take(id, index);
    mergeEmpty();
    return true;
  }

  function canMove(id, target) {
    return groupOf(id) >= 0 && (Boolean(groups[target]) ||
      target === 1 && groups.length === 1 && groups[0].tabs.length > 1);
  }

  function move(id, target, before = null) {
    if (!canMove(id, target) || before === id ||
        before !== null && groupOf(before) !== target) return false;
    const source = groupOf(id);
    const next = groups[source].tabs[groups[source].tabs.indexOf(id) + 1] ?? null;
    if (source === target && before === next) return false;
    take(id, source);
    if (!groups[target]) groups.push({tabs: [], active: null});
    const tabs = groups[target].tabs;
    tabs.splice(before === null ? tabs.length : tabs.indexOf(before), 0, id);
    mergeEmpty();
    select(id);
    return true;
  }

  return {groups, get focused() { return focused; }, groupOf, focus, select, open, close, canMove, move};
}

function placeRulesBesideCapture(layout, capture, rules) {
  if (layout.groupOf(capture) === 1) layout.move(capture, 0);
  if (layout.groupOf(rules) === -1) layout.open(rules, 0, {activate: false});
  if (layout.groupOf(rules) === 0) layout.move(rules, 1);
  layout.select(capture);
  layout.select(rules);
}

function showCollectionOverview(layout) {
  const overview = 'page:collections';
  const group = layout.groupOf(overview);
  if (group >= 0 && group !== layout.focused && layout.groups[group].active !== overview) {
    layout.move(overview, layout.focused);
  } else {
    layout.open(overview);
  }
}

function handleViewTabKey(event) {
  const current = event.target.closest('[role="tab"]');
  if (!current || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const list = event.currentTarget;
  const vertical = list.getAttribute('aria-orientation') === 'vertical';
  const previous = vertical ? 'ArrowUp' : 'ArrowLeft';
  const next = vertical ? 'ArrowDown' : 'ArrowRight';
  const key = event.key;
  if (![previous, next, 'Home', 'End'].includes(key)) return;
  const tabs = [...list.querySelectorAll(':scope > [role="tab"]:enabled')];
  const index = tabs.indexOf(current);
  if (index < 0) return;
  event.preventDefault();
  const target = key === 'Home' ? tabs[0] : key === 'End' ? tabs.at(-1) :
    tabs[(index + (key === previous ? -1 : 1) + tabs.length) % tabs.length];
  target.focus();
  target.click();
}

function installTabMiddleClose(root, onClose) {
  let pressed;
  root.addEventListener('mousedown', event => {
    if (event.button !== 1) return;
    pressed = event.target.closest('[data-tab-id]');
    if (pressed) event.preventDefault();
  });
  document.addEventListener('mouseup', event => {
    if (event.button !== 1) return;
    const tab = pressed;
    pressed = null;
    if (tab && tab === event.target.closest?.('[data-tab-id]')) onClose(tab.dataset.tabId);
  });
}

function installTabDragging(root, layout, onMove) {
  let drag;
  let mark;
  let frame;
  let suppressClick = false;
  const edge = 32;

  function destination(x, y) {
    const hit = document.elementFromPoint(x, y);
    if (!root.contains(hit)) return null;
    const bar = hit.closest('[data-tab-group]');
    if (!bar) {
      const {right} = root.getBoundingClientRect();
      if (layout.groups.length === 1 && x >= right - edge && layout.canMove(drag.id, 1)) {
        return {group: 1, before: null};
      }
      return null;
    }
    const group = Number(bar.dataset.tabGroup);
    if (!layout.canMove(drag.id, group)) return null;
    const tabs = [...bar.querySelectorAll('[data-tab-id]')].filter(tab => tab !== drag.source);
    const next = tabs.find(tab => {
      const {left, width} = tab.getBoundingClientRect();
      return x < left + width / 2;
    });
    return {group, bar, before: next?.dataset.tabId ?? null, anchor: next ?? tabs.at(-1), side: next ? 'before' : 'after'};
  }

  function clearMark() {
    delete root.dataset.tabSplitDrop;
    if (mark?.bar) delete mark.bar.dataset.tabDropGroup;
    if (mark?.anchor) delete mark.anchor.dataset.tabDrop;
    mark = null;
  }

  function paint() {
    const place = destination(drag.x, drag.y);
    if (place && mark && mark.bar === place.bar && mark.anchor === place.anchor && mark.side === place.side) return;
    clearMark();
    if (!place) return;
    mark = place;
    if (place.bar) {
      place.bar.dataset.tabDropGroup = '';
      if (place.anchor) place.anchor.dataset.tabDrop = place.side;
    } else {
      root.dataset.tabSplitDrop = '';
    }
  }

  function scroll() {
    frame = null;
    const bar = mark?.bar;
    if (!bar) return;
    const {left, right} = bar.getBoundingClientRect();
    const step = drag.x < left + 24 ? -8 : drag.x > right - 24 ? 8 : 0;
    if (!step) return;
    const previous = bar.scrollLeft;
    bar.scrollLeft += step;
    if (bar.scrollLeft === previous) return;
    paint();
    frame = requestAnimationFrame(scroll);
  }

  function stop() {
    if (!drag) return;
    const {source, pointerId, preview} = drag;
    drag = null;
    clearMark();
    cancelAnimationFrame(frame);
    frame = null;
    preview?.remove();
    delete source.dataset.tabDragSource;
    delete root.dataset.tabDragging;
    if (root.hasPointerCapture(pointerId)) root.releasePointerCapture(pointerId);
  }

  root.addEventListener('pointerdown', event => {
    if (drag || event.button !== 0) return;
    suppressClick = false;
    const handle = event.target.closest('[role="tab"], [data-tab-drag-handle]');
    const source = handle?.closest('[data-tab-id]');
    if (!source || !root.contains(source) || !layout.canMove(source.dataset.tabId, layout.groupOf(source.dataset.tabId))) return;
    drag = {source, handle, id: source.dataset.tabId, pointerId: event.pointerId, x: event.clientX, y: event.clientY};
  });

  root.addEventListener('pointermove', event => {
    if (!drag || event.pointerId !== drag.pointerId) return;
    if (!event.buttons || !drag.source.isConnected) return stop();
    if (!drag.preview) {
      if (Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5) return;
      const preview = document.createElement('div');
      preview.className = 'workbench-tab-drag-preview';
      preview.textContent = drag.handle.title || drag.handle.textContent.trim();
      preview.setAttribute('aria-hidden', 'true');
      document.body.append(preview);
      drag.preview = preview;
      drag.source.dataset.tabDragSource = '';
      root.dataset.tabDragging = '';
      suppressClick = true;
      root.setPointerCapture(drag.pointerId);
    }
    drag.x = event.clientX;
    drag.y = event.clientY;
    const {width, height} = drag.preview.getBoundingClientRect();
    drag.preview.style.left = Math.max(0, Math.min(drag.x + 12, innerWidth - width - 4)) + 'px';
    drag.preview.style.top = Math.max(0, Math.min(drag.y + 12, innerHeight - height - 4)) + 'px';
    paint();
    if (frame === null || frame === undefined) frame = requestAnimationFrame(scroll);
  });

  root.addEventListener('pointerup', event => {
    if (!drag || event.pointerId !== drag.pointerId) return;
    const id = drag.id;
    const place = drag.preview && destination(event.clientX, event.clientY);
    stop();
    if (place && layout.move(id, place.group, place.before)) onMove(id);
  });
  root.addEventListener('pointerleave', () => { if (drag && !drag.preview) stop(); });
  root.addEventListener('pointercancel', stop);
  root.addEventListener('lostpointercapture', stop);
  root.addEventListener('selectstart', event => { if (drag) event.preventDefault(); });
  root.addEventListener('click', event => {
    if (!suppressClick || !event.detail) return;
    suppressClick = false;
    event.preventDefault();
    event.stopImmediatePropagation();
  }, true);
  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || !drag) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    stop();
  }, true);
}
