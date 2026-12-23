# Client platform capabilities

English · [简体中文](README.md)

Messages and code blocks share the Copy operation. The platform package chooses the desktop text-write bridge when available and uses the browser clipboard method in a web client. The desktop bridge also contributes Save code. The UI maps action IDs to labels and icons.

Detection checks whether services exist without requesting permissions or reading local files. Invocation checks availability again and reports success, cancellation, unavailability, or failure. Browser clipboard access depends on browser policy and user interaction. Both clients submit plain text and keep the operation on the interaction device. A declined desktop write does not retry through the browser provider.

Save uses a native dialog in the Electron main process. The renderer supplies only bounded text. The user selects the target in the dialog. The operation stays on the client device. Runtime and Worker enforce their own project and remote file permissions.

Run `pnpm --filter @omuvo/platform test` for basic and enhanced actions, capability changes, and failure handling.
