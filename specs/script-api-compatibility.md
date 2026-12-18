# Reqable Python 脚本兼容性

Recho 已支持两个通信回调及两个抓包展示回调和常用的请求、响应修改。迁移 Reqable 脚本时，把 `from reqable import *` 改成 `from recho import *`，并检查下表中的行为差异。在「脚本」子标签保存完整源码，在「规则」子标签用 `reqScript://` 或 `resScript://` 引用该条目。同一份源码可以定义两个回调，引擎会在相应阶段调用对应的函数。 [Recho 脚本规则帮助](../docs/script-rules.md) · [Reqable 脚本说明](https://reqable.com/zh-CN/docs/capture/script) · [Python 运行入口](../engine/src/python_bridge.py)

| API | Recho 实现 | 与 Reqable 的差异 |
|---|---|---|
| `onRequest(context, request)`、`onResponse(context, response)` | 返回请求或响应对象，`print()` 输出到脚本控制台。跨阶段传递可 JSON 序列化的数据时使用 `context.shared`。 | 两边都支持用 `None` 中断。Recho 将 `None` 记录为脚本错误，异常同样记录到控制台。Recho 可选择复用 Python 进程，每次调用仍会重新执行脚本源码。 |
| `afterRequest(context, request)`、`afterResponse(context, response)` | 使用 `afterReqScript://` 和 `afterResScript://` 引用，仅修改桌面抓包展示。 | Recho 扩展。异常及返回 None 不影响通信。 |
| `Context` | 提供 `url`、`scheme`、`host`、`port` 和 `shared`。 | `id`、`timestamp`、`uid` 来自脚本上下文，当前抓包调用没有接入真实会话元数据。没有 Reqable 的 `cid`、`ctime`、`sid`、`stime`、`comment`、`toJson()` 以及 `Connection`、`Address`、`App` 对象。Recho 的 `app` 与 `connection` 为 `None`，`env` 和 `highlight` 在脚本上下文内传递，未接入全局环境或抓包列表。 |
| `HttpRequest`、`HttpResponse` | 读写方法、路径、查询参数、头、正文及响应 `code`，支持读取 `response.request`、`mime`、`contentType`。设置 MIME 时可修改 `headers["content-type"]`。 | 目前 `protocol` 固定为 `HTTP/1.1`，`response.message` 由状态码查表，和 Reqable 的 HTTP/2 响应返回空消息的规则有差异。Recho 的 `trailers` 是占位对象，读写未接入报文。没有 Reqable 的 `toJson()`、`serialize()` 和 `contentType` setter。 |
| `HttpQueries`、`HttpHeaders` | 支持迭代、按名称或索引取值、`index()`、`indexes()`、`add()`、`remove()`、`clear()`。查询及头的 `add()` 支持追加同名项，按键赋值更新第一个同名项或新增，`remove()` 删除全部同名项。 | Reqable `HttpQueries.concat()` 默认编码并保留 `*`、`=`。Recho 默认不编码，`concat(encode=True)` 使用 Python 标准编码。参与签名时需按目标协议明确编码规则。两类对象缺少 Reqable 框架的 `entries`、`toDict()`、`toJson()`、`of()`、`serialize()`，`HttpQueries` 还缺少 `parse()`。 |
| `HttpBody`、`HttpMultipartBody` | 支持正文类型判断、`payload`、JSON 读写、文本、字节和本地文件、Multipart 以及 `writeFile()`。 | `jsonify()` 在 Recho 返回解析结果，Reqable 修改原对象后返回 `None`。Reqable 框架另有 `replace()`、`of()`、`parse()` 和 `serialize()`。Recho 的分部工厂支持 `name` 和 `filename`，暂缺 Reqable 的 `headers`、`type` 和 `charset` 参数。读取字节时使用 `body.payload`。 |

[Reqable API 文档](https://reqable.com/zh-CN/docs/capture/addons) · [Reqable API 文档源码](https://github.com/reqable/reqable-docs/blob/master/zh-CN/capture/24_addons.md) · [Reqable Python 框架](https://github.com/reqable/python-scripting-api/tree/31aa337615e2fa660ffa834e9eda1e505712ade3) · [Recho Python API](../engine/src/python_bridge.py)

## Reqable 模板仓库

五份上游源码下载到了本地 `dist/reqable-script-templates/`，文件内容保留原样。以下验证均使用本地构造的报文和模板示例值，只在内存里替换了导入名称。

| 模板 | 依赖和本地验证 |
|---|---|
| AES 加密 | 需要给 Recho 配置的 Python 安装 `cryptography`。在请求回调中验证了加密结果打印。[源码](https://github.com/reqable/python-scripting-templates/blob/dcbd3b16bc14aac649c90c1c0d36f77d224e9690/templates/aes_encryption.py) |
| AES 解密 | 同样依赖 `cryptography`。在响应回调中验证了模板自带密文可以解密。[源码](https://github.com/reqable/python-scripting-templates/blob/dcbd3b16bc14aac649c90c1c0d36f77d224e9690/templates/aes_decryption.py) |
| 阿里云 OSS 签名 | 使用 Python 标准库。示例按 GET 构造签名，已在本地验证生成 `Authorization`。[源码](https://github.com/reqable/python-scripting-templates/blob/dcbd3b16bc14aac649c90c1c0d36f77d224e9690/templates/aliyun_oss_signature.py) |
| AWS 签名 | 使用 Python 标准库。空正文样本能生成 `Authorization`。上游模板的文本、二进制分支将 `HttpBody` 当作正文原始值，实测会报错，迁移时取 `request.body.payload`。还需按目标服务的签名规则核对查询参数的编码和顺序。[源码](https://github.com/reqable/python-scripting-templates/blob/dcbd3b16bc14aac649c90c1c0d36f77d224e9690/templates/aws_signature.py) |
| 请求参数 MD5 签名 | 使用 Python 标准库。已验证生成 `signature` 请求头，含空格、分隔符等字符时需按签名约定明确编码。[源码](https://github.com/reqable/python-scripting-templates/blob/dcbd3b16bc14aac649c90c1c0d36f77d224e9690/templates/md5_sign_for_query.py) |

OSS 和 AWS 模板只验证了本地生成签名头。云服务验签需使用对应的真实配置。
