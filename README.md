# Recho

Recho 是面向 Windows 和 macOS 的桌面抓包、流量调试和 API 测试工具。工作台通过系统 WebView 运行，Rust 代理引擎在应用内处理流量。

## 功能

- **抓包与筛选**。多个调试标签独立管理实时记录。支持域名多选、条件筛选和自动高亮，点击域名计数可清空选择。请求和响应正文可按 Raw、JSON、Tree 或 Hex 查看。
- **保存与回看**。开启无痕模式时，新抓包仅保留在内存中。关闭后自动存储新抓包。历史记录可按日期查询，支持 HAR 导入导出、书签和流量对比。
- **API 测试**。可从抓包记录重发请求或复制 cURL。编辑器支持 HTTP、原始 HTTP、WebSocket 和 gRPC，可管理请求草稿、集合、环境变量和 Protobuf 规范。
- **流量调试**。重写支持替换请求、替换响应、重定向 URL、修改请求和修改响应。提供请求与响应断点、脚本编辑及实时控制台，也可用镜像、L4 和 L7 网关、访问控制、上游代理和反向代理控制流量。
- **MCP**。打开「调试工具 → MCP」可查看客户端连接配置并管理访问令牌。

## 开始抓包

1. 启动 Recho，在窗口顶部查看代理地址。首次运行优先使用 `9090`，端口被占用时会选用并保存一个可用端口。
2. 在 Recho 中启用系统代理，或将测试客户端的 HTTP 代理设为该地址和端口。使用手机时，将手机和电脑连到同一局域网，再配置手机的 Wi-Fi 代理。
3. 在调试列表打开一条记录，查看请求、响应和命中的规则。

### HTTPS 解密

本机信任 Recho 的 CA 后，Recho 会按 SSL 配置自动解密 HTTPS。未解密的连接会透传，抓包列表显示闭锁图标。

在 Android 或 iOS 的证书引导中，先扫安装码下载证书，按系统步骤安装并信任。启用 SSL 代理后，Recho 会对符合 SSL 规则的连接尝试解密。未信任 CA 或启用证书固定的应用可能连接失败，可为相应域名配置透传。

## 从源码构建

需要 Rust 1.95 或更新版本以及平台 C/C++ 编译工具。Windows 运行时需要 WebView2 Runtime，macOS 使用系统 WKWebView。

在 macOS 上运行以下命令。

```sh
./scripts/build.sh
open app/build/release/recho.app
```

在 Windows 的 Visual Studio Developer PowerShell 中运行以下命令。

```powershell
./scripts/build.ps1
./app/build/release/recho.exe
```

也可用 `cargo run --locked -p recho` 启动调试版。构建产物位于 `app/build/`。

默认数据目录在 Windows 上是 `%LOCALAPPDATA%\recho`，在 macOS 上是 `~/Library/Application Support/recho`。可用 `RECHO_DATA_DIR` 指定其他绝对路径，例如此前的 `recho-webview` 工作区。`RECHO_PROXY_PORT` 可指定端口，设置为 `0` 时由系统分配。

## API 请求变量

在请求编辑器点「请求变量」查看来源、缺失项和内置变量。集合请求中的 `{{name}}` 优先读取当前环境，再读取全局环境。设备标识可配置为固定值，登录凭证应由认证流程提供。

URL、请求头和正文可使用 `{{$uuid}}` 或 `{{$guid}}` 生成 UUID v4。每次引用独立生成，包括生成 cURL 时。同一请求内需要复用同一值时，请使用普通变量。时间变量使用 UTC，`{{$timestamp}}` 为毫秒，`{{$timestampInSeconds}}` 为秒，另有 `{{$timestampISO}}`、`{{$date}}` 和 `{{$datetime}}`。测试数据可用 `{{$randomInt}}`（0–999）、`{{$randomBoolean}}` 和 `{{$randomEmail}}`。

MCP 的 `http_request` 通过 `variables` 传入单次调用的字符串变量，不会写入环境。请求变量面板仅显示最近一次传入的变量名。MCP 创建或更新集合请求后，检查 `variablesReady`、`variables.missing` 和 `variables.unknown`。变量齐全仅表示引用可解析，凭证是否有效仍取决于服务端。

## 验证

macOS 运行 `./scripts/check.sh`，Windows 运行 `./scripts/check.ps1`。完整检查还需要 Node.js、Python 3 和 OpenSSL。

## 许可证

Recho 的原创代码和文档采用 MIT 或 Apache-2.0 双许可。你可以任选其一，按所选条款商用、修改和再分发。[MIT](LICENSE-MIT) · [Apache-2.0](LICENSE-APACHE)

Recho 名称和应用图标适用独立的品牌条款。发布修改版时须更换产品名称和图标，可以用文字注明基于 Recho。[品牌条款](LICENSE-BRAND)

第三方依赖和随附字体沿用各自的许可证。[NOTICE](NOTICE) · [字体来源](desktop/assets/fonts/SOURCES.md)
