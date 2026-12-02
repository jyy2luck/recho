---
description: "实时抓包与批量保存实施任务"
---

# Tasks: 实时抓包与批量保存

**Input** [spec.md](spec.md)、[plan.md](plan.md)、[data-model.md](data-model.md)、[行为约定](contracts/capture.md)

## Phase 1: Setup

- [x] T001 确认当前抓包写入、详情读取和正常退出调用路径，记录在 `specs/003-capture-persistence/plan.md`。

## Phase 2: Foundational

- [x] T002 在 `engine/src/storage.rs` 和 `engine/src/desktop_history.rs` 保持实时、待保存和历史记录使用同一标识，并允许读取旧正文。见 [data-model.md](data-model.md) 的 `Capture.id` 和 `Capture.body`。

## Phase 3: User Story 1 - 立即查看实时抓包

**Independent Test** 在代理仍有流量时点击刚完成的小响应，确认首帧显示正文，且其他请求的更新不清除当前详情。

- [x] T003 [US1] 在 `engine/src/storage.rs` 和 `engine/src/native.rs` 提供字节上限内的即时详情，保留已有预览及历史回读。见 [data-model.md](data-model.md) 的 `Capture.body`。
- [x] T004 [US1] 在 `desktop/src/worker.rs`、`desktop/src/main.rs` 与 `desktop/src/workbench.rs` 直接展示即时详情，限定刷新范围并区分加载状态。见 [data-model.md](data-model.md) 的 `Detail.selection`。
- [x] T005 [US1] 在 `desktop/src/worker.rs` 和 `desktop/src/capture_spaces.rs` 合并详情和筛选更新。新抓包按现有条件增量匹配，保留常规控制命令容量，并区分队列已满和引擎已停止。

## Phase 4: User Story 2 - 在高流量时继续抓包和保存

**Independent Test** 触发后台写入且延迟存储，确认代理继续转发、详情继续可读、记录可归档并在历史中打开。

- [x] T006 [US2] 在 `engine/src/capture_persistence.rs`、`engine/src/storage.rs`、`engine/src/desktop_history.rs` 和 `engine/src/server.rs` 积累最新记录状态并按字节或条数触发后台事务，限制积压和正文容量。见 [data-model.md](data-model.md) 的 `PendingCapture.snapshot`、`PendingCapture.byteSize`、`Capture.body` 和 `Capture.incognito`。
- [x] T007 [US2] 在 `engine/src/desktop_history.rs` 和 `engine/src/native.rs` 确保手动归档等待相关记录保存，保留既有历史查询，并协调旧写入和删除。见 [data-model.md](data-model.md) 的 `Capture.archived` 和 `PendingCapture.snapshot`。

## Phase 5: User Story 3 - 正常退出时保存余下记录

**Independent Test** 低于批次水位时模拟保存失败和成功的正常退出，验证原有窗口和重开后的历史。

- [x] T008 [US3] 在 `engine/src/server.rs` 和 `engine/src/native.rs` 停止接收新抓包并封存已接收信息，等待最终保存。
- [x] T009 [US3] 在 `desktop/src/worker.rs` 和 `desktop/src/main.rs` 等待最终保存结果。失败时保持窗口并允许再次尝试。

## Final Phase: Verification

- [x] T010 使用 `specs/003-capture-persistence/quickstart.md` 运行引擎和桌面回归验证，记录尚未执行的实机场景。

## Dependencies & Execution Order

T001、T002 提供基础。T003 与 T006 的存储接口约定后，桌面详情和后台写入可以并行推进。T007 和 T008 依赖提交机制，T009 依赖退出接口。T010 在全部接口接通后执行。

首个可验证增量是实时查看。完整交付包含流量积压处理、显式归档和主动关闭保存。
