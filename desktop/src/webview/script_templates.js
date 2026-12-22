const pythonScriptStarter = t.table(() => ({
  request: `from recho import *

def onRequest(context, request):
    # ${t('打印请求 URL')}
    # print(context.url)

    # ${t('设置查询参数和请求头')}
    # request.queries["preview"] = "1"
    # request.headers["X-Debug"] = "1"

    # ${t('替换正文，或从本地文件读取正文')}
    # request.body = "Hello, Recho"
    # request.body.textFromFile("~/Desktop/body.json")

    # ${t('解析并修改 JSON 正文')}
    # request.body.jsonify()
    # request.body["preview"] = True

    return request
`,
  response: `from recho import *

def onResponse(context, response):
    # ${t('打印状态码和原请求 URL')}
    # print(response.code, response.request.url)

    # ${t('设置响应状态码和响应头')}
    # response.code = 201
    # response.headers["X-Debug"] = "1"

    # ${t('解析并修改 JSON 正文')}
    # response.body.jsonify()
    # response.body["preview"] = True

    return response
`,
}));

const aesDecrypt = () => `// ${t('按目标接口的约定替换示例密钥、IV 和解密后的正文类型。')}
const key = "1234567812345678";
const iv = "1234567812345678";
const contentType = "application/octet-stream";

const body = response.bodyBase64 ?? response.body;
if (body) {
    response.bodyBase64 = rechoCrypto.aesCbcDecrypt(key, iv, body, response.bodyBase64 !== undefined);
    delete response.body;
    response.headers["content-type"] = contentType;
    delete response.headers["content-encoding"];
}
`;

const builtInScriptTemplates = t.table(() => ([
  ['request', t('Python 请求示例'), 'reqScript', pythonScriptStarter.request],
  ['response', t('Python 响应示例'), 'resScript', pythonScriptStarter.response],
  ['after-request', t('Python 请求后示例'), 'afterReqScript', pythonScriptStarter.request.replace('def onRequest', 'def afterRequest')],
  ['after-response', t('Python 响应后示例'), 'afterResScript', pythonScriptStarter.response.replace('def onResponse', 'def afterResponse')],
  ['aes-encrypt', t('AES 加密'), 'reqScript', `// ${t('示例采用 AES-CBC 和 PKCS#7。按目标接口的约定替换示例密钥和 IV。')}
const key = "1234567812345678";
const iv = "1234567812345678";

const body = request.bodyBase64 ?? request.body;
if (body) {
    request.body = rechoCrypto.aesCbcEncrypt(key, iv, body, request.bodyBase64 !== undefined);
    delete request.bodyBase64;
    request.headers["content-type"] = "text/plain; charset=us-ascii";
    delete request.headers["content-encoding"];
}
`, {kind: 'javascript'}],
  ['aes-decrypt', t('AES 解密'), 'resScript', aesDecrypt(), {kind: 'javascript'}],
  ['after-decrypt-request', t('AES 请求解密（仅展示）'), 'afterReqScript', aesDecrypt().replaceAll('response.', 'request.'), {kind: 'javascript'}],
  ['after-decrypt-response', t('AES 响应解密（仅展示）'), 'afterResScript', aesDecrypt(), {kind: 'javascript'}],
  ['oss-sign', t('阿里云 OSS 签名'), 'reqScript', String.raw`import base64
import hmac
from email.utils import formatdate
from urllib.parse import unquote

ACCESS_KEY_ID = "YOUR_ACCESS_KEY_ID"
ACCESS_KEY_SECRET = "YOUR_ACCESS_KEY_SECRET"


def onRequest(context, request):
    # shortcut: ${t('使用 OSS V1 签名读取对象。签名子资源或 x-oss-* 头时补充规范化字段。')}
    bucket = context.host.split(".", 1)[0]
    date = formatdate(usegmt=True)
    resource = f"/{bucket}{unquote(request.path)}"
    fields = [request.method, request.headers.get("Content-MD5", ""),
              request.headers.get("Content-Type", ""), date, resource]
    digest = hmac.digest(ACCESS_KEY_SECRET.encode(), "\n".join(fields).encode(), "sha1")
    signature = base64.b64encode(digest).decode("ascii")
    request.headers["Date"] = date
    request.headers["Authorization"] = f"OSS {ACCESS_KEY_ID}:{signature}"
    return request
`, {pattern: 'https://bucket.oss-cn-hangzhou.aliyuncs.com', filter: ' includeFilter://m:GET'}],
  ['aws-sign', t('AWS 签名'), 'reqScript', String.raw`import hashlib
import hmac
from datetime import datetime, timezone
from urllib.parse import quote_from_bytes, unquote_to_bytes, urlsplit

# ${t('示例使用 AWS Signature V4 签名 S3 请求。')}
ACCESS_KEY = "YOUR_ACCESS_KEY"
SECRET_KEY = "YOUR_SECRET_KEY"
REGION = "us-east-1"


def encode(component):
    return quote_from_bytes(unquote_to_bytes(component), safe="-_.~")


def onRequest(context, request):
    if request.body.isMultipart:
        raise ValueError("${t('请先提供要签名的原始 multipart 字节')}")
    body = request.body.payload if request.body.isBinary else str(request.body).encode("utf-8")
    payload_hash = hashlib.sha256(body).hexdigest()
    timestamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    request.headers["X-Amz-Date"] = timestamp
    request.headers["X-Amz-Content-Sha256"] = payload_hash

    path = "/".join(encode(segment) for segment in request.path.split("/"))
    query = []
    for pair in filter(None, request.queries.wire().split("&")):
        name, _, value = pair.partition("=")
        query.append((encode(name), encode(value)))
    canonical_query = "&".join(f"{name}={value}" for name, value in sorted(query))

    authority = urlsplit(request.url).netloc.rsplit("@", 1)[-1]
    headers = {"host": [request.headers.get("Host", authority)]}
    for header in request.headers:
        name, _, value = header.partition(":")
        name = name.lower()
        if name in ("content-md5", "content-type") or name.startswith("x-amz-"):
            headers.setdefault(name, []).append(" ".join(value.split()))
    names = sorted(headers)
    signed_headers = ";".join(names)
    canonical_headers = "".join(f"{name}:{','.join(headers[name])}\n" for name in names)
    canonical_request = "\n".join([request.method, path, canonical_query, canonical_headers,
                                   signed_headers, payload_hash])

    algorithm = "AWS4-HMAC-SHA256"
    date = timestamp[:8]
    scope = f"{date}/{REGION}/s3/aws4_request"
    request_hash = hashlib.sha256(canonical_request.encode()).hexdigest()
    string_to_sign = "\n".join([algorithm, timestamp, scope, request_hash])
    key = ("AWS4" + SECRET_KEY).encode()
    for part in (date, REGION, "s3", "aws4_request"):
        key = hmac.digest(key, part.encode(), "sha256")
    signature = hmac.new(key, string_to_sign.encode(), "sha256").hexdigest()
    request.headers["Authorization"] = (
        f"{algorithm} Credential={ACCESS_KEY}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    )
    return request
`, {pattern: 'https://bucket.s3.us-east-1.amazonaws.com'}],
  ['query-md5', t('请求参数 MD5 签名'), 'reqScript', String.raw`import hashlib
from recho import HttpQueries


def onRequest(context, request):
    # ${t('对参数键和值排序后做 URL 编码。按服务端的签名约定调整拼接方式。')}
    query = HttpQueries(sorted(request.queries)).concat(encode=True)
    request.headers["signature"] = hashlib.md5(query.encode("utf-8")).hexdigest()
    return request
`],
].map(([id, name, operation, text, {pattern = 'api.example.com/search', filter = '', kind = 'python'} = {}]) => ({
  id: 'builtin-' + id, name,
  content: {
    line: `${pattern} ${operation}://{${name}}${filter}`,
    script_name: name, kind, text,
  },
}))));
let scriptTemplates = startupRuleWorkspace.templates ?? {groups: [], entries: []};

function useScriptTemplate(view, {name, content}) {
  const reserved = [...ruleDrafts.values()].filter(draft =>
    ['files', 'values'].includes(draft.part) && !draft.entry.group).map(draft => draft.entry.name);
  ruleData(view, {type: 'use_script_template', name, content, reserved}, ({file, script}) => {
    const key = JSON.stringify(['files', ruleId(), 'draft']);
    cacheRuleDraft(key, {part: 'files', previous: null, entry: file, script});
    const previous = selectedTab();
    pinWorkbenchTab(previous);
    openRuleNavigationItem({navigation: 'rules', part: 'files'}, key, file.name, false);
    const group = tabs.groups[tabs.focused];
    const next = group.tabs[group.tabs.indexOf(previous) + 1];
    if (next && next !== group.active) {
      tabs.move(group.active, tabs.focused, next);
      refreshWorkbench();
    }
  });
}

function saveScriptTemplates(view, library, selected = view.selected, created, onSaved) {
  ruleData(view, {type: 'save_script_templates', library, created}, () => {
    scriptTemplates = library;
    const old = view.selected;
    view.selected = selected;
    delete view.target.dataset.dirty;
    view.dirty = false;
    drawWorkbenchTabs();
    for (const other of ruleViews) if (other.navigation === 'templates') drawRules(other);
    if (onSaved) return onSaved();
    if (created && view.entryDocument && old?.startsWith('new:')) {
      view.dirty = false;
      discardTab('item:templates:' + old);
      openRuleNavigationItem({navigation: 'templates', part: 'templates'}, created, library.entries.find(entry => entry.id === created).name, false);
      return;
    }
    if (created) {
      view.templateDraft = null;
      view.dirty = false;
      view.search.value = '';
      view.closedGroups.delete(library.entries.find(entry => entry.id === created).group);
    }
    if (view.part === 'templates') drawRules(view);
    if (created) view.items.querySelector('[data-template][aria-pressed="true"]')?.focus();
    report(t('已更新模板'));
  });
}

function openScriptTemplateMenu(view, event) {
  const options = [[t('内置模板'), () => {}, true]];
  for (const entry of builtInScriptTemplates) options.push([entry.name, () => useScriptTemplate(view, entry)]);
  if (scriptTemplates.entries.length) options.push([t('本地模板'), () => {}, true]);
  for (const entry of scriptTemplates.entries) {
    const label = entry.group ? entry.group + ' / ' + entry.name : entry.name;
    options.push([label, () => useScriptTemplate(view, entry)]);
  }
  if (view.part === 'files') {
    options.push([t('将当前规则保存为模板…'), () => saveCurrentScriptTemplate(view), !view.selected]);
  }
  if (view.part !== 'templates') options.push([t('管理模板'), () => switchRuleTab(view, 'templates')]);
  ruleTreeMenu(view, event, options);
}

function saveCurrentScriptTemplate(view) {
  const source = view.editor.querySelector('[data-rule-source]');
  const item = ruleTreeEntries(view).get(view.selected);
  if (!source || !item) return;
  const start = source.value.slice(0, source.selectionStart).lastIndexOf('\n') + 1;
  const end = source.value.indexOf('\n', source.selectionStart);
  const line = source.value.slice(start, end < 0 ? undefined : end).trim();
  const {name, group = ''} = item.entry;
  ruleData(view, {type: 'capture_script_template', name, group, line}, content => {
    ruleTreePrompt(view, t('模板名称'), item.entry.name, name => {
      if (!name) return t('请输入名称');
      if (scriptTemplates.entries.some(entry => !entry.group && entry.name === name)) return t('顶层已有同名模板');
      const entry = {id: ruleId(), name, group: '', content};
      saveScriptTemplates(view, {...scriptTemplates, entries: [...scriptTemplates.entries, entry]});
    }, undefined, t('保存'), [content.line, content.script_name + ' (' + scriptFileKinds[content.kind] + ')']);
  });
}

function nameTemplateGroup(view, previous = '') {
  ruleTreePrompt(view, t('分组名称'), previous, name => {
    if (!name) return t('请输入分组名称');
    if (name === previous) return;
    if (scriptTemplates.groups.includes(name)) return t('已有同名分组');
    const {groups, entries} = scriptTemplates;
    saveScriptTemplates(view, previous ? {
      groups: groups.map(group => group === previous ? name : group),
      entries: entries.map(entry => entry.group === previous ? {...entry, group: name} : entry),
    } : {groups: [...groups, name], entries});
  });
}

function changeLocalTemplate(view, entry, changes) {
  const next = {...entry, ...changes};
  if (!next.name) return t('请输入名称');
  if (scriptTemplates.entries.some(item => item.id !== entry.id && item.group === next.group && item.name === next.name)) {
    return t('该位置已有同名模板');
  }
  const entries = scriptTemplates.entries.map(item => item.id === entry.id ? next : item);
  if (changes.group) view.closedGroups.delete(changes.group);
  saveScriptTemplates(view, {...scriptTemplates, entries});
}

const templateStarter = {
  python: 'def onRequest(context, request):\n    return request\n',
  javascript: 'function onRequest(context, request) {\n  return request;\n}\n',
};

function editNewScriptTemplate(view) {
  const {editor, templateDraft: draft} = view;
  const form = make('form', '', 'workspace-editor rule-text-editor script-template-form');
  const name = networkInput(form, t('模板名称'), draft.name);
  const group = networkInput(form, t('分组'), draft.group,
    Object.fromEntries([['', t('顶层')], ...scriptTemplates.groups.map(group => [group, group])]));
  const kind = networkInput(form, t('脚本语言'), draft.kind, scriptFileKinds);
  const line = ruleArea(form, t('规则'), draft.line, 1);
  const text = ruleArea(form, t('脚本'), draft.text);
  line.parentElement.classList.add('script-template-rule');
  const actions = make('div', '', 'workspace-toolbar');
  const save = make('button', t('保存模板'), 'button-primary');
  save.type = 'submit';
  for (const control of [name, line, text]) control.required = true;
  actions.append(save, workspaceButton(t('取消'), () => withRuleConfirmation(view, () => {
    view.templateDraft = null;
    view.dirty = false;
    if (view.entryDocument) return closeWorkbenchTab('item:templates:' + view.selected);
    drawScriptTemplates(view);
    view.actions.querySelector('button')?.focus();
  })));
  form.append(actions);
  editor.append(form);
  let onSaved;
  editor.ruleSave = callback => {
    onSaved = callback;
    form.requestSubmit();
    onSaved = undefined;
  };
  decorateRuleSource(line, undefined, ruleOperations);
  decorateRuleSource(text, kind.value);
  form.addEventListener('input', () => {
    view.target.dataset.dirty = 'true';
    drawWorkbenchTabs();
    if (kind.value !== draft.kind) {
      if (text.value === templateStarter[draft.kind]) text.value = templateStarter[kind.value];
      Object.assign(draft, {kind: kind.value, text: text.value});
      view.dirty = true;
      drawScriptTemplates(view);
      editor.querySelector('select[data-template-language]')?.focus();
      return;
    }
    Object.assign(draft, {name: name.value, group: group.value, line: line.value, text: text.value});
    view.dirty = true;
  });
  kind.dataset.templateLanguage = '';
  form.addEventListener('submit', event => {
    event.preventDefault();
    if (view.busy) return;
    const title = name.value.trim();
    if (!title) {
      view.error.textContent = t('请输入模板名称');
      name.focus();
      return;
    }
    if (scriptTemplates.entries.some(entry => entry.group === group.value && entry.name === title)) {
      view.error.textContent = t('该位置已有同名模板');
      name.focus();
      return;
    }
    const id = ruleId();
    const entry = {id, name: title, group: group.value,
      content: {line: line.value.trim(), script_name: t('脚本'), kind: kind.value, text: text.value}};
    saveScriptTemplates(view, {...scriptTemplates, entries: [...scriptTemplates.entries, entry]}, id, id, onSaved);
  });
}

function drawScriptTemplates(view) {
  const {actions, items, editor, search} = view;
  const {groups, entries} = scriptTemplates;
  if (view.navigation) view.target.toggleAttribute('data-template-creation', Boolean(view.templateDraft));
  const query = search.value.trim().toLowerCase();
  const matches = entry => !query || entry.name.toLowerCase().includes(query) || entry.group?.toLowerCase().includes(query);
  const builtIn = builtInScriptTemplates.filter(matches);
  const local = entries.filter(matches);
  const selected = [...builtIn, ...local].find(entry => entry.id === view.selected);
  const topLevel = local.filter(entry => !entry.group);
  const visibleGroups = groups.filter(group => !query || group.toLowerCase().includes(query) || local.some(entry => entry.group === group));
  const hasMatches = builtIn.length > 0 || topLevel.length > 0 || visibleGroups.length > 0;
  const scroll = items.scrollTop;
  actions.replaceChildren(workspaceButton(t('新建模板'), () => {
    if (view.navigation) return openRuleNavigationItem(view, 'new:' + ruleId(), t('新建模板'), false);
    if (!view.templateDraft) {
      view.templateDraft = {name: '', group: '', kind: 'python',
        line: `api.example.com/path reqScript://{${t('脚本')}}`, text: templateStarter.python};
    }
    drawScriptTemplates(view);
    editor.querySelector('input')?.focus();
  }), workspaceButton(t('新建分组'), () => nameTemplateGroup(view)));
  items.replaceChildren();
  editor.replaceChildren();
  editor.ruleSave = null;
  function rows(container, entries) {
    for (const entry of entries) {
      const row = make('div', '', 'rule-workspace-row');
      const button = workspaceButton('', event => {
        if (view.navigation) {
          if (event.detail < 2) openRuleNavigationItem(view, entry.id, entry.name, true);
          return;
        }
        withRuleConfirmation(view, () => {
        view.templateDraft = null;
        view.dirty = false;
        view.selected = entry.id;
        drawScriptTemplates(view);
        [...items.querySelectorAll('button')].find(control => control.dataset.template === entry.id)?.focus();
        });
      });
      if (view.navigation) button.addEventListener('dblclick', () => openRuleNavigationItem(view, entry.id, entry.name, false));
      button.dataset.template = entry.id;
      button.setAttribute('aria-pressed', String(!view.templateDraft && entry.id === view.selected));
      button.append(make('span', entry.name, 'rule-row-title'));
      row.append(button);
      container.append(row);
    }
  }
  if (builtIn.length) {
    items.append(make('div', t('内置模板'), 'script-template-heading muted'));
    rows(items, builtIn);
  }
  if (!query || topLevel.length || visibleGroups.length) items.append(make('div', t('本地模板'), 'script-template-heading muted'));
  rows(items, topLevel);
  for (const group of visibleGroups) {
    const members = entries.filter(entry => entry.group === group);
    const folder = make('details', '', 'rule-tree-folder script-template-group');
    folder.open = Boolean(query) || !view.closedGroups.has(group);
    const summary = make('summary', '');
    summary.append(make('span', group));
    const menu = workspaceButton('…', event => ruleTreeMenu(view, event, [
      [t('重命名分组…'), () => nameTemplateGroup(view, group)],
      [t('删除分组…'), () => ruleTreePrompt(view, t('删除「') + group + t('」？组内模板会移到顶层。'), null, () => {
        const names = new Set(entries.filter(entry => !entry.group).map(entry => entry.name));
        if (members.some(entry => names.has(entry.name))) {
          view.error.textContent = t('顶层已有同名模板，请先重命名');
          return;
        }
        saveScriptTemplates(view, {groups: groups.filter(name => name !== group),
          entries: entries.map(entry => entry.group === group ? {...entry, group: ''} : entry)});
      }, undefined, t('删除分组'))],
    ]));
    menu.setAttribute('aria-label', t('分组操作 ') + group);
    summary.append(menu);
    folder.append(summary);
    folder.addEventListener('toggle', () => {
      if (query) return;
      if (folder.open) view.closedGroups.delete(group);
      else view.closedGroups.add(group);
    });
    rows(folder, members.filter(matches));
    items.append(folder);
  }
  if (!hasMatches) items.append(make('p', t('没有匹配的模板'), 'script-template-heading muted'));
  items.scrollTop = scroll;
  if (view.entryDocument && view.selected?.startsWith('new:') && !view.templateDraft) {
    view.templateDraft = {name: '', group: '', kind: 'python', line: `api.example.com/path reqScript://{${t('脚本')}}`, text: templateStarter.python};
  }
  if (view.templateDraft) return editNewScriptTemplate(view);
  if (view.navigation) {
    syncNavigationSelection();
    return;
  }
  if (!selected) {
    if (hasMatches) editor.append(make('p', t('选择模板以预览'), 'muted'));
    return;
  }
  const toolbar = make('header', '', 'rule-editor-header script-template-preview-tools');
  const name = make('strong', selected.name, 'rule-editor-name');
  name.title = selected.name;
  const use = workspaceButton(t('使用模板'), () => useScriptTemplate(view, selected));
  toolbar.append(name, use);
  if (selected.group !== undefined) {
    const actions = ruleMenuButton(view, t('更多'), [
      [t('重命名'), () => ruleTreePrompt(view, t('模板名称'), selected.name,
        name => changeLocalTemplate(view, selected, {name}))],
      [t('移动到…'), () => ruleTreePrompt(view, t('移动到'), selected.group,
        group => changeLocalTemplate(view, selected, {group}), [['', t('顶层')], ...groups.map(group => [group, group])])],
      [t('删除'), () => ruleTreePrompt(view, t('删除模板「') + selected.name + '」？', null, () =>
        saveScriptTemplates(view, {groups, entries: entries.filter(entry => entry !== selected)}, null), undefined, t('删除'))],
    ]);
    actions.classList.add('script-template-actions');
    toolbar.append(actions);
  }
  const {content} = selected;
  const preview = make('div', '', 'workspace-editor rule-text-editor script-template-preview');
  const rule = ruleArea(preview, t('规则'), content.line, 1);
  const script = ruleArea(preview, t('脚本 (') + scriptFileKinds[content.kind] + ')', content.text);
  const editable = selected.group !== undefined;
  rule.readOnly = script.readOnly = !editable;
  if (editable) {
    editor.ruleSave = onSaved => {
      if (view.busy || !view.dirty || !rule.value.trim()) return;
      const content = {...selected.content, line: rule.value.trim(), text: script.value};
      const entries = scriptTemplates.entries.map(item => item.id === selected.id ? {...item, content} : item);
      saveScriptTemplates(view, {...scriptTemplates, entries}, view.selected, undefined, onSaved);
    };
    const save = workspaceButton(t('保存'), () => editor.ruleSave());
    let active = script;
    preview.addEventListener('focusin', event => { if (event.target.matches('textarea')) active = event.target; });
    const edit = command => {
      active.focus();
      document.execCommand(command);
    };
    const discard = workspaceButton(t('放弃修改'), () => withRuleConfirmation(view, () => {
      view.dirty = false;
      delete view.target.dataset.dirty;
      drawRules(view);
      drawWorkbenchTabs();
    }));
    discard.disabled = save.disabled = true;
    toolbar.append(workspaceButton(t('撤销'), () => edit('undo')), workspaceButton(t('重做'), () => edit('redo')), discard, save);
    preview.addEventListener('input', () => {
      view.dirty = rule.value !== content.line || script.value !== content.text;
      view.target.dataset.dirty = String(view.dirty);
      discard.disabled = save.disabled = !view.dirty;
      use.disabled = view.dirty;
      toolbar.querySelector('.script-template-actions').disabled = view.dirty;
      drawWorkbenchTabs();
    });
    preview.addEventListener('keydown', event => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        event.stopPropagation();
        save.click();
      }
    });
  }
  decorateRuleSource(rule);
  decorateRuleSource(script, content.kind);
  editor.append(toolbar, preview);
}
