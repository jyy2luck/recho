function qrCodeCanvas(code, label) {
  const qr = make('canvas');
  qr.width = qr.height = (code.size + 8) * 4;
  qr.setAttribute('role', 'img');
  qr.setAttribute('aria-label', label);
  const context = qr.getContext('2d');
  context.fillStyle = '#fff';
  context.fillRect(0, 0, qr.width, qr.height);
  context.fillStyle = '#000';
  code.modules.forEach((module, index) => {
    if (module) context.fillRect((4 + index % code.size) * 4, (4 + Math.floor(index / code.size)) * 4, 4, 4);
  });
  return qr;
}

function initializeSettings({send, openCertificates, openPage, saveTheme}) {
  const page = document.getElementById("settings-page");
  const element = (id) => document.getElementById(id) ?? page.querySelector("#" + id);
  const address = element("settings-address");
  const portButton = element("settings-port");
  const copyAddress = element("settings-copy-address");
  const copyHttpsAddress = element("settings-copy-https-address");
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
  const presets = element("settings-port-presets");
  const autoDialog = element("proxy-auto-dialog");
  const clearCache = element("settings-clear-cache");
  const resetApp = element("settings-reset");
  const dataFeedback = element("settings-data-feedback");
  const requestLayout = element("settings-request-layout");
  const root = document.documentElement;
  const systemMode = matchMedia("(prefers-color-scheme: dark)");
  let appearance = "system";
  let status;
  let proxyPending = false;
  let preferencesPending = false;
  let portPending = false;
  let copyPending = false;
  let dataPending;

  const compact = element("history-compact");
  const result = element("history-result");
  compact.onclick = () => {
    compact.disabled = true;
    result.hidden = false;
    result.classList.remove("settings-error");
    result.textContent = "正在释放空间…";
    send({type: "history_storage", release: true});
  };

  function updateMode() {
    root.dataset.mode = appearance === "system" ? (systemMode.matches ? "dark" : "light") : appearance;
  }

  function error(target, message = "") {
    target.textContent = message;
    target.hidden = !message;
  }

  function dataStatus(message = "", failed = false) {
    error(dataFeedback, message);
    dataFeedback.classList.toggle("settings-error", failed);
  }

  function renderDataControls() {
    clearCache.disabled = resetApp.disabled = !status?.port || Boolean(dataPending);
  }

  function maintainData(type) {
    const reset = type === "reset_app";
    const label = reset ? "重置应用" : "清除缓存";
    const description = reset
      ? "此操作会删除本地设置、规则、工作区、集合、环境、访问令牌、抓包历史和 Recho CA 文件，并重启应用。"
      : "此操作会删除所有实时捕获、抓包历史及关联的正文。";
    dialog(label, make("p", description), () => {
      dataPending = type;
      dataStatus(reset ? "正在重置应用…" : "正在清除缓存…");
      renderDataControls();
      send({type});
    }, label, {danger: true});
  }

  function renderStatus() {
    if (!status) return;
    const ready = status.port > 0;
    address.textContent = ready ? `代理地址  ${status.host}:${status.port}` : "正在启动引擎…";
    portButton.disabled = copyAddress.disabled = copyHttpsAddress.disabled = !ready;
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
    updatePortPresets();
    error(portError);
    portDialog.showModal();
    portNumber.select();
  }

  function inputPort() {
    const value = portNumber.value.trim();
    const number = Number(value);
    return /^\d+$/.test(value) && number <= 65535 ? number : null;
  }

  function updatePortPresets() {
    for (const preset of presets.querySelectorAll("[data-port]")) {
      preset.setAttribute("aria-pressed", preset.dataset.port === portNumber.value);
    }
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
  element("settings-about").append(element("about-content").content.cloneNode(true));
  element("settings-data-path").textContent = settingsDataDirectory;
  const choices = page.querySelectorAll("[data-appearance], [data-color]");
  for (const button of choices) {
    const [key, value] = Object.entries(button.dataset)[0];
    button.addEventListener("click", () => saveTheme(key, value));
  }
  requestLayout.addEventListener("change", () => saveTheme("request_layout", requestLayout.value));
  for (const button of page.querySelectorAll("[data-location]")) {
    button.addEventListener("click", () => send({type: "settings_location", location: button.dataset.location}));
  }
  element("open-user-guide").onclick = () => {
    const guide = element("user-guide").content.cloneNode(true);
    for (const key of guide.querySelectorAll("kbd")) key.textContent = shortcutLabel(key.dataset.key);
    dialog("使用文档", guide);
  };
  clearCache.addEventListener("click", () => maintainData("clear_cache"));
  resetApp.addEventListener("click", () => maintainData("reset_app"));
  portButton.addEventListener("click", openPort);
  closePort.addEventListener("click", () => portDialog.close());
  element("settings-cancel-port").addEventListener("click", () => portDialog.close());
  portDialog.addEventListener("cancel", (event) => {
    if (portPending) event.preventDefault();
  });
  portNumber.addEventListener("input", () => {
    error(portError);
    updatePortPresets();
  });
  element("settings-port-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const port = inputPort();
    if (port === null) {
      error(portError, "端口必须是 0–65535");
      return;
    }
    sendPort({type: "port", port});
  });
  presets.addEventListener("click", (event) => {
    const preset = event.target.closest("[data-port]");
    if (!preset) return;
    portNumber.value = preset.dataset.port;
    error(portError);
    updatePortPresets();
  });
  element("settings-suggest-port").addEventListener("click", () => {
    sendPort({type: "suggest_port", current: inputPort() ?? status.port});
  });
  copyAddress.addEventListener("click", () => {
    copyPending = true;
    copyText(`${status.host}:${status.port}`);
  });
  copyHttpsAddress.addEventListener("click", () => {
    copyPending = true;
    copyText(`https://${status.host}:${status.port}`);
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
    certificates.addEventListener("click", openCertificates);
  } else {
    certificates.hidden = true;
  }

  return {
    mount(target) {
      page.hidden = false;
      target.append(page);
    },
    open(section) {
      openPage();
      if (section) element(`settings-${section}-title`).focus();
    },
    openPort,
    togglePreference,
    setTheme(theme) {
      appearance = theme.appearance;
      updateMode();
      root.dataset.appearance = appearance;
      root.dataset.theme = theme.color;
      root.dataset.requestLayout = requestLayout.value = theme.request_layout;
      for (const button of choices) {
        const [key, value] = Object.entries(button.dataset)[0];
        button.setAttribute("aria-pressed", theme[key] === value);
      }
    },
    receive(message) {
      switch (message.type) {
        case "history_storage":
          compact.disabled = false;
          result.classList.toggle("settings-error", Boolean(message.error));
          result.hidden = !message.error && message.released == null;
          if (message.error) {
            result.textContent = "历史库操作失败，" + message.error;
            break;
          }
          element("history-size").textContent = (message.bytes / 1048576).toFixed(1) + " MiB";
          if (message.released != null) {
            const amount = message.released < 1048576
              ? (message.released / 1024).toFixed(1) + " KiB"
              : (message.released / 1048576).toFixed(1) + " MiB";
            result.textContent = message.released ? "已释放 " + amount : "暂无可释放的空间";
          }
          break;
        case "clipboard_written":
          if (copyPending) {
            copyPending = false;
            error(connectionError, message.error ? "无法复制代理地址" : "");
          }
          break;
        case "status":
          status = message;
          proxyPending = preferencesPending = false;
          renderStatus();
          renderDataControls();
          break;
        case "cache_cleared":
          dataPending = undefined;
          dataStatus(message.error || "抓包缓存已清除", Boolean(message.error));
          renderDataControls();
          break;
        case "reset_failed":
          dataPending = undefined;
          dataStatus(message.message, true);
          renderDataControls();
          break;
        case "close_failed":
          if (dataPending === "reset_app") {
            dataPending = undefined;
            dataStatus(message.message, true);
            renderDataControls();
          }
          break;
        case "suggested_port":
        case "port_changed":
          portPending = closePort.disabled = portFields.disabled = false;
          if (message.type === "port_changed") {
            portDialog.close();
          } else {
            portNumber.value = message.port;
            updatePortPresets();
            portNumber.focus();
            portNumber.select();
          }
          break;
        case "error":
          if (message.request != null) break;
          if (portPending) {
            portPending = closePort.disabled = portFields.disabled = false;
            error(portError, message.message);
          } else if (proxyPending || preferencesPending) {
            error(connectionError, message.message);
          }
          proxyPending = preferencesPending = false;
          renderStatus();
          break;
      }
    },
  };
}

function initializeCertificates({send, copyText}) {
  const modal = byId('certificate-dialog');
  const title = byId('certificate-title');
  const content = byId('certificate-content');
  const footer = byId('certificate-actions');
  const feedback = byId('certificate-feedback');
  const close = byId('certificate-close');
  const names = {android: 'Android', ios: 'iOS', firefox: 'Firefox', java: 'Java VM', magisk: 'Magisk'};
  const formats = [['导出 .crt', 'export_der'], ['导出 .pem', 'export_pem'], ['导出 .0', 'export_android']];
  let page, previous, setup, manual, usb, status, certificate, network, pending, message, confirmation;
  let visibleQr = 'download';
  const qrToggles = [];
  let devices = [];
  let adb = '', jdk, javaTrusted;

  function controls(...items) {
    const row = make('div', '', 'settings-row');
    for (const [label, run, disabled = false] of items) {
      const control = make('button', label);
      control.type = 'button';
      control.disabled = Boolean(pending || disabled);
      control.addEventListener('click', typeof run === 'function' ? run : () => request(run));
      row.append(control);
    }
    return row;
  }
  function installationTabs(label, selected, choices, extra) {
    const header = make('div', '', 'certificate-tab-header');
    const tabs = make('div', '', 'view-tabs');
    tabs.setAttribute('role', 'tablist');
    tabs.setAttribute('aria-label', label);
    const panels = choices.map(([name, activate], index) => {
      const tab = make('button', name, 'view-tab');
      const active = index === selected;
      tab.type = 'button';
      tab.id = `certificate-${page}-tab-${index}`;
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-selected', active);
      tab.tabIndex = active ? 0 : -1;
      tab.disabled = Boolean(pending && !active);
      if (!active) tab.addEventListener('click', () => {
        tab.focus({preventScroll: true});
        activate();
      });
      const panel = make('div', '', 'certificate-tab-panel');
      panel.id = `certificate-${page}-panel-${index}`;
      panel.hidden = !active;
      panel.setAttribute('role', 'tabpanel');
      panel.setAttribute('aria-labelledby', tab.id);
      tab.setAttribute('aria-controls', panel.id);
      tabs.append(tab);
      return panel;
    });
    tabs.addEventListener('keydown', handleViewTabKey);
    panels[selected].append(...content.children);
    header.append(tabs);
    if (extra) header.append(extra);
    content.append(header, ...panels);
  }
  function request(action, data = {}) {
    if (pending) return;
    pending = action;
    confirmation = null;
    message = null;
    render();
    send({type: 'certificate', action, ...data});
  }
  function open(next = 'local', from, first = false) {
    if (!modal.open) {
      setup = first;
      modal.showModal();
    }
    previous = from;
    page = next;
    manual = usb = false;
    visibleQr = 'download';
    confirmation = message = null;
    if (page === 'local' || page === 'details' || page === 'magisk') request('check');
    else if (['android', 'ios', 'firefox', 'java'].includes(page)) request('network');
    render();
  }
  function dismiss() {
    if (pending) return;
    if (setup && !status?.intercept_tls_configured) send({type: 'tls', enabled: true});
    setup = false;
    modal.close();
  }
  function finish() {
    if (pending) return;
    if (confirmation) {
      confirmation = null;
      render();
    } else if (previous) {
      open(previous);
    } else {
      dismiss();
    }
  }
  function step(label, description, ...items) {
    const section = make('section', '', 'certificate-step');
    section.append(make('strong', label), make('p', description), ...items);
    content.append(section);
    return section;
  }
  function value(label, text) {
    if (!text) return make('span');
    const row = make('div', '', 'settings-row');
    row.append(make('span', label), make('code', text), controls(['复制', () => copyText(text)]));
    return row;
  }
  function confirm(label, description, action) {
    confirmation = {label, description, action};
    render();
  }
  function trustState() {
    return !certificate || certificate.trusted == null ? '信任状态未知'
      : certificate.trusted ? '系统已信任' : certificate.installed ? '已安装，尚未信任' : '尚未安装';
  }
  function local() {
    if (setup) content.append(make('p', '信任 Recho CA 后，调试时默认解密经过 Recho 的 HTTPS 流量。'));
    if (manual) {
      step('导出 CA 证书', '保存 Recho 的公开根证书。', controls(formats[0]));
      const mac = navigator.platform.startsWith('Mac');
      step(mac ? '导入到登录钥匙串' : '将证书导入当前用户',
        mac ? '在钥匙串访问中打开「登录」，导入 .crt 后打开证书，展开「信任」，将 SSL 设为「始终信任」。'
          : '打开 .crt，选择「安装证书 → 当前用户」，将证书放入「受信任的根证书颁发机构」。',
        controls([mac ? '打开钥匙串访问' : '打开证书管理器', 'open_keychain'], ['重新检查信任', 'check']));
      return;
    }
    const trusted = certificate?.trusted;
    content.append(make('strong', trustState()), controls(
      [trusted ? '移除信任' : '安装并信任', () => confirm(trusted ? '移除 CA 证书信任' : '安装并信任 CA 证书',
        trusted ? '确认移除 Recho CA 的系统信任。' : '仅在本机为你要调试的 HTTPS 连接信任此 CA。',
        trusted ? 'untrust' : 'trust')],
      ['重新检查', 'check'],
      ['查看 CA 证书', () => open('details', 'local')],
    ));
    if (!setup) content.append(controls(...Object.entries(names).map(([id, label]) => [label, () => open(id, 'local')])));
  }
  function wifi(android) {
    const section = step('配置 Wi-Fi 代理', android
      ? '将手机与电脑连到同一网络，在手机的 Wi-Fi 设置中选择「手动代理」。'
      : '将 iOS 设备与电脑连到同一网络，在 Wi-Fi 详情中选择「配置代理 → 手动」。');
    if (network?.lan && status?.port) section.append(value(android ? '主机' : '服务器', network.lan), value('端口', String(status.port)));
    const hasDownload = Boolean(network?.lan && network.download);
    const install = step('第 1 步 · 安装 CA 证书', !hasDownload
      ? '将手机与电脑连接到同一局域网后，即可扫码下载 CA 证书。'
      : status?.running ? '保存代理设置后，用手机扫描安装二维码下载 CA 证书。'
      : '启动调试并保存代理设置后，用手机扫描二维码下载 CA 证书。');
    if (hasDownload) {
      if (!status?.running) install.append(controls(['启动调试', () => send({type: 'capture', running: true}), !status]));
      appendQr(install, 'download', '安装', '下载地址');
    }
    return install;
  }
  function appendQr(section, kind, label, addressLabel) {
    const code = network[kind];
    const qr = qrCodeCanvas(code, `${label}二维码`);
    qr.id = `certificate-qr-${kind}`;
    const address = value(addressLabel, code.url);
    const toggle = make('button');
    toggle.type = 'button';
    toggle.setAttribute('aria-controls', qr.id);
    const update = () => {
      const expanded = visibleQr === kind;
      qr.hidden = !expanded;
      toggle.textContent = `${expanded ? '隐藏' : '显示'}${label}二维码`;
      toggle.setAttribute('aria-expanded', String(expanded));
    };
    toggle.addEventListener('click', () => {
      visibleQr = visibleQr === kind ? null : kind;
      qrToggles.forEach(update => update());
    });
    qrToggles.push(update);
    update();
    address.append(toggle);
    section.append(address, qr);
  }
  function verify(mobile = true) {
    if (!network?.verify || !status?.running || (mobile && !network.lan)) return;
    if (!mobile) {
      step('验证 CA 信任', '安装并信任 CA 后，从使用该信任库的应用通过 Recho 代理访问此地址。验证状态在重启后保留。', value('验证地址', network.verify.url));
      return;
    }
    const activation = status.intercept_tls === false
      ? '验证状态在重启后保留。当前 SSL 代理已关闭，请在 SSL 配置中开启。'
      : '验证成功后，Recho 会按 SSL 配置解密此设备的流量，重启后仍然有效。';
    const section = step('第 2 步 · 验证 CA 证书', `安装并信任 CA 后，用手机扫描验证二维码。${activation}`);
    appendQr(section, 'verify', '验证', '验证地址');
  }
  function androidUsb() {
    const section = step('通过 USB 发送证书', '用 USB 连接手机，开启 USB 调试，并在手机上批准调试授权。',
      controls(['刷新设备', 'android_devices'], ['ADB 路径…', 'android_pick']),
      make('code', adb || '自动查找 ADB'));
    if (!devices.length) section.append(make('p', '未发现连接的设备', 'settings-note'));
    for (const device of devices) {
      const card = make('div', '', 'certificate-step');
      const state = {device: '已连接', unauthorized: '请在设备上授权 USB 调试', offline: '离线'}[device.state] ?? device.state;
      card.append(make('strong', device.model), make('p', `${device.serial} · ${state}`), controls(
        ['发送 CA 证书', () => request('android_send', {serial: device.serial}), device.state !== 'device'],
        ['打开设备安全设置', () => request('android_settings', {serial: device.serial}), device.state !== 'device'],
      ));
      section.append(card);
    }
  }
  function java() {
    const state = javaTrusted == null ? '未知证书安装状态' : javaTrusted ? 'CA 已安装到此 JDK' : '此 JDK 尚未安装 CA';
    content.append(make('strong', state));
    const section = step('Java 安装路径', '选择 JVM 实际使用的 JDK，Recho 会检查该 JDK 的 cacerts。',
      controls(['选择 JDK 目录…', 'java_pick'], formats[0]));
    if (jdk) section.append(make('code', jdk), controls(
      ['现在安装', () => confirm('安装 CA 到 Java 信任库', jdk, 'java_trust'), javaTrusted !== false],
      ['重新检查', 'java_check'], ['复制手动安装命令', 'java_manual'],
    ));
  }
  function render() {
    if (!modal.open) return;
    const restoreTabFocus = content.contains(document.activeElement) && document.activeElement.matches('.view-tab');
    const titles = {local: setup ? '首次 HTTPS 调试' : '安装 CA 证书到本机',
      details: 'CA 证书信息', exports: '导出 CA 证书'};
    title.textContent = confirmation?.label ?? titles[page] ?? `安装 CA 证书到 ${names[page]}`;
    content.replaceChildren();
    qrToggles.length = 0;
    footer.replaceChildren();
    close.disabled = Boolean(pending);
    if (confirmation) {
      content.append(make('p', confirmation.description));
      footer.append(controls(['取消', () => finish()], ['确认', confirmation.action]));
    } else {
      switch (page) {
        case 'local':
          local();
          installationTabs('本机证书安装方式', Number(manual), [
            ['自动', () => { manual = false; request('check'); }],
            ['手动', () => { manual = true; render(); }],
          ]);
          break;
        case 'details': {
          const metadata = make('dl', '', 'certificate-metadata');
          if (certificate?.subject) {
            for (const [label, key] of [['主题', 'subject'], ['签发者', 'issuer'], ['序列号', 'serial'],
              ['有效期起始', 'not_before'], ['有效期截止', 'not_after'],
              ['SHA-256', 'sha256'], ['SHA-1', 'sha1'], ['Android 文件名', 'android_name']]) {
              metadata.append(make('dt', label), make('dd', certificate[key]));
            }
          }
          content.append(metadata, make('p', trustState()), controls(
            ['复制 PEM', 'copy'], ['在文件管理器中显示', 'reveal'], ...formats));
          break;
        }
        case 'exports': content.append(controls(...formats, ['导出 Magisk 模块 (.zip)', 'export_magisk'])); break;
        case 'android': {
          const guide = '在 Android 设置中打开「安全 → 加密与凭据 → 安装证书 → CA 证书」，选择下载或发送到手机的证书。';
          if (usb) {
            androidUsb();
            step('第 1 步 · 安装 CA 证书', guide);
          } else wifi(true).append(make('p', guide));
          verify();
          installationTabs('Android 证书安装方式', Number(usb), [
            ['Wi-Fi 下载', () => { usb = false; visibleQr = 'download'; request('network'); }],
            ['USB / ADB', () => { usb = true; request('android_devices'); }],
          ], controls(formats[0]));
          break;
        }
        case 'ios':
          wifi(false).append(
            make('p', '打开「设置 → 通用 → VPN 与设备管理」，选中下载的描述文件并安装。'),
            make('p', '打开「设置 → 通用 → 关于本机 → 证书信任设置」，为 Recho CA 启用完全信任。'),
            controls(formats[0]),
          );
          verify();
          break;
        case 'firefox':
          step('导出 CA 证书', '将 Recho CA 导入 Firefox 的证书颁发机构列表。', controls(formats[0]));
          step('在 Firefox 中导入', '打开「设置 → 隐私与安全 → 证书 → 查看证书 → 证书颁发机构 → 导入」，选择导出的 .crt。',
            value('设置地址', 'about:preferences#privacy'));
          step('信任网站证书', '勾选「信任此 CA 来标识网站」，然后保存。');
          verify(false);
          break;
        case 'magisk':
          step('下载模块', '模块包含此 Recho 实例的公开 CA，适用于 Android 7–13 Magisk 设备。',
            controls(['导出 Magisk 模块 (.zip)', 'export_magisk']));
          if (certificate?.android_name) content.append(value('证书文件', certificate.android_name));
          step('在 Magisk 中安装', '在设备上打开「模块 → 从本地安装」，选择导出的 ZIP，安装完成后重启设备。');
          break;
        case 'java': java(); verify(false); break;
      }
      const trusted = certificate?.trusted === true;
      footer.append(controls([previous ? '返回' : setup && !trusted ? '稍后安装' : '完成', () => finish()]));
    }
    feedback.textContent = pending ? '正在处理…' : message?.error || message?.notice || '';
    feedback.className = message?.error ? 'settings-error' : 'settings-note';
    feedback.hidden = !feedback.textContent;
    if (restoreTabFocus) content.querySelector('.view-tab[aria-selected="true"]')?.focus({preventScroll: true});
  }
  close.addEventListener('click', () => dismiss());
  modal.addEventListener('cancel', event => { event.preventDefault(); dismiss(); });
  return {
    open,
    trustState,
    export(format) {
      open('exports');
      request(format);
    },
    receive(reply) {
      if (reply.type === 'status') {
        const first = reply.running && !status?.running && !reply.intercept_tls_configured;
        const connectionChanged = reply.running !== status?.running || reply.port !== status?.port || reply.intercept_tls !== status?.intercept_tls;
        const initial = !status;
        status = reply;
        if (initial && !first && !modal.open) request('check');
        if (first && !modal.open) open('local', undefined, true);
        else if (connectionChanged && modal.open && (page === 'android' || page === 'ios')) render();
      } else if (reply.type === 'certificate') {
        const action = pending;
        pending = null;
        message = reply;
        if (reply.subject) certificate = reply;
        else if (reply.error && ['check', 'trust', 'untrust'].includes(action)) certificate = null;
        const badge = byId('status-ca');
        badge.title = 'CA 证书 · ' + trustState();
        badge.toggleAttribute('data-untrusted', certificate?.trusted === false);
        badge.querySelector('i').textContent = certificate?.trusted === false ? '\ue002' : '\ue8e8';
        if (reply.download) network = reply;
        if (reply.devices || reply.error && ['android_devices', 'android_pick'].includes(action)) devices = reply.devices ?? [];
        if (reply.adb !== undefined) adb = reply.adb;
        if (reply.jdk !== undefined && reply.jdk !== jdk) javaTrusted = undefined;
        if (reply.jdk !== undefined) jdk = reply.jdk;
        if (reply.java_trusted !== undefined) javaTrusted = reply.java_trusted;
        else if (reply.error && ['java_pick', 'java_check', 'java_trust'].includes(action)) javaTrusted = undefined;
        if (reply.copy) copyText(reply.copy);
        render();
      }
    },
  };
}

function initializeMcp() {
  const clients = {
    claude: 'Claude Code', cursor: 'Cursor', codex: 'Codex', vs_code: 'VS Code',
    windsurf: 'Windsurf', copilot: 'Copilot', kiro: 'Kiro', gemini: 'Gemini CLI',
    trae: 'TRAE', qoder: 'Qoder', code_buddy: 'CodeBuddy', other: '更多客户端',
  };
  let view, serial = 0;
  let port = 0;
  let token = '', host = '', allTools = false;

  function visible() {
    return view?.root.isConnected && byId('shell-dialog').open;
  }
  function go(page, client = view?.client) {
    view ??= { root: make('div', '', 'mcp-settings') };
    Object.assign(view, {page, client, feedback: null, confirm: null, pending: null, data: null});
    const title = page === 'client' ? `将 Recho 连接到 ${clients[client]}`
      : page === 'service' ? 'MCP 服务' : '配置 MCP 客户端';
    if (!visible()) dialog(title, view.root);
    else byId('shell-dialog-title').textContent = title;
    if (page === 'client') preview();
    else render();
  }
  function open(page = 'clients') {
    view = {root: make('div', '', 'mcp-settings')};
    go(page);
    if (port) loadAccess();
  }
  function loadAccess() {
    view.loading = true;
    view.data = null;
    send({type: 'access_tokens'});
    render();
  }
  function manageTokens() {
    const {page, client} = view;
    openAccessTokens(created => {
      if (created) token = created;
      go(page, client);
      loadAccess();
    });
  }
  function request(action) {
    const request = ++serial;
    view.pending = {request, action};
    view.confirm = null;
    view.feedback = null;
    send({type: 'mcp_config', request, action, client: view.client,
      token: token || null, host: host || null, http: view.http, all_tools: allTools});
    render();
  }
  function preview() {
    view.data = null;
    if (view.access && port) request('preview');
    else render();
  }
  function toolbar(...controls) {
    const container = make('div', '', 'workspace-toolbar');
    container.append(...controls);
    return container;
  }
  function action(label, run, disabled = false) {
    const control = workspaceButton(label, run);
    control.disabled = Boolean(disabled);
    return control;
  }
  function choice(label, options, selected, change) {
    const container = make('label', label);
    const control = selectOptions(options, selected);
    control.addEventListener('change', () => change(control.value));
    container.append(control);
    return container;
  }
  function code(label, text, copyLabel, copy, disabled = false) {
    const block = make('section', '', 'mcp-code');
    block.append(toolbar(make('strong', label), action(copyLabel, copy, disabled)), make('pre', text));
    return block;
  }
  function saveRemote(enabled) {
    view.confirm = null;
    view.saving = true;
    view.feedback = null;
    send({type: 'save_tool_settings', kind: 'mcp', settings: {mcpRemoteEnabled: enabled},
      expected: {mcpRemoteEnabled: view.access.remote_enabled}});
    render();
  }
  function renderService(root) {
    root.append(make('p', '将 Recho 接入 AI 客户端，查询抓包和调试数据。'));
    const options = toolbar();
    const remote = networkInput(options, '允许远程访问', view.access?.remote_enabled, 'checkbox');
    remote.disabled = !view.access || view.loading || view.saving || view.confirm;
    remote.addEventListener('change', () => {
      if (remote.checked) {
        view.confirm = 'remote';
        render();
      } else saveRemote(false);
    });
    if (port) options.append(make('span', `本机端口  ${port}`));
    if (view.access?.remote_enabled && view.access.remote_port) {
      options.append(make('span', `远程端口  ${view.access.remote_port}`));
    }
    root.append(options, toolbar(action('管理访问令牌', manageTokens, !port),
      action('配置 MCP 客户端', () => go('clients'), view.saving)));
    if (view.confirm === 'remote') {
      root.append(make('p', 'Recho 将在独立端口监听。只有持有访问令牌的客户端可以连接。'),
        toolbar(action('取消', () => { view.confirm = null; render(); }),
          action('启用远程访问', () => saveRemote(true))));
    }
  }
  function renderClient(root) {
    const access = view.access;
    const data = view.data;
    const blocked = !token || view.pending || view.loading || view.confirm;
    const setTransport = (http) => {
      if (view.http !== http) { view.http = http; preview(); }
    };
    const stdio = action('Stdio', () => setTransport(false), view.confirm);
    const http = action('HTTP', () => setTransport(true), view.confirm);
    stdio.setAttribute('aria-pressed', !view.http);
    http.setAttribute('aria-pressed', view.http);
    const transport = toolbar(stdio, http);
    transport.classList.add('mcp-transport');
    transport.setAttribute('role', 'group');
    transport.setAttribute('aria-label', '传输方式');
    root.append(transport);
    if (data?.instructions) root.append(make('p', data.instructions, 'muted'));
    const codexHttp = view.client === 'codex' && view.http;
    if (codexHttp && data) root.append(toolbar(make('code', data.codex_path || '~/.codex/config.toml'),
      action('打开配置文件夹', () => request('open_folder'), !data.codex_path || view.pending || view.confirm)));
    if (access) {
      const tokens = access.tokens.map(item => [item.id, item.name]);
      const addresses = [['', '本机 127.0.0.1']];
      if (access.remote_enabled) {
        for (const address of access.addresses) if (address !== '127.0.0.1') addresses.push([address, address]);
      }
      const options = make('fieldset', '', 'mcp-options');
      options.disabled = Boolean(view.confirm);
      options.append(toolbar(
        choice('访问令牌', tokens.length ? tokens : [['', '未选择']], token, value => { token = value; preview(); }),
        action('管理访问令牌', manageTokens)),
        toolbar(choice('工具范围', [['minimal', 'minimal · 常用工具'], ['all', 'all · 全部工具']], allTools ? 'all' : 'minimal',
          value => { allTools = value === 'all'; preview(); })),
        toolbar(choice('连接地址', addresses, host, value => { host = value; preview(); })));
      root.append(options);
    }
    if (data) {
      const snippets = make('div', '', 'mcp-snippets');
      if (data.command) snippets.append(code('终端命令', data.command, '复制命令', () => request('copy_command'), blocked));
      snippets.append(code('手动配置', data.config, '复制配置', () => request('copy_config'), blocked),
        code(view.http ? '服务器 URL' : '辅助程序路径', data.address, '复制地址或路径', () => copyText(data.address), view.http && blocked));
      root.append(snippets);
    }
    if (access && !token) root.append(make('p', '新建访问令牌后即可复制命令或配置。', 'muted'));
    if (view.http && access && !access.remote_enabled) {
      root.append(make('p', '其他设备连接时，可在服务设置中启用远程访问并选择连接地址。', 'muted'));
    }
    const actions = toolbar(action('返回', () => go('clients')), action('服务设置', () => go('service')));
    if (codexHttp) {
      root.append(make('p', '令牌会以明文保存在配置中。保存后请完全退出并重新打开 Codex，再用 /mcp 查看连接。', 'muted'));
      actions.append(action('写入本机 Codex 配置…', () => { view.confirm = 'codex'; render(); }, blocked || !data?.codex_path));
      if (view.confirm === 'codex') {
        root.append(make('p', data.codex_path + ' 将添加或替换 [mcp_servers.recho] 段。访问令牌会以明文保存在此文件中。'),
          toolbar(action('取消', () => { view.confirm = null; render(); }),
            action('同意并写入', () => request('write_codex'))));
      }
    }
    if (data?.installable) actions.append(action('在客户端安装', () => request('install'), blocked));
    root.append(actions);
  }
  function render() {
    if (!visible()) return;
    const {root} = view;
    root.replaceChildren();
    if (view.page === 'clients') {
      root.append(make('p', '选择要连接 Recho 的客户端', 'muted'));
      const grid = make('div', '', 'mcp-client-grid');
      for (const [id, name] of Object.entries(clients)) {
        grid.append(action(name, () => { view.http = id === 'codex'; go('client', id); }));
      }
      root.append(grid, toolbar(action('服务设置', () => go('service'))));
    } else if (view.page === 'service') renderService(root);
    else renderClient(root);
    if (view.loading || view.saving || view.pending) root.append(make('p', '正在处理…', 'muted'));
    else if (!port) root.append(make('p', '正在等待 Recho 引擎就绪…', 'muted'));
    if (view.feedback) root.append(make('p', view.feedback.text, view.feedback.error ? 'workspace-error' : 'muted'));
    if (!view.access && port && !view.loading) {
      root.append(action('重新读取访问配置', loadAccess));
    } else if (view.access && view.page === 'client' && !view.data && !view.pending) {
      root.append(action('重新读取客户端配置', preview));
    }
  }
  function receive(message) {
    if (message.type === 'status') {
      if (port === message.port) return;
      port = message.port;
      if (port && visible()) loadAccess();
      return;
    }
    if (!visible()) return;
    if (message.type === 'access_tokens') {
      view.loading = false;
      if (message.error) {
        view.feedback = {text: message.error, error: true};
        return render();
      }
      view.access = message;
      if (!message.tokens.some(item => item.id === token)) token = message.tokens[0]?.id ?? '';
      if (!message.remote_enabled || !message.addresses.includes(host)) host = '';
      if (view.page === 'client') preview();
      else render();
    } else if (message.type === 'tool_settings' && message.kind === 'mcp' && view.saving) {
      view.saving = false;
      if (message.error) {
        view.feedback = {text: message.error, error: true};
        render();
      } else loadAccess();
    } else if (message.type === 'mcp_config' && message.request === view.pending?.request) {
      const {action} = view.pending;
      view.pending = null;
      if (message.error) view.feedback = {text: message.error, error: true};
      else if (action === 'preview') view.data = message.data;
      else if (message.data?.copy) copyText(message.data.copy);
      else if (message.data?.notice) view.feedback = {text: message.data.notice};
      render();
    }
  }

  byId('shell-dialog').addEventListener('close', () => {
    if (!view || visible()) return;
    view.data = null;
    view.pending = null;
    view.root.replaceChildren();
  });
  return {open, receive};
}
