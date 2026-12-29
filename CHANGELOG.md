# Changes

What is under a version here becomes the text of its release, and what the program shows before it updates. So it is written for
those who use Smooth: what they will notice, in plain words.

## 0.7.1 (Linux Port)

Ported upstream **`v0.7.0`** and **`v0.7.1`** natively to Linux (X11 / GNOME / PipeWire / NetworkManager / BlueZ / UDisks2), while preserving 100% of our Linux-exclusive features and performance optimizations:

### New from upstream `0.7.0` & `0.7.1` (adapted to Linux)
- **Vertical bar & flexible layout:** place the bar on **Bottom, Top, Left, or Right**, arrange islands into **Left, Middle, and Right** zones (or pick the **Classic** layout), set custom distance from screen edge, enable a **full-width glass strip** behind the bar (`Off` / `When maximised` / `Always`), lock or reset the layout, and customize per-monitor bar visibility, auto-hide, and islands.
- **40 languages & full RTL layout:** expanded from 16 to **40 languages** including right-to-left mirroring, shaping, and caret navigation for Arabic & Persian, with clean non-Windows Linux terminology across all catalogs.
- **Graphics card (GPU) & Virtual Desktops islands + compact meters:** new **GPU island** reading load, VRAM, and temperature via `nvidia-smi` and Linux `/sys/class/drm` (`amdgpu` / `hwmon`), **Virtual Desktops island** (dots or numbers, wheel switching, click to open overview / switch, right-click to add/close) via EWMH `_NET_NUMBER_OF_DESKTOPS` / `_NET_CURRENT_DESKTOP`, compact & number-only meter styles, and configurable **mouse wheel over the bar** (volume or virtual desktops).
- **Dynamic Pill & Notifications upgrades:** **synced song lyrics** via `lrclib.net` (in the pill and Home Lyrics tab), **standalone player** mode, **new song flashes**, **hover music controls** on the pill, **song progress line**, **finished downloads watcher** (`~/Downloads`), **Caps Lock / Num Lock / output switch hints**, **configurable pill at rest** (Greeting, Date, Weather, Your own words, Only a dot, Nothing), **corner notification cards** (`↖ ↗ ↙ ↘` in addition to the pill), **instant notification delivery** & deep-click activation (`v0.7.1`), **per-screen notification routing**, **over-fullscreen alerts**, **event reminders** with video-call join links, **quiet while screen-shared**, and **window/tray flash alerts**.
- **Start Menu folders, A–Z list, sizes & places:** organize Start pins into **drag-and-drop folders**, switch all apps between Grid and **A–Z Letter List** (with `.desktop` Categories), pick 3 sizes and 3 open positions, customize the Start button (Smooth / Squares / Picture / Hidden), show Documents/Downloads/Pictures shortcuts beside power, **Super+X** system tools menu, custom search engines, date arithmetic (`today + 90`), and search habit learning.
- **Apps, badges, progress & Trash:** **unread badge counts & progress bars** via Unity `com.canonical.Unity.LauncherEntry` D-Bus + StatusNotifierItem, **one icon per window** (with optional titles), **recently used apps**, **Trash / Recycle Bin** on the bar (`gio trash`), **desktop/app drag-and-drop**, **Shift+click** new window, **Peek at windows**, configurable hover previews, dot/line/off running indicators, **rounded square icons**, and **Super+Shift+Left/Right** window tiling/screen hopping + **Alt+`** same-app switcher.
- **Home, Calendar, Weather, Clipboard & Quick Settings:** **standalone Calendar panel** (click clock), **second calendar** (Lunar, Islamic, Hebrew, Persian, etc.), **stopwatch**, ringing timer with **5-minute snooze**, **7-day + hourly weather** with UV index, sunrise/sunset, and **Air Quality**, **QR codes** for copied links, **OCR text extraction** from images (via `tesseract` when installed), **RGB/HSL colour formats**, **removable USB/disk ejection** (`udisksctl`), **Bluetooth device battery rings** (BlueZ `Battery1` / `UPower`), **keyboard layout indicator & switcher** (`xkblayout-state` / `gsettings`), **Dark Mode / Hotspot / VPN / Airplane / Microphone mute** quick tiles, **Settings search bar**, **import/export settings**, live `config.toml` reload, and **OpenCode / GitHub Copilot / Orca** AI agent & limit tracking alongside Claude Code, Claude Desktop, Codex, and T3 Code.

### Preserved Linux-exclusive features
- **Per-app PipeWire scroll volume + unclipped live audio dock badge** (now unified with `v0.7.1`'s `Volume` wheel setting & Pill HUD, enabled by default on Linux) and right-click `Mute app` / `Unmute app`.
- **Quick Markdown / TXT Notes** (`~/.local/share/smooth/notes/*.md`): Home `Notes` tab, Start search integration, and split-pane Markdown workspace with interactive checkboxes.
- **Optional OpenGL ES 2.0 / EGL GPU compositor backend** (`Settings → Appearance → Renderer`, zero C `-dev` headers, automatic CPU fallback).
- **X11 Window Attention modes** (`Settings → Notifications → Window attention`: `Notify`, `Bring to front`, `Bar only`) working in both the Dynamic Pill and the new corner notification card.
- **Instant MIT-SHM XComposite Live glass**, **zero-stutter fullscreen gaming**, **fast boot startup**, **live `nmcli monitor` network sync**, **instant Flatpak/Telegram launch**, **Numpad/ABNT2 dead keys**, **`icon-matcher` 3-tier matching**, and **crash-safe GNOME/Zorin dock & top-bar guard**.

## 0.6.0 (Linux Port)

Ported all upstream `v0.6.0` features and fixes natively to Linux (X11 / GNOME / PipeWire / NetworkManager / BlueZ), including:
- All **16 languages** with automatic `LC_ALL`/`LC_MESSAGES`/`LANG` detection and GNOME `org.gnome.desktop.input-sources` keyboard layout parsing for multilingual natural-language dates & timers.
- **Show desktop** corner island wired to EWMH `_NET_SHOWING_DESKTOP`.
- Global shortcuts **Super+N** (Notifications), **Super+Ctrl+V** (Sound & PipeWire per-app mixer), **Ctrl+Esc** (Start), and **Super / Alt+Tab** support over fullscreen games, backed by the crash-safe GNOME keybinding guard.
- Clipboard **Clear all** and per-row **Copy / Keep / Delete** buttons, plus ephemeral login codes (never written to disk unless pinned).
- **Claude Desktop** (`plan-usage-history.json`) support on Linux (XDG, `~/.config/Claude`, Flatpak) alongside clean **Claude Code** connect/disconnect (`claude_undo`), plus newest Codex session tracking.
- Active Wi-Fi rescan (`nmcli --rescan yes`), background-threaded power profiles, lazy Bluetooth/disk/notification polling (`dbus-monitor` automatically stops when notifications are disabled), non-modal Settings, minimized window previews in Alt+Tab, click-cover-to-open-player, pixel-aligned scroll strips, and clean non-Windows terminology across all 16 language catalogs.
- **Native X11 XDND v5 drag-and-drop** (`take.rs`): drag screenshots, files, or text directly out of the pill or clipboard history across all monitors into any Linux application (`text/uri-list`, `x-special/gnome-copied-files`, `image/png`, `UTF8_STRING`, with automatic `INCR` support for large images and smooth velocity-tilted drag preview).
- **Bottom-up dock reveal/hide animation** (`play.rs`, `glass.rs`, `scene.rs`): bound each island's `Carrier` pivot to its screen-edge resting anchor (`glass.rest`), preserved normalized anchors during `pop_in`, fixed `Prop::Rotation` radians-to-degrees conversion, and added interruptible `Carrier::enter`/`leave` transitions so the dock smoothly rises from below the bottom edge.
- **Reliable GNOME top-panel hiding** (`taskbar.rs`): upgraded `smooth-hide-panel@smooth-linux` to collapse height to 0, disable input region/struts, track `monitors-changed` and `Main.panel`, queue activation in `gsettings`, and auto-enable as soon as GNOME Shell reloads.
- **Real X11 Live glass blur & crisp Wallpaper glass** (`backdrop.rs`, `wallpaper.rs`, `scene.rs`, `jobs.rs`): implemented true behind-the-window XComposite live blur (`Fundo: Ao vivo`) at quarter resolution with occlusion culling, workspace filtering, alpha-blended CSD windows, FNV-1a change detection, and `1.55×` Acrylic saturation; upgraded `Papel de parede` glass to sharper quarter-res bilinear frosted blur with corrected BGRA saturation, GNOME `.xml` / solid-color / empty-dark-URI wallpaper support, monotonic `Bitmap.id` cache keys, and live `dconf watch` desktop wallpaper/theme tracking.
- **Full X11 Numpad, Caps Lock, AltGr, and ABNT2 dead-key typing** (`win.rs`): fixed keypad digits/operators/ABNT2 comma with live `Num Lock` modifier detection, Latin-1 (`ç`/`Ç`), dead-key composition, and `MappingNotify` keymap reload.
- **High-FPS compositor & frame-pacing optimization** (`scene.rs`, `effect.rs`, `overlay.rs`, `win.rs`, `app.rs`, `util.rs`): replaced exact-size scratch pixmaps with zero-allocation byte buffer pools, added a zero-alloc analytical rounded-corner clipper (skipping >98% of interior pixels), fused wallpaper sampling + vertical glass tint + specular sheen into a single 32-bit SWAR integer scanline pass, added a fast 32-bit SWAR bilinear blitter with transparent-span skipping, switched drop shadows to pooled 4× single-channel alpha blur, reused `GlassCache` across rigid-body animations (`Carrier::enter`/`leave`, `pop_in`/`pop_out`, `lift`, `press`), upgraded X11 presentation to a 4-slot MIT-SHM ring buffer with streaming RGBA→BGRA conversion and zero intermediate frame copies, fixed `WAKE_PIPE` phantom wakeups in `pump_x11()`, added XRandR native display refresh-rate detection (60–120 Hz) with phase-locked `ppoll` nanosecond frame pacing, and deferred background live-backdrop refreshes while animations are in flight.
- **Instant Live backdrop & zero hover shadow halo** (`backdrop.rs`, `scene.rs`, `wins.rs`, `jobs.rs`, `overlay.rs`, `app.rs`): switched `LiveCapturer` to front-to-back pixel occlusion culling + zero-copy MIT-SHM `shm::get_image` (stopping after the frontmost maximized 32-bit window in ~2 ms instead of reading hidden windows behind it), watched `_NET_CURRENT_DESKTOP` / `_NET_CLIENT_LIST_STACKING` / live `ConfigureNotify`, removed Caret-blocked backdrop deferrals and updated immediately on window switches and menu opens, kept Live/Wallpaper backdrops screen-locked during animations, and cached soft studio Gaussian shadows (`ShadowCache` + quarter-res blurred morph shadow) so hover lift never shows a hard grey border.
- **Zero-stutter fullscreen game enter & exit** (`keys.rs`, `taskbar.rs`, `backdrop.rs`, `wins.rs`, `app.rs`): separated user GNOME `gsettings` shortcut state from temporary game-mode X11 key grabs so entering/leaving fullscreen never spawns `gsettings` or freezes GNOME Shell, stopped calling synchronous `taskbar::hide()` (`gnome-extensions`) on game exit, skipped XComposite `NameWindowPixmap`/`shm::get_image` readback on `_NET_WM_STATE_FULLSCREEN` windows, detected fullscreen immediately on `Foreground`/`Moved` before `s.raise()` so Mutter unredirection is never interrupted, and ignored override-redirect `ConfigureNotify` self-echoes.
- **Per-app dock volume on scroll + live audio badge** (`audio.rs`, `state.rs`, `bar.rs`, `input.rs`, `menu.rs`, `ui.rs`): reads PipeWire stream `Props` (`channelVolumes`/`mute`) and PIDs directly from `pw-dump` with zero extra subprocesses, shows a crisp accent/muted speaker badge on dock app icons that magnifies in lockstep with the icon, adjusts that single app's volume on scroll wheel with a dynamic **Per-App Volume Pill HUD** (`Pill::AppVolume`) and spring micro-bounce, and adds **Mute app / Unmute app** to the app right-click menu.
- **Quick Markdown / TXT Notes** (`notes.rs`, `views/notes.rs`, `views/home.rs`, `search.rs`): plain `.md` / `.txt` notes auto-saved atomically in `~/.local/share/smooth/notes/` (zero lock-in), integrated into the **Home panel** (`Notes` tab with quick capture), **Start search**, and a dedicated split-pane **Markdown Notes workspace** with live search, pinning, interactive clickable `- [ ]` / `- [x]` checkboxes, `#` / `##` headings, bullets, quotes, code blocks, formatting chips, copy Markdown, external editor launch, and open folder.
- **Optional OpenGL ES 2.0 / EGL GPU compositor backend** (`gpu.rs`, `overlay.rs`, `win.rs`, `settings.rs`): pure-Rust runtime `dlopen` loader for `libX11.so.6`, `libEGL.so.1`, and `libGLESv2.so.2` (zero C `-dev` build headers) matching the window's 32-bit ARGB `visual32`, rendering analytical GLSL SDF frosted glass + screen-locked backdrop + specular sheen + rim, analytical SDF soft drop shadows, hardware bilinear textured quads with VRAM layer texture caching and nested rounded clips/scroll edge fades, selectable under **Settings → Appearance → Renderer** (`CPU` / `GPU (OpenGL)`) with automatic safe fallback to CPU.
- **Fast boot startup, live network detection & instant Flatpak/Telegram launch** (`main.rs`, `app.rs`, `win.rs`, `taskbar.rs`, `painter.rs`, `power.rs`, `net.rs`, `apps.rs`, `util.rs`, `install.rs`):
  - Catches `SIGTERM`/`SIGINT`/`SIGHUP` on logout/reboot/shutdown and writes `gsettings`/`dconf` fallbacks in `taskbar::restore()` so the native Zorin/GNOME taskbar & top bar are never left hidden across a reboot.
  - Presents Smooth's first frame BEFORE asynchronously hiding the native taskbar (`taskbar::hide_async`), eliminates the redundant boot `restore → hide` flip-flop, loads essential UI/fallback fonts via fast `fc-match` (~15 ms instead of scanning thousands of system font files on cold boot), removes synchronous `powerprofilesctl` from `power::battery()`, collapses `system_look()` into a single `gsettings list-recursively` call, and installs autostart with `X-GNOME-Autostart-Phase=Panel` & `StartupNotify=false`.
  - Forces `LC_ALL=C` on `nmcli`/`bluetoothctl` (fixing localized `"conectado"`/`"habilitado"` parsing), supports `connected (externally)`, publishes Wi-Fi/Ethernet status before probing BlueZ, and watches `nmcli monitor` with fast early-boot retries so network status updates immediately at login.
  - Strips `DESKTOP_AUTOSTART_ID`, `DESKTOP_STARTUP_ID`, `GIO_LAUNCHED_DESKTOP_FILE`, and `GIO_LAUNCHED_DESKTOP_FILE_PID` from spawned child apps (fixing ~50 s Flatpak/Qt/Telegram session-registration stalls), detaches launched apps with `setsid` and `$HOME`/`Path=` working directory, cleans empty Flatpak `@@u %U @@` / `--file-forwarding` / trailing `--` tokens from `Exec=`, and wakes already-running `DBusActivatable=true` apps (like Telegram in the tray) directly via `org.freedesktop.Application.Activate`.
- **Window attention / urgency alerts & optional auto-focus for games and apps** (`wins.rs`, `app.rs`, `bar.rs`, `acts.rs`, `settings.rs`): watches X11 `_NET_WM_STATE_DEMANDS_ATTENTION` and ICCCM `WM_HINTS` `UrgencyHint` on all open windows (e.g. Dota 2 match found, Discord, Steam) with a 3-mode setting under **Settings → Notifications → Window attention**: **Notify** (hops dock icon, lights amber indicator dot, and displays a clickable Dynamic Pill alert to jump straight to the window), **Bring to front** (automatically switches workspace and raises the window above everything via pager `_NET_ACTIVE_WINDOW`, just like Windows), or **Bar only**.

### Upstream 0.6.0 notes

### New

- Smooth speaks 16 languages: English, Czech, German, Spanish, French, Italian, Hungarian, Polish, Portuguese, Vietnamese, Turkish,
  Russian, Japanese, Korean, and Chinese in both ways of writing. It follows the language of Windows, or the one you choose under
  Settings → General.
- "Dentist tomorrow 3pm" works in all of them, and so does a timer. Smooth also understands the languages of the keyboards you have
  installed.
- A button in the corner shows the desktop, and a second click brings your windows back. Turn on "Show desktop" under Settings → Bar →
  Islands. It can be dragged along the bar like the others.
- Win and Alt+Tab can open Smooth in full-screen games too. They follow what you chose under Settings → Shortcuts.
- Win+N opens the notifications, Win+Ctrl+V the volume of each app, and Ctrl+Esc opens Start.
- The clipboard list has a button that clears everything you did not keep, and buttons to copy, keep and delete on the chosen row.
- The limits of Claude can come from the Claude app, without Claude Code. Choose it under Settings → AI limits.
- A click on the cover or the title of a song opens its player.
- Alt+Tab shows a picture of minimized windows.
- Your own events count down in the pill, not only those from calendar links.
- The list of Wi-Fi networks has a button to look again.
- Every download comes with a checksum and a proof that it was built from the public code.

### Better

- The settings stay open next to other windows, so you can look something up while you change them.
- Login codes from notifications are not written to the disk, unless you keep one. Those that older versions kept there are removed.
- Notifications are read only while something shows them, and only when there are new ones.
- The bars of the player follow the music, also when it is quiet or plays on another output.
- Live wallpapers keep moving while a panel is open.
- Panels leave the disks and the power settings alone until something shows them, so they open faster.
- Search finds names with more accents without typing them, and knows more kinds of web addresses.
- Chinese, Japanese and Korean text is drawn inside the field while you compose it.
- Removing Smooth leaves nothing behind that it added elsewhere.
- The language no longer depends on your region. With Windows in English, Smooth is in English.

### Fixed

- The Start menu of Windows should no longer open together with ours. That happened with games like Counter-Strike 2, on a busy PC, and
  next to PowerToys. If it still does for you, tell us in which game.
- Start opens only when Win was pressed alone, not after a longer shortcut.
- The taskbar of Windows hides also when Smooth starts before it. A restart of Explorer is no longer held up, and icons in the background
  come back after it.
- With space reserved for the bar, windows end where it begins again.
- The bar stays while the menu of an icon in the background is open. Their menus open next to them, and a double click reaches them.
- Notifications of Windows make their sound again.
- Smooth joins WPA3 and older WPA networks, and keeps a saved network when joining fails.
- The brightness of a laptop screen is right on battery, and quick settings notice the charger and waking up.
- Previews of windows come back after the graphics driver was reset.
- A window closed in Alt+Tab no longer leaves a gap, and a last row that is not full stands in the middle.
- "Draw on it" opens the picture in newer versions of the Snipping Tool.
- Space on a button no longer types a space into the search field as well.
- Cleared notifications stay cleared.
- The pill names only programs that really use the microphone.
- The limits of Codex come from the newest session of the account you use.
- Events that repeat once a quarter, every two weeks or on extra dates show on the right days.
- Login codes that look like a year are found, and telephone numbers are not taken for one.
- The calculator reads 5,000 as five thousand, and a price is no longer taken for a time.
- A copy of more than 500 files is kept whole.
- "Run as administrator" keeps what a shortcut hands to its program.
- Steam games are in Start once, not twice.

More than fifty people made this version. For the languages, thank you @AlexBrin, @ltwpzhg3794-cmyk, @NikolaJyun, @giorno3247, @nazunamoe,
@networkchannel, @pavelsiller, @ardakrt, @aquirozdev, @DeadforKen, @miguepaintball, @VitorAf0nso, @luh3o, @recn1, @23xjzjdfqif123175,
@Carpethuret and @Taekominami! For everything else, thank you @4i8, @9050nasser, @AakashMutum, @adityasinha-4real, @akashsaladi,
@benoitzelsmann, @BlackSoul1337, @CJKaufman, @cremedebacuri, @Danielxpj, @daviddimi, @demacrook, @DizaDesire, @dxrk666, @fransobral,
@GOLDSTEALTH, @Hasher95, @Incognito391, @Istiak-ahamed, @lemon079, @lunar-me, @mirpri, @MMETehrani, @Normolo, @p4c1f1cu5, @pyrosensei,
@RevKM, @rudycelekli, @saltlake002, @ssh-gaurav, @uqruu8, @vijaydotin, @vladimirdeynichenko, @VoolFI71, @webtools-dotcom, @X1nDi, @Xiasts,
@yrCodem, @yuvrajsarvaiya505-lgtm, @damian5602, @melkor2193 and @brnmadalena, and everyone who wrote down what went wrong!

## 0.5.0

### New

- Icons of programs in the background can be pinned to the bar. Choose "Pin icons" in quick settings, or go to Settings → Bar → Tray
  icons.
- With a bar on every screen, each can show only the apps that have a window there. It is "Open apps" under Settings → Bar.
- Panels can float beside the bar, so nothing on it moves when they open. Turn on "Floating panels" under Settings → Bar.
- The preview of a player has buttons for previous, pause and next, and they reach that player and no other.
- The volume of each app is one click away: the arrow next to the volume in quick settings.
- The size of the app icons on the bar can be chosen, from 16 to 32 pixels.
- A middle click can close an app instead of opening a new window. There is a switch for it under Settings → Bar.
- The disk island can show how busy the disk is instead of the free space.
- The accent can be the one of Windows. That also follows programs with moving wallpapers when they set it.
- The brightness of a screen that shows HDR can be changed.

### Better

- Search finds files on all disks when Windows is set to index them.
- New programs show up in Start within seconds, and uninstalled ones leave it.
- A click on a notification opens what it is about when the program says where that is.
- The bar steps aside for more games, not only those from Steam.
- Another tab or another page of the settings changes only what is new, and the rest no longer blinks. Changing a colour or a size no
  longer takes you back to the top of the page.
- Icons in the notification area are sharp.
- A picture of the wallpaper stands in for the glass on Windows 10, and the icons there are no longer empty boxes. Smooth is still made
  for Windows 11.

### Fixed

- SourceTree and other programs that show their progress on the taskbar no longer crash at their start.
- Menus of icons in the background stay open, and the bar no longer covers their last entries.
- Pinned profiles of Chrome and Brave have their own icon, open, and keep their windows to themselves.
- The bar comes back over maximized windows that draw their own title bar.
- Programs that dim the screen or draw on it no longer make the bar go away.
- Alt+Tab goes to the previous window even when the pointer lies over another one.
- Turning off the bar on other screens no longer crashes Smooth when the settings are open on one of them.
- A laptop beside a bigger screen has its brightness back, and a screen that cannot be dimmed no longer dims another one.
- Events made in other time zones show at the right time. Events on weekdays stay away from the weekend, and those that give their length
  have one.
- "timer 1.5h" runs for an hour and a half, not for fifteen hours.
- A screenshot flies into the pill once, not twice.
- The preview of a colour stays in sight while you pick it.

Most of this was made by people who joined in since the last version. Thank you @yanexx01, @W4L0KI, @marotherwise, @ardakrt, @till-tus,
@AetherLapse, @usopp-sama, @VitorAf0nso, @desmonub, @juminai, @MihCWats, @samu-el, @Kukzze, @yrCodem, @uqruu8, @arex6240,
@Jnyananjan, @dlndaii, @n3vzery, @electr0x0 and everyone who wrote down what went wrong!

## 0.4.1

### Fixed

- Maximized windows end where the bar begins. The space for the bar was not kept before, so it covered their edge.
- Pinned programs like Steam and Proton VPN have their icon back, and open with a click.
- Icons of programs in the background stay in the list. Some of them, Proton VPN for one, were gone after a moment.
- Windows of programs that run as administrator come back when you click them on the bar.
- Pins keep the order they have on the Windows taskbar, also when some of the programs are open already.
- Smooth no longer closes right after its start on some versions of Windows when there are a few notifications.
- The bar no longer waits for the Windows taskbar to answer. That could make it hang, most of all on older versions of Windows 11.
- Events that repeat every month show all their dates, and "the second Tuesday" or "the last working day" are understood.

### Better

- Win+B goes to the icons of programs in the background. The arrow keys move between them, and Shift+F10 or the menu key opens their
  menu.

Most of this comes from people who found the cause or sent the fix. Thank you @sakazux, @sh-ayu, @pyrosensei, @pabloescobar-reborn,
@sivasaiboggu and @MortezaFp!

## 0.4.0

### New

- Win+V opens what you copied: texts, links, colours, files, and pictures large enough to see. Type to search, and Enter puts it
  right where you were typing. What you need often can be kept for good.
- A screenshot flies into the pill and waits there for a few seconds. Drag it into a chat or a folder, or point at it for a closer
  look and draw on it. It goes away by itself and stays in the list. If you would rather not see it, there is a switch under
  *Settings → Notifications*.
- Everything in the list can be dragged out into any program.

### Better

- The bar no longer comes out over a game or a video in full screen when the pointer gets to the edge of the screen.

## 0.3.1

### Better

- A program started from Start, from search or from the bar has the keyboard at once. Before, you often had to click into it first,
  most of all with browsers.

## 0.3.0

### New

- The menu of an app in Start and in search opens the location of its file, and uninstalls it after a question. Apps from the Store
  also have a way to their settings there.
- The menu of an app on the bar opens the location of its file too.

### Better

- Menus over a panel are frosted, so that the text under them no longer shines through.

## 0.2.0

The first version to download, and the first that can replace itself with the next one.

### New

- Smooth looks for new versions. The pill says when there is one, a click shows what is new, and one more click brings it. If the
  new version does not start, the old one takes its place again.
- Windows can be moved by dragging their preview out of the bar, also to another screen.
- The agents of T3 Code can speak up in the pill when they need an answer. It is off until you switch it on under Notifications.
- Apps found by searching can be pinned to Start.

### Better

- Alt+Tab lays windows out wider than tall, so two or three of them are next to each other.
- A bar that hides comes back faster, and spreads out from where the pointer is.
- AI limits take less room: small rings on the bar, everything else after a click.
