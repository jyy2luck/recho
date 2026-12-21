let toolboxMediaSequence = 0;
const toolboxMediaRequests = new Map();

function requestToolboxMedia(parent, action, values, complete) {
  const request = ++toolboxMediaSequence;
  toolboxMediaRequests.set(request, message => {
    if (parent.isConnected && parent.closest('dialog')?.open) {
      complete(message.data, message.error);
    }
  });
  send({type: 'toolbox_media', request, action, ...values});
}

function receiveToolboxMedia(message) {
  const complete = toolboxMediaRequests.get(message.request);
  toolboxMediaRequests.delete(message.request);
  complete?.(message);
}

function openToolboxMedia(key) {
  const items = {
    image: [t('图片'), drawToolboxImage],
    color: [t('色彩'), drawToolboxColor],
    qr: [t('二维码'), drawToolboxQr],
    ip: [t('IP 查询'), drawToolboxIp],
  };
  const [title, draw] = items[key];
  const panel = make('div', '', 'workspace-editor toolbox-media');
  const status = make('p', '', 'muted toolbox-media-status');
  status.setAttribute('role', 'status');
  const showStatus = (text, error = false) => {
    status.textContent = text;
    status.classList.toggle('workspace-error', error);
  };
  const beforeOpen = draw(panel, showStatus);
  panel.append(status);
  dialog(title, panel);
  beforeOpen?.();
}

function toolboxImageType(base64) {
  const header = atob(base64.slice(0, 32));
  if (header.startsWith('\x89PNG\r\n\x1a\n')) return 'png';
  if (header.startsWith('\xff\xd8\xff')) return 'jpeg';
  if (/^GIF8[79]a/.test(header)) return 'gif';
  if (header.startsWith('RIFF') && header.slice(8, 12) === 'WEBP') return 'webp';
  if (header.slice(4, 12) === 'ftypavif' || header.slice(4, 12) === 'ftypavis') return 'avif';
  if (header.startsWith('BM')) return 'bmp';
  if (header.startsWith('\0\0\x01\0')) return 'x-icon';
  return '';
}

function drawToolboxImage(panel, showStatus) {
  const source = networkInput(panel, t('Base64 或图片 Data URL'), [], 'lines');
  source.rows = 3;
  source.spellcheck = false;
  const file = make('input');
  file.type = 'file';
  file.accept = 'image/png,image/jpeg,image/gif,image/webp,image/avif,image/bmp,image/x-icon';
  file.hidden = true;
  const image = make('img');
  image.alt = t('图片预览');
  const preview = make('div', '', 'toolbox-image-preview');
  preview.hidden = true;
  preview.append(image);
  const actions = make('div', '', 'workspace-toolbar');
  const zoom = selectOptions([['fit', t('适应预览区')], ...[25, 50, 100, 200, 400].map(scale => [String(scale), scale + '%'])], 'fit');
  zoom.setAttribute('aria-label', t('缩放比例'));
  zoom.disabled = true;
  const metadata = make('span', '', 'muted');
  let selection = 0;
  let data = '';
  const copy = workspaceButton(t('复制 Data URL'), () => {
    if (data.length > 500_000) {
      showStatus(t('图片超过剪贴板传输上限，可从输入框复制完整 Data URL。'), true);
      return;
    }
    copyText(data);
  });
  copy.disabled = true;
  function scaleImage() {
    image.style.maxWidth = zoom.value === 'fit' ? '100%' : 'none';
    image.style.width = zoom.value === 'fit' ? '' : image.naturalWidth * Number(zoom.value) / 100 + 'px';
  }
  zoom.addEventListener('change', scaleImage);
  function clear() {
    preview.hidden = copy.disabled = zoom.disabled = true;
    metadata.textContent = '';
    data = '';
  }
  function display(value) {
    clear();
    if (value.length > 24 * 1024 * 1024) {
      showStatus(t('图片超过预览上限。'), true);
      return;
    }
    const encoded = value.replace(/\s+/g, '');
    const match = /^data:[\w.+/-]+;base64,([A-Za-z0-9+/]+={0,2})$/i.exec(encoded);
    const body = match?.[1] ?? encoded;
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(body) || body.length % 4 === 1) {
      showStatus(t('请输入图片的 Base64 或 Data URL。'), true);
      return;
    }
    try {
      const mime = toolboxImageType(body);
      if (!mime) throw new Error(t('无法识别图片格式。'));
      image.src = 'data:image/' + mime + ';base64,' + body;
    } catch {
      showStatus(t('无法识别图片格式。'), true);
      return;
    }
    showStatus(t('正在读取图片…'));
  }
  image.addEventListener('load', () => {
    data = image.src;
    preview.hidden = copy.disabled = zoom.disabled = false;
    metadata.textContent = image.naturalWidth + ' × ' + image.naturalHeight + ' px';
    scaleImage();
    showStatus('');
  });
  image.addEventListener('error', () => {
    clear();
    showStatus(t('无法读取图片。请检查格式或 Base64 内容。'), true);
  });
  file.addEventListener('change', () => {
    const chosen = file.files[0];
    file.value = '';
    if (!chosen) return;
    if (chosen.size > 16 * 1024 * 1024) {
      showStatus(t('图片超过 16 MiB。'), true);
      return;
    }
    const current = ++selection;
    const reader = new FileReader();
    reader.addEventListener('load', () => {
      if (current !== selection) return;
      source.value = reader.result;
      display(reader.result);
    });
    reader.addEventListener('error', () => {
      if (current === selection) showStatus(t('无法读取图片文件。'), true);
    });
    reader.readAsDataURL(chosen);
  });
  const open = workspaceButton(t('打开图片'), () => file.click());
  const decode = workspaceButton(t('预览'), () => {
    selection++;
    display(source.value);
  });
  actions.append(open, decode, zoom, copy, metadata);
  panel.append(file, actions, preview);
  return () => open.focus();
}

function toolboxColorValues(color) {
  const hex = color.toUpperCase();
  const rgb = [1, 3, 5].map(index => parseInt(hex.slice(index, index + 2), 16));
  const [red, green, blue] = rgb.map(channel => channel / 255);
  const min = Math.min(red, green, blue);
  const max = Math.max(red, green, blue);
  const chroma = max - min;
  const light = (max + min) / 2;
  const hue = chroma === 0 ? 0 : (max === red ? (green - blue) / chroma
    : max === green ? (blue - red) / chroma + 2 : (red - green) / chroma + 4);
  const saturation = chroma === 0 ? 0 : chroma / (1 - Math.abs(2 * light - 1));
  return {
    hex,
    rgb: `rgb(${rgb.join(', ')})`,
    hsl: `hsl(${Math.round((hue * 60 + 360) % 360) % 360}, ${Math.round(saturation * 100)}%, ${Math.round(light * 100)}%)`,
  };
}

function drawToolboxColor(panel, showStatus) {
  const picker = networkInput(panel, t('颜色'), '#4A74D7', 'color');
  const values = ['HEX', 'RGB', 'HSL'].map(label => {
    const row = make('div', '', 'workspace-toolbar');
    const field = networkInput(row, label, '');
    field.spellcheck = false;
    row.append(workspaceButton(t('复制 ') + label, () => copyText(field.value)));
    panel.append(row);
    return field;
  });
  function update(color) {
    const {hex, rgb, hsl} = toolboxColorValues(color);
    picker.value = hex;
    values[0].value = hex;
    values[1].value = rgb;
    values[2].value = hsl;
    showStatus('');
  }
  picker.addEventListener('input', () => update(picker.value));
  const context = make('canvas').getContext('2d');
  function read(field) {
    const value = field.value.trim();
    const hex = /^#?(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(value);
    const css = hex ? '#' + value.replace(/^#/, '') : value;
    if ((!hex && !/^(?:rgb|hsl)\([\d.%,\s+-]+\)$/i.test(value)) || !CSS.supports('color', css)) {
      showStatus(t('请输入 3 或 6 位 HEX、RGB 或 HSL 颜色。'), true);
      return;
    }
    context.fillStyle = css;
    if (!/^#[0-9a-f]{6}$/i.test(context.fillStyle)) {
      showStatus(t('请输入不带透明度的颜色。'), true);
      return;
    }
    update(context.fillStyle);
  }
  for (const field of values) {
    field.addEventListener('change', () => read(field));
    field.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {
        event.preventDefault();
        read(field);
      }
    });
  }
  update(picker.value);
  return () => picker.focus();
}

function drawToolboxQr(panel, showStatus) {
  const content = networkInput(panel, t('文本或网址'), [], 'lines');
  content.rows = 3;
  content.maxLength = 3_000;
  const preview = make('div', '', 'toolbox-qr-preview');
  const actions = make('div', '', 'workspace-toolbar');
  const save = workspaceButton(t('保存 PNG'), () => {
    const png = preview.firstElementChild.toDataURL('image/png').split(',')[1];
    save.disabled = true;
    requestToolboxMedia(panel, 'save_qr', {png}, (saved, error) => {
      save.disabled = !preview.firstElementChild;
      showStatus(error || (saved ? t('已保存二维码。') : ''), Boolean(error));
    });
  });
  save.disabled = true;
  const generate = workspaceButton(t('生成'), () => {
    const text = content.value;
    generate.disabled = true;
    showStatus(t('正在生成…'));
    requestToolboxMedia(panel, 'qr', {text}, (code, error) => {
      generate.disabled = false;
      if (error) {
        showStatus(error, true);
        return;
      }
      if (content.value !== text) {
        showStatus('');
        return;
      }
      preview.replaceChildren(qrCodeCanvas(code, t('生成的二维码')));
      save.disabled = false;
      showStatus('');
    });
  });
  generate.classList.add('button-primary');
  content.addEventListener('input', () => {
    preview.replaceChildren();
    save.disabled = true;
    showStatus('');
  });
  actions.append(generate, save);
  panel.append(actions, preview);
  return () => content.focus();
}

function drawToolboxIp(panel, showStatus) {
  const address = networkInput(panel, t('IP 地址'), '');
  address.spellcheck = false;
  address.maxLength = 45;
  address.placeholder = t('留空查询当前公网 IP');
  const source = make('p', t('查询由 IPWHO.IS 提供。点击查询后会发送输入的 IP 地址。'), 'muted toolbox-media-note');
  const results = make('div');
  const lookup = workspaceButton(t('查询'), () => {
    lookup.disabled = address.disabled = true;
    results.replaceChildren();
    showStatus(t('正在查询…'));
    requestToolboxMedia(panel, 'ip', {address: address.value}, (data, error) => {
      lookup.disabled = address.disabled = false;
      showStatus(error || '', Boolean(error));
      if (error) return;
      const fields = [
        [t('IP 地址'), data.ip],
        [t('类型'), data.type],
        [t('位置'), [data.country, data.region, data.city].filter(Boolean).join(' · ')],
        [t('经纬度'), data.latitude != null && data.longitude != null ? `${data.latitude}, ${data.longitude}` : ''],
        [t('组织'), data.connection?.org],
        [t('运营商'), data.connection?.isp],
        ['ASN', data.connection?.asn ? 'AS' + data.connection.asn : ''],
        [t('时区'), data.timezone?.id],
      ];
      const [table, rows] = workspaceTable([t('项目'), t('结果')]);
      for (const [name, value] of fields) {
        if (!value) continue;
        const row = rows.insertRow();
        row.insertCell().textContent = name;
        row.insertCell().textContent = value;
      }
      results.append(table, workspaceButton(t('复制查询结果'), () =>
        copyText(fields.filter(([, value]) => value).map(([name, value]) => name + ' ' + value).join('\n'))));
    });
  });
  lookup.classList.add('button-primary');
  address.addEventListener('keydown', event => {
    if (event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      lookup.click();
    }
  });
  const actions = make('div', '', 'workspace-toolbar');
  actions.append(lookup);
  panel.append(source, actions, results);
  return () => address.focus();
}
