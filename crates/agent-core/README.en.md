# omuvo-agent-core

[简体中文](README.md) · English

This crate defines Agent profiles, actions, and typed adapter results. A profile provides a stable ID, Agent kind, display name, and the adapter's supported actions. The Runtime maintains public identities for sessions and turns. The adapter supplies native identities and may supply a verified correlation to a Runtime turn reservation.

Adapters implement `AdapterCapabilities` to declare their active tool policy, image input support and model catalog. Inspection reads this contract on demand. The same contract validates turn options before native dispatch, while the Runtime checks the authorized Profile and binding generation. Default text input does not query the catalog. The default adapter contract has no tool access, images or model overrides.

Adapters can separately report the configured native session model and the model reported for a native turn. Turn model evidence must be tied to the native turn identity and can come from history or live events. Model fields carry only bounded model identifiers, not raw configuration, URLs, or synthetic placeholders. Configuration, catalog entries, native execution reports, and actual gateway routing may differ.

The Runtime intersects adapter declarations with connection permissions and checks ownership and session state when accepting actions. Creation and resumption are independent actions. A loaded session can start another turn. Connection loss, permission changes, and version differences each have their own signals. Adapters currently declare support in code.

The Runtime routes by profile and consumes the same typed history, events, errors, and opaque interaction handles for each adapter. Adapters parse native frames and prepare public-safe content. The Runtime assigns public timeline IDs, enforces permissions and write ownership, and publishes session changes.

Turn input carries text and an optional validated PNG. The Runtime checks the separate image action when a PNG is present. Image support is bound to the current adapter and can be absent on older or unverified protocol versions.

A dispatched turn can expose an interrupt target before there is evidence that the Agent accepted the prompt. Starting, finishing, stopping, and releasing a session each need their own evidence. A transport failure after dispatch can leave the outcome unknown.

Adapters use `Action::ContinueAfterUnknown` to declare support for sending new text after an unknown outcome. An adapter may set `NativeHistoryTurn::allows_text_continuation` only after checking the native record for that turn. The public timeline can omit tool activity, so it cannot establish that the native turn contained only text. The Runtime must also verify the original write reservation, process release, session revision and current permissions. The original operation keeps its outcome and is never retried automatically.

Interaction resolution reports whether the native Agent consumed the user's decision, withdrew the request, or left the decision outcome unknown. The timeline reports the separate result of tool execution.

Claude and Pi share defaults for subprocess capacity, idle release, dispatch time and turn supervision. The watchdog uses elapsed monotonic time. Native progress refreshes the silence budget, and waiting for a user decision uses an independent, fixed budget. Adapters classify progress using their native protocol and own their startup, cancellation and idle clocks. The optional Runtime environment setting `OMUVO_TURN_TOTAL_TIMEOUT_SECS` is an unsigned whole number of seconds and limits both silence and approval deadlines. Empty or invalid values prevent those adapters from opening. An unset value or zero disables the total cap.
