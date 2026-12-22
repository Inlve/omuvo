# Desktop shell

English · [简体中文](README.md)

Electron displays the same Web app used by the browser. The launcher starts the Rust Runtime and reads its startup metadata from a private child-process pipe. It passes one single-use access URL to the desktop. The renderer uses an isolated profile, Chromium sandboxing, and the shared WebSocket client. Its network requests are restricted to local HTTP on the assigned Runtime port and the WebSocket at /v1 on that port.

Run pnpm dev:desktop from the repository root. See the [local transport contract](../../packages/contracts/v1/transport.en.md) for access links and session recovery. The GUI acceptance suite lives in [scripts/acceptance](../../scripts/acceptance/desktop-web.test.ts). With the Runtime, Web and Electron builds available, run node --test scripts/acceptance/desktop-web.test.ts on a Unix workstation with Chrome and Codex installed. The suite uses temporary profiles, a local synthetic model, and a scripted adapter fixture to verify the two frontends against the same Runtime.

Desktop contributes Save code to the [platform action list](../../packages/platform/README.en.md). The sandboxed preload exposes this command to the main frame, requires a user gesture, and limits UTF-8 text to 256 KiB. The main process validates the session, page, and request, then opens a native dialog tied to the window and exclusively creates a file at the user-selected path. Cancelling, navigating away, and choosing an existing destination leave files intact. Run `pnpm --filter @omuvo/desktop test` to exercise the write path using a simulated dialog.
