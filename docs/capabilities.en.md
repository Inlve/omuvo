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

The code toolbar consumes platform actions. Web copy uses the browser clipboard when available. Desktop copy uses a dedicated plain-text action. The preload bridge requires active user interaction, and the main process checks that the request came from the trusted workbench's main frame and enforces a size limit. The desktop host also contributes Save As. Its main process owns target selection and bounds the write. The renderer supplies only text. Neither action sends content to the Runtime.

Future file reads should distinguish picking and reading a file, reopening a previously authorized file and reading a workspace file. The first two use local client authority. The last belongs to the execution host. A picker alone confers no persistent access. Keep any durable grant with the host and expose a scoped reference to the view. Opening a file does not authorize attaching its contents to a model request. General file reading is outside this phase.

## Native Agent capabilities

Request `Agent.inspect` explicitly for the selected Profile before offering controls. The result describes this integration's policy and discovery surface. Keep native command discovery separate from invoking a command. Preserve the selected Profile and reject missing, revoked or stale model choices before dispatch.

| Capability                                | Codex                                                      | Claude Code                               | Pi                                   |
| ----------------------------------------- | ---------------------------------------------------------- | ----------------------------------------- | ------------------------------------ |
| Tool activity                             | Authorized native activity                                 | Restricted mode and safe history metadata | Safe history metadata                |
| Model and effort choice                   | On-demand native catalog, rechecked for the turn           | Configured Profile                        | Configured Profile                   |
| Images                                    | Available for a Profile and model that support image turns | Unavailable                               | Unavailable                          |
| MCP, skills and native command invocation | Unavailable through this integration                       | Unavailable through this integration      | Unavailable through this integration |

See the [native inspection contract](../packages/contracts/v1/sessions.en.md#native-capability-inspection) for shape, authorization and size limits.

## Agent lifecycle acceptance

Use these cases when adding an Agent or changing shared lifecycle behavior. They define the acceptance target for the affected paths.

The logical session keeps its stable identity and Profile. A binding generation identifies the current attachment to the native session and fences events from an older attachment. The native process and client connection can end independently. A subscription can detach and resume. A turn owns its execution state, an interaction owns its prompt and response state, and an operation receipt records the outcome of one request. Closing any one of these scopes leaves the others subject to their own transition rules.

| Case                                                                                 | Expected result                                                                                                                                                                                                                                                                   |
| ------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A new Agent implements existing list, resume, and send semantics                     | Add its adapter, registration, capability declaration, and shared contract cases. The same Runtime lifecycle and frontend actions work through the existing interfaces. A genuinely new operation first gets an explicit contract for its inputs, outcomes, and authority.        |
| A turn completes while a stop is pending                                             | Exercise both event orders. The turn reaches one confirmed terminal state and its receipt reflects the relevant operation. An already completed turn stays completed when a stop result arrives later.                                                                            |
| The Runtime receives a delayed delta or interaction from an older binding generation | It leaves the current turn, timeline, pending interactions, and receipts unchanged.                                                                                                                                                                                               |
| The client disconnects after dispatch, before seeing the write receipt               | Reconnect and query the original operation ID. The client preserves the draft or pending state and does not automatically resubmit. While the result is unknown, reject conflicting writes until authoritative state confirms the outcome or a defined recovery flow resolves it. |
| An observer attempts a write, or a Profile lacks a requested action                  | Return the applicable denial or unsupported result before native dispatch. Recovery preserves the original session, Profile, target, and permission scope.                                                                                                                        |

### Adapter process reuse

When the native protocol and authorization scope permit it, start the process on demand and keep its bidirectional channel open across turns. The adapter correlates native events with sessions and turns. The shared Runtime owns write exclusion and idle leases. If a Profile requires a process per turn, document the specific constraint, review rationale and alternative test in the adapter guide. Claude Code's single-turn read approval is one example.

Register each new adapter in the shared conformance suite. Verify these behaviors independently.

1. Complete two distinct turns in the same session. Use launch records and liveness checks to prove both used one process. A shared history file alone cannot establish reuse.
2. Reconnect a subscription after a client reload. Reading history leaves the write lease unchanged. A delayed event or stop for an earlier turn cannot disturb the next one.
3. Count only safely releasable sessions toward the idle limit. Release the least recently used first, based on effective use. Exclude preparation, active turns, running background work and unresolved writes.
4. Confirm resource release through child exit for dedicated processes or session unload for shared services. Restore context from the same native session and verify that no prompt was dispatched twice.

### Recovery checks

- Restart the Runtime after a confirmed stop. Even when native history contains only the user message, the bound turn keeps its confirmed status and the next turn can proceed. Unconfirmed writes stay protected.
- If the Profile supports explicit continuation after an unknown turn, interrupt a dispatched message, reopen the original session and check the history before sending. Race two confirmations and verify exactly one new dispatch. A stale confirmation preserves its draft. Verify that the next ordinary message succeeds on the first attempt.
- Exercise a consumed approval followed by a tool failure, a native withdrawal and a disconnect after sending a decision. Check the receipt, interaction closure and tool status independently against the evidence.
- Abandon empty sessions or reject their first turns. Reclaim safe reservations so other Profiles can create sessions. Preserve active work and unresolved writes.
- Exhaust release checks and deliver a late close notification. Only verified evidence from the current release attempt can restore write access.

## Acceptance

- Render the same code in basic and enhanced hosts. Removing a provider must prevent a stale button from invoking it.
- Test cancellation, revoked authority, invalid inputs and repeated execution. Automated checks use simulated selection and temporary files.
- Preserve the session Profile across clients. Observers cannot write. A display label cannot enable an unsupported action.
- The Runtime can offer Codex, Claude Code and Pi together. Clients request `Agent.profiles` during the handshake, select a Profile for new conversations and rely on the persisted mapping for existing sessions. CLI option and version probes cannot confirm model or account availability.
