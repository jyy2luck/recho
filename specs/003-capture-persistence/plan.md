# Implementation Plan: 实时抓包与批量保存

**Branch** `feat/rules-values-workspace` · **Date** 2026-12-02 · **Spec** [spec.md](spec.md)

## Summary

桌面端先发布内存中的抓包状态和正文。后台接收待保存的最新状态，达到数据水位后合并提交。正常退出和手动归档等待写入结果。详情缓存、待保存数据以及写入中的批次都计入相应的内存限制。

## Technical Context

- Rust 2024，桌面最低 1.95，核心最低 1.85。复用 Tokio、rusqlite 和 eframe。
- 独立 SQLite 写入连接将字节预算内的正文与摘要合入后台事务。旧记录及 HAR 导入沿用外部文件读取路径。长流保存可用摘要。
- Windows 为主要交互验证平台，保留共用桌面代码的 macOS 兼容性。
- 验证使用 Rust 回归测试和隔离的本机代理测试。近期缓存详情应绕过磁盘等待。转发和详情读取均独立于后台写入。
- 定期保留策略清理和保存重试不占据转发的关键路径。无痕记录保持在内存中。

## Constitution Check

项目当前章程仍是未实例化的模板。设计复用现有引擎、工作台和归档界面，保留无痕模式与已有历史，并为正常关闭与写入失败设可验证的行为。设计复核通过。

## Project Structure

- `engine/src/storage.rs` 与 `engine/src/desktop_history.rs` 负责内存更新、持久化、归档、查询和兼容读取。
- `engine/src/server.rs` 与 `engine/src/native.rs` 负责引擎生命周期、详情接口和正常关闭前的保存。
- `desktop/src/worker.rs`、`desktop/src/main.rs` 与 `desktop/src/workbench.rs` 负责详情展示、选择隔离和等待保存结果。详情和筛选各保留最新待执行任务，常规控制命令单独排队。
- [可观察行为](contracts/capture.md)、[数据模型](data-model.md)、[决策](research.md)和[验证指南](quickstart.md)记录各层边界。
