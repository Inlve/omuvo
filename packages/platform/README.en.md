# Client platform capabilities

English · [简体中文](README.md)

The shared code block subscribes to platform actions. Providers register the operations they implement. An environment with clipboard write support contributes Copy. The restricted desktop bridge also contributes Save code. The UI maps action IDs to labels and icons. Provider selection stays at the platform composition entry point.

The list describes currently exposed actions. Detection checks whether services exist without requesting permissions or reading local files. Invocation checks availability again and reports success, cancellation, unavailability, or failure. Clipboard access can still depend on browser policy and user interaction.

Save uses a native dialog in the Electron main process. The renderer supplies only bounded text. The user selects the target in the dialog. The operation stays on the client device. Runtime and Worker enforce their own project and remote file permissions.

Run `pnpm --filter @omuvo/platform test` for basic and enhanced actions, capability changes, and failure handling.
