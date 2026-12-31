# Recho 已知问题

## 001 · Tree 和 DataTable 滚动时不显示滚动条

**状态**　等待上游正式版（2026-12-31 记录）

**复现**　在 Windows 上使用 Recho 的 Release 构建，GPUI Kit 版本为 1.2.0。让列表内容超出可视区域，将指针放在内容区中间，使用鼠标滚轮上下滚动。

| 测试区域 | 实测表现 |
| --- | --- |
| 抓包请求列表（`DataTable`） | 行正常滚动，右侧滑块未出现 |
| 书签目录（`Tree`，95 条书签） | 目录正常滚动，右侧滑块未出现 |
| 工作区域名列表（普通滚动容器） | 滑块随滚动出现，停止约 2 秒后开始淡出 |

**上游进展**　部分控件在事件捕获阶段处理滚动并停止传播，滚动条在冒泡阶段收不到显示信号。GPUI Kit 已于 2026-12-29 合并 [修复 PR #5287](https://github.com/longbridge/gpui-kit/pull/5287)，关闭了 [Issue #5286](https://github.com/longbridge/gpui-kit/issues/5286)。Recho [当前锁定的 1.2.0](../Cargo.lock) 未包含该修复。

**处理决定**　保留[设计标准](design-system/README.md#滚动条强制)规定的原生 `ScrollbarMode::Scrolling`。暂不改为常驻显示，也不引入本地补丁。

### 升级后验收

- [ ] 确认 [GPUI Kit 正式版](https://github.com/longbridge/gpui-kit/releases)包含 #5287，升级后核对 `Cargo.lock` 中实际使用的 `gpui-base` 版本。
- [ ] 在 Windows 上复测抓包表格纵向和横向滚动、书签目录纵向滚动。内容移动时对应滑块出现，停止后自动淡出。
- [ ] 复测工作区域名列表，确认原有显隐行为不变。内容未溢出时滚动条保持隐藏。
- [ ] 在 macOS 上用触控板复测，记录通过验证的版本和日期后关闭本条问题。
