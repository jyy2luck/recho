# 重写规则速查

打开「规则」。**Rules** 用来写匹配条件和动作，**Values** 用来保存可复用的正文、配置和脚本。每个文档可以写多行，`#` 开头的行是注释。勾选规则列表里的项目即可启用。

每行以域名或 URL 开头，后面跟一个或多个动作。域名可以带路径，`*` 匹配所有域名。`includeFilter://m:POST` 只匹配 POST，`excludeFilter://m:POST` 排除 POST。

```text
api.test/items reqBody://{request.json} includeFilter://m:POST
api.test/items resBody://{response.json}
```

`{request.json}` 引用 Values 根目录里的同名条目。用 `{A.a}` 引用 A 文件夹里的 `a`，用 `{B.a}` 引用 B 文件夹里的同名条目。嵌套文件夹可写成 `{A.测试.a}`。简单内容可以直接写成 `(hello)`。

当根目录同时有名为 `A.a` 的 Value 时，`{A.a}` 优先引用根目录条目。用 `{/A/a}` 可明确引用 A 文件夹里的 `a`。

编辑器顶部的快捷按钮插入可组合的语法片段。点击「条件过滤」或「直接返回」，选择过滤条件或状态码即可插入。按 Tab 移到下一个占位符，Esc 结束。键入语法前缀或动作后的 `{` 可打开补全菜单，输入文件夹前缀（如 `{A.`）会筛选该目录中的候选。用方向键选择，按回车或 Tab 确认。

请求前与响应后的脚本动作可以写在同一行。 [脚本规则](script-rules.md)

## 五类常用写法

| 类型 | 示例 | 效果 |
| --- | --- | --- |
| 替换请求 | `api.test/items reqBody://{request.json}` | 将发送到上游的请求正文换成指定内容 |
| 替换响应 | `api.test/items resBody://{response.json}` | 将上游响应的正文换成指定内容 |
| 重定向 URL | `api.test/items http://127.0.0.1:18771/items` | 代理直接转发到目标 URL，客户端在同一次请求中收到结果 |
| 修改请求 | `api.test/items reqHeaders://x-debug=1 urlParams://mode=test` | 给请求设置指定请求头和查询参数 |
| 修改响应 | `api.test/items resHeaders://x-debug=1 replaceStatus://201` | 给上游响应设置指定响应头和状态码 |

将域名或路径指到指定 IP，写成 `127.0.0.1:18771 api.test/items` 或 `api.test/items host://127.0.0.1:18771`。这种写法保留原 URL 和 Host。目标端口可省略，省略时使用请求端口。直接填写目标 URL 时，末尾 `/*` 会附上原请求路径和查询参数，例如 `api.test http://127.0.0.1:18771/test/*`。

同一个 IP 可以匹配多个域名，例如 `127.0.0.1 a.example.test b.example.test`。直接填写目标域名 `api.test staging.test` 时，代理使用目标域名并沿用请求的协议、路径和查询参数。

`file://{response.json}` 和 `statusCode://404` 可以由代理直接返回响应。`replaceStatus://404` 则修改上游实际返回的状态码。`method://PATCH` 可以改写转发给上游的请求方法。

命中 `api.test/items D:\mock_data\response.json` 或 `api.test/items file://D:\mock_data\response.json` 时，代理读取本机文件并直接返回。带空格的绝对路径可用双引号。找不到文件时返回 404。

`api.test/items includeFilter://m:POST resBody://{response.json} statusCode://400` 只对 POST 直接返回 400 和指定正文。用 `reqDelay://1000` 延迟发送请求，用 `resDelay://2000` 延迟发回响应，单位为毫秒。

## 修改正文、头部和参数

- `reqReplace://old=new` 与 `resReplace://old=new` 替换 UTF-8 正文中的文字。可在 Values 中存放 JSON 对象，例如 `{"old":"new","/[0-9]+/g":"number"}`。正则支持 `g`、`i`、`m`、`s`。
- `reqMerge://{request-patch.json}` 与 `resMerge://{response-patch.json}` 合并 JSON 对象字段。对 `application/x-www-form-urlencoded` 正文按参数名更新，也可直接写 `key=value`。
- `reqHeaders` 和 `resHeaders` 接受 `key=value`、JSON 对象或每行一个 `Header: Value`。JSON 对象中的 `null` 移除对应头部。
- `headerReplace://req.accept:html=plain` 替换请求头值中的一部分，`headerReplace://res.content-type:html=plain` 修改响应头值。`delete://reqHeaders.x-debug|urlParams.tmp` 删除请求头和查询参数，`delete://resHeaders.x-debug` 删除响应头。
- `urlParams://mode=test` 按参数名覆盖 `mode`，并保留其它参数。要追加同名参数，使用 `reqEdits://{query-append.json}`。在 Values 中写 `[ {"type":"queryAdd","replacement":"mode=extra"} ]`。
- `reqEdits` 和 `resEdits` 接受 Recho 的有序修改列表。类型包括 `body`、`headerAdd`、`headerReplace`、`headerRemove`。请求另外支持 `queryAdd`、`queryReplace`、`queryRemove`。可写 `search`、`replacement`、`regex`、`caseSensitive` 和 `enabled`。

同名头部和查询参数设置发生冲突时，靠前的设置优先。可以用 `lineProps://important` 提升当前规则优先级。

## 本机示例

从「规则」导入示例，启用其中的五个规则文档。示例的上游使用 `127.0.0.1:18771`，目标域名使用 `rewrite.test`。修改示例中的端口即可连接自己的本机回显服务。 [五类规则样例](../engine/fixtures/rewrite-rules.json)

请求断点写作 `example.test breakpoint://request`，响应断点写作 `example.test breakpoint://response`。同一阶段的脚本和断点分别写在两行。关闭断点开关时继续执行脚本。

## 请求条件过滤

在域名前加 `$` 要求路径完全一致，末尾斜杠也要一致。未写查询串时忽略请求参数，写了则完整比较查询串。

| 条件 | 示例 | 命中范围 |
| --- | --- | --- |
| 方法 | `m:POST`、`method=/^P.*/` | 方法名或正则 |
| 请求头 | `reqH:user-agent=Android` | 请求头包含 Android，忽略大小写 |
| 请求头存在性 | `req.token`、`reqH:!token` | 存在、不存在 |
| 请求体 | `b:gameId`、`body:!/debug/i` | 正文包含 gameId、正则不匹配 debug |
| URL | `*/api/*`、`!/debug/i` | 路径通配符、完整 URL 正则取反 |

操作符为 `includeFilter://` 或 `excludeFilter://`。多个包含条件满足任意一个即可，任意排除命中都优先排除。请求头支持 req、reqH、reqHeader、reqHeaders 及 h、header。普通字符串按包含匹配，完全匹配请使用锚定正则并转义特殊字符。正则采用 Rust regex 语法，不支持环视和反向引用。正文匹配会在转发前按请求大小限制读取正文。

以下规则仅对带有 Android 标记的 POST 请求执行展示脚本，缺少 User-Agent 时也会排除。

```text
example.test/api includeFilter://m:POST excludeFilter://reqH:user-agent!=Android afterResScript://{查看明文}
```
