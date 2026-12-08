# 脚本规则

在「脚本」子标签新建 Python 或 JavaScript 脚本并保存，再到「规则」子标签填写匹配条件和执行动作。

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

按 `Ctrl+S` 或 `Cmd+S` 保存当前项。双击规则可保存并启用，双击脚本可保存代码。在顶部开启「启用脚本」后，已启用的规则才会执行。
