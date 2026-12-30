# Implementation Plan — recho 原生工作台

**分支** `refactor/gpui` · **基准** `4202605` · **历史对照代码** `a1163b9`

[需求与完成条件](spec.md) · [任务清单](tasks.md) · [对照记录](comparison.md) · [构建说明](../../README.md)

## 桌面入口与源码位置

根目录的 Cargo 工作区包含 `desktop` 和 `engine`。唯一桌面程序 `recho` 从 `desktop/src/main.rs` 启动，使用 `services/` 中的命令校验、桌面会话、更新及本地存储。下表路径相对 `desktop/src/`。

| 场景 | 原生入口 | 核对重点 |
|---|---|---|
| US1 工作台 | `main.rs`、`chrome.rs` | 左右栏选中项、标签顺序、焦点、菜单与快捷键 |
| US2 抓包与历史 | `capture.rs`、`capture/`、`traffic.rs`、`inspector.rs`、`library.rs` | 记录身份、正文分页、历史与实时切换 |
| US3 请求与集合 | `api.rs`、`api/editor.rs`、`api/fields.rs`、`api/proto.rs`、`api/catalog.rs`、`api/overview.rs` | 每份请求独立输入，弹窗读写与在途请求隔离 |
| US4 规则及脚本 | `rules.rs`、`rules/tree.rs`、`rules/editor.rs`、`rules/completion.rs`、`rules/debug.rs` | 文档身份、预览、版本、引用、冲突与日志 |
| US5 设置与工具 | `settings.rs`、`settings/`、`rules/network.rs` | 状态反馈、授权、网络表单、工具输入输出 |
| US6 菜单 | `chrome.rs`、`api/menus.rs`、`capture/`、`rules/tree.rs` | 同一目标与选区、禁用条件、子菜单、取消后的焦点 |

## 构建与复测

使用 Rust 1.100 或更高版本。在仓库根目录运行以下命令。

```sh
cargo build --locked -p recho
cargo test --workspace --locked
cargo run --locked -p recho -- --isolated
```

正式构建沿用 Windows 的 `scripts/build.ps1` 和 macOS 的 `scripts/build.sh`。发布命名、安装位置和更新清单遵循 [发布说明](../../docs/releases.md)。Windows 验证 ZIP 内的可执行文件和抓包引擎，macOS 验证通用包和更新流程。

历史基线和 [逐项记录](review.json) 用于复查旧版行为。原生截图使用独立数据目录，避免同时写入用户工作区。

### 本地自测

日常检查覆盖实时抓包、规则新增与编辑、脚本注入和 MCP 控制。工具箱仅在全量检查中运行。持续集成使用全量脚本。

| 入口 | 默认核心检查 | 全量检查 |
|---|---|---|
| Windows | `./scripts/check.ps1` | `./scripts/check.ps1 -Full` |
| macOS | `./scripts/check.sh` | `./scripts/check.sh --full` |
| 原生截图 | `cargo run --locked -p recho --features parity -- --compare` | `cargo run --locked -p recho --features parity -- --compare --full` |

截图输出到 `app/build/parity/native`。精简运行保留以前的截图，可按修改时间核对本次输出。

## 交互回归

1. **工作台与菜单**。先复查共用控件、拖动及键盘焦点，再对照每个调用点。修改共享控件后重测抓包、集合与规则三处，覆盖窄栏、禁用和多选。
2. **内容与编辑器**。依次检查抓包详情、集合及环境、请求记录与协议、规则与脚本。用本地服务、隔离工作区和两份文档测异步回包、取消、冲突和重启。T102–T104 已覆盖拖至右侧、取消和拖回空白处，继续验证中间插入和滚动边界。
3. **配置与工具**。对照弹窗、右键、输入、输出与错误。涉及系统信任、真实代理、更新安装等操作使用专用隔离环境。无可用环境时保留未验证记录。
