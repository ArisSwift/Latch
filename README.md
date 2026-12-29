# Latch

Latch is a local secret vault for apps and AI agents. It stores API keys and
tokens and serves them locally over an owner-only channel. It is built with
Rust, tao and wry over the system webview. The design mockups it was ported
from live in `Designs/mockups/`.

## Install

For a step-by-step install and MCP setup checklist written for both people
and AI coding agents, read [INSTALL.md](INSTALL.md).

Release binaries are provided for Linux, Windows and macOS. Put the `latch`
binary on your `PATH`, run `latch install`, then open Latch and follow the
first setup below. The build-from-source steps are at the bottom of this
file.

To publish a release, push a version tag such as `v0.1.0`. CI builds the
Linux, Windows and macOS binaries and attaches them to the GitHub Release for
that tag.

## First setup

1. Latch starts at login (systemd user service on Linux, per-user Run key
   on Windows, LaunchAgent on macOS) and sits in the tray. Click its tray
   icon, or run `latch`, to open the window.
2. First open asks you to create a master password (8+ characters). This is the
   vault password. Pick a real one you will remember, there is no recovery.
3. Create an agent on the Agents screen first (name it, tick whichever secrets
   it may read now, or leave them all unticked and allow keys later).
4. Add your secrets on the Secrets screen whenever you are ready, and allow
   them to the agent from its Edit button. Then use the agent's Connect button
   and pick your client (OpenCode, Claude, or another MCP client). Latch
   writes the client config for you and stores the agent token in a private
   file only the built-in helper program reads. The token never sits in the
   client config and never passes through chat.
5. Restart your agent client session so it picks up the new MCP server. The
   agent then has exactly two tools: `list_secrets` (names only) and
   `run_with_secret`, which runs a command with the key injected into its
   environment. Secret values are never returned to the agent, so they never
   enter its chat, thoughts, or session history. There is deliberately no
   tool that hands a value to the model.

## Backup and restore

```sh
latch backup PATH     # copy the encrypted vault file to PATH
latch restore PATH    # asks for a typed yes, copies PATH over the vault
```

Restore first copies any current vault to `vault.enc.bak` inside the data
dir, so a bad restore never leaves you without the previous vault. Only
`vault.enc` is backed up or restored. Your keystore file and keyring entries
are deliberately NOT backed up, because the vault key is derived from your
master password: after a restore you unlock with that password and Latch
stores the key afresh. Agent credential files for the MCP helper also stay
behind, run Connect again for an agent after restoring onto a new machine.

## How it runs

- `latch` opens the window, the tray icon and the service together.
- `latch --background` runs the service and tray with the window hidden. This
  is what the login service runs. Clicking the tray icon opens the window.
  Closing the window hides it to the tray, it does not quit. Use Quit Latch in
  the tray menu to stop everything.
- `latch serve` runs only the HTTP service, no window or tray (for servers
  and tests).
- `latch mcp --agent NAME` is the MCP server agents talk to over stdio. You
  normally never run this by hand, your client config launches it.
- `latch install` / `latch uninstall` add or remove the start-at-login
  service: systemd user unit `latch.service` on Linux (autostart desktop
  entry as a fallback when systemd refuses), the per-user `Run` registry key
  on Windows, and a `com.latch.app` LaunchAgent plist on macOS.

Useful command line, for a terminal when the window is closed:

- `latch status`
- `latch secret list` (names, masks and hit counts only)
- `latch secret set NAME` with the value in `LATCH_SECRET_VALUE` and optional `LATCH_SECRET_GROUP`
- `latch secret allow NAME --agent AGENT --cmd "curl https://api.example.com/*"` (optional `--host`)
- `latch secret rules NAME --agent AGENT`
- `latch agent create NAME --secrets KEY1,KEY2 [--role TEXT]`
- `latch agent pause|resume|rotate NAME`
- `latch connect --agent NAME --client OpenCode|Claude`
- `latch agent token NAME` (prints a token, keep it private)
- `latch init` and `latch unlock` read the master password from `LATCH_PASSWORD`; run them yourself in a private terminal

## Locking, honestly

Locking seals only the window. The service keeps serving agents while sealed,
which is deliberate: an agent should never stall because the UI timed out.
Serving stops only when Latch quits, or when you pause an agent's token
(Agents screen, tray menu, or the command line above).

After the first unlock, the derived vault key is kept in a private file
(`keystore.key`, owner read/write only) so the service can be serving again
after a reboot without you typing the password first. Latch deliberately
does not use any system wallet, neither KDE Wallet nor GNOME Keyring nor
the Secret Service behind them, so no wallet prompt or locked wallet can
ever stall boot serving. (Linux vaults built by older versions that stored the
key in a keyring instead are migrated back to the file on load.) That
stored key is the thing to protect: anyone who can read it as your
user, or who is sitting at your unlocked desktop, can reach the vault. This
is a solo-machine vault. It stops accidents, like a key landing in chat, it
is not a seal against another program already running as you with bad intent.
There is no password recovery, ever.

## Security notes and current limits

- Vault file: PBKDF2-HMAC-SHA256 (600,000 rounds) + ChaCha20-Poly1305 (ring).
- Agent tokens are stored hashed (SHA-256) for authentication. The usable
  token itself lives only in each agent's private credential file
  (owner-only, read by the MCP helper on every call), which is why the
  unlocked window can Reveal or Copy it and `latch agent token NAME` can
  print it in your own terminal. Rotating replaces it everywhere at once.
- Agents never receive secret values. The MCP server offers only
  `list_secrets` (names and metadata) and `run_with_secret` (runs a command
  with the value injected into its environment). `get_secret` is disabled
  by design, because anything returned to a model enters its context, chat
  history, and provider logs.
- The daemon enforces a per-agent, per-secret command allowlist before any
  value leaves the vault: default deny, program plus exact or glob-matched
  arguments, optional pinned host for network tools. Shells, interpreters,
  `env` and `printenv` are blocked unless you explicitly allow them for that
  agent and secret. Commands run as argv directly (never through a shell
  Latch adds), in a clean environment containing only a minimal PATH for the
  platform and the one secret, with a 30 second timeout and a 64 KiB cap per
  output stream.
- The first use of a command that is not allowlisted does not run. It waits
  up to two minutes for your decision from the desktop notification buttons
  or the banner in the Latch window (approve once, approve always, or deny).
  No answer means deny, and approving while sealed is allowed, because the
  unlocked desktop session itself is the gate there, the same trust as the
  tray emergency pause. Every run, approval, and denial is written to the
  serve log with agent, secret name, command, and result, never values.
- Output scrubbing: stdout and stderr are collected into one buffer and the
  plain value plus its base64, hex, and URL-encoded forms, including values
  split across lines or streams, are replaced with `[REDACTED]` before
  anything returns to the agent. The same scrub is applied to serve log
  entries and webhook payloads. Honest limit: an allowed command could still
  transform a key in a way no scrubber recognises, so the allowlist and your
  approval are the real protection, not the redaction.
- Transports: on Linux and macOS agent traffic between the MCP helper and
  the service rides a Unix socket (`latch.sock` in the data dir, socket
  owner-only, directory owner-only), which websites cannot reach. On Windows
  the helper uses the loopback TCP endpoint below, sending its per-call agent
  token on every request because Windows has no Unix socket there. The TCP
  endpoint on 127.0.0.1:8443 remains for local tooling and is hardened: a
  valid agent token is required on every route (constant-time compare), any
  Origin header is rejected, Host must be 127.0.0.1 or localhost on the
  bound port, no CORS headers are ever sent, and failed token attempts are
  rate limited per source. It is still plain HTTP on loopback only. LAN
  access and HTTPS from the mockups are not built yet. Do not expose this
  port beyond loopback until they are.
- Webhook alerts (Settings) POST a small JSON event to your URL on blocked
  hits and token rotations, if you enable those events. Payloads carry names
  and statuses only, scrubbed like everything else. Use an HTTPS URL if the
  endpoint is reachable from the internet.
- Backups contain only `vault.enc`. Keyring entries, the keystore fallback
  file, and agent credential files are never backed up, because the key is
  re-derived from your master password on restore, and agents reconnect with
  fresh credentials afterwards.

## Data locations

- Linux: `~/.local/share/latch/` (or `$XDG_DATA_HOME/latch`).
- macOS: `~/Library/Application Support/Latch/`.
- Windows: `%LOCALAPPDATA%\Latch\`.
- Any platform: `LATCH_HOME` overrides the data dir (used by tests). The
  vault and keys live there: `vault.enc`, the agent socket `latch.sock` on
  Linux and macOS, per-agent credential files under `agents/`, all
  owner-only on Unix. The vault key itself lives in `keystore.key` there,
  owner-only, by design. Latch does not use any system wallet.

## Build

Release binaries are built for Linux, Windows and macOS. To build from source:

```sh
CARGO_NET_OFFLINE=false cargo build --release
mkdir -p ~/.local/bin
cp target/release/latch ~/.local/bin/latch
latch install
```

`.cargo/config.toml` defaults Cargo to offline mode for local development, so
set `CARGO_NET_OFFLINE=false` for a first build on a fresh machine. Windows
builds to `target\release\latch.exe` and needs the MSVC toolchain plus the
WebView2 runtime; macOS needs the Xcode command line tools.

On Linux it needs WebKitGTK 4.1 and GTK 3 development libraries at build time
(`webkit2gtk-4.1`, `gtk+-3.0`, `libsoup-3.0`, `javascriptcoregtk-4.1` via
pkg-config; on Debian/Ubuntu the packages are `libwebkit2gtk-4.1-dev`,
`libgtk-3-dev`, `libsoup-3.0-dev`, `libjavascriptcoregtk-4.1-dev`,
`libxdo-dev`, `libssl-dev` and `librsvg2-dev`). See [INSTALL.md](INSTALL.md)
for the full setup guide and troubleshooting.

## License

Latch is source-available for personal, non-commercial use. You may not sell or
redistribute the Software or its binaries, and sharing is limited to linking
to the official GitHub repository. Read [LICENSE](LICENSE) for the full terms.
