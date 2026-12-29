# Android Termux Shell Execution (`termuxrun`)

On this Android/Termux host, Android SELinux W^X restrictions can cause direct Go subprocess execution to fail with `fork/exec .../bash: permission denied`.

- When the `termuxrun` MCP server exposes `run_command` and `check_command`, never call the built-in `run_command` or `manage_task` tools.
- Use `call_mcp_tool` with ServerName `termuxrun` and ToolName `run_command` or `check_command`.
- Always pass the current workspace's absolute path as `cwd` to `run_command`.
- When ZeroChat provides these tools instead, use the `zerochat` MCP server.
