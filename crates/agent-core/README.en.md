# omuvo-agent-core

[简体中文](README.md) · English

This crate defines Agent profiles, actions, and typed adapter results. A profile provides a stable ID, Agent kind, display name, and the adapter's supported actions. The Runtime maintains public identities for sessions and turns. The adapter supplies native identities and may supply a verified correlation to a Runtime turn reservation.

The Runtime intersects adapter declarations with connection permissions and checks ownership and session state when accepting actions. Creation and resumption are independent actions. A loaded session can start another turn. Connection loss, permission changes, and version differences each have their own signals. Adapters currently declare support in code.

The Runtime routes by profile and consumes the same typed history, events, errors, and opaque interaction handles for each adapter. Adapters parse native frames and prepare public-safe content. The Runtime assigns public timeline IDs, enforces permissions and write ownership, and publishes session changes.

A dispatched turn can expose an interrupt target before there is evidence that the Agent accepted the prompt. Starting, finishing, stopping, and releasing a session each need their own evidence. A transport failure after dispatch can leave the outcome unknown.

Interaction resolution reports whether the native Agent consumed the user's decision, withdrew the request, or left the decision outcome unknown. The timeline reports the separate result of tool execution.
