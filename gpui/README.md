# Recho 原生工作台

GPUI Kit 1.1 提供组件和资源，GPUI Fast 负责渲染。原生程序通过 `recho_desktop` 的 `native-ui` 功能调用桌面服务。原版 `recho` 继续使用默认的 `webview` 功能。两个程序使用各自的 Cargo 工作区和锁文件。

## Windows 上试用

已构建的程序在 `app/build/native/debug/recho.exe`。从仓库根目录执行下列命令。隔离会话使用临时目录和本机回环端口，关闭即清除该目录。隔离流量由对照采集器在本机产生。两个版本同名，从仓库根目录构建时请使用下方独立输出目录，防止覆盖原版。

```powershell
./app/build/native/debug/recho.exe --isolated
```

省略 `--isolated` 会按原版的方式读取用户目录和代理设置，可能按已保存的偏好接管系统代理。可设置绝对路径 `RECHO_DATA_DIR` 和 `RECHO_PROXY_PORT`。切勿让两个进程同时写同一份数据。需要保留试用数据时，请给 GPUI 版使用独立的长期目录。MCP 仍可通过 `--mcp` 运行。

## 构建及测试

使用 Rust 1.100.1。在这台 Windows 机器上，独立工具链已安装至 `app/build/gpui-rust`，可以在当前 PowerShell 会话中设置 `$env:RUSTUP_HOME = Join-Path (Resolve-Path app/build) 'gpui-rust'`。其他机器使用已安装的对应工具链即可。

```sh
cargo +1.100.1 build --locked --manifest-path gpui/Cargo.toml --target-dir app/build/native
cargo +1.100.1 test --locked --manifest-path gpui/Cargo.toml --target-dir app/build/native
```

## 复现双版本对照

在 Windows x64 桌面上从仓库根目录运行。原版采集脚本使用 Node 22 和待测应用自己的临时 WebView2 调试端口。GPUI 采集器需启用 `parity` 并显式传入 `--compare`。它会启动隔离引擎、切换页面、构造测试草稿、派发鼠标事件和保存原生渲染结果。

```sh
cargo build --locked -p recho
node gpui/tests/legacy/capture.mjs
cargo +1.100.1 run --locked --manifest-path gpui/Cargo.toml --target-dir app/build/native --features parity -- --compare
node gpui/tests/compare.mjs
```

打开 `app/build/parity/index.html` 查看 105 组图片与逐项验收记录。左右方向键切换，可切为上下排列，点击图片查看原尺寸。截图是本机测试产物，未纳入 Git。请结合[对照记录](../specs/005-gpui-fast/comparison.md)理解验证范围。
