# 桌面壳

简体中文 · [English](README.en.md)

Electron 展示与浏览器相同的 Web 应用。启动器启动 Rust Runtime，通过专用子进程管道读取启动信息，并向桌面端传入一个一次性访问链接。渲染进程使用隔离配置、Chromium 沙箱和共享 WebSocket 客户端。其网络访问限定于 Runtime 分配的本机 HTTP 端口及同一端口的 /v1 WebSocket。

在仓库根目录运行 pnpm dev:desktop。访问链接和会话恢复见[本地传输契约](../../packages/contracts/v1/transport.md)。双端验收脚本位于 [scripts/acceptance](../../scripts/acceptance/desktop-web.test.ts)。准备好 Runtime、Web 和 Electron 构建产物后，可在装有 Chrome 和 Codex 的 Unix 桌面运行 node --test scripts/acceptance/desktop-web.test.ts。测试使用临时配置、本地模拟模型和脚本化适配器，验证两个界面连接同一个 Runtime 的行为。
