# 脚本规则

在「规则」工作区的 Values 列表选择「新建脚本」，选择 Python 或 JavaScript 并保存，再到 Rules 填写匹配条件和执行动作。

| 动作 | 执行时机 |
| --- | --- |
| `reqScript://{A.check}` | 请求转发给上游前 |
| `resScript://{A.format}` | 收到响应后，发给客户端前 |
| `afterReqScript://{A.inspect}` | 请求转发后，仅处理抓包展示 |
| `afterResScript://{A.decode}` | 响应完成后，仅处理抓包展示 |

```text
api.example.com/search reqScript://{A.check} resScript://{A.format}
```

每行先写域名、URL 或 `*`，四种脚本动作每种最多写一次。可以用 `includeFilter://m:POST` 和 `excludeFilter://m:POST` 限定请求方法。空行及以 `#` 开头的行可用于分段和注释。

`{A.check}` 引用 A 文件夹里的 `check`。嵌套文件夹可按 `{A.测试.check}` 引用，根目录条目可直接写 `{check}`。如果根目录存在同名的点号条目，使用 `{/A/check}` 明确指定文件夹。执行语言由脚本条目决定。同一份脚本可被多条规则引用，保存脚本后，引用它的已启用规则会使用新代码。

在桌面抓包中查看解密结果时，用 `afterResScript://{A.decode}` 并将 Python 入口改成 `afterResponse(context, response)`。仍可通过 `response.request` 读取实际请求。请求展示使用 `afterRequest(context, request)`。JavaScript 只需更换规则协议，继续直接操作 request 或 response。

后处理在后台执行，仅使用完整捕获的报文。正文与头部修改显示在现有对比标签中。失败或缓存淘汰时显示传输内容。重发、归档和导出保留传输数据。展示副本只在内存中缓存，请避免在脚本日志中打印密钥和明文。

Python 使用 `onRequest(context, request)` 和 `onResponse(context, response)`。JavaScript 直接读取和修改当前阶段的 `request` 或 `response` 对象。脚本页顶部可打开脚本控制台和 Python 环境设置。

抓包规则中的 Python 和 JavaScript 各自最多并发执行 4 个脚本，默认分别限时 5000 毫秒和 100 毫秒。排队时间计入限时。超时后，脚本控制台会显示各阶段的耗时。JavaScript 的原生函数可能在超时后才结束，期间仍占用并发名额，执行结果会被丢弃。

Python 默认复用同一规则文件、脚本条目、源码、解释器和执行阶段的进程。每次执行都会重新加载脚本源码，导入的模块可能保留状态。进程空闲 120 秒或累计调用 256 次后回收。隐私模式下每次都启动新进程。

在规则行末追加以下属性即可调整该行脚本的行为。

| 行属性 | 用途 |
| --- | --- |
| `lineProps://noPythonReuse` | 每次启动新的 Python 进程，适用于需要隔离模块状态的脚本。 |
| `lineProps://passOnScriptError` | 脚本超时或抛出异常时记录错误，保留进入该脚本前的报文并继续后续规则。Python 主动返回 `None` 或报文校验失败仍会中断。 |

默认情况下脚本失败会中断请求。只在允许放行原始内容的调试规则上使用 `passOnScriptError`，涉及脱敏或访问控制的规则应保持默认行为。

MCP 的 `minimal` 和 `all` 范围都支持用 `rules_list` 读取工作区，用 `rule_workspace_create` 一次保存新规则和它引用的脚本。在 `file` 中填写规则名称和文本，在 `values` 中填写各脚本的名称、语言和代码。新规则默认停用。要在保存时启用，请将 `file.enabled` 设为 `true`。

替换已有内容需要 `all` 范围。先用 `rules_list` 读取原始快照，再提交修改后的完整列表，保留未改动的条目。调用 `rule_files_set` 时，将原始的 `files`、`enabled` 和 `disabledKinds` 组成对象传入 `expected`。调用 `rule_values_set` 时，将原始 `values` 数组传入 `expected`。

JavaScript 脚本中的文本正文使用 `body`，二进制正文使用 Base64 编码的 `bodyBase64`。切换正文类型时，先删除原字段。模板库的「AES 加密」和「AES 解密」使用 Recho 内置的 AES-CBC 和 PKCS#7。

按 `Ctrl+S` 或 `Cmd+S` 保存当前项。双击规则或脚本名称固定预览标签。点击复选框或聚焦规则行后按空格切换启停。项目勾选后会执行其中已匹配的重写和脚本动作。
