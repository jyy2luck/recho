# 脚本规则

在「规则」工作区的 Values 列表选择「新建脚本」，选择 Python 或 JavaScript 并保存，再到 Rules 填写匹配条件和执行动作。

| 动作 | 执行时机 |
| --- | --- |
| `reqScript://{A.check}` | 请求转发给上游前 |
| `resScript://{A.format}` | 收到响应后，发给客户端前 |

```text
api.example.com/search reqScript://{A.check} resScript://{A.format}
```

每行先写域名、URL 或 `*`，接着可写一个请求动作和一个响应动作。可以用 `includeFilter://m:POST` 和 `excludeFilter://m:POST` 限定请求方法。空行及以 `#` 开头的行可用于分段和注释。

`{A.check}` 引用 A 文件夹里的 `check`。嵌套文件夹可按 `{A.测试.check}` 引用，根目录条目可直接写 `{check}`。如果根目录存在同名的点号条目，使用 `{/A/check}` 明确指定文件夹。执行语言由脚本条目决定。同一份脚本可被多条规则引用，保存脚本后，引用它的已启用规则会使用新代码。

Python 使用 `onRequest(context, request)` 和 `onResponse(context, response)`。JavaScript 直接读取和修改当前阶段的 `request` 或 `response` 对象。脚本页顶部可打开脚本控制台和 Python 环境设置。

已有的结构化脚本规则会出现在 Rules 中，点击条目可以编辑请求前、响应后脚本，或在「JSON 编辑」里修改匹配条件。通过 MCP 的 `rule_create` 或 `capture_script_create` 创建的结构化规则也在此管理。

MCP 的 `rule_workspace_create` 可以一次保存文本规则和它引用的脚本 Values。传入 `file` 的名称与规则文本，以及 `values` 中各脚本的名称、语言和代码。规则默认停用，传入 `file.enabled: true` 时保存并启用。

JavaScript 脚本中的文本正文使用 `body`，二进制正文使用 Base64 编码的 `bodyBase64`。切换正文类型时，先删除原字段。模板库的「AES 加密」和「AES 解密」使用 Recho 内置的 AES-CBC 和 PKCS#7。

按 `Ctrl+S` 或 `Cmd+S` 保存当前项。双击规则可保存并启用，双击脚本可保存代码。项目勾选后会执行其中已匹配的重写和脚本动作。
