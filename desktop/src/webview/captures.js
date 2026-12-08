function formatCaptureSize(bytes) {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  if (bytes >= 1e3) return `${(bytes / 1e3).toFixed(1)} KB`;
  return `${bytes} B`;
}

function initializeCaptures({onSelect, onCount = () => {}, onActivate = () => {}, onAction, copyText}) {
  const grid = document.getElementById("capture-grid");
  const table = grid.parentElement;
  const header = document.getElementById("capture-columns");
  const rowWindow = document.getElementById("capture-row-window");
  const rowGroup = document.getElementById("capture-rows");
  const empty = document.getElementById("capture-empty");
  const emptyMessage = document.getElementById("capture-empty-message");
  const menu = document.getElementById("capture-context-menu");
  const rowHeight = Number.parseFloat(getComputedStyle(table).getPropertyValue("--capture-row-height"));
  const columns = [
    {title: "ID", field: "live_id", width: 60, min: 44},
    {title: "图标", field: "protocol", width: 60, min: 48},
    {title: "方法", field: "method", width: 80, min: 52},
    {title: "URL", field: "url", width: 64, min: 64},
    {title: "应用程序", field: "application", width: 108, min: 74},
    {title: "状态码", field: "status", width: 65, min: 64},
    {title: "服务器 IP", field: "server_ip", width: 112, min: 78},
    {title: "时长", field: "duration_ms", width: 75, min: 54},
    {title: "大小", field: "response_bytes", width: 75, min: 54},
  ];
  const rows = new Map();
  const selection = new Set();
  const headings = [];
  let ids = [];
  let predicate = null;
  let current = null;
  let anchor = null;
  let contextId = null;
  let sortColumn = 0;
  let ascending = true;
  let flexibleUrl = true;
  let paintPending = false;
  let paintedRows = new Map();
  let marked = new Set();
  let highlight = '';
  let history = false;
  let allDates = false;
  let running = false;

  function layoutColumns() {
    const widths = columns.map(({width}, index) => index === 0 && allDates ? columns[0].dateWidth ?? 132 : width);
    const tracks = widths.map((width, index) => flexibleUrl && columns[index].field === "url" ? `minmax(${width}px, 1fr)` : `${width}px`);
    table.style.setProperty("--capture-columns", tracks.join(" "));
    table.style.setProperty("--capture-min-width", `${widths.reduce((sum, width) => sum + width, 0)}px`);
  }

  function selectionChanged(id) {
    if (current !== id) {
      current = id;
      onSelect(id, true);
    }
    onCount(ids.length, rows.size, selection.size);
    paintSelection();
  }

  function paintSelection() {
    let activeDescendant = null;
    for (const row of rowGroup.children) {
      const active = row.dataset.id === current;
      row.classList.toggle("active", active);
      const selected = String(selection.has(row.dataset.id));
      if (row.getAttribute("aria-selected") !== selected) row.setAttribute("aria-selected", selected);
      if (active) activeDescendant = row.id;
    }
    if (grid.getAttribute("aria-activedescendant") !== activeDescendant) {
      if (activeDescendant === null) grid.removeAttribute("aria-activedescendant");
      else grid.setAttribute("aria-activedescendant", activeDescendant);
    }
  }

  function clearSelection() {
    selection.clear();
    anchor = null;
    selectionChanged(null);
  }

  function choose(id, event = {}) {
    const additive = event.ctrlKey || event.metaKey;
    const start = event.shiftKey ? ids.indexOf(anchor) : -1;
    if (!additive) selection.clear();
    if (start !== -1) {
      const end = ids.indexOf(id);
      for (const match of ids.slice(Math.min(start, end), Math.max(start, end) + 1)) selection.add(match);
    } else {
      anchor = id;
      if (!additive || event.shiftKey || !selection.delete(id)) selection.add(id);
    }
    selectionChanged(selection.has(id) ? id : selection.values().next().value ?? null);
  }

  function getRows() {
    return Array.from(rows.values());
  }

  function getSelected() {
    return Array.from(selection, id => rows.get(id));
  }

  function updateResults() {
    let records = getRows();
    if (predicate) records = records.filter(record => predicate(record));
    const field = columns[sortColumn].field;
    if (!history) records.sort((first, second) => {
      const a = first[field];
      const b = second[field];
      const order = a < b ? -1 : a > b ? 1 : (first.live_id ?? 0) - (second.live_id ?? 0);
      return ascending ? order : -order;
    });
    ids = records.map(record => record.id);
    rowWindow.style.height = `${ids.length * rowHeight}px`;
    grid.setAttribute("aria-rowcount", ids.length + 1);
    empty.hidden = ids.length > 0;
    renderEmpty();
    for (const id of selection) {
      if (!rows.has(id)) selection.delete(id);
    }
    if (!rows.has(anchor)) anchor = null;
    selectionChanged(selection.has(current) ? current : selection.values().next().value ?? null);
    if (contextId !== null && !ids.includes(contextId)) closeMenu();
    schedulePaint();
  }

  function renderEmpty() {
    const noCaptures = !rows.size && !history;
    emptyMessage.textContent = history ? '没有匹配的历史记录' : noCaptures ? `${running ? '停止' : '开始'}调试　⌘ / Ctrl + G` : '没有符合当前筛选条件的请求';
    empty.querySelector('button').hidden = !noCaptures;
  }

  function setSort(index) {
    if (history) return;
    headings[sortColumn].removeAttribute("aria-sort");
    ascending = sortColumn === index ? !ascending : true;
    sortColumn = index;
    headings[index].setAttribute("aria-sort", ascending ? "ascending" : "descending");
    grid.scrollTop = 0;
    updateResults();
  }

  function addHeading(column, index) {
    const heading = document.createElement("div");
    heading.className = "capture-heading";
    heading.setAttribute("role", "columnheader");
    const button = document.createElement("button");
    button.className = "capture-sort";
    button.type = "button";
    button.textContent = column.title;
    button.addEventListener("click", () => setSort(index));
    const resize = document.createElement("div");
    resize.className = "capture-resize";
    resize.tabIndex = 0;
    resize.setAttribute("role", "separator");
    resize.setAttribute("aria-orientation", "vertical");
    resize.setAttribute("aria-label", `调整${column.title}列宽`);
    resize.setAttribute("aria-valuemin", column.min);
    resize.setAttribute("aria-valuemax", 1600);
    resize.setAttribute("aria-valuenow", column.width);
    const resizeTo = width => {
      if (column.field === "url") flexibleUrl = false;
      setColumnWidth(index, Math.round(Math.min(1600, Math.max(column.min, width))));
      layoutColumns();
    };
    let originX;
    let originWidth;
    resize.addEventListener("pointerdown", event => {
      if (event.button !== 0) return;
      originX = event.clientX;
      originWidth = heading.offsetWidth;
      resize.setPointerCapture(event.pointerId);
    });
    resize.addEventListener("pointermove", event => {
      if (resize.hasPointerCapture(event.pointerId)) resizeTo(originWidth + event.clientX - originX);
    });
    resize.addEventListener('dblclick', () => fitColumn(index));
    resize.addEventListener("keydown", event => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      event.preventDefault();
      resizeTo(heading.offsetWidth + (event.key === "ArrowLeft" ? -12 : 12));
    });
    heading.append(button, resize);
    header.append(heading);
    headings.push(heading);
  }

  function setColumnWidth(index, width) {
    if (index === 0 && allDates) columns[index].dateWidth = width;
    else columns[index].width = width;
    headings[index].lastElementChild.setAttribute('aria-valuenow', width);
  }

  function cellValues(record) {
    const id = history ? (allDates && record.history_date && record.history_id != null
      ? `${record.history_date} / ${record.history_id}` : record.history_id) : record.live_id;
    return [id ?? '—', record.tls_decrypted === false ? '\ue897' : record.url.startsWith('https:') ? '♢' : '↔', record.method, record.url, record.application,
      record.status || '…', record.server_ip, `${record.duration_ms} ms`, formatCaptureSize(record.response_bytes)];
  }

  function fitColumn(index) {
    const column = columns[index];
    const heading = headings[index];
    const context = document.createElement('canvas').getContext('2d');
    context.font = getComputedStyle(grid).font;
    let width = context.measureText(heading.firstElementChild.textContent).width + 28;
    for (const id of ids) width = Math.max(width, context.measureText(String(cellValues(rows.get(id))[index])).width + (index === 4 ? 37 : 18));
    setColumnWidth(index, Math.ceil(Math.min(1600, Math.max(column.min, width))));
    if (column.field === 'url') flexibleUrl = false;
    layoutColumns();
  }

  function renderRow(record) {
    const row = document.createElement("div");
    row.className = "capture-row";
    row.dataset.id = record.id;
    row.setAttribute("role", "row");
    const values = cellValues(record);
    for (const [column, value] of values.entries()) {
      const cell = document.createElement("div");
      cell.setAttribute("role", "gridcell");
      cell.textContent = value;
      if (column === 0 && record.rule_hit) {
        const mark = document.createElement("span");
        mark.className = "capture-rule-hit";
        mark.textContent = "•";
        mark.title = "命中本地规则";
        cell.prepend(mark);
      }
      if (column === 1) {
        if (record.tls_decrypted === false) cell.className = 'capture-locked';
        const label = record.tls_decrypted === false ? 'SSL 流量未解密' : record.protocol;
        if (label) {
          cell.title = label;
          cell.setAttribute("aria-label", label);
        }
      }
      if (column === 4) {
        const icon = document.createElement('i');
        icon.className = 'capture-app-icon';
        icon.setAttribute('aria-hidden', 'true');
        icon.textContent = '\ue069';
        cell.prepend(icon);
      }
      if (column === 3 || column === 4 || column === 6) cell.title = value;
      if (column === 5) cell.className = record.error || record.status >= 400 ? "capture-status-error" : "capture-status-ok";
      row.append(cell);
    }
    return row;
  }

  function schedulePaint() {
    if (paintPending) return;
    paintPending = true;
    requestAnimationFrame(() => {
      paintPending = false;
      const start = Math.max(0, Math.floor(grid.scrollTop / rowHeight) - 4);
      const end = Math.min(ids.length, Math.ceil((grid.scrollTop + grid.clientHeight - header.offsetHeight) / rowHeight) + 4);
      const nextRows = new Map();
      const visible = [];
      for (let index = start; index < end; index++) {
        const id = ids[index];
        const record = rows.get(id);
        const previous = paintedRows.get(id);
        const entry = previous?.record === record ? previous : {record, node: renderRow(record), index: -1};
        const row = entry.node;
        if (entry.index !== index) {
          entry.index = index;
          row.classList.toggle("striped", index % 2 === 0);
          row.id = `capture-row-${index}`;
          row.setAttribute("aria-rowindex", index + 2);
        }
        const color = marked.has(id) ? highlight : undefined;
        if (row.dataset.highlight !== color) {
          if (color === undefined) delete row.dataset.highlight;
          else row.dataset.highlight = color;
        }
        nextRows.set(id, entry);
        visible.push(row);
      }
      paintedRows = nextRows;
      rowGroup.style.transform = `translateY(${start * rowHeight}px)`;
      const children = rowGroup.children;
      if (visible.length !== children.length || visible.some((row, index) => row !== children[index])) {
        rowGroup.replaceChildren(...visible);
      }
      paintSelection();
    });
  }

  function closeMenu(restoreFocus = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    contextId = null;
    if (restoreFocus) grid.focus({preventScroll: true});
  }

  function openMenu(id, x, y) {
    if (!selection.has(id)) choose(id);
    contextId = id;
    const record = rows.get(id);
    const comparable = getSelected().filter(item => !item.incognito).length;
    for (const button of menu.querySelectorAll("button")) {
      switch (button.dataset.captureAction) {
        case "edit_resend":
        case "export_har": button.disabled = !onAction; break;
        case "bookmark":
        case "add_compare": button.disabled = !onAction || record.incognito; break;
        case "compare": button.disabled = !onAction || record.incognito || comparable < 2; break;
        case "create-file-rule": button.disabled = !onAction || !/^https?:\/\//.test(record.url); break;
        case "add-mirror":
        case "add-gateway": button.disabled = !onAction || !/^(https?|wss?):\/\//.test(record.url); break;
        case "hide": button.hidden = history; break;
      }
    }
    menu.querySelector('[data-live-only]').hidden = history;
    menu.hidden = false;
    menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - menu.offsetHeight - 4))}px`;
    menu.querySelector("button:not(:disabled)").focus({preventScroll: true});
  }

  menu.addEventListener("click", event => {
    const button = event.target.closest("button");
    const record = rows.get(contextId);
    if (!button || !record) return;
    closeMenu(true);
    const selected = getSelected();
    switch (button.dataset.captureAction) {
      case "copy_url": copyText(record.url); break;
      case "copy_curl":
      case "create-file-rule":
      case "add-rewrite":
      case "add-breakpoint":
      case "add-script":
      case "add-mirror":
      case "add-gateway":
      case "edit_resend":
        onAction?.(button.dataset.captureAction, [record]); break;
      case "compare": onAction?.("compare", selected.filter(item => !item.incognito)); break;
      default: onAction?.(button.dataset.captureAction, selected); break;
    }
  });
  menu.addEventListener("keydown", event => {
    const buttons = Array.from(menu.querySelectorAll("button:not(:disabled):not([hidden])"));
    const index = buttons.indexOf(document.activeElement);
    switch (event.key) {
      case "ArrowDown": buttons[(index + 1) % buttons.length].focus(); break;
      case "ArrowUp": buttons[(index - 1 + buttons.length) % buttons.length].focus(); break;
      case "Home": buttons[0].focus(); break;
      case "End": buttons.at(-1).focus(); break;
      case "Tab": closeMenu(true); return;
      case "Escape": closeMenu(true); break;
      default: return;
    }
    event.preventDefault();
  });
  document.addEventListener("pointerdown", event => {
    if (!menu.contains(event.target)) closeMenu();
  });
  window.addEventListener("resize", () => closeMenu());

  grid.addEventListener("scroll", () => {
    closeMenu();
    schedulePaint();
  }, {passive: true});
  new ResizeObserver(() => {
    grid.style.setProperty('--capture-viewport-height', `${grid.clientHeight}px`);
    schedulePaint();
  }).observe(grid);
  rowGroup.addEventListener("click", event => {
    const row = event.target.closest("[data-id]");
    if (!row || !rows.has(row.dataset.id)) return;
    grid.focus({preventScroll: true});
    choose(row.dataset.id, event);
  });
  rowGroup.addEventListener("dblclick", event => {
    const row = event.target.closest("[data-id]");
    if (row && current === row.dataset.id) onActivate(current);
  });
  rowGroup.addEventListener("contextmenu", event => {
    const row = event.target.closest("[data-id]");
    if (!row || !rows.has(row.dataset.id)) return;
    event.preventDefault();
    openMenu(row.dataset.id, event.clientX, event.clientY);
  });
  grid.addEventListener("keydown", event => {
    if (event.target !== grid || event.altKey) return;
    const command = event.ctrlKey || event.metaKey;
    if (history && command && event.key.toLowerCase() === "a" && ids.length > 0) {
      event.preventDefault();
      selection.clear();
      for (const id of ids) selection.add(id);
      if (!selection.has(anchor)) anchor = ids[0];
      selectionChanged(selection.has(current) ? current : anchor);
      return;
    }
    if (command && event.shiftKey && event.key.toLowerCase() === "c" && current !== null) {
      event.preventDefault();
      onAction?.('copy_curl', [rows.get(current)]);
      return;
    }
    if (command) return;
    if (event.key === "Escape") {
      event.preventDefault();
      clearSelection();
      return;
    }
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      if (current !== null) {
        event.preventDefault();
        const rect = grid.getBoundingClientRect();
        openMenu(current, rect.left + 12, rect.top + header.offsetHeight);
      }
      return;
    }
    if (event.key === "Enter" && current !== null) {
      event.preventDefault();
      onActivate(current);
      return;
    }
    if (ids.length === 0) return;
    const headerHeight = header.offsetHeight;
    const page = Math.max(1, Math.floor((grid.clientHeight - headerHeight) / rowHeight));
    let index = ids.indexOf(current);
    switch (event.key) {
      case "ArrowDown": index++; break;
      case "ArrowUp": index = index === -1 ? ids.length - 1 : index - 1; break;
      case "PageDown": index += page; break;
      case "PageUp": index = index === -1 ? ids.length - page : index - page; break;
      case "Home": index = 0; break;
      case "End": index = ids.length - 1; break;
      default: return;
    }
    event.preventDefault();
    index = Math.max(0, Math.min(ids.length - 1, index));
    choose(ids[index], event);
    const top = index * rowHeight;
    if (top < grid.scrollTop) grid.scrollTop = top;
    else if (top + rowHeight + headerHeight > grid.scrollTop + grid.clientHeight) {
      grid.scrollTop = top + rowHeight + headerHeight - grid.clientHeight;
    }
  });

  columns.forEach(addHeading);
  headings[sortColumn].setAttribute("aria-sort", "ascending");
  layoutColumns();
  return {
    receive(message) {
      if (message.replace) rows.clear();
      const field = columns[sortColumn].field;
      const previousCurrent = current;
      let orderChanged = message.replace || predicate !== null;
      let selectedChanged = false;
      for (const record of message.rows) {
        const previous = rows.get(record.id);
        orderChanged ||= !previous || previous[field] !== record[field] || previous.live_id !== record.live_id;
        selectedChanged ||= record.id === current;
        rows.set(record.id, record);
      }
      for (const id of message.removed ?? []) {
        orderChanged = rows.delete(id) || orderChanged;
      }
      if (orderChanged) updateResults();
      if (selectedChanged && current === previousCurrent) onSelect(current, false);
      schedulePaint();
    },
    getRow: id => rows.get(id),
    getRows,
    getSelected,
    selectionState: () => ({ids: [...selection], current, anchor}),
    restoreSelection(state) {
      selection.clear();
      for (const id of state?.ids ?? []) if (rows.has(id)) selection.add(id);
      anchor = rows.has(state?.anchor) ? state.anchor : null;
      selectionChanged(selection.has(state?.current) ? state.current : selection.values().next().value ?? null);
    },
    setMode(archived, showDates = false) {
      if (history !== archived || allDates !== showDates) paintedRows.clear();
      history = archived;
      allDates = showDates;
      headings[0].firstElementChild.textContent = allDates ? '日期 / ID' : 'ID';
      headings[0].lastElementChild.setAttribute('aria-valuenow', allDates ? columns[0].dateWidth ?? 132 : columns[0].width);
      headings[sortColumn].toggleAttribute('aria-sort', !history);
      if (!history) headings[sortColumn].setAttribute('aria-sort', ascending ? 'ascending' : 'descending');
      for (const heading of headings) heading.firstElementChild.disabled = history;
      layoutColumns();
      updateResults();
    },
    setRunning(next) { running = next; renderEmpty(); },
    fitColumns() { columns.forEach((_, index) => fitColumn(index)); },
    setHighlights(ids, color = '') {
      marked = new Set(ids);
      highlight = color;
      schedulePaint();
    },
    setPredicate(next) {
      predicate = next ?? null;
      grid.scrollTop = 0;
      updateResults();
    },
    clearSelection,
  };
}
