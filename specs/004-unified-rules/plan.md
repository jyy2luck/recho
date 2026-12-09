# Implementation Plan — 统一规则编辑器

复用 Rust 规则引擎和桌面 WebView 的文本编辑器、草稿、文件夹、诊断和 Values 存储。按 [Recho 设计语言](../../docs/design-language.md) 继承工作台排版。

1. 把旧脚本文档迁入可混写的规则文件工作区，编译时复用请求与响应阶段以及原有脚本绑定。保存和导入以真实启用状态更新。
2. 在现有规则解析器与 HTTP 代理管线中添加本机文件、裸域名目标和分阶段延迟。保留 host 路由和直接响应的现有选择顺序。
3. 将桌面规则入口合并成 Rules 和 Values。将片段插入、选值菜单、语法高亮及补全接到已有文本输入和草稿流程。
4. Values 用原有类型存储，普通内容编辑器复用保真 JSON 格式化，语法错误使用明确的行列定位。
5. 验证升级、启动、规则命中、快捷菜单、补全与 Values 的保存和格式化。

[研究记录](research.md) · [数据模型](data-model.md) · [操作约定](contracts/rules.md) · [验收](quickstart.md) · [任务](tasks.md)
