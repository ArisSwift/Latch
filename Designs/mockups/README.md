# Latch overhaul mockups

Restructure of the three original designs in `../secret_vault`, `../agent_access_tokens`
and `../vault_settings_endpoint`, using the colours and motion from
`../latch_design_system.md`. Nothing in the originals was edited.

## Screens

| File | Screen | Notes |
| --- | --- | --- |
| `01-vault-login.html` | Vault login (new) | Was not in the originals. Sealed state drawn inside the app window, same rail dimmed behind it. |
| `02-secrets.html` | Secrets grid | Was `secret_vault`. Reveal, copy, filters and test serve all work in the mockup. |
| `03-agents.html` | Agents and tokens | Was `agent_access_tokens`. Pause, rotate, copy and filters work. Connect panel added 2026-12-13: pick an agent and a client, Latch writes a token-free config snippet pointing at the `latch-mcp` helper. The token lives in a private store only the helper reads, never in the client config, so the agent cannot read it into chat by accident. Create Agent added later the same day, first as an inline form, then turned into a modal dialog: the top button opens it, and each card gained an Edit button opening the same modal prefilled with that agent, so which keys an agent may read can be changed any time. The key pick list is built from one vault secrets list in the script (the real app feeds it from the Secrets screen), so keys added later appear there automatically. |
| `04-settings.html` | Settings and endpoint | Was `vault_settings_endpoint`. Toggles, webhook test and kill switch work. Seal now jumps to the login screen. |
| `index.html` | Board | Links to all four. |
| `latch.css` | Shared styles | Vanilla CSS only. |

Fake keys in these mockups are the same invented samples from the originals. No real
secret appears here.

## What changed from the originals, and why

1. **One app window instead of three web pages.** The originals are standalone pages
   with their own header each. Latch will run as a Rust + GTK4 + WebKitGTK6 window
   (the ArisOS stack), so the mockups now draw that window: a fixed left rail
   (Secrets, Agents and Tokens, Settings, endpoint status, Lock vault) and one main
   pane that swaps content. In the real app this is one `gtk::Stack` with three
   webviews, or one webview with three views. The rail never moves between screens.
2. **Top pill nav is gone.** It became the left rail. The endpoint status pill and a
   new Lock vault button moved into the rail foot, where they stay visible on every
   screen. Lock vault jumps to the login screen.
3. **Login screen made from scratch.** `01-vault-login.html` is the sealed state of
   the same window, not a blank page: the rail sits dimmed behind the unlock card.
   It says the important true thing from the settings design, agents keep being
   served while the UI is sealed, shows the endpoint still live, and counts attempts
   left. In the real app this screen is the UI lock only; the serving endpoint keeps
   running behind it, exactly as the settings screen describes.
4. **Grid cards everywhere, tightened.** Secrets stay a 3 column card grid and agents
   a 2 column grid, because token cards carry more text. Cards got a dashed add card
   at the end of the secrets grid so adding is visible without opening anything.
   The old slide over drawers (add secret, issue token) stay planned for the real
   app, docked over the main pane, not whole new pages.
5. **Serve log became rows, not a table.** Same information, smaller footprint under
   the agents grid, and it wraps on narrow windows instead of scrolling sideways.
6. **No CDN, no Tailwind, no icon font.** The originals load Tailwind and two Google
   Fonts from the internet. A webview app may run offline, so the mockups use one
   local stylesheet, system font fallbacks with the Latch font names first (Mulish,
   Instrument Sans, Spline Sans Mono if bundled later), and inline SVG icons. When
   this gets built for real, the markup ports as drawn; only the fake data becomes
   real bindings to Rust.
7. **Kept as was:** the dark Latch palette, flat surfaces with 1px borders and no
   shadows, 12px card corners, light blue primary actions, green only for live
   status, red only for the kill switch and blocked hits, and motion limited to
   transform and opacity with a reduced motion fallback.

## How this maps to the Rust build (suggested, Aris decides)

- Window: `gtk4` + `webkit6`, pages served through a custom URI scheme, same as
  ArisOS. Pages talk to Rust through WebKit script message handlers.
- One webview, three views switched by the rail, plus the sealed view in front.
  Switching views must not reload the page, so search text and reveal states survive.
- The serving endpoint (`vault.local:8443` in the mockups) is a separate concern
  from the UI lock. Sealing the UI must never stop the endpoint.
- Reveal auto hides after 30 seconds (settings toggle) and the UI auto seals after
  15 minutes. Both timers live in Rust, not in the page, so a closed or reloaded
  webview cannot keep a key on screen.
