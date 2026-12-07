function initializeDetail({send, getRow}) {
  const detail = document.getElementById("detail");
  const placeholder = detail.querySelector("#detail-placeholder");
  const selection = detail.querySelector("#detail-selection");
  const url = detail.querySelector("#detail-url");
  const protocol = detail.querySelector("#detail-protocol");
  const status = detail.querySelector("#detail-status");
  const metrics = detail.querySelector("#detail-response-metrics");
  let selected = null;
  let requestNumber = 0;

  const panels = Array.from(detail.querySelectorAll("[data-phase]"), (section) => ({
    phase: section.dataset.phase,
    tablist: section.querySelector('[role="tablist"]'),
    tabs: Array.from(section.querySelectorAll('[role="tab"]')),
    active: section.querySelector('[aria-selected="true"]'),
    content: section.querySelector('[role="tabpanel"]'),
    bodyFormat: 'Raw',
    pending: null,
    result: null,
  }));

  function text(tag, value) {
    const element = document.createElement(tag);
    element.textContent = value;
    return element;
  }

  function table(fields, title) {
    const element = document.createElement("table");
    if (title) element.createCaption().textContent = title;
    const body = element.createTBody();
    for (const [key, value] of fields) {
      const row = body.insertRow();
      const name = text("th", key);
      name.scope = "row";
      row.append(name, text("td", value));
    }
    return element;
  }

  function overview(row, target) {
    if (row.error) {
      const error = text("p", row.error);
      error.setAttribute("role", "alert");
      target.append(error);
    }
    target.append(table([
      ["方法", row.method],
      ["协议", row.protocol || "—"],
      ["应用程序", row.application || "—"],
      ["服务器 IP", row.server_ip || "—"],
      ["状态", row.status || "—"],
    ]));
    const urlWithoutFragment = row.url.split("#", 1)[0];
    const queryStart = urlWithoutFragment.indexOf("?");
    if (queryStart !== -1) {
      const params = new URLSearchParams(urlWithoutFragment.slice(queryStart + 1));
      if (params.size) target.append(table(params, "查询参数"));
    }
  }

  function lines(headers) {
    return headers.split(/\r?\n/).filter(Boolean);
  }

  function fields(headers) {
    return lines(headers).map((line) => {
      const separator = line.indexOf(":", 1);
      if (separator < 0) return [line, ""];
      return [line.slice(0, separator), line.slice(separator + 1).trim()];
    });
  }

  function hexDump(body) {
    const bytes = new TextEncoder().encode(body);
    const result = [];
    for (let index = 0; index < bytes.length; index += 16) {
      const line = [...bytes.subarray(index, index + 16)];
      const hex = line.map(byte => byte.toString(16).padStart(2, '0')).join(' ');
      const ascii = line.map(byte => byte >= 32 && byte < 127 ? String.fromCharCode(byte) : '.').join('');
      result.push(`${index.toString(16).padStart(8, '0')}  ${hex.padEnd(47)}  ${ascii}`);
    }
    return result.join('\n');
  }

  function tree(value, label = '', depth = 0) {
    if (value === null || typeof value !== 'object' || depth === 24) {
      return text('div', `${label}${JSON.stringify(value)}`);
    }
    const branch = text('details', '');
    const entries = Object.entries(value);
    branch.open = depth < 1;
    branch.append(text('summary', `${label}${Array.isArray(value) ? '[' + entries.length + ']' : '{' + entries.length + '}'}`));
    for (const [key, item] of entries) branch.append(tree(item, `${key}: `, depth + 1));
    return branch;
  }

  function renderBody(panel, target, result) {
    const body = result.body;
    const binary = result.body_kind === 'hex';
    let json;
    if (!binary) try { json = JSON.parse(body); } catch { /* Plain text and truncated previews are common. */ }
    const format = binary ? 'Hex' : panel.bodyFormat;
    const toolbar = text('div', '');
    toolbar.className = 'detail-formats';
    for (const name of ['Raw', 'JSON', 'Tree', 'Hex']) {
      const button = text('button', name);
      button.type = 'button';
      button.disabled = binary ? name !== 'Hex' : ['JSON', 'Tree'].includes(name) && json === undefined;
      button.setAttribute('aria-pressed', name === format);
      button.addEventListener('click', () => {
        panel.bodyFormat = name;
        render(panel);
        panel.content.querySelector(`.detail-formats [aria-pressed="true"]`)?.focus();
      });
      toolbar.append(button);
    }
    const copy = text('button', result.notice ? '复制预览' : '复制正文');
    copy.type = 'button';
    copy.addEventListener('click', () => copyText(body));
    toolbar.append(copy);
    target.append(toolbar);
    if (format === 'Tree' && json !== undefined) {
      const content = tree(json);
      content.classList.add('detail-tree');
      target.append(content);
      return;
    }
    const output = format === 'JSON' && json !== undefined ? JSON.stringify(json, null, 2)
      : format === 'Hex' && !binary ? hexDump(body) : body;
    target.append(text('pre', output));
  }

  function render(panel) {
    const row = getRow(selected);
    const target = panel.content;
    const result = panel.result;
    target.replaceChildren();
    if (!row) return;

    const tab = panel.active.dataset.tab;
    if (tab === "overview") {
      overview(row, target);
      return;
    }
    if (!result) {
      target.append(text("p", "正在读取详情…"));
      return;
    }
    if (result.type === "error") {
      const error = text("p", result.message);
      error.setAttribute("role", "alert");
      target.append(error);
      return;
    }
    if (tab === "headers") {
      if (result.headers) target.append(table(fields(result.headers)));
      if (result.trailers) target.append(table(fields(result.trailers), "尾部"));
      if (!result.headers && !result.trailers) target.append(text("p", "无头部"));
      return;
    }
    if (result.notice) target.append(text("p", result.notice));
    if (tab === "raw") {
      const version = row.protocol === "HTTP/2" || row.protocol === "HTTP/3" ? `${row.protocol}.0` : row.protocol;
      const start = panel.phase === "request"
        ? [row.method, row.url, version].filter(Boolean).join(" ")
        : [version, row.status].filter(Boolean).join(" ");
      const head = [start, ...lines(result.headers)].filter(Boolean).join("\r\n");
      target.append(text("pre", [head, result.body].filter(Boolean).join("\r\n\r\n")));
      if (result.trailers) target.append(table(fields(result.trailers), "尾部"));
      return;
    }
    if (result.body) {
      renderBody(panel, target, result);
    } else if (!result.notice) {
      target.append(text("p", panel.phase === "request" ? "无请求体" : "无响应体"));
    }
  }

  function activate(panel, active) {
    panel.active = active;
    for (const tab of panel.tabs) {
      tab.setAttribute("aria-selected", tab === active);
      tab.tabIndex = tab === active ? 0 : -1;
    }
    panel.content.setAttribute("aria-labelledby", active.id);
    render(panel);
    panel.content.scrollTop = panel.content.scrollLeft = 0;
  }

  for (const panel of panels) {
    panel.tablist.addEventListener("click", (event) => {
      const tab = event.target.closest('[role="tab"]');
      if (tab) activate(panel, tab);
    });
    panel.tablist.addEventListener("keydown", (event) => {
      const index = panel.tabs.indexOf(panel.active);
      const count = panel.tabs.length;
      let next;
      switch (event.key) {
        case "ArrowLeft": next = (index + count - 1) % count; break;
        case "ArrowRight": next = (index + 1) % count; break;
        case "Home": next = 0; break;
        case "End": next = count - 1; break;
        default: return;
      }
      event.preventDefault();
      activate(panel, panel.tabs[next]);
      panel.active.focus();
    });
  }

  function refresh() {
    const row = getRow(selected);
    selection.hidden = !row;
    placeholder.hidden = Boolean(row);
    if (!row) return;

    url.textContent = url.title = row.url;
    protocol.textContent = /^HTTP\/[23](\.0)?$/.test(row.protocol) ? `h${row.protocol[5]}` : row.protocol;
    protocol.title = row.protocol;
    protocol.hidden = !row.protocol;
    status.textContent = row.status || "";
    status.hidden = !row.status;
    status.dataset.error = Boolean(row.error) || row.status >= 400;
    metrics.textContent = `${row.duration_ms} ms · ${row.response_bytes} bytes`;
    for (const panel of panels) {
      panel.pending = ++requestNumber;
      send({type: "detail", id: selected, phase: panel.phase, request: panel.pending});
      render(panel);
    }
  }

  detail.querySelector('#detail-reload').addEventListener('click', refresh);

  return {
    select(id) {
      if (selected === id) return;
      selected = id;
      for (const panel of panels) {
        panel.pending = null;
        panel.result = null;
        panel.content.scrollTop = panel.content.scrollLeft = 0;
      }
      refresh();
    },
    refresh,
    receive(message) {
      if (message.request == null) return;
      const panel = panels.find((panel) => panel.pending === message.request);
      if (!panel) return;
      panel.pending = null;
      panel.result = message;
      render(panel);
    },
  };
}
