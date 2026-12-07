function initializeSettings({send, openCertificates}) {
  const element = (id) => document.getElementById(id);
  const connection = element("connection-settings");
  const address = element("settings-address");
  const portButton = element("settings-port");
  const copyAddress = element("settings-copy-address");
  const systemProxy = element("settings-system-proxy");
  const proxyState = element("settings-proxy-state");
  const preferenceFields = element("settings-proxy-preferences");
  const preferences = Array.from(preferenceFields.querySelectorAll("[data-proxy]"));
  const certificates = element("settings-certificates");
  const connectionError = element("settings-error");
  const portDialog = element("proxy-port-dialog");
  const portNumber = element("settings-port-number");
  const portFields = element("settings-port-fields");
  const portError = element("settings-port-error");
  const closePort = element("settings-close-port");
  const autoDialog = element("proxy-auto-dialog");
  const root = document.documentElement;
  const systemMode = matchMedia("(prefers-color-scheme: dark)");
  let appearance = "system";
  let status;
  let proxyPending = false;
  let preferencesPending = false;
  let portPending = false;

  function updateMode() {
    root.dataset.mode = appearance === "system" ? (systemMode.matches ? "dark" : "light") : appearance;
  }

  function error(target, message = "") {
    target.textContent = message;
    target.hidden = !message;
  }

  function renderStatus() {
    if (!status) return;
    const ready = status.port > 0;
    address.textContent = ready ? `代理地址  ${status.host}:${status.port}` : "正在启动引擎…";
    portButton.disabled = copyAddress.disabled = !ready;
    systemProxy.textContent = status.system_proxy || status.system_proxy_pending ? "恢复系统代理" : "启用系统代理";
    systemProxy.disabled = proxyPending || !ready || !(status.running || status.system_proxy_pending || status.system_proxy);
    proxyState.textContent = status.system_proxy ? "已启用" : status.system_proxy_pending ? "等待恢复" : "";
    preferenceFields.disabled = !status.proxy_preferences || preferencesPending;
    for (const input of preferences) {
      input.checked = Boolean(status.proxy_preferences?.[input.dataset.proxy]);
      if (input.dataset.proxy === "socks") input.disabled = !status.socks_supported;
    }
    element("settings-socks-label").title = status.socks_supported ? "" : "此平台的系统代理不支持 SOCKS5";
  }

  function openPort() {
    if (!status?.port || portDialog.open) return;
    portNumber.value = status.port;
    error(portError);
    portDialog.showModal();
    portNumber.select();
  }

  function inputPort() {
    const value = portNumber.value.trim();
    const number = Number(value);
    return /^\d+$/.test(value) && number <= 65535 ? number : null;
  }

  function sendPort(message) {
    error(portError);
    portPending = closePort.disabled = portFields.disabled = true;
    send(message);
  }

  function savePreference(key, checked) {
    error(connectionError);
    preferencesPending = true;
    renderStatus();
    send({type: "proxy_preferences", preferences: {...status.proxy_preferences, [key]: checked}});
  }
  function togglePreference(key, checked = !status?.proxy_preferences?.[key]) {
    if (!status?.proxy_preferences || preferencesPending || key === 'socks' && !status.socks_supported) return;
    if (key === 'auto' && checked) {
      autoDialog.returnValue = '';
      autoDialog.showModal();
      return;
    }
    savePreference(key, checked);
  }

  systemMode.addEventListener("change", updateMode);
  updateMode();
  portButton.addEventListener("click", openPort);
  closePort.addEventListener("click", () => portDialog.close());
  portDialog.addEventListener("cancel", (event) => {
    if (portPending) event.preventDefault();
  });
  portNumber.addEventListener("input", () => error(portError));
  element("settings-port-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const port = inputPort();
    if (port === null) {
      error(portError, "端口必须是 0–65535");
      return;
    }
    sendPort({type: "port", port});
  });
  element("settings-port-presets").addEventListener("click", (event) => {
    const preset = event.target.closest("[data-port]");
    if (!preset) return;
    portNumber.value = preset.dataset.port;
    error(portError);
  });
  element("settings-suggest-port").addEventListener("click", () => {
    sendPort({type: "suggest_port", current: inputPort() ?? status.port});
  });
  copyAddress.addEventListener("click", () => {
    const input = document.createElement("input");
    input.className = "settings-clipboard";
    input.value = `${status.host}:${status.port}`;
    input.readOnly = true;
    connection.append(input);
    input.select();
    const copied = document.execCommand("copy");
    input.remove();
    copyAddress.focus();
    error(connectionError, copied ? "" : "无法复制代理地址");
  });
  systemProxy.addEventListener("click", () => {
    error(connectionError);
    proxyPending = true;
    renderStatus();
    send({type: "system_proxy", enabled: !(status.system_proxy || status.system_proxy_pending)});
  });
  preferenceFields.addEventListener("change", (event) => {
    const {dataset: {proxy}, checked} = event.target;
    if (!proxy) return;
    if (proxy === "auto" && checked) event.target.checked = false;
    togglePreference(proxy, checked);
  });
  autoDialog.addEventListener("close", () => {
    if (autoDialog.returnValue === "enable") savePreference("auto", true);
  });
  if (openCertificates) {
    certificates.addEventListener("click", () => {
      connection.close();
      openCertificates();
    });
  } else {
    certificates.hidden = true;
  }

  return {
    open() {
      if (connection.open) return;
      error(connectionError);
      connection.showModal();
    },
    openPort,
    togglePreference,
    setAppearance(value) {
      appearance = value;
      updateMode();
    },
    setTheme(value) {
      root.dataset.theme = value;
    },
    receive(message) {
      switch (message.type) {
        case "status":
          status = message;
          proxyPending = preferencesPending = false;
          renderStatus();
          break;
        case "suggested_port":
        case "port_changed":
          portPending = closePort.disabled = portFields.disabled = false;
          if (message.type === "port_changed") {
            portDialog.close();
          } else {
            portNumber.value = message.port;
            portNumber.select();
          }
          break;
        case "error":
          if (message.request != null) break;
          if (portPending) {
            portPending = closePort.disabled = portFields.disabled = false;
            error(portError, message.message);
          } else if (connection.open) {
            error(connectionError, message.message);
          }
          proxyPending = preferencesPending = false;
          renderStatus();
          break;
      }
    },
  };
}
