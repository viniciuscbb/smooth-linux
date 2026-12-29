<div align="center">

<h1>Smooth for Linux</h1>

<p><strong>Unofficial Linux port of <a href="https://github.com/fursonek/smooth">fursonek/smooth</a></strong> — a floating glass bar of islands and a central dynamic pill that expands into everything you need.</p>

<p>
  🇺🇸 <strong>English</strong> | 🇧🇷 <a href="README.pt-BR.md">Português (Brasil)</a>
</p>

<p>
  <img src="https://img.shields.io/badge/platform-Linux%20(X11)-blue" alt="Linux X11">
  <img src="https://img.shields.io/badge/tested%20on-Zorin%20OS%2018.2%20%2F%20GNOME%2046-15a6f0" alt="Zorin OS 18.2">
  <img src="https://img.shields.io/badge/rust-pure%20Rust-orange" alt="Pure Rust">
  <img src="https://img.shields.io/badge/license-GPL--3.0-green" alt="GPL-3.0">
</p>

</div>

> **Note:** This is an **unofficial community port to Linux** based on the original Windows 11 project **[Smooth](https://github.com/fursonek/smooth)** by **[@fursonek](https://github.com/fursonek)**. All credit for the original concept, design system, spring physics, core logic, and visual identity belongs to the original author and contributors. This fork keeps `crates/core` and `crates/shapes` intact, tunes the springs in `crates/motion` for Linux and replaces the Windows compositor and OS layer with a **pure-Rust Linux backend** (zero C `-dev` headers required).

---

## Previews

<p align="center">
  <img src="docs/images/linux-bar-dark.png" width="100%" alt="Smooth for Linux floating bar (dark theme)">
</p>

<p align="center">
  <img src="docs/images/linux-home.png" width="48%" alt="Home panel with music, timer, stash, calendar and notifications">
  <img src="docs/images/linux-quick.png" width="48%" alt="Quick settings panel with Wi-Fi, Bluetooth, audio and brightness">
</p>

---

## Features

- **Floating glass bar with islands (horizontal or vertical):** place the bar on **Bottom, Top, Left, or Right**, arrange islands into **Left / Middle / Right** zones or **Classic** layout, optionally add a **full-width glass strip** behind the bar, and configure bars per screen. Includes apps (with **per-app PipeWire scroll volume**, live audio/muted icon badges, unread badges/progress bars, Trash drop target, and right-click app mute), status/clock/weather/keyboard layout/Bluetooth battery rings, memory, CPU, **GPU** (`nvidia-smi` / DRM), disk, network, **virtual desktops** (EWMH), AI plan limits (Claude Desktop, Claude Code, Codex, T3 Code, Orca, custom JSON/HTTPS), GitHub activity, screen time, wallpaper, and **Show Desktop** (`_NET_SHOWING_DESKTOP`).
- **Pure-Rust CPU & optional GPU (OpenGL ES / EGL) compositor:** `tiny-skia` + `cosmic-text` retained scene graph with analytical springs from `smooth-motion`, spring-tracked dock lens magnification, pixel-aligned scroll strips with smooth edge fades, XComposite live behind-window glass blur & vibrant wallpaper glass, studio Gaussian shadows, zero-copy 4-slot MIT-SHM X11 blits, XRandR 60–120 Hz phase-locked frame pacing, plus an **optional runtime-loaded OpenGL ES 2.0 / EGL GPU backend** (`Settings → Appearance → Renderer`, zero C `-dev` headers, automatic CPU fallback).
- **Dynamic central pill & corner notifications:** shows currently playing media (MPRIS2, with local & HTTPS cover art, **synced lyrics** via `lrclib.net`, hover controls, progress line, and exact `SetPosition` scrubbing) with animated waveform, running timer/stopwatch, upcoming calendar & personal events with reminders, notifications (in the pill or **corner notification cards** with `v0.7.1` instant delivery), **X11 window attention** alerts/auto-focus (e.g. Dota 2 match found), system & **per-app scroll volume HUD**, mic/camera privacy indicator, finished downloads, Caps/Num Lock hints, ephemeral one-time login codes, and instant screenshot previews caught via XFixes + `Print`.
- **Home panel, Standalone Calendar & Quick Markdown Notes:** media player with seeking & lyrics, timer/stopwatch & focus mode, clipboard stash (drag & drop files/images/text, QR codes, optional `tesseract` OCR), to-do list, **Quick Markdown/TXT notes** (plain `.md` files auto-saved in `~/.local/share/smooth/notes/` with a split-pane Markdown workspace, interactive clickable checkboxes, formatting chips, and Start search integration), notifications, and calendar (with second lunar/Islamic/Hebrew/Persian calendar and multilingual natural-language quick-add).
- **Start & Search (`Super` / `Super+S` / `Super+X` / `Ctrl+Esc`):** drag-and-drop **Start folders**, **A–Z list** with app categories, 3 sizes & 3 positions, installed `.desktop` apps, Flatpaks, Steam games (deduplicated), recent files, calculator (`5,000`, decimal-comma & date math like `today + 90`), custom search engines, web shortcuts (`timer 10` / `temporizador 10`, `yt lo-fi`, `gh rust`), accent-insensitive search with habit learning, native Linux system settings pages (`gnome-control-center`, `zorin-appearance`, `gnome-system-monitor`, `baobab`, `update-manager`), and **Super+X** system tools menu.
- **Clipboard History (`Super`+`V`):** instant event-driven XFixes watcher for texts, links (with **QR code** preview), colors (hex/rgb/hsl), files, and image thumbnails (with optional `tesseract` OCR) via `xclip`, with Clear-all, configurable retention/limit, and per-row Copy/Keep/Delete actions, automatically skipping password managers and unpinned login codes.
- **Alt+Tab Switcher (+ `Alt+\`` same-app):** visual window switcher with live thumbnails (including minimized windows), centered partial last rows, keyboard typing filter, arrow navigation, `Del`/`Ctrl+W` or hover `×` to close cleanly, per-screen / bar-anchored options, and instant switch on `Alt` release — also usable over full-screen games when enabled.
- **Quick Settings (`Super`+`A` / `Super+B` / `Super+Ctrl+V`):** Wi-Fi with active rescan (`nmcli`), lazy-scanned Bluetooth with **battery rings** (`bluetoothctl` / `UPower`), audio outputs & real per-app PipeWire volume/mute mixer (`wpctl` / `pw-dump`), brightness (`xrandr`), direct Night Light, Dark Mode, VPN, Hotspot, Airplane & Mic Mute tiles, **ejectable USB drives** (`udisksctl`), crosshair color picker with `Esc` cancel, background-threaded power profiles (`powerprofilesctl`), system tray (StatusNotifierItem), and session actions (incl. Hibernate). **Settings** includes instant search, import/export, and live `config.toml` reload.
- **Built-in Linux window & icon matching:** inspired by [PeppoDev/icon-matcher](https://github.com/PeppoDev/icon-matcher), matches X11 windows to `.desktop` entries across three tiers (deterministic `StartupWMClass`/`X-Flatpak`/Steam → executable/AppImage/`env` unwrapping → heuristic scoring), reads both Freedesktop (`theme/size/cat`) and WhiteSur/Papirus (`theme/cat/size`) icon layouts, supports extensionless AppImage icons, and falls back to X11 `_NET_WM_ICON` directly from the window.
- **Crash-safe dock, top-bar & keybinding guard:** hides `zorin-dash@zorinos.com`, `zorin-taskbar@zorinos.com`, `dash-to-dock`, `ubuntu-dock`, `dash-to-panel`, and `dock-from-dash`, installs a minimal companion extension (`smooth-hide-panel@smooth-linux`) to hide GNOME's built-in top bar while Smooth runs, reserves work area cleanly via a WM-managed EWMH `_NET_WM_STRUT_PARTIAL` dock window so maximised apps stop right beside Smooth on any edge, supports auto-hide edge reveal (`When in the way` / `Always`), and backs up conflicting GNOME shortcuts in `~/.local/share/smooth/keys.json`. A detached watchdog (`--guard` / `--watch`) and `--restore` automatically restore everything on exit or crash.
- **40 languages, RTL & native theming:** speaks **40 languages** (including right-to-left Arabic & Persian) with automatic locale detection, GNOME keyboard layout awareness for natural-language dates/timers, and GNOME/Zorin light/dark mode, accent color, clock format, animations setting, and wallpaper sync.

---

## Requirements & Compatibility

- **Session:** **X11** (`echo $XDG_SESSION_TYPE` should print `x11`). *Wayland is not yet supported.*
- **Tested on:** **Zorin OS 18.2** (Ubuntu 24.04 base, GNOME Shell 46.0, X11).
- **Build dependencies:** Only **Rust** (1.90+) and a C linker (`build-essential` / `gcc`). No GTK/X11/Cairo `-dev` packages needed.
- **Optional runtime CLI tools** (usually preinstalled on Ubuntu/Zorin/GNOME):

| Feature | Tool |
|---|---|
| Clipboard history | `xclip` |
| Audio volume / per-app mixer / privacy | `wpctl`, `pw-dump` (PipeWire) |
| Wi-Fi & network | `nmcli` (NetworkManager) |
| Bluetooth | `bluetoothctl` (BlueZ) |
| External monitor brightness | `xrandr` |
| Power profiles | `powerprofilesctl` |
| Dock hide/restore & theme sync | `gnome-extensions`, `gsettings` |
| Notifications | `dbus-monitor` |
| Optional GPU backend | Runtime `libEGL.so.1` + `libGLESv2.so.2` (standard Mesa/NVIDIA drivers) |
| Removable drive eject | `udisksctl` (UDisks2) |
| Optional image OCR | `tesseract` |
| GPU metrics | `nvidia-smi` / Linux `/sys/class/drm` (`amdgpu` / `hwmon`) |

On Ubuntu / Zorin OS / Debian, install anything missing with:

```bash
sudo apt install -y build-essential git xclip
```

---

## Step-by-Step Tutorial

### 1. Install Rust (if you don't have it)

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

### 2. Clone and Build

```bash
git clone https://github.com/viniciuscbb/smooth-linux.git
cd smooth-linux
cargo build --release
```

The compiled binary will be at `./target/release/smooth`.

### 3. Try It Safely First (`--try`)

Run Smooth **alongside** your current dock without hiding anything or taking over global shortcuts:

```bash
./target/release/smooth --try
```

To close it:

```bash
./target/release/smooth --quit
```

### 4. Install as Your Native System Bar

Copy the binary to `~/.local/bin/smooth` and create a desktop menu entry (`~/.local/share/applications/smooth.desktop`):

```bash
./target/release/smooth --install
```

Start it in the background **replacing your current Zorin/GNOME dock**:

```bash
nohup ~/.local/bin/smooth >/dev/null 2>&1 & disown
```

> Make sure `~/.local/bin` is in your `PATH`, or always invoke it as `~/.local/bin/smooth`.

### 5. Start Automatically on Login

Right-click the bar → **Settings → General** → enable **Start with system**.  
This creates `~/.config/autostart/smooth.desktop`.

### 6. CLI Reference

| Command | Description |
|---|---|
| `smooth` | Start replacing your dock (or open Settings if already running) |
| `smooth --try` | Test mode beside your existing dock (nothing hidden, no keys grabbed) |
| `smooth --install` | Atomically install to `~/.local/bin/smooth` + desktop shortcut |
| `smooth --quit` | Stop the running instance cleanly and restore the system dock |
| `smooth --restore` | Force-restore previously disabled GNOME/Zorin dock extensions |
| `smooth --uninstall` | Restore the system dock and remove binary, shortcut, and autostart |
| `smooth --render <view> <out.png>` | Render any view offline (e.g. `bar`, `home`, `start`, `quick`, `clips`) |
| `smooth --version` | Print version |

### 7. Restore Your Original Dock / Uninstall

```bash
# Stop Smooth and bring back the Zorin/GNOME dock immediately
~/.local/bin/smooth --quit

# Manual fallback if needed
~/.local/bin/smooth --restore
# or directly:
gnome-extensions enable zorin-dash@zorinos.com
gnome-extensions enable zorin-taskbar@zorinos.com

# Full uninstall
~/.local/bin/smooth --uninstall
```

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| <kbd>Super</kbd> / <kbd>Super</kbd>+<kbd>S</kbd> / <kbd>Ctrl</kbd>+<kbd>Esc</kbd> | Open Start & Search |
| <kbd>Super</kbd>+<kbd>1</kbd>…<kbd>9</kbd> | Focus/launch app on the bar (+<kbd>Shift</kbd> for new window) |
| <kbd>Super</kbd>+<kbd>A</kbd> | Open Quick Settings |
| <kbd>Super</kbd>+<kbd>N</kbd> | Open Notifications |
| <kbd>Super</kbd>+<kbd>B</kbd> | Focus system tray icons in Quick Settings |
| <kbd>Super</kbd>+<kbd>V</kbd> | Open Clipboard History |
| <kbd>Super</kbd>+<kbd>Ctrl</kbd>+<kbd>V</kbd> | Open Sound & per-app PipeWire mixer |
| <kbd>Alt</kbd>+<kbd>Tab</kbd> | Open window switcher (type to filter, <kbd>Del</kbd> closes) |
| Volume keys | Show Smooth pill volume HUD |
| <kbd>Print</kbd> | Capture screenshot into central pill |
| Middle-click on app | New window (or close app if enabled in Settings) |
| Right-click on bar / icon | Context menu |

Each shortcut can be toggled in **Settings**.

---

## Architecture

| Crate | Role | Status |
|---|---|---|
| [`crates/motion`](crates/motion) | Interruptible analytical springs | Tuned for Linux |
| [`crates/shapes`](crates/shapes) | Color, wallpaper palette extraction, geometry | Kept from upstream |
| [`crates/core`](crates/core) | Pure app logic (layout, search, tasks, config, i18n, feeds) | Kept from upstream |
| [`crates/compose`](crates/compose) | Retained scene graph, glass/shadow cache, `tiny-skia` + `cosmic-text` renderer, vector icons | Rewritten for Linux (pure Rust) |
| [`crates/platform`](crates/platform) | X11 windows, MPRIS2, PipeWire, NetworkManager, BlueZ, desktop/icon matcher, Zorin dock guard | Rewritten for Linux |
| [`crates/shell`](crates/shell) | X11 ARGB32 windowing, XShape click-through, event loop, views, IPC | Ported to Linux |

User configuration and data live in `~/.local/share/smooth/` (override with `SMOOTH_HOME`).

### Testing the Platform Layer

```bash
cargo test --workspace
cargo run --profile fast -p smooth-platform --example probe -- all
```

---

## Known Limitations

- **X11 only:** Wayland sessions are not yet supported (no Wayland layer-shell backend yet).
- **Self-update is disabled on Linux:** pull the latest changes and run `cargo build --release && ./target/release/smooth --install`.
- **Software compositing:** while heavily optimized with dirty-rect blits and glass/mask caching (~1.15 ms warm frames), full-screen rapid animations may use slightly more CPU than a GPU compositor.

---

## Credits & Attribution

- **Original project:** **[Smooth](https://github.com/fursonek/smooth)** created by **[@fursonek](https://github.com/fursonek)** and contributors. This Linux port would not exist without their incredible design, spring engine, and clean multi-crate architecture.
- **Linux window & icon matching inspiration:** **[icon-matcher](https://github.com/PeppoDev/icon-matcher)** by **[@PeppoDev](https://github.com/PeppoDev)** — inspired the deterministic + heuristic `WM_CLASS`/title matching strategy and `icons-matched/` compatibility.
- **Weather data:** [Open-Meteo](https://open-meteo.com) (CC BY 4.0).
- **Linux rendering stack:** `tiny-skia`, `cosmic-text`, `resvg`, `image`, `x11rb`, `zbus`, `ureq`, `rusqlite`.

---

## License

Like the original repository, Smooth for Linux is free software licensed under the **[GNU GPL v3.0](LICENSE)**.  
The `motion`, `shapes`, and `compose` crates are dual-licensed under MIT or Apache 2.0.

Smooth for Linux is an independent community project and is not affiliated with or endorsed by Microsoft, Zorin OS, or the GNOME Project.
