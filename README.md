# termuxrun

*Read this in [Español](README.es.md).*

Local MCP server for executing shell commands on Android with Termux. It is designed
for clients such as Antigravity CLI (`agy`) that receive `permission denied` when trying
to spawn Bash directly under Android's SELinux restrictions. The server invokes the
Android system linker when required and prepares the Termux environment for each command.

Distributed as source code. Cargo compiles it directly on the phone, with no Android
Studio or NDK required. Repository: [albalday/termuxrun](https://github.com/albalday/termuxrun).

## Installation in Termux

Run these steps in a normal Termux session inside your home directory. Rust 1.87 or
newer is required. The first build downloads dependencies and may take several minutes.
If your device has limited memory, pass `-j 1` to Cargo.

### From GitHub

Copy and paste this block in Termux to install `termuxrun`, update `~/.bashrc` with
`~/.local/bin` (for `agy`) and `~/.cargo/bin` (for `termuxrun`), and register the
Antigravity CLI plugin:

```bash
pkg update
pkg install -y rust git bash termux-exec
cargo install --locked --root "$HOME/.cargo" --git https://github.com/albalday/termuxrun.git termuxrun
"$HOME/.cargo/bin/termuxrun" install --bashrc
source "$HOME/.bashrc"
termuxrun --version
termuxrun doctor
```

To install a specific release tag, add `--tag v1.0.0` before the final `termuxrun`.
`Cargo.lock` pins the dependencies for each release.
See the [Termux Rust package](https://github.com/termux/termux-packages/blob/master/packages/rust/build.sh)
and [cargo install options](https://doc.rust-lang.org/cargo/commands/cargo-install.html).

### From a release tarball

Save the tarball and its SHA-256 checksum in the same directory and run these commands
from there. Extract into Termux's private storage because Android shared storage may
block executing binaries.

```bash
pkg install -y rust bash termux-exec tar gzip coreutils
sha256sum -c termuxrun-1.0.0.tar.gz.sha256 &&
tar -xzf termuxrun-1.0.0.tar.gz -C "$HOME" &&
cd "$HOME/termuxrun-1.0.0" &&
cargo install --locked --root "$HOME/.cargo" --path .
"$HOME/.cargo/bin/termuxrun" install --bashrc
source "$HOME/.bashrc"
termuxrun doctor
```

The archive contains the project source and templates. Cargo still needs network access
for any dependencies not already cached.

## Antigravity CLI Setup

If you ran the installation block above, the plugin is already configured. To reinstall
or update only the plugin without recompiling:

```bash
termuxrun install --bashrc
```

The installer writes `plugin.json`, `mcp_config.json`, and `rules/AGENTS.md` under
`~/.gemini/config/plugins/termuxrun/`. Running it again updates these three files.
With `--bashrc`, it creates `~/.bashrc` if missing and appends
`export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"` when those paths are not already
configured (covering both `agy` in `~/.local/bin` and `termuxrun` in `~/.cargo/bin`).
Omit `--bashrc` if you manage `PATH` yourself; for other shells, add that export to your
shell's startup file.

Restart `agy`, open `/mcp`, and verify that `run_command` and `check_command` are listed.
Try running `pwd && git --version` in a project. Review every command before approving
it: the server runs commands with your Termux user permissions, and `cwd` only sets the
working directory.

If the installer finds an existing directory with an unrecognized manifest, inspect its
contents and back it up before running `termuxrun install --force`.

## Other MCP Clients

```bash
termuxrun install --target json
```

Copy the `mcpServers.termuxrun` entry into your client's MCP configuration if it uses
that format. For other formats, use the printed `command` and `args` values. Do not
overwrite existing entries. This option only prints to stdout; the client runs
`termuxrun mcp` over stdio.

Setting `TERMUXRUN_DISABLED=1` hides both tools and rejects tool calls (useful when a
host wrapper provides its own shell MCP tools and wants to avoid duplicates).

## Usage and Diagnostics

```bash
termuxrun --help
termuxrun doctor
termuxrun exec --cwd "$HOME" -- 'pwd && git --version'
termuxrun exec -- printf '%s\n' 'argument with spaces'
```

With a single argument, `exec` runs it as a shell command line. With multiple arguments,
each argument is preserved verbatim. The exit status matches the executed command.

- `doctor` inspects the shell, Android linker, `libtermux-exec.so`, and plugin state.
  You should see `ok` and `script-ok` with exit code 0. It can run before installing
  the plugin.
- If `libtermux-exec.so` is missing, check `pkg show termux-exec` and restart Termux
  after installing it.
- If Bash cannot find `termuxrun`, run `"$HOME/.cargo/bin/termuxrun" install --bashrc`
  and open a new session.
- If you move the binary, run `termuxrun install` again to regenerate paths.

### MCP Tools

| Tool | Usage |
| --- | --- |
| `run_command` | Takes `command` and absolute path `cwd`. Optional: `env`, `timeout_seconds` (1–240, default 30), and `background`. |
| `check_command` | Without `job_id`, lists jobs. With `job_id`, accepts `wait_seconds` (0–240), `pattern`, `full_output`, and `stop`. |

If a command times out, the process keeps running in the background and returns a
`job_id` that you can poll in the same session. By default, only new output since the
previous check is returned. `pattern` accepts case-insensitive literal alternatives such
as `DONE|READY`. `stop: true` terminates the whole process group. Closing the server's
stdin also stops all active jobs.

Up to 8 concurrent jobs are allowed. Each job retains up to 2 MiB of initial output and
1 MiB of trailing output. Long responses are truncated to 16,000 characters. See
[architecture.md](architecture.md) for protocol details and the test plan.

## Updating and Uninstalling

To update from GitHub, rerun `cargo install` and run `termuxrun install` if you use the
plugin, then restart your MCP client.

To remove the plugin and binary, close the client and run:

```bash
"$HOME/.cargo/bin/termuxrun" uninstall
cargo uninstall --root "$HOME/.cargo" termuxrun
```

`~/.bashrc` is left untouched. Remove any manually added entries from other MCP clients.

## Development and Distribution

With Rust and Cargo installed, run from the repository root on Linux or Termux:

```bash
cargo test --locked
cargo build --release --locked
./target/release/termuxrun doctor
```

To build a source release archive on Linux (requires GNU Make, GNU tar, gzip, and
coreutils):

```bash
make dist
cd target/dist
sha256sum -c termuxrun-1.0.0.tar.gz.sha256
```

Cross-compilation is also available for developers with the
[Android NDK](https://developer.android.com/ndk/downloads),
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk), and the `aarch64-linux-android` Rust
target. `make android` builds for API 24 and verifies the ELF with `readelf`.

## License

`termuxrun` is distributed under the [Apache License 2.0](LICENSE).
It is provided "as is", without warranties of any kind. Sections 7 and 8 of the license
detail the disclaimer of warranty and limitation of liability.

[![M8ven Score](https://m8ven.ai/badge/mcp/albalday-termuxrun-29cdjf?v=360313c7f0158150e3cf1037281c7dc1)](https://m8ven.ai/mcp/albalday-termuxrun-29cdjf?s=readme)
