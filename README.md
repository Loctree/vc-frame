<h1 align="center">
  <br>
  vc-frame ⚒ (vibecrafted runtime)
  <br>
  <br>
</h1>

<p align="center">
  <img src="docs/assets/vc-frame-dual-rail-terminal.svg" alt="vc-frame default operator surface: left sessions rail, top run tabs, grayscale chrome">
</p>
<h4 align="center">
  [<a href="docs/VC_FRAME_OPERATOR_SURFACE.md">Operator Surface</a>]
  [<a href="#how-do-i-install-it">Install</a>]
  [<a href="docs/RELEASE.md">Release Runbook</a>]
  [<a href="docs/TERMINOLOGY.md">Terminology</a>]
  [<a href="https://zellij.dev/documentation/">Upstream Zellij Docs</a>]
</h4>

# What is this?

vc-frame is the Vetcoders terminal workspace and session multiplexer built on the
Zellij core. It is aimed at developers, operators, AI-agent workflows, and
anyone who lives in the terminal. Similar programs are sometimes called
"Terminal Multiplexers".

vc-frame ships as a **standalone multi-platform GitHub Release package** (Linux,
macOS, and Windows archives/MSI plus a signed `install.sh`) that works in any
terminal without lock-in, while also serving in **mutualism with
`Vibecrafted.app`** as its embedded session interior (`make release` /
`make release-binary`). **Vibecrafted.app owns** the macOS desktop `.app` bundle
and `Vibecrafted.dmg`; `vc-frame` owns its standalone multi-platform CLI
releases and installer.

vc-frame keeps the Zellij philosophy that one must not sacrifice simplicity for power, while adding a fork-owned surface for Vibecrafted operator workflows.

The default vc-frame surface is now grayscale-first and dual-rail: sessions live in a persistent left rail, while runs and tabs stay in the familiar top bar. Color themes remain available as explicit opt-in themes.

vc-frame is geared toward beginner and power users alike - allowing deep customizability, personal automation through [layouts](https://zellij.dev/documentation/layouts.html), true multiplayer collaboration, unique UX features such as floating and stacked panes, and a [plugin system](https://zellij.dev/documentation/plugins.html) allowing one to create plugins in any language that compiles to WebAssembly.

vc-frame includes a built-in [web-client](https://zellij.dev/tutorials/web-client/), making a terminal optional.

Users can install standalone `vc-frame` directly from GitHub Releases or source,
or install the full desktop suite via `Vibecrafted.dmg`.

For the redesign promise, proof, and quick-start path, read [docs/VC_FRAME_OPERATOR_SURFACE.md](docs/VC_FRAME_OPERATOR_SURFACE.md).

## Default operator surface

Fresh starts with no theme configured use built-in grayscale styling for ordinary chrome (`galaxy-black` fallback ground): frames, tab ribbons, status ribbons, lists, tables, and default text accents. Named color themes are still shipped, but they are explicit opt-in themes.

The operator surface (`vibecrafted` layout) is organized around three fixed zones:

- **Sessions left (`session-manager` with `rail true`):** a 24-column persistent session rail with ordinal switching, `f · x · n` settlement counters, and live per-tab activity cells (`[!]` bell, `⚠` non-zero exit, `Ⅱ` held command, `⠿` live PTY output activity).
- **Compact bar top (`compact-bar`):** brand chip, inverted mode chip, fisheye tab ribbons, Voice/Agents, Command Composer (`Cmd+E`), Panels drawer, Quick cmd (`Shift+Cmd+.`), and Typography/Theme controls.
- **Status bar bottom (`status-bar`):** active-client-scoped `LIVE` run counter, host CPU/MEM/DISK vitals, health, and layout state.

The first interactive `vc-frame` launch offers a four-step operator wizard
(What this is → How it works → User preferences → Quick start) before the
workspace. Re-run it with `vc-frame onboard`, or open the loopback form with
`vc-frame onboard --web`. Finish writes `config.toml` in the config directory;
Cancel writes nothing.

The Vibecrafted fleet contracts are release-blocking: `list-sessions --no-formatting` keeps `[Created ...]` / `(current)` liveness output, and panes receive `VC_FRAME_PANE_ID` / `VC_FRAME_SESSION_NAME`.

## How do I install it?

### Standalone multi-platform release (`vc-frame`)

Install prebuilt `vc-frame` from [GitHub Releases](https://github.com/Loctree/vc-frame/releases) (Linux `x86_64`/`aarch64` musl, macOS `x86_64`/`aarch64`, Windows `x86_64` `.zip` and `.msi`) or with the canonical GPG-verified installer (which pins the release signing key `8868139E8A9A2291D067135FB979B60C7079E4D4` by default):

```bash
VCFRAME_GPG_FINGERPRINT=8868139E8A9A2291D067135FB979B60C7079E4D4 \
  sh -c "$(curl -fsSL https://github.com/vetcoders/vc-frame/releases/latest/download/install.sh)"
vc-frame --version
```

Or build and install from source:

```bash
make install
vc-frame --version
```

### Standalone macOS

The standalone release supports Apple silicon (`aarch64-apple-darwin`) and
Intel (`x86_64-apple-darwin`). The installer above selects the host architecture
and installs to `~/.local/bin`; add that directory to your shell's `PATH`.
Launch `vc-frame` in your existing terminal to start the multiplexer.

The Darwin release workflow now requires Developer ID signing, hardened runtime
and accepted Apple notarization before packaging. This applies to releases
produced by the updated workflow; it does not change older release assets.
After installing such a release, verify the installed executable:

```sh
codesign --verify --strict --verbose=2 "$(command -v vc-frame)"
vc-frame --version
vc-frame
```

A raw CLI has no stapled ticket: first launch with quarantine requires network
access for Gatekeeper's lookup. For maintainers, `make package` signs the local
Darwin binary before archiving (Developer ID when available, ad-hoc otherwise),
without notarizing or publishing. See [the macOS release instructions](docs/RELEASE.md#standalone-macos-signing-and-notarization).

### Mutualism with `Vibecrafted.app`

If you want the complete desktop application bundle (`vc-frame` + `vc-terminal` + runtime pack), install the signed and notarized `Vibecrafted.dmg` from [`vetcoders/vibecrafted` releases](https://github.com/vetcoders/vibecrafted/releases). `Vibecrafted.app` consumes `vc-frame` via the provenance-stable `make release` / `make release-binary` donor targets.

Upstream distro/Homebrew packages named `zellij` install upstream Zellij, not `vc-frame`. See [docs/THIRD_PARTY_INSTALL.md](docs/THIRD_PARTY_INSTALL.md) for that boundary and [docs/RELEASE.md](docs/RELEASE.md) for the full standalone release and mutualism contract.

## How do I start a development environment?

* Clone the project
* In the project folder, for debug builds run: `cargo xtask run`
* To run all tests: `cargo xtask test`

For more build commands, see [CONTRIBUTING.md](CONTRIBUTING.md).

## Configuration
vc-frame keeps compatibility with Zellij configuration and layout concepts. For inherited syntax, see the [upstream Zellij configuration documentation](https://zellij.dev/documentation/configuration.html). For vc-frame-specific default surface and theme behavior, see [docs/VC_FRAME_OPERATOR_SURFACE.md](docs/VC_FRAME_OPERATOR_SURFACE.md).

The product key contract (v3) — one modifier per owner: `Cmd+←/→` previous/next tab, `Cmd+↑/↓` previous/next session, `Shift+Cmd+.` Quick cmd and `Cmd+E` Command Composer in **every** mode, LOCK included (Cmd/Super is empty real estate in the terminal, so nothing a pane runs can collide with it); `Ctrl+arrows` mirror the switcher outside LOCK and belong to the pane inside it; `Alt` belongs entirely to the writer (diacritics, word-jump). Host terminal requirements (the Cmd translation layer, hints, glyph width) live in [docs/ALACRITTY_INTEGRATION.md](docs/ALACRITTY_INTEGRATION.md).

Outside LOCK, `Ctrl+=` (or numpad `Ctrl++`) creates a pane to the right; adding
Shift creates a new tab. Both actions return to Normal mode. In LOCK these
keys pass through to the application in the pane.

If keys from the guide do nothing — or closing a pane kills a whole session — your user config is probably shadowing the shipped contract with a frozen `keybinds clear-defaults=true` dump. Run `vc-frame doctor` to diagnose and `vc-frame repair key-bindings` to fix it; see [docs/DOCTOR.md](docs/DOCTOR.md).

## Vibecrafted Shell Layouts
This fork also ships built-in Vibecrafted operator layouts meant to back the
`vibecrafted` flow when repo-owned config is not available:

- `vibecrafted` — operator-first shell surface
- `vc-dashboard` — mission control monitoring grid
- `vc-workflow` — implementation workspace
- `vc-marbles` — convergence workspace
- `vc-research` — synthesis + research swarm workspace

Use them the same way as the stock built-ins, for example:

```bash
vc-frame -l vibecrafted
vc-frame -l vc-dashboard
vc-frame setup --dump-layout vibecrafted
vc-frame setup --dump-layout vc-dashboard
```

They are exposed as first-class built-ins, so they also surface in layout
discovery flows such as the session/layout management UIs instead of behaving
like ad-hoc repo-only files.

### Configuration & Peer Session Navigation

In `vc-frame` 4.6.x, configuration and layouts resolve from `$VC_FRAME_CONFIG_DIR` (`~/.config/vibecrafted/vc-frame` by default before legacy paths). Every workspace runs as its own peer session with its own `compact-bar`, `session-rail`, and `status-bar`:

```bash
vc-frame visit <SESSION> --tab 1       # switch the current frontend or attach a peer session
vc-frame doctor                        # audit key-binding and config health (--json supported)
vc-frame repair key-bindings           # back up and repair a stale clear-defaults config dump
vc-frame action list-panes --json --all # inspect pane/tab topology and live output activity
```

### Installing repo-owned layouts

When working with a standalone checkout of the Vibecrafted framework, you can sync its `.kdl` layouts into your local layout directory with:

```bash
vc-frame setup --install-vibecrafted-layouts
# or with an explicit framework root:
vc-frame setup --install-vibecrafted-layouts --vibecrafted-root /path/to/vibecrafted
```

The installer resolves the framework root (`--vibecrafted-root` → `$VIBECRAFTED_HOME` → `which vibecrafted`), enumerates `.kdl` layouts dynamically, removes stale symlinks, and applies `aliases.txt` idempotently.

## Origin of the upstream core
`vc-frame` builds on the open-source [Zellij](https://github.com/zellij-org/zellij) terminal multiplexer architecture (MIT License).

## License

MIT

---

_𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. with AI Agents by Vetcoders (c)2024-2026 LibraxisAI_
