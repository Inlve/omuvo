# omuvo-worker

Worker 对实际工作环境有最终裁决权，负责后续接入文件、进程、授权和资源治理。参见 [v1 执行与授权边界](../../packages/contracts/v1/execution.md)。

当前二进制入口打印工程自检状态。执行 `cargo run --locked -p omuvo-worker -- --version` 验证产品版本，执行 `cargo run --locked -p omuvo-worker` 确认实际执行能力为空。进程打印后退出，不分配执行宿主或监听端口。
