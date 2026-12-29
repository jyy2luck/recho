# 协作流程

需要修改代码的问题先在对话中逐条记录，等用户明确说「开始」后再统一处理。不需要修改代码的任务（如调研、打包、查看日志或更新文档）在用户提出后直接执行。

# 界面设计

所有新增或调整的界面、控件和交互都必须遵循 Recho 设计标准。优先复用现有主题变量、控件和交互模式。新增共用样式或交互模式时，同步更新标准。 [Recho 设计标准](docs/design-system/README.md)

新增或调整控件前，先检查项目锁定版本的 GPUI Kit。已有组件满足需求时必须优先复用，通过主题、属性或共用薄封装适配样式，禁止用 `div()` 重写同类标准控件。仅在组件能力不足、特殊业务交互或性能验证有明确依据时自行实现，并记录原因。

# 本地打包

- 用户明确指定目标平台、架构或包类型时，以指定要求为准。目标平台和架构默认采用当前构建机器的操作系统和架构。未指定包类型时（如「打一个包」「打一个新包」），默认打增量包。包名中的架构使用产物的实际架构，如 `arm64` 或 `x64`。
- 打增量包（预览包）时，复用已有构建缓存，运行 `cargo build --locked -p recho`。
  - 在 macOS 上运行 `python3 scripts/bundle-macos.py debug` 和 `codesign --force --sign - app/build/debug/recho.app`，将可直接打开的 `.app` 复制到 `dist/preview/recho-macos-<arch>-preview-YYYYMMDD-HHMMSS/recho.app`。
  - 在 Windows 上将 `app/build/debug/recho.exe` 压缩为 `dist/preview/recho-windows-<arch>-preview-YYYYMMDD-HHMMSS.zip`。Geist 许可证内置于程序，可从「帮助 → 关于 recho」查看。
- 打正式包时，macOS 运行 `./scripts/build.sh`，Windows 运行 `./scripts/build.ps1`。按 `.github/workflows/package.yml` 中对应平台的步骤，将正式 ZIP 输出到 `dist/` 根目录。
