# Data Model — 统一规则编辑器

| 实体 | 字段与约束 |
| --- | --- |
| Rule Document | 文件夹、名称、文本、启用状态、排序和脚本引用绑定。每份文档可组合多类动作。旧文档按原实际启用状态迁移。 |
| Value | 稳定 ID、文件夹、名称、正文和类型。类型为 TXT、JSON、Python 或 JavaScript，普通内容和脚本在同一列表。 |
| Local File Action | 命中的规则行、绝对文件路径和读取结果。文件内容在请求命中后读取。 |
| Shortcut Option | 插入片段与当前选项。方法默认 GET，直接返回状态码默认 403。 |
