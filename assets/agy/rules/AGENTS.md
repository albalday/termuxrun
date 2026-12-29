# Android Termux Shell Execution (`termuxrun`)

**NEVER** call the built-in `run_command` or `manage_task` tools on this Android/Termux host (direct Go `fork/exec` fails with `permission denied` under SELinux W^X).

- Immediately invoke `call_mcp_tool` with `ServerName: "termuxrun_termuxrun"` (use `"termuxrun"` only if listed without the plugin prefix in `<mcp_servers>`).
- **Do not read the MCP schema file first** — the complete parameter schema is below:
  - `ToolName: "run_command"`: `{"command": "<bash line>", "cwd": "<absolute workspace path>"}` (optional: `timeout_seconds` 1-240 default 30, `background` bool, `env` string map).
  - `ToolName: "check_command"`: `{}` to list jobs, or `{"job_id": <int>}` (optional: `wait_seconds` 0-240 default 15, `pattern` `|`-separated case-insensitive literals, `stop` bool, `full_output` bool).
- When `zerochat` provides `run_command` / `check_command` instead of `termuxrun`, use the `zerochat` MCP server.
