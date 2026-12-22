# Use Parachute from other agents (MCP)

`parachute mcp` serves Parachute over the Model Context Protocol on stdio. Claude Code,
Codex or any other MCP client can then read your screen as text, run programs and hand
whole tasks to Parachute.

Add it to Claude Code:

```sh
claude mcp add parachute -- parachute mcp
```

For another client, add this to its MCP config:

```json
{"mcpServers": {"parachute": {"command": "parachute", "args": ["mcp"]}}}
```

## Tools

| Tool | What it does |
|---|---|
| `observe` | The active window (or the window of `app`) as Parachute's model sees it, plus the other windows. Same as `parachute tree`. |
| `windows` | The window list (apps on Android). Same as `parachute windows`. |
| `run_program` | Runs a JSON program and reports ok or the failure. Same as `parachute do`. The program language is in [how-it-works.md](how-it-works.md#3-the-program-language). |
| `run_task` | Runs Parachute's own agent loop on a task, with the model from your settings. Same as `parachute run --json`. |

Every tool takes an optional `platform` (`linux` or `android`). The default comes from
`--platform` (and `--serial`), for example `parachute --platform android mcp`.

## Safety

Risky steps (buy, send, delete, ...) are refused, and the result says what was refused.
Start the server with `parachute mcp --yes` to allow them; do that only when you trust the
client. One tool call runs at a time.

## Try it by hand

The server speaks JSON-RPC, one message per line:

```sh
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  | parachute mcp
```
