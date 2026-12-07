function initializeRecords({send, dialog}) {
  let nextRequest = 0;
  let editor;
  let pendingWorkspace;

  function element(tag, text) {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function open({raw = false, row = null} = {}) {
    const panel = element("div");
    panel.className = "workspace-editor";
    function field(title, control) {
      const label = element("label");
      label.append(element("span", title), control);
      panel.append(label);
      return control;
    }

    const url = field(raw ? "服务器 URL" : "请求 URL", element("input"));
    url.type = "url";
    url.required = true;
    url.placeholder = "https://example.com/";
    url.value = row?.url || "";
    let method, protocol, headers, body, base64, rawMessage;
    if (raw) {
      rawMessage = field("HTTP/1.1 报文", element("textarea"));
      rawMessage.rows = 8;
      rawMessage.value = "GET / HTTP/1.1\n\n";
    } else {
      method = field("方法", element("input"));
      method.value = row?.method || "GET";
      protocol = field("协议", element("select"));
      for (const version of ["HTTP/1.1", "HTTP/2", "HTTP/3"]) protocol.append(element("option", version));
      const detected = row?.protocol.replace(/\.0$/, "");
      if (detected === "HTTP/2" || detected === "HTTP/3") protocol.value = detected;
      headers = field("请求头", element("textarea"));
      headers.spellcheck = false;
      body = field("请求正文", element("textarea"));
      base64 = element("input");
      base64.type = "checkbox";
      field("Base64 正文", base64);
    }

    const transmit = element("button", "发送");
    transmit.type = "button";
    const notice = element("p");
    notice.setAttribute("role", "status");
    const result = element("pre");
    result.style.whiteSpace = "pre-wrap";
    result.style.overflowWrap = "anywhere";
    panel.append(transmit, notice, result);
    const state = {panel, transmit, notice, result, headers, body, base64, incognito: row?.incognito};
    editor = state;
    transmit.addEventListener("click", () => {
      if (!url.reportValidity() || state.sending || state.loading) return;
      state.sending = ++nextRequest;
      transmit.disabled = true;
      notice.textContent = "正在发送请求";
      result.textContent = "";
      send({
        type: "send_request",
        request: state.sending,
        draft: {
          url: url.value.trim(),
          method: method?.value.trim() || "GET",
          protocol: protocol?.value || "HTTP/1.1",
          headers: headers?.value || "",
          body: body?.value || "",
          base64: base64?.checked || false,
          raw: rawMessage?.value ?? null,
        },
      });
    });
    body?.addEventListener("input", () => {
      if (!state.loading && !state.sending && !state.incognito) transmit.disabled = false;
    });

    dialog(row ? "编辑并重发" : raw ? "新建原始请求" : "新建 API 请求", panel);
    if (row && !raw) {
      state.loading = ++nextRequest;
      transmit.disabled = true;
      notice.textContent = "正在读取请求";
      send({type: "load_request", request: state.loading, id: row.id});
    }
  }

  function requestWorkspace(panel, action, callback) {
    const request = ++nextRequest;
    pendingWorkspace = {panel, request, callback};
    send({type: "record_workspace", request, action});
  }

  function field(panel, labelText, input) {
    const label = element("label");
    label.append(element("span", labelText), input);
    panel.append(label);
  }

  function openProto() {
    const panel = element("div");
    panel.className = "workspace-editor";
    const select = element("select");
    const name = element("input");
    const source = element("textarea");
    source.rows = 12;
    source.spellcheck = false;
    const save = element("button", "校验并保存");
    save.type = "button";
    const status = element("p");
    status.setAttribute("role", "status");
    field(panel, "规范", select);
    field(panel, "名称", name);
    field(panel, "源码", source);
    panel.append(save, status);
    let id = null;

    function show(spec) {
      id = spec?.id ?? null;
      name.value = spec?.name ?? "service.proto";
      source.value = spec?.source ?? 'syntax = "proto3";\n';
    }

    function apply(action, callback) {
      save.disabled = true;
      select.disabled = true;
      name.readOnly = true;
      source.readOnly = true;
      status.textContent = "正在读取";
      requestWorkspace(panel, action, (data, error) => {
        save.disabled = false;
        select.disabled = false;
        name.readOnly = false;
        source.readOnly = false;
        status.textContent = error ?? "";
        if (data) callback(data);
        else select.value = id ?? "";
      });
    }

    function options(specs) {
      const fresh = element("option", "新建 Protobuf");
      fresh.value = "";
      select.replaceChildren(fresh);
      for (const spec of specs) {
        const option = element("option", spec.name);
        option.value = spec.id;
        select.append(option);
      }
      select.value = id ?? "";
    }

    select.addEventListener("change", () => {
      if (!select.value) {
        status.textContent = "";
        show(null);
      } else {
        apply({type: "read_spec", id: select.value}, ({spec}) => show(spec));
      }
    });
    save.addEventListener("click", () => {
      apply({type: "save_spec", id, name: name.value, source: source.value}, data => {
        show(data.spec);
        options(data.specs);
        status.textContent = "规范已保存";
      });
      status.textContent = "正在校验规范";
    });
    show(null);
    dialog("Protobuf 规范", panel);
    apply({type: "list_specs"}, ({specs}) => options(specs));
  }

  function openComparison(rows = []) {
    const panel = element("div");
    panel.className = "workspace-editor";
    const status = element("p");
    status.setAttribute("role", "status");
    const columns = element("div");
    columns.style.display = "grid";
    columns.style.gridTemplateColumns = "repeat(2,minmax(0,1fr))";
    columns.style.gap = "12px";
    panel.append(status, columns);

    function display({entries, pair}) {
      columns.replaceChildren();
      status.textContent = entries.length ? "" : "暂无对比记录";
      if (!entries.length) return;
      const pairIds = pair.map(item => item.id);
      for (const [index, side] of ["左侧", "右侧"].entries()) {
        const column = element("div");
        const select = element("select");
        select.setAttribute("aria-label", side);
        select.style.maxWidth = "100%";
        const item = pair[index];
        if (!item) {
          const empty = element("option", "请选择记录");
          empty.value = "";
          select.append(empty);
        }
        for (const entry of entries) {
          const option = element("option", `${entry.method} ${entry.url}`);
          option.value = entry.id;
          option.disabled = pairIds[1 - index] === entry.id;
          select.append(option);
        }
        select.value = item?.id ?? "";
        select.addEventListener("change", () => {
          const ids = [select.value, pairIds[1 - index]].filter(Boolean);
          if (index === 1) ids.reverse();
          if (ids.length === 2) load(ids, false);
        });
        field(column, side, select);
        if (item) {
          const title = element("h3", `${item.method} ${item.url}`);
          title.style.overflowWrap = "anywhere";
          column.append(title);
          for (const [label, message] of [["请求", item.request], [`响应 ${item.status || ""}`, item.response]]) {
            const content = element("pre", [message.headers, message.body].filter(Boolean).join("\n\n") || "—");
            content.style.whiteSpace = "pre-wrap";
            content.style.overflowWrap = "anywhere";
            column.append(element("h4", label), content);
            if (message.truncated) column.append(element("p", "报文不完整或已截断"));
          }
        }
        columns.append(column);
      }
    }

    function load(ids, add) {
      status.textContent = "正在读取对比报文";
      requestWorkspace(panel, {type: "comparison", ids, add}, (data, error) => {
        if (error) status.textContent = error;
        else display(data);
      });
    }

    dialog("对比池", panel);
    const ids = rows.map(row => row.id);
    load(ids, ids.length > 0);
  }

  function receive(message) {
    if (message.type === "record_workspace" && message.request === pendingWorkspace?.request) {
      const {panel, callback} = pendingWorkspace;
      pendingWorkspace = null;
      if (panel.isConnected) callback(message.data, message.error);
      return;
    }
    if (!editor?.panel.isConnected) return;
    if (message.type === "request_draft" && message.request === editor.loading) {
      editor.loading = null;
      const draft = message.draft;
      editor.headers.value = draft?.headers ?? "";
      editor.body.value = draft?.body ?? "";
      editor.base64.checked = draft?.base64 ?? false;
      editor.notice.textContent = editor.incognito ? "无痕草稿仅供查看" : message.error ?? draft?.notice ?? "";
      editor.transmit.disabled = !!(editor.incognito || message.error || draft?.notice);
    } else if (message.type === "request_result" && message.request === editor.sending) {
      editor.sending = null;
      editor.transmit.disabled = false;
      if (message.error) {
        editor.notice.textContent = message.error;
        return;
      }
      const response = message.response;
      editor.notice.textContent = `${response.protocol} ${response.status} · ${response.duration} ms${response.truncated ? " · 预览已截断" : ""}`;
      editor.result.textContent = [response.headers, response.body].filter(Boolean).join("\n\n");
    }
  }

  return {open, openProto, openComparison, receive};
}
