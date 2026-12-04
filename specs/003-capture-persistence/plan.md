# Implementation Plan: 实时抓包与归档

**Branch** `feat/capture-write-batching` · **Date** 2026-12-04 · **Spec** [spec.md](spec.md)

## Summary

桌面实时抓包优先使用内存。显式归档、自动模式的后台批次和超限归档复用同一 SQLite 写入路径。按 ID 保存的快照与实时列表独立。清空和关闭标签清理实时状态，退出只等待符合自动保存条件的记录。

## Technical Context

- Rust 2024，桌面最低 1.95，核心最低 1.85。复用 Tokio、rusqlite 和 eframe。
- 同一记录使用一个捕获 ID。显式归档批次使用事务写入快照，历史已有该 ID 时去重。旧历史及 HAR 导入沿用兼容读取路径。
- 设置保存模式、实时列表上限和自动归档间隔。引擎在捕获开始时确定写入资格，并按标签维护实时 ID、在途状态和延迟。超限时，手动和无痕记录固定等待 10 秒，自动记录使用设置值。抓包期间的自动归档使用 5 秒批次窗口及 1 MiB、128 条水位。
- 超限处理从已完成记录中按捕获顺序选择最早的记录。手动和无痕记录只释放内存，自动记录在提交或确认历史已有快照后移出。写入失败保留自动记录，晚到事件受删除状态约束。
- 背景写入、历史保留维护和近期详情缓存独立于代理转发。测试使用隔离目录和本地 HTTP 流量，覆盖设置、重启、超限时序、失败重试与混合模式。

## Constitution Check

项目章程仍使用模板。设计沿用既有桌面引擎、历史结构和设置入口。复核覆盖持久化资格、旧历史兼容、写入失败和测试边界。

## Project Structure

- `engine/src/settings.rs` 管理保存模式、上限和延迟，负责加载默认值和校验设置。
- `engine/src/storage.rs`、`engine/src/capture_persistence.rs` 与 `engine/src/desktop_history.rs` 管理实时状态、批次事务、超限处理、历史和旧数据读取。
- `engine/src/server.rs` 与 `engine/src/native.rs` 接通引擎生命周期、维护循环和桌面调用。
- `desktop/src/capture_spaces.rs`、`desktop/src/worker.rs`、`desktop/src/workbench.rs` 和 `desktop/src/native_menu.rs` 接通模式、归档、清空与状态反馈。
- [可观察行为](contracts/capture.md)、[数据模型](data-model.md)、[决策](research.md)和[验证指南](quickstart.md)记录各层边界。
