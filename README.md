# Latch

Aris's personal secret vault. It stores API keys and tokens for his apps and for
his AI agents (Ethel first), and serves them locally. Built with Rust, GTK4 and
WebKitGTK6, in the same style as ArisOS. The design mockups it was ported from
live in `Designs/mockups/`.

## First setup

1. Latch starts at login (systemd user service) and sits in the tray. Click its
   tray icon, or run `latch`, to open the window.
2. First open asks you to create a master password (8+ characters). This is the
   vault password. Pick a real one you will remember, there is no recovery.
3. Create an agent on the Agents screen first (name it, tick whichever secrets
   it may read now, or leave them all unticked and allow keys later).
4. Add your secrets on the Secrets screen whenever you are ready, and allow
   them to the agent from its Edit button. Then use the agent's Connect button
   and pick your client (OpenCode or Claude). Latch writes the client config
   for you and stores the agent token in a private file only the built-in
   helper program reads. The token never sits in the client config and never
   passes through chat.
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
  service (systemd user unit `latch.service`, autostart desktop entry as a
  fallback when systemd refuses).

Useful command line, for a terminal when the window is closed:

- `latch status`
- `latch agent create NAME --secrets KEY1,KEY2`
- `latch agent pause|resume|rotate NAME`
- `latch secret set NAME` with the value in `LATCH_SECRET_VALUE`
- `latch connect --agent NAME --client OpenCode`

## Locking, honestly

Locking the vault UI only seals the screen. The service keeps serving agents
while sealed, which is deliberate: an agent should never stall because a
window timed out. Serving stops only when Latch quits, or when you pause an
agent's token (Agents screen, tray menu, or the command line above).

After the first unlock, the derived vault key is kept in a private file
(`keystore.key`, owner read/write only) so the service can be serving again
after a reboot without you typing the password first. That file is the thing
to protect: anyone who can read it as your user can read the vault. This is a
solo-machine vault. It stops accidents, like a token landing in chat, it is
not a seal against another program already running as you with bad intent.

## Security notes and current limits

- Vault file: PBKDF2-HMAC-SHA256 (600,000 rounds) + ChaCha20-Poly1305 (ring).
- Agent tokens are stored hashed (SHA-256). The app can never show a token
  again after creation, it only shows a short fingerprint. Rotating is how a
  lost token gets replaced.
- The HTTP endpoint binds 127.0.0.1:8443 (plain HTTP, this machine only).
  LAN access and HTTPS from the mockups are not built yet. Do not expose this
  port beyond loopback until they are.
- Every fetch is written to the serve log (Settings of the vault: who got
  what, when). Pausing a token cuts access at once, including from the tray.
- Webhook alerts (Settings) POST a small JSON event to your URL on blocked
  hits and token rotations, if you enable those events.

## Data locations

- Vault and keys: `~/.local/share/latch/` (`vault.enc`, `keystore.key`,
  per-agent credential files under `agents/`, all owner-only).
- Set `LATCH_HOME` to keep a separate vault (used by tests).

## Build

```sh
cargo build --release
cp target/release/latch ~/.local/bin/latch
latch install
```

Needs GTK4 and WebKitGTK 6 development libraries at build time
(`gtk4`, `webkitgtk-6.0` via pkg-config).
