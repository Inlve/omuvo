# Security policy

## Supported versions

omuvo is in early development. Security fixes currently target `main`. There is no backport schedule or response time commitment.

## Private reporting

If the repository's GitHub **Security** page offers **Report a vulnerability**, use it to submit a private report. This feature is currently disabled here. Use [GitHub Issues](https://github.com/Inlve/omuvo/issues) only to ask maintainers for a confidential contact channel and wait for confirmation before sharing details. Keep vulnerability details, reproduction material, logs, and affected user information out of public issues, PRs, and comments.

Through a confirmed private channel, provide the affected version or commit, scenario, minimal evidence, required permissions, and actual impact. Share only necessary and sanitized information. Remove credentials, session contents, and private paths. Coordinate public disclosure timing with the maintainers.

## Security review checklist

- **Identity and authorization**. Recheck identity, object ownership, current authorization, and delegation scope at the authoritative Runtime and Worker. Cover preview, execution, approval, receipt queries, reconnects, and revocation. Client input, loopback addresses, and protocol handshakes confer no privileges.
- **Layer boundaries**. Inspect trust boundaries between the Electron main process and renderer, Runtime, Worker, and native adapters. Check IPC/RPC input, path constraints, same-origin restrictions, sandboxing, process inheritance, and rejection behavior. Verify that unknown capabilities, expired approvals, and unauthorized operations fail closed.
- **Optional actions**. Check registration, removal and invocation separately. Discovery must not request access. Treat renderer input and plugin capability claims as untrusted. Verify the sender and owning frame, bound the payload and recheck the target after asynchronous selection. A local file operation must never silently cross into an Agent request, remote workspace or different authority.
- **Local privacy and outbound traffic**. Keep product-collected data and diagnostic logs local. Prohibit automatic uploads of product telemetry, logs, or session contents, as well as vendor accounts or hosted services. For models, Agents, or user-provided services that the user explicitly connects, separately check authorization, destination, purpose, and the minimum fields needed for the transfer. Diagnostic export requires active user inspection, redaction, and approval. Measure outbound behavior for the product, host, dependencies, updater, and plugins using the versions and configurations under review. Record the coverage and results. Check errors, logs, screenshots, and rendered content for exposure of credentials and sensitive contents.
- **Resources and recovery**. Bound message sizes, buffering, disk writes, logs, and process resources. Include omuvo itself in these checks and cover sustained output, slow clients, disconnects, and abnormal exits. Review retries, replay, and deduplication for repeated side effects and unbounded resource use.
- **Supply chain and delivery**. Review dependencies, lockfiles, install scripts, and network behavior. Check CI permissions, workflow inputs, signatures, and release artifacts. Pay particular attention to untrusted PR or user content. Tests and builds may only use real credentials or private data with explicit authorization.
- **Evidence and acceptance**. Tie checks to changed paths and specific scenarios, including denial and failure paths. Use isolated directories, synthetic data, and loopback endpoints, and document results and coverage gaps.
