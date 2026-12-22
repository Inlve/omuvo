# omuvo

omuvo 是本机 Agent 工作台。当前开发入口使用本机 Codex，涵盖会话列表、会话详情和运行中的交互。Agent Runtime 单独运行，界面可在桌面窗口或浏览器中打开。

## 开发启动

需要 Git、Node.js 24 和 npm。本机 Codex CLI 需要位于 `PATH` 中。Codex 沿用用户本机的配置和鉴权。

```sh
npm ci --no-audit --no-fund
npm start
```

`npm start` 打包 Web 界面，启动仅监听 `127.0.0.1` 的 Runtime 和 Electron 窗口。关掉窗口后 Runtime 会继续运行。在 macOS 上可从 Dock 重新打开同一个工作台。需要结束开发会话时，在启动它的终端按 `Ctrl-C`。

也可只启动 Web 工作台。

```sh
npm run web
```

用浏览器打开终端显示的一次性本机链接。链接用于建立访问会话，应留在本机。用 `Ctrl-C` 结束 Runtime。

首次桌面启动可能需要下载与锁定版本匹配的 Electron 二进制。如果默认缓存目录不可写，设置 `electron_config_cache` 到可写目录，然后在项目内执行 `./node_modules/.bin/install-electron`。

## 验证

```sh
npm test
npm run check
npm run build
```

`npm run check` 检查 Node.js 模块语法，并在内存中构建 React 界面以验证 JSX 与导入关系。构建输出位于 `dist/`。Codex worktree 环境先检查工作目录，再按锁定文件安装各 worktree 的独立依赖。私有 `.codex/config.toml` 和本地 `.env` 文件由 Git 忽略。
