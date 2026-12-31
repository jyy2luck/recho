# Recho MCP 工具声明规范

HTTP 和 stdio 共用 [工具清单与分发](../engine/src/mcp.rs)。修改工具时以实际的 `tools/list` 和 `tools/call` 为准。声明遵循 [MCP Tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)。

## 新增或调整工具

1. **命名**。新工具用小写蛇形命名，优先采用「对象、子对象、动作」顺序，如 `collection_folder_create`。保留已发布的名称和参数。说明第一句写清适用场景、读写对象和作用范围。容易混淆的操作注明区别，尤其是实时、历史、测试会话、保存与发送。
2. **发现**。初始化说明只写全局约束。具体的选择条件放在相关工具上，跨工具步骤放进 Skill。检查每个可用范围内是否能找到必要的上游 ID。新增查询只暴露任务需要的字段。
3. **输入**。用 `schema` 限制顶层字段。对象列出属性，数组声明 `items`，字典声明值类型。注明单位、默认值、分页、枚举和字段来源。条件必填或互斥同时写入 Schema 和参数说明，以便只展示部分 Schema 的客户端理解。服务端仍须在产生副作用前校验。
4. **结果**。稳定的对象结果在 [output.rs](../engine/src/mcp/output.rs) 声明 `outputSchema`，返回 `structuredContent` 和等价的 JSON 文本。保留旧工具的数组及混合返回形式。标明分页终止条件、截断、缺失与部分结果。区分无匹配、未完成和无法读取。
5. **风险**。用 `declaration` 声明只读、破坏性、幂等性和外部交互。只要某种输入可覆盖、删除或中断现有数据或流量，就按可能破坏处理。清除、替换、发送等操作明确作用对象和授权要求。注解只能提示客户端，令牌与范围检查由服务端执行。
6. **错误**。未知工具、无权调用和错误的请求结构返回 JSON-RPC 错误。工具输入或执行错误返回 `isError` 和可操作的说明，避免回显密钥或完整报文。遇到快照冲突时重新读取，禁止盲目覆盖。

## 字段交接

| 上游结果 | 下游参数 |
| --- | --- |
| `test_sessions_list.sessions[].id` | 查询用 `captureSessionId`，AI 分析和规则预览用 `sessionId`，对比用 `leftSessionId` 和 `rightSessionId` |
| 指定会话内的 `records[].id` | `recordId` 或对应侧的 `leftRecordId`、`rightRecordId` |
| `capture_live_status.sessionCursor` | `capture_live_filter.after`，后续页使用最新游标 |
| `collection_paths.paths[]` | `collectionId` 或 `parent`，子目录全路径也可作为 `collection_folder_get.id` |
| 分类配置的原值 | 同一分类更新的 `expected`，键集合应与 `settings` 完全一致 |

## 验收

用临时数据验证成功、失败、范围隔离和字段交接。覆盖 `minimal`、`all` 和只读 `test-sessions`。依赖客户端展示的行为还需核对实际工具清单。变更用法时同步场景指南和 Skill。

```sh
cargo test --locked -p recho-engine --lib mcp::
cargo build --locked -p recho-engine
node --test --test-name-pattern="MCP " engine/extensions.test.mjs
```
