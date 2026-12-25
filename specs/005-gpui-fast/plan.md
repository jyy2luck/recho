# Implementation Plan — recho 原生工作台

**分支** `refactor/gpui-fast` · **基准** `4202605` · **本轮已核对代码** `e3e196d`

[需求与完成条件](spec.md) · [任务清单](tasks.md) · [对照记录](comparison.md) · [构建说明](../../gpui/README.md)

## 接手顺序

1. 在仓库根目录查看 `git status -sb` 和 `git log -5 --oneline`，保留未提交的工作。阅读 [设计标准](../../docs/design-system/README.md) 和上面的任务清单。
2. 优先处理 T089、T090 和 T017–T026。分栏后的焦点和事件归属会影响菜单命中、文档保存和脚本日志。验证时同时保留两份内容不同的草稿。
3. 从 [逐项记录](../../gpui/tests/review.json) 找到目标键。打开本机 `app/build/parity/index.html#rule_context`，将片段名换成目标键即可定位场景。没有本机截图时按下文复现。
4. 在原版找到创建控件、事件处理和可用性判断的源码，运行相同操作，记下触发前后的选区、焦点、内容及持久化结果。若截图和源码均未覆盖某种状态，新增场景再修复。
5. 完成后按下文更新测试与文档，把尚未验证的范围写回清单。下一轮以仓库中的证据为准。

## 技术边界与源码位置

原版和 GPUI 分别使用根工作区及 [gpui/Cargo.toml](../../gpui/Cargo.toml) 的独立锁文件。原版保留默认 WebView，原生程序通过 `native-ui` 复用桌面服务和 Rust 引擎，GPUI Kit 1.1 提供控件与资源，GPUI Fast 负责布局及渲染。每个进程使用一个引擎。保留现有数据格式、配置、命令校验、文件对话框及关闭时的恢复流程。共用交互有变化时同步维护设计标准。

下表原版文件相对 `desktop/src/webview/`，原生文件相对 `gpui/src/`。

| 场景 | 原版入口 | 原生入口 | 核对重点 |
|---|---|---|---|
| US1 工作台 | `shell.js` | `main.rs`、`chrome.rs` | 左右栏选中项、标签顺序、焦点、菜单与快捷键 |
| US2 抓包与历史 | `captures.js`、`captures.html` | `capture.rs`、`capture/`、`traffic.rs`、`inspector.rs`、`library.rs` | 记录身份、正文分页、历史与实时切换 |
| US3 请求与集合 | `records.js`、`collections.js`、`workspaces.js` | `api.rs`、`api/editor.rs`、`api/fields.rs`、`api/proto.rs`、`api/catalog.rs`、`api/overview.rs` | 每份请求独立输入，弹窗读写与在途请求隔离 |
| US4 规则及脚本 | `rule_tree.js`、`rules.js`、`rule_values.js` | `rules.rs`、`rules/tree.rs`、`rules/editor.rs`、`rules/completion.rs`、`rules/debug.rs` | 文档身份、预览、版本、引用、冲突与日志 |
| US5 设置与工具 | `shell.js`、`workspaces.js` | `settings.rs`、`settings/`、`rules/network.rs` | 状态反馈、授权、网络表单、工具输入输出 |
| US6 菜单 | 各模块的 `contextmenu`、菜单键和行尾按钮 | `chrome.rs`、`api/menus.rs`、`capture/`、`rules/tree.rs` | 同一目标与选区、禁用条件、子菜单、取消后的焦点 |

## 迁移顺序和依赖

1. **保留基线**。使用独立数据目录、端口和输出目录，两版都生成名为 recho 的程序。原生测试构建和发布入口分开，切勿让两端同时写同一份用户数据。
2. **工作台与菜单**。先复查共用控件、拖动及键盘焦点，再对照每个调用点。修改共享控件后重测抓包、集合与规则三处，覆盖窄栏、禁用和多选。
3. **内容与编辑器**。依次检查抓包详情、集合及环境、请求记录与协议、规则与脚本。用本地服务、隔离工作区和两份文档测异步回包、取消、冲突和重启。T102–T104 已覆盖拖至右侧、取消和拖回空白处，继续验证中间插入和滚动边界。
4. **配置与工具**。对照弹窗、右键、输入、输出与错误。涉及系统信任、真实代理、更新安装等操作使用专用隔离环境。无可用环境时保留未验证记录。
5. **全量复测**。在两平台分别按 [完成条件](spec.md#success-criteria) 记录结果。保持原版可以运行，原生更新通道及安装包兼容性验证前不得用原版安装器覆盖原生程序。

## Windows x64 复现

编译和运行两个版本的 recho 都不需要 Node.js。原版使用默认 Rust 工具链构建，GPUI 版使用 Rust 1.100.1。

双版本自动化验收中，只有采集原版截图和生成 HTML 对照页这两步使用 Node.js 22。GPUI 版由 Rust 程序自行截图。以下命令从仓库根目录执行，结束时恢复原先的工具链环境。

```powershell
cargo build --locked -p recho
if ($LASTEXITCODE) { throw '原版构建失败' }
node gpui/tests/legacy/capture.mjs
if ($LASTEXITCODE) { throw '原版采集失败' }

$previousRustup = $env:RUSTUP_HOME
try {
    $localToolchain = Join-Path (Resolve-Path app/build) 'gpui-rust'
    if (Test-Path -LiteralPath $localToolchain) { $env:RUSTUP_HOME = $localToolchain }
    $nativeArgs = @('--locked', '--manifest-path', 'gpui/Cargo.toml', '--target-dir', 'app/build/native')
    cargo +1.100.1 test @nativeArgs
    if ($LASTEXITCODE) { throw '原生测试失败' }
    cargo +1.100.1 run @nativeArgs --features parity -- --compare
    if ($LASTEXITCODE) { throw '原生采集失败' }
    node gpui/tests/compare.mjs
    if ($LASTEXITCODE) { throw '对照页生成失败' }
    cargo +1.100.1 build @nativeArgs
    if ($LASTEXITCODE) { throw '普通版构建失败' }
} finally {
    $env:RUSTUP_HOME = $previousRustup
}
```

原版程序位于 `app/build/debug/recho.exe`，原生普通版位于 `app/build/native/debug/recho.exe`。手动核对原生版时使用 `--isolated`。截图写入 `app/build/parity/legacy/` 和 `app/build/parity/native/`。两次采集都结束后再生成对照页，避免混用旧截图和仍在写入的 PNG。

## 证据与更新规则

- [原版采集](../../gpui/tests/legacy/capture.mjs) 与 [原生采集](../../gpui/src/parity.rs) 使用同一场景键。尽量从实际按钮、菜单或键盘触发操作，断言输出与状态。直接注入的测试数据和未执行的副作用写入验收范围。
- [对照页生成器](../../gpui/tests/compare.mjs) 控制分组、场景名和数量校验。[review.json](../../gpui/tests/review.json) 保存每项的改动、剩余问题和状态。无第三个字段时显示“仍有差异”。新增场景时同步更新两端采集、生成器、任务和对照记录。
- 区分已验证的单项动作、视觉差异及完整工作流。只有经过两端复测的具体动作可以勾选。遇到回归时重新打开对应任务。更新 [comparison.md](comparison.md) 的日期、平台、实测数和未覆盖项，并在本机重新生成 HTML。
- 本机 Spec Kit 通过 `.specify/feature.json` 选择特性目录。该文件不入库。新工作区可在运行检查脚本前设置 `$env:SPECIFY_FEATURE_DIRECTORY = 'specs/005-gpui-fast'`。
