# 桌面壳

简体中文 · [English](README.en.md)

窗口默认深色，创建前先恢复 Electron `nativeTheme`，以 `#09090b` 作为初始背景，页面加载且首帧就绪后才显示。`pnpm ui:check` 校验 `startup-theme.json` 中的首帧颜色与深色主题的 `--neutral-1` 令牌一致。布局设置中的深色、浅色或跟随系统通过专用桥接同步；仅将该枚举保存到系统应用数据目录下的 `omuvo/theme`。读取失败回退深色，写入失败时当前选择仍生效。Chromium 配置仍然隔离且临时。运行 `OMUVO_DESKTOP_SMOKE=1 pnpm dev:desktop` 可用隔离目录检查首个可见帧、原生主题及工作台挂载。

Electron 展示与浏览器相同的 Web 应用。启动器启动 Rust Runtime，通过专用子进程管道读取启动信息，并向桌面端传入一个一次性访问链接。渲染进程使用隔离配置、Chromium 沙箱和共享 WebSocket 客户端。其网络访问限定于 Runtime 分配的本机 HTTP 端口及同一端口的 /v1 WebSocket。

消息和代码的「复制」使用专用的剪贴板纯文本写入命令。沙箱内的 preload 要求用户手势，主进程校验可信工作台页面和 256 KiB UTF-8 上限。Chromium 剪贴板权限继续保持关闭。该命令不读取剪贴板，也不与 Runtime 通信。

在仓库根目录运行 pnpm dev:desktop。访问链接和会话恢复见[本地传输契约](../../packages/contracts/v1/transport.md)。双端验收脚本位于 [scripts/acceptance](../../scripts/acceptance/desktop-web.test.ts)。准备好 Runtime、Web 和 Electron 构建产物后，可在装有 Chrome 和 Codex 的 Unix 桌面运行 node --test scripts/acceptance/desktop-web.test.ts。测试使用临时配置、本地模拟模型和脚本化适配器，验证两个界面连接同一个 Runtime 的行为。

桌面端为[交互端平台能力](../../packages/platform/README.md)提供「保存代码」。沙箱内的 preload 只向顶层页面暴露该命令，执行要求用户手势并限制 UTF-8 文本为 256 KiB。主进程验证会话、页面和请求，再打开受窗口约束的本机对话框，按用户选择的路径排他创建新文件。取消、导航离开和目标已存在时均不写入。运行 `pnpm --filter @omuvo/desktop test` 可用模拟对话框验证这条写入路径。
