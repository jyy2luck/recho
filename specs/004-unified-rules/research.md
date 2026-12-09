# Research — 统一规则编辑器

- 裸域名使用原请求的协议，裸 IP 目标继续使用 host 路由。Whistle 把前者称作协议继承。 [inherit](https://wproxy.org/docs/rules/inherit) · [host](https://wproxy.org/docs/rules/host)
- 本地文件响应复用直接响应通路，在请求命中时读取。Whistle 的 `file` 缺文件返回 404。 [file](https://wproxy.org/docs/rules/file) · [xfile](https://wproxy.org/docs/rules/xfile)
- 脚本继续使用花括号引用。普通文本和脚本按动作和 Value 类型匹配。阶段与回调沿用 Recho 的实现。 [Recho 脚本说明](../../docs/script-rules.md)
- 采用完整目标 URL 生成代理转发片段。Whistle 的 `redirect://` 动作执行 HTTP 302。 [redirect](https://wproxy.org/docs/rules/redirect)
- 请求与响应延迟用毫秒作为单位，分别在对应的 HTTP 阶段等待。 [reqDelay](https://wproxy.org/docs/rules/reqDelay) · [resDelay](https://wproxy.org/docs/rules/resDelay)
