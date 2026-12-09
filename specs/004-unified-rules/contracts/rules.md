# Rule Editor Contract

- 规则列表项目勾选后参与匹配。Rules 和 Values 可在同一工作区切换。
- 方法过滤使用 `includeFilter://m:GET`，直接响应状态码使用 `statusCode://403`，调整已有响应状态使用 `replaceStatus://403`。
- `pattern D:\mock_data\data.json` 与 `pattern file://D:\mock_data\data.json` 返回本地文件。Windows 带空格路径可用双引号，POSIX 使用绝对路径。
- `pattern target.example.test` 替换目标域名。`127.0.0.1 a.example.test b.example.test` 把两个匹配项指向同一 IP。
- `reqScript://{name}` 和 `resScript://{folder.name}` 选择脚本 Value。`reqDelay://1000` 与 `resDelay://2000` 分别延迟请求和响应。
- 编辑器按钮与补全向文本插入可编辑的规则片段。常用方法和状态码可用分体按钮选择。
