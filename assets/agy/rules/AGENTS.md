# Android Termux Shell Execution (`termuxrun`)

On this Android/Termux host, Android SELinux W^X restrictions can cause direct Go subprocess execution to fail with `fork/exec .../bash: permission denied`.

- When the `termuxrun` MCP server exposes `run_command` and `check_command`, never call the built-in `run_command` or `manage_task` tools.
- Use `call_mcp_tool` with `ServerName: "termuxrun"` and `ToolName: "run_command"` or `"check_command"` (or the exposed `termuxrun` tools directly if loaded eagerly).
- Always pass the current workspace's absolute path as `cwd` to `run_command`.
- Arguments:
  - `run_command`: `command` (string, required), `cwd` (string, required), optional `timeout_seconds` (1-240, default 30), `background` (bool), `env` (string map).
  - `check_command`: optional `job_id` (int; omit to list jobs), `wait_seconds` (0-240, default 15), `pattern` (string, `|`-separated case-insensitive literals), `stop` (bool), `full_output` (bool).
- When ZeroChat provides these tools instead, use the `zerochat` MCP server.
