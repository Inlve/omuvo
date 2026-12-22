# Capability boundaries and action registration

English · [简体中文](capabilities.md)

One conversation view can offer different actions on different devices. Components describe intent, adapters supply implementations, and the resource owner authorizes execution. Changing clients preserves the session's Agent Profile. The Runtime host manages native login. The Profile ID alone cannot prove the native account has stayed the same.

## Ownership

| Question                                 | Owner                                                          | Example                                                                   |
| ---------------------------------------- | -------------------------------------------------------------- | ------------------------------------------------------------------------- |
| What can this interaction device offer?  | [Platform package](../packages/platform/README.en.md) and host | Copy and Save As on code blocks                                           |
| Which methods can this connection call?  | [Client SDK](../packages/client/README.en.md) and Runtime      | Negotiated methods and observer access                                    |
| Which actions does an Agent implement?   | [Agent core](../crates/agent-core/README.en.md) and adapter    | Native actions declared for a Profile                                     |
| Can this session perform the action now? | Session action policy and Runtime                              | Subscription, turn, receipt, ownership and write lock                     |
| Who controls the working directory?      | [Execution host](../packages/contracts/v1/execution.en.md)     | The execution host authorizes operations independently of client features |

## Extension rules

1. Share an operation when intent, authority and outcome match. Detect actual implementations in adapters. Keep OS, browser and Agent brand checks out of shared business logic.
2. Providers contribute optional operations to a specific UI location. Shared components subscribe to the list and look up labels, icons and invocation by ID. Adding another implementation of an existing operation leaves business components unchanged. A new operation needs explicit inputs, outcomes, presentation and authorization.
3. Compose a separate component at the boundary when a feature needs its own interaction. Future plugins must use scoped operations. Only trusted built-ins participate today. Third-party loading is outside this phase.
4. Separate implementation support, permission, availability and session state. Never prompt during discovery. Refresh affected operations on revocation, reconnect or session change. Recheck the target and authorization on execution. Unknown or stale state must fail closed.
5. Cancellation ends the operation. Allow fallback only if the target, side effects and data scope remain equivalent. Preserve the existing session when native resume fails. Never silently switch the Agent or create a new session.

## Code organization

- The [platform entry point](../packages/platform/index.ts) discovers host implementations and maintains a list of operations for subscribers. Connect new implementations of existing operations here.
- The [code block toolbar](../apps/web/src/CodeBlockActions.tsx) maps operation IDs to labels and icons, subscribes to the list and renders each entry. Save and Copy share an input type. Future file reads need a separate interface that returns a scoped file reference.
- The [session action policy](../apps/web/src/sessionActions.ts) combines Runtime methods with session state. Platform operations are independent of session controls, so a read-only observer can still copy visible text.

## Local files

The code toolbar consumes platform actions. Copy appears when the browser exposes the clipboard method. The desktop host contributes Save As. The main process owns target selection and bounds the write. The renderer supplies only text. Cancellation or denial never sends content to the Runtime.

Future file reads should distinguish picking and reading a file, reopening a previously authorized file and reading a workspace file. The first two use local client authority. The last belongs to the execution host. A picker alone confers no persistent access. Keep any durable grant with the host and expose a scoped reference to the view. Opening a file does not authorize attaching its contents to a model request. General file reading is outside this phase.

## Acceptance

- Render the same code in basic and enhanced hosts. Removing a provider must prevent a stale button from invoking it.
- Test cancellation, revoked authority, invalid inputs and repeated execution. Automated checks use simulated selection and temporary files.
- Preserve the session Profile across clients. Observers cannot write. A display label cannot enable an unsupported action.
- The Runtime can offer Codex and Claude Code together. Clients request `Agent.profiles` during the handshake, select a Profile for new conversations and rely on the persisted mapping for existing sessions. Probing Claude CLI options cannot confirm model or account availability.
