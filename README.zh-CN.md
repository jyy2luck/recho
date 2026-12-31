<h1 align="center">Recho</h1>

<p align="center">
  <a href="https://github.com/jyy2luck/recho/actions/workflows/check.yml?query=branch%3Amain+event%3Apush"><img src="https://img.shields.io/github/actions/workflow/status/jyy2luck/recho/check.yml?branch=main&amp;event=push&amp;label=CI&amp;logo=github&amp;logoColor=white" alt="main 分支 CI 状态"></a>
  <a href="#许可证"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green" alt="许可证 MIT 或 Apache-2.0"></a>
  <a href="https://github.com/jyy2luck/recho/releases/latest"><img src="https://img.shields.io/badge/macOS-12%2B-black?logo=apple&amp;logoColor=white" alt="macOS 12 及以上"></a>
  <a href="https://github.com/jyy2luck/recho/releases/latest"><img src="https://img.shields.io/badge/Windows-x64-0078D4" alt="Windows x64"></a>
</p>

<p align="center"><b>轻量的抓包与 API 调试工具，内置 MCP 服务。</b><br>
让编程助手和你一起查请求、写规则、测接口。</p>

<p align="center"><a href="README.md">English</a> · <b>简体中文</b></p>

<p align="center"><a href="docs/recho-user-guide.html"><b>Recho 用户手册</b></a> · 下载 HTML 文件后用浏览器打开，支持中英文切换和离线阅读。</p>

<p align="center"><a href="https://github.com/jyy2luck/recho/releases/latest"><b>下载</b></a> · <a href="#mcp">MCP</a> · <a href="#抓包列表高级筛选">高级筛选</a> · <a href="#规则编辑器">规则编辑器</a> · <a href="#python-与-javascript-脚本">脚本</a> · <a href="#api-调试">API 调试</a> · <a href="#快速上手">快速上手</a></p>

Recho 支持 **Windows 和 macOS**。GPUI 原生界面与 Rust 代理引擎在同一进程内运行。Windows 便携版解压后只有一个 `recho.exe`，双击即可启动。

<p align="center"><b>压缩包 10.82 MiB</b> · <b>单文件 23.71 MiB</b> · <b>约 2,066 次请求/秒</b><br>
<a href="#性能实测">查看 macOS 三小时抓包对比与 Windows 吞吐量实测</a></p>

## MCP

通过内置的模型上下文协议（MCP）服务，**Codex、Claude Code 和 Cursor** 可以直接查询 Recho 的实时抓包和历史记录，定义重写规则，编写 Python 或 JavaScript 脚本，还能发送 HTTP 请求并检查结果。

在状态栏点击「MCP → 配置 MCP 客户端」，选择客户端并按提示完成连接。保持 Recho 运行，先让助手用 `network_query` 校验 `status >= 400`，并设置 `validateOnly=true`。所有工具范围都支持这项检查，返回 `valid=true` 即表示连接成功，过程中不会读取抓包。

在配置窗口打开「MCP 使用指南」，选择场景并点击「复制提示词」。也可在线浏览 [24 个场景提示词](docs/mcp-prompts.zh-CN.md)，或先试试下面的结账示例。`minimal` 允许发送请求和创建规则。只需分析测试会话时，可使用「测试会话（只读）」令牌。

| 想做什么 | 可以直接这样问 |
| --- | --- |
| 定位失败原因 | 找到最近一次返回 `409` 的 `POST /v1/checkout`，对比请求和响应，告诉我哪件商品库存不足，还差几件。 |
| 查找慢接口 | 在这次测试会话中找出调用超过五次、平均耗时超过一秒的接口，给我看看查询条件和抓包记录 ID。 |
| 模拟服务异常 | 为 `api.shop.test/v1/checkout` 建一条规则，只对 POST 请求直接返回 `503`，先别启用。 |
| 编写调试脚本 | 为 `api.shop.test/v1/checkout` 写两个脚本。用 Python 给请求加 `X-Debug` 头，用 JavaScript 给响应加 `X-Recho` 头。把脚本和引用它们的新规则一起保存，先别启用。 |

MCP 工具 `rule_workspace_create` 可以一次保存规则和它引用的脚本。通过该工具创建的规则**默认停用**，审核后再启用。已连接的客户端可以读取敏感流量、发送请求，请只向可信客户端授权。

选定一个常规测试会话后，用 `network_query` 把问题转成可编辑的查询表达式，例如 `duration > 1s AND method = POST`。

用 `compare_test_sessions` 对比两次测试会话，用 `compare_capture_fields` 按字段路径查看两条已定位的请求或响应。

用 `inspect_ai_session` 汇总指定测试会话中的模型流耗时、工具调用关联和 Token 用量。摘要附带抓包 ID 和时间线元数据。

用 `preview_rules` 在指定测试会话的原始报文上离线试算规则草稿，可查看命中、重叠、冲突和跳过的操作。

### 安装可选的 Recho Skill

[Recho Skill](skills/recho/SKILL.md) 帮助助手选择抓包范围、统计慢接口、对比会话并在保存规则前检查影响。它沿用已连接的 MCP 服务和令牌权限。

在「MCP 使用指南」底部选择本机的 Codex、Claude Code 或 Cursor，点击「安装 Recho Skill…」并核对目标路径。确认后 Recho 从应用内安装，不下载文件、不写入令牌，也不会覆盖已有目录。

手动安装时，把 [skills/recho](skills/recho) 整个目录复制到客户端的技能目录下，保留 `references` 和 `agents`。例如 [Codex](https://developers.openai.com/codex/skills/) 使用 `~/.agents/skills/recho/`，[Claude Code](https://code.claude.com/docs/en/skills) 使用 `~/.claude/skills/recho/`，[Cursor](https://cursor.com/docs/context/skills) 可使用 `~/.cursor/skills/recho/`。已有同名技能时请先检查差异。新开对话后，试着问「用 Recho 只观察我下一次提交订单的操作，先告诉我准备好了，别重放请求」。

## 抓包列表高级筛选

同一个结账接口，有时返回 `409`，有时 HTTP 状态码是 `200`，错误却写在响应体里。打开「条件筛选」，用两层条件把两种失败都找出来。

- **外层选「全部满足（AND）」**，URL 包含 `/v1/checkout`，方法为 `POST`。
- **在外层添加「任一满足（OR）」条件组**，状态码为 `409`，或响应体包含 `INSUFFICIENT_STOCK`。

可以跨组拖动条件，用正则表达式匹配请求头、响应头和正文，再保存这组搜索条件供下次复用。想同时观察前后的正常请求，可以用「自动高亮」标出异常记录。

开启无痕模式后，新抓包只保留在内存中。关闭后，后续记录会自动保存到历史。

## 规则编辑器

编辑器沿用 **Whistle** 的规则写法。在 **Rules** 里，每行先写域名或 URL，再写匹配条件和动作。把常用的 JSON、响应正文和脚本存到 **Values**，在动作后输入 `{` 即可补全引用。也可以通过快捷按钮插入片段，按 Tab 跳到下一个参数。

```text
$api.shop.test/v1/checkout includeFilter://m:POST statusCode://503
api.shop.test/v1/stock resDelay://800
```

第一行用 `$` 精确匹配结账路径，只让该路径的 POST 请求直接返回 `503`，第二行让库存接口延迟 800 毫秒返回。还可以把接口转发到本地服务，用 `file://{stock.json}` 返回预先保存的响应，或设断点在转发前手动修改请求。

[重写规则速查](docs/rewrite-rules.md)

## Python 与 JavaScript 脚本

先停用上面的 `503` 规则。在 **Values** 里分别保存两个脚本，再用一行规则让 Python 处理请求、JavaScript 处理响应。

```text
api.shop.test/v1/checkout reqScript://{tagOrder} resScript://{markResult}
```

**Python 请求脚本 `tagOrder`** 在转发前给请求加上调试标记。

```python
def onRequest(context, request):
    request.headers["X-Debug"] = "checkout"
    return request
```

**JavaScript 响应脚本 `markResult`** 在客户端收到响应前加上响应头。

```javascript
response.headers["X-Recho"] = "checkout";
```

只想整理抓包里看到的正文？用 `afterReqScript` 或 `afterResScript` 做展示处理，重发和导出仍保留原始报文。[脚本与控制台说明](docs/script-rules.md)

## API 调试

用过 **Postman** 的开发者可以沿用熟悉的集合、环境变量和脚本。比如，选中返回 `409` 的结账请求，点击「编辑并重发」。原订单要买 3 件，库存只剩 2 件。把数量改为 2，重发到测试服务器，看看订单能否确认。

把请求保存到集合，地址改用 `{{baseUrl}}/v1/checkout`，切换环境就能换服务器。在「响应后」添加 JavaScript 测试，同时检查 HTTP 状态码和订单状态。

```javascript
pm.test("Checkout confirmed", () => {
  assert(pm.response.code === 200);
  assert(pm.response.json().status === "confirmed");
});
```

- 支持导入 Postman 集合、导出 Postman v2.1 JSON。请求前和响应后脚本可以在集合内共用，也能为单条请求单独配置。
- 支持 HTTP、原始 HTTP、WebSocket 消息收发，以及加载 Protobuf 规范后调用 gRPC 方法。
- 可以对比两次抓包、复制 cURL、导入导出 HAR。分享前请移除凭证等敏感信息。

### 在 CI 中运行集合

从「集合运行」导出计划。可用 `--env` 加载环境变量 JSON 对象，例如 `{"baseUrl":"http://127.0.0.1:8080"}`。`--report` 将脱敏后的 JSON 报告保存到文件，省略时输出到标准输出。

Windows 下等待桌面程序退出，并将它的退出码传给 CI。

```powershell
$rechoRun = Start-Process -FilePath '.\recho.exe' -ArgumentList '--run-collection "checkout plan.json" --env "test env.json" --report "report.json"' -Wait -PassThru -ErrorAction Stop
exit $rechoRun.ExitCode
```

macOS 下直接调用应用包中的可执行文件。

```sh
./recho.app/Contents/MacOS/recho --run-collection "checkout plan.json" --env "test env.json" --report "report.json"
```

退出码 `0` 表示通过，`1` 表示有步骤失败，`2` 表示配置校验、文件读取或报告写入等错误。埋点批次在发出的请求体中时，将 `tracking.source` 设为 `request`。

### 从会话对比开始回归

在「调试 → 测试会话」按项目、版本、用例找到两次记录。打开「对比会话」，选 A 为基准、B 为待测版本。可以直接查看规则快照差异。打开某个接口，保存 A 的次数断言，以后再选该会话为 A 时自动复查，包括期望零次的接口。B 仍在记录或有证据缺失时结果为待确认。

选定 B 的请求后，可把状态码、耗时上限或响应 JSON 的字段差异带到「集合运行」。选择目标步骤，或确认从 B 的常规 HTTP 请求新建步骤。点击步骤可编辑断言、提取变量和勾选前置依赖。保存到计划后，导出 JSON 供下次运行。计划可能含凭证，分享前请检查。仅运行报告会脱敏。

### 检查多批埋点

下例放在最后一次查询的步骤里。运行器先等待 1 秒再发出该请求，合并同一数据行中先前 `firstBatch` 步骤和当前步骤的响应数组。每个页面实例必须先有一次展示，再有一次退出，两者的事件时间相差不超过 5 秒。

```json
{
  "tracking": {
    "includeSteps": ["firstBatch"],
    "waitMs": 1000,
    "eventsPointer": "/events",
    "eventNamePointer": "/name",
    "timestampPointer": "/timeMs",
    "rules": [
      {"event": "page_show", "groupBy": "/pageId", "count": 1},
      {"event": "page_exit", "groupBy": "/pageId", "count": 1, "after": "page_show", "windowMs": 5000}
    ]
  }
}
```

`includeSteps` 按执行顺序列出前面的 HTTP 步骤，不可重复。只检查列出的批次和当前批次，合计最多 4096 个事件。每个事件的 `stepIndex` 从 1 开始，`eventIndex` 从 0 开始。顺序按步骤和批内位置判断。`waitMs` 最多 60000，仅延迟当前请求。`windowMs` 使用事件中的非负整数毫秒时间戳，从同组最近的前置事件算起，包含上限。

历史库打开失败时，桌面端使用独立的临时历史库并在状态栏提示。请在退出前导出所需证据。原历史库不会被自动替换。

## 性能实测

### macOS 上连续抓包 3 小时

在同一台 M1 Max（32 GiB）上，Recho 和 Whistle 分别通过本地 HTTP 代理转发了 **64,800 次请求**，每个响应都与请求正文逐字节一致。负载包括 8 KiB 常规请求、20 路并发，以及 1、5、10 MiB 的大包。

本次测试中，Recho 平均内存占用低约 **51%**，累计 CPU 时间少约 **62%**。Whistle 的往返延迟更低，10 MiB 大包的 p95 为 **26.09 ms**，Recho 为 **79.92 ms**。

| 三小时负载 | Recho 0.2.1 | Whistle 客户端 1.6.17 |
| --- | ---: | ---: |
| 平均物理内存占用 | 297.5 MiB | 607.5 MiB |
| 内存采样峰值 | 862.1 MiB | 1,237.2 MiB |
| 平均 CPU（100% 为一个核心） | 2.05% | 5.42% |
| 累计 CPU 时间 | 220.9 秒 | 585.0 秒 |
| 全部请求 p50 / p95 往返延迟 | 14.38 / 32.47 ms | 6.18 / 12.52 ms |

![两款客户端的内存和 CPU 变化曲线，浅蓝色为每小时的大包阶段，灰色为前后各 5 分钟的空闲期](docs/benchmarks/macos/usage.svg)

每 5 秒采集一次客户端及其子进程的资源占用，表格仅统计有负载的 3 小时。Recho 使用隔离模式，抓包历史保存在内存中。Whistle 使用全新配置。两者保留的正文和磁盘缓存量不同。每款客户端各测一轮，结果仅适用于本机 HTTP 回环场景。

[分阶段结果、直连基线与复测方法](docs/benchmarks/macos/) · [原始 CSV](docs/benchmarks/macos/data/)

### Windows x64 吞吐量

在本机 HTTP 回环测试中，Windows x64 正式构建 [`069452f`](https://github.com/jyy2luck/recho/commit/069452f9aa495a981b112e464c5b54c48695298b) 三轮吞吐量的中位数约为 **2,066 次请求/秒**。每次响应都与发送的数据逐字节一致。

<details>
<summary>查看测试条件和三轮结果</summary>

测试机运行 Windows 11 专业版，处理器为 AMD Ryzen 5 9600X。Recho 以隔离模式运行，开启无痕抓包。一个 Python 客户端通过 Recho 向本机回显服务串行发送 HTTP/1.1 POST 请求，请求体和响应体各 1 KiB。预热 100 次后计时三轮，每轮 1,000 次。

| 轮次 | 请求数/秒 | 往返耗时中位数 | 往返耗时 P95 |
| --- | ---: | ---: | ---: |
| 1 | 2,138 | 0.47 ms | 0.56 ms |
| 2 | 1,950 | 0.47 ms | 0.61 ms |
| 3 | 2,066 | 0.46 ms | 0.62 ms |

往返耗时包含同一台机器上的客户端、代理和回显服务。本次未测 HTTPS 解密、历史记录写盘、多客户端并发或外网请求。

</details>

## 快速上手

1. [下载 Recho](https://github.com/jyy2luck/recho/releases/latest)。Windows x64 可选安装包或便携 ZIP，macOS 支持 Apple 芯片和 Intel。已发布版本可能与当前分支有差异。
2. 在「设置 → 连接与代理」中启用系统代理，或把测试客户端的 HTTP 代理设为界面显示的地址。手机抓包时，将手机和电脑连到同一 Wi-Fi，使用电脑的局域网地址。
3. 发起一次请求，在「调试」列表选中记录，查看请求头、响应头，或切换 JSON、Tree、Raw、Hex 视图。

**查看 HTTPS 正文**需要在测试设备上信任 Recho 的 CA，并为目标域名启用 SSL 代理。仅检查已获授权的流量。遇到证书固定的应用，可为相关域名配置透传。

## 许可证

原创代码和文档可任选 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 许可。Recho 名称和图标适用[品牌条款](LICENSE-BRAND)，分发修改版时须更换名称和图标。第三方许可见 [NOTICE](NOTICE)。
