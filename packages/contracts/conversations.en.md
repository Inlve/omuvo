# Local session API

English · [简体中文](conversations.md)

- The runtime entry point `startRuntime({port = 0})` returns `{url, close}`. The launcher passes the one-time `url` to the client. After a successful connection, the browser uses an HttpOnly, SameSite=Strict session cookie. JSON write requests must also originate from the current page's origin. Treat the URL as a credential.
- `GET /api/status` returns `{available, error?}`. An explanation is returned if startup fails.
- `GET /api/sessions?cursor=&archived=false` returns `{sessions, nextCursor}`. Each session is `{id,title,cwd,agent,createdAt,updatedAt}`.
- `POST /api/sessions` accepts an empty object and returns a session summary.
- `GET /api/sessions/:id` returns `{session,items,running,turnId,error,requests,revision}`. The request is read-only.
- `GET /api/sessions/:id/events` provides an SSE stream. The JSON data in each default `message` event is a state snapshot of the same structure. The current state is sent first when a connection opens. Reconnecting does not start a turn again.
- `POST /api/sessions/:id/send` accepts `{text}` and returns `{turnId}`. On the first send to an existing session, the runtime resumes the native session before starting a turn.
- `POST /api/sessions/:id/stop` accepts an empty object and returns `{ok:true}`.
- `POST /api/sessions/:id/respond` accepts `{requestId,decision}` or `{requestId,answers}` and returns `{ok:true}`.
- A single event item is `{id,kind,text,title?,status?}` with kind user, assistant, reasoning, plan, or tool. Reasoning includes only public summaries.
- An active request is `{id,kind,title,reason,questions?}`. An approval has kind approval and decision accept, decline, or cancel. A question has kind input, with answers mapping question IDs to arrays of strings.
- API errors return `{error,code}`.

The runtime reads existing records with `thread/read` and acquires no write lock when opening them. When sending, it serializes operations on the same session, verifies the historical working directory is available, resumes the native session, verifies the working directory, and starts the turn. A repeated send while a session is being released returns 409. New sessions start under the current HOME by default, the built-in Codex sandbox is read-only, and the user decides on each native approval. Command and file approvals accept one-time approval, rejection, or cancellation. Other native interactions are treated as unsupported. The interface does not write user input to product logs. Codex persists its native history according to its own behavior. Live reconnection is available only while the process is running. Once the Runtime exits, persisted history is supplied by Codex.

Run `pnpm --filter @omuvo/runtime test` to validate the integration. The test uses a temporary HOME and CODEX_HOME, a real Codex app-server, and a loopback Responses fixture. It requires no real model account or history.
