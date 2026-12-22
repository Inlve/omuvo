# omuvo-runtime

Runtime 管理会话、Agent Profile、审批、订阅和 Harness 适配。协议边界参见 [v1 会话契约](../../packages/contracts/v1/sessions.md)。

当前二进制入口报告工程自检状态。执行 `cargo run --locked -p omuvo-runtime -- --version` 确认版本，执行 `cargo run --locked -p omuvo-runtime` 确认协议草案版本与空方法集。进程打印后退出，不启动网络或 IPC。Electron 和 Web 仍使用现有 Node Runtime。
