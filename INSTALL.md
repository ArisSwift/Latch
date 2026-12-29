# Install Latch and connect the MCP server

This guide is for a person installing Latch and for an AI coding agent helping
with the install. It covers installing the `latch` binary, starting the
service, connecting the MCP server to an agent client, and checking that the
connection works.

## Rules for AI agents

- Never ask the human to paste the Latch master password, a secret value, an
  agent token, or the contents of `keystore.key` into chat.
- Do not print, log, save, or echo those values anywhere. Do not read
  `vault.enc`, `keystore.key`, or files inside `agents/` to debug a problem.
- Do not run `latch agent token NAME` or use Reveal/Copy token in the window
  unless the human explicitly asks you to. The MCP helper reads its own
  credential file directly.
- Do not work around the disabled `get_secret` tool. Latch intentionally
  exposes only `list_secrets` (names and metadata) and `run_with_secret`
  (runs a command with one secret in its environment and scrubs the value
  from output). Secret values must never enter model context, chat history,
  logs, or client config files.
- Creating the vault, typing the master password, and adding secret values
  are human steps. If the vault does not exist yet, stop and ask the human to
  do steps 2 and 3 in the Latch window. If they ask for CLI setup, let them
  run the commands that take the password or value themselves.
- A command that is not allowlisted for an agent and secret is held up to two
  minutes for approval in the Latch window or desktop notification. Tell the
  human to expect that prompt. Do not retry it in a loop.

## 1. Install the binary

### From a release archive

Release binaries are published for Linux and Windows. Download the one for
the OS and CPU architecture, then put the binary somewhere stable on `PATH`.
macOS builds from source.

Linux:

```sh
mkdir -p ~/.local/bin
install -m 755 ./latch ~/.local/bin/latch
export PATH="$HOME/.local/bin:$PATH"
```

Add `~/.local/bin` to the shell profile if it is not already there.

Windows: place `latch.exe` in a stable folder such as
`%LOCALAPPDATA%\Programs\Latch` and add that folder to `PATH`, or call the
full path to `latch.exe` in the next steps. `latch install` records the
current executable path, so move the binary to its final location before
registering autostart.

Check the binary starts:

```sh
latch status
```

### Build from source

Requirements:

- Rust stable toolchain (MSVC toolchain on Windows).
- Linux build libraries: `pkg-config`, WebKitGTK 4.1, GTK 3, libsoup 3, and
  JavaScriptCoreGTK 4.1 development packages. On Debian/Ubuntu:

```sh
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
  libjavascriptcoregtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev
```

- Windows uses the WebView2 runtime, which is present on current Windows 10
  and 11 systems. macOS uses WKWebView from the OS.

From the repository checkout:

```sh
CARGO_NET_OFFLINE=false cargo build --release
```

The repository's `.cargo/config.toml` defaults Cargo to offline mode, hence
the `CARGO_NET_OFFLINE=false` override for a machine without the crate cache.
The binary is `target/release/latch` on Linux/macOS and
`target\release\latch.exe` on Windows.

## 2. Register autostart and open the vault

Register the login service first:

```sh
latch install
```

`latch install` sets up a systemd user unit on Linux (with an XDG autostart
fallback), a per-user `Run` registry value on Windows, and a
`~/Library/LaunchAgents/com.latch.app.plist` LaunchAgent on macOS. On Linux it
also enables and starts the service.

Start Latch if it is not already running: use `latch` to open the window and
tray right away, or `latch --background` for tray-only. Once the login service
is running, open the window from the tray icon instead of starting a second
copy. `latch serve` runs a headless HTTP service with no window or tray.

Check the service with:

```sh
latch status
```

After the vault exists and the service is running, the output should include
`exists=true` and `serving=true`. Before the vault is created, `exists=false`
is expected.

## 3. Let the human create the vault and agent

The human does these steps in the Latch window:

1. Create the master password (8+ characters). There is no recovery if it is
   lost.
2. Add secrets on the Secrets screen.
3. Create an agent on the Agents screen and tick the secrets it may read.
4. Optionally allow commands for that agent and secret. Otherwise the first
   new command waits for approval.

After the human has created the vault, an AI agent can read the secret names,
create agents, allow commands, and connect configs with the CLI. The CLI needs
the vault to be readable from `keystore.key`, which exists after the first
setup or unlock. If the vault was restored from a backup and `keystore.key`
is missing, ask the human to open Latch and unlock once with the master
password first.

Useful CLI commands:

```sh
latch secret list
latch agent create NAME --secrets SECRET_NAME,SECOND_SECRET --role "What it does"
latch secret allow SECRET_NAME --agent NAME --cmd "curl https://api.example.com/*"
latch secret rules SECRET_NAME --agent NAME
latch agent pause NAME
latch agent resume NAME
latch agent rotate NAME
```

`latch secret list` prints secret names, masks, and hit counts only. Command
rules are per agent and per secret, use argv directly with no shell, and
support exact strings or `*` globs in arguments. Keep rules as narrow as the
task allows.

## 4. Connect the MCP server

Run Connect from the Latch window, or run the CLI using the installed binary
so the generated config records its stable absolute path:

```sh
latch connect --agent NAME --client OpenCode
```

or:

```sh
latch connect --agent NAME --client Claude
```

What this does:

- `OpenCode` writes or merges an `mcp.latch` entry in
  `~/.config/opencode/opencode.json`.
- `Claude` writes or merges an `mcpServers.latch` entry in `~/.claude.json`.
- Both entries launch `latch mcp --agent NAME` over stdio. The client config
  contains the executable and argument list only. No agent token or secret
  value is written into it.
- The agent token stays in the private Latch data dir under `agents/`, and
  the MCP helper re-reads it on every call, so rotating an agent token takes
  effect without restarting the client.
- If the agent's credential file is missing, `connect` mints a fresh token
  and updates the agent's token hash.

For any other MCP client, configure a stdio server with:

- command: the absolute path to the `latch` executable
- arguments: `mcp --agent NAME`

Use an absolute path because desktop clients often do not inherit your shell
`PATH`. Do not configure an HTTP URL or put a token in the client config.

Restart the agent client session after connecting so it loads the new MCP
server.

## 5. Verify the MCP connection

After restarting the client, confirm the `latch` MCP server is present and
offers these tools:

- `list_secrets`: lists only the secret names, group, hit count, and last
  fetch time that this agent is allowed to see. It never returns values.
- `run_with_secret`: runs a command with one secret injected into an
  environment variable. The response contains scrubbed output and the exit
  code, never the raw secret.
- `get_secret`: intentionally disabled. It returns an error and must not be
  enabled or emulated.

A safe smoke test is to call `list_secrets` first, then call
`run_with_secret` with an allowlisted command or a harmless check such as:

```json
{
  "name": "SECRET_NAME",
  "command": ["python3", "-c", "import os; print('ok' if os.environ.get('SECRET_NAME') else 'missing')"],
  "env_var": "SECRET_NAME"
}
```

That prints only `ok` or `missing`. If `python3` is not allowlisted for that
agent and secret, the call waits for the human to approve it once in Latch or
the notification. Never pass a command that prints the secret value.

Check the daemon itself with:

```sh
latch status
```

`serving=true` means the local service has the vault loaded. `uiLocked=true`
only means the window is sealed; it does not stop the service from serving
connected agents.

## 6. Troubleshooting

- `latch-mcp: no credential for agent 'NAME'`: run `latch connect --agent
  NAME --client ...` again, or use Connect in the Latch window. Make sure the
  human has created the vault and opened Latch at least once.
- `cannot reach latch socket` or `cannot reach latch endpoint`: the daemon is
  not running. Start Latch (`latch --background`, `latch`, or the installed
  login service) and confirm `latch status` shows `serving=true`. Also make
  sure any `LATCH_HOME` override matches the environment the daemon uses.
- `vault is locked` or an unlock error: open Latch and unlock with the master
  password. Restored backups need one unlock to recreate `keystore.key`.
- Agent paused or denied: resume it with `latch agent resume NAME`, or check
  the allowed secret scope and command rules with `latch secret list` and
  `latch secret rules SECRET_NAME --agent NAME`.
- Command waits for approval: tell the human to approve or deny it in the
  Latch window or desktop notification. No answer in two minutes denies it.
- Wrong data dir: Linux uses `~/.local/share/latch` (or
  `$XDG_DATA_HOME/latch`), macOS uses `~/Library/Application Support/Latch`,
  and Windows uses `%LOCALAPPDATA%\Latch`. `LATCH_HOME` overrides all of them.

## Data and config reference

- Latch data dir: `vault.enc`, `keystore.key`, `config.json`, `agents/NAME.token`,
  and `latch.sock` on Linux and macOS. Keep all of it private.
- OpenCode config written by Connect: `~/.config/opencode/opencode.json`.
- Claude config written by Connect: `~/.claude.json`.
- Backups contain only `vault.enc`. After restoring, reconnect agents so
  their credential files exist on the new machine.
