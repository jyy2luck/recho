# 桌面发布

在 GitHub Actions 的 Package desktop 中选择分支手动运行，只生成构建产物。发布时同步更新 desktop/Cargo.toml 和 Cargo.lock，推送匹配版本的 vX.Y.Z 标签。手动选择该标签也会发布。工作流校验版本后自动生成说明并公开 GitHub Release。

- macOS 12 及以上提供 arm64 和 x64 通用 DMG、ZIP。使用临时签名，未经 Apple 公证。
- Windows x64 提供 Inno Setup 6 当前用户安装程序和便携 ZIP，需安装 WebView2 Runtime。Windows 7 缺少应用使用的 DPI API，也无法更新 WebView2，暂不支持。

在 GitHub 仓库的 Settings → Secrets and variables → Actions 中添加inuyashajyy 账号具有仓库写入和发布权限的 GITEE_TOKEN。工作流只推送当前版本标签到 inuyashajyy/recho，不覆盖已有标签或修改分支。未配置时仅发布 GitHub 并显示警告。请只允许可信维护者创建发布标签。

Gitee 同步 GitHub 已发布的四个安装包及签名更新清单。新建 Release 时先标记为预发布，逐个验证附件的匿名下载内容，最后上传更新清单并转为正式发布。

若标签推送或附件上传失败，修复权限或网络后重跑失败的发布任务。任务使用 GitHub 已发布的原文件及签名，完整验证 Gitee 已有附件的字节内容，避免重复上传。如果同名附件内容不一致，任务失败，维护者需修复该附件后再重试。

跨境上传超时时，工作流会自动重试。如果仍失败，可在能够访问 Gitee 的机器上使用 GitHub 已发布的附件继续同步。将该版本的全部附件保存到 `dist/`，将 `gh release view <tag> --json name,body,assets` 的输出保存为 `release.json`，设置 `TAG`、`GITHUB_SHA`（该标签对应的提交）和 `GITEE_TOKEN` 环境变量，再在包含这些文件的目录运行 `node <仓库路径>/scripts/gitee-release.mjs`。确保 Gitee 已有对应标签，并在同步完成后重跑失败的发布任务。
