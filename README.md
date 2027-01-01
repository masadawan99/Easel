# Easel

A Rust desktop client for Ubuntu amd64, **unofficial, not affiliated with Figma**. Easel embeds Chromium through the cef crate and renders a local HTML strip in a separate CEF BrowserView. Figma runs as the web app.

## Install

Download the `.deb` from the [latest release](https://github.com/masadawan99/Easel/releases/latest), or build it yourself (below). Then, from its folder, run

```sh
sudo apt install ./easel_*.deb
easel
```

The desktop entry registers a handler for `figma://` links. If another client is the default, select Easel in the desktop chooser or run `xdg-mime default easel.desktop x-scheme-handler/figma`. Launching `easel 'figma://design/KEY/Name'` or passing an HTTPS Figma URL opens a tab. The first launch starts on Files.

## Build and test

Use amd64 Debian 13 or Ubuntu 26.04 with Rust 1.100, Cargo, a C toolchain, binutils and dpkg-dev. Allow several GB of disk space. The lockfile selects cef and cef-dll-sys 158.1.1+158.0.7. The sys build script fetches the CEF binary distribution. For a cached distribution set CEF_PATH to its flattened cef-rs directory with archive.json, libcef.so, headers and locales.

```sh
cargo test --locked --no-default-features --lib
cargo check --locked --features cef/dox
packaging/build-deb.sh
dpkg-deb -I easel_*.deb
dpkg-deb -c easel_*.deb
```

The first command exercises routing, session transitions, fonts, plugin manifests and notification filtering without Chromium. DejaVu Sans enables the positive font test. The second checks Rust types without linking. The package build uses thin LTO, one codegen unit and stripped symbols. The script expects the default Cargo build directory and writes `easel_0.2.1_amd64.deb` here. It uses t64 library names with older alternatives where appropriate. Verify dependencies on a clean target and check `ldd /opt/easel/libcef.so` for missing libraries.

The executable uses an origin-relative library search path. The package includes a per-executable AppArmor user namespace allowance for Ubuntu. The profile otherwise runs unconfined. Chromium's sandbox stays enabled. When supplied by CEF, the Linux sandbox helper is installed root-owned with mode 4755. **Only package trusted CEF artifacts.** Without the helper the kernel must permit unprivileged user namespaces. Keep the sandbox enabled when diagnosing launch failures. Easel configures no remote debugging port.

## Development plugins

**Only import trusted plugins. Plugin code runs with page access** and can read or change your Figma documents and act as you. The manifest permissions do not sandbox it. Choose **Plugins → Import manifest…** in the tab strip, select a local `manifest.json`, then choose a plugin or command and press **Run** in an editable file. **Remove** forgets the whole plugin and leaves its files in place. **Done** returns to tabs.

The local strip controls the Zenity file chooser and registry (`~/.local/share/easel/plugins.json`). Web pages cannot supply file paths or request imports. Keep built JavaScript and any HTML under the manifest directory. Easel reads them again on each run (16 MiB total). Reimport after changing names or menu commands. Single and named UI pages are supported. Widgets and parameter prompts are unsupported. This uses Figma’s internal console API, which can change, may close another running plugin and may require a file reload. Client storage uses page IndexedDB.

## Desktop notifications

Every 30 seconds Easel checks the bell feed from one active www.figma.com tab. The first successful response sets a silent baseline. Later unread arrivals appear via the freedesktop notification service (`libnotify-bin`), grouped above three at once. Comment text may appear on the lock screen. Supported file links open on click within two minutes if the desktop supports actions. Polling needs a signed-in session and depends on Figma’s internal feed format.

## Controls

| Keys | Action |
| --- | --- |
| Ctrl+T / Ctrl+W | New Files tab / close current tab |
| Ctrl+Shift+T | Reopen a closed tab, up to 20 this session |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Ctrl+1 through Ctrl+8 / Ctrl+9 | Select by position / last |
| Ctrl+Page Up or Page Down | Previous or next |
| Ctrl+Shift+Page Up or Page Down | Move the tab left or right |
| Ctrl+R | Reload |
| Ctrl+plus, Ctrl+minus, Ctrl+0 | Browser zoom in, out, reset |
| F11 | Fullscreen |

Use Home for Files, + for a new tab and middle-click to close. Drag along the strip to reorder within pinned or unpinned tabs. Release well outside the strip to move the live view to a new window. Right-click a tab for pinning, duplication, link actions, moving and closing. Pinned tabs stay at the left but can still be closed. Closing the last tab closes its window.

Easel stores login data, cache, window sizes, maximised state, titles and URLs under `~/.local/share/easel`. Keep this directory private. The first 0.2 launch reads the single-window tabs.json from 0.1 and writes a list of windows. Restored windows load only their selected tab. A file opened from Files leaves a Home tab available. On supported Figma pages, scripts retry failed assets, reload stalled loading screens at most twice in ten minutes, and remember the page and viewport in the URL and local storage. This depends on Figma's page structure and API.

## Memory and scale

Optional `~/.local/share/easel/settings.json` with defaults, read at startup

```json
{"sleep_minutes":30,"max_loaded_hidden_tabs":null,"interface_scale":1.0}
```

The scale factor (0.6–2.0) sets initial browser zoom and strip height. Set the hidden tab limit to an integer to keep only that many recently hidden views loaded across windows. Every 30 seconds Easel checks whether to freeze hidden pages after five minutes or request sleep at the configured interval. Below 10% available RAM it requests sleep after ten minutes, below 5% on the next check. Selecting a frozen page resumes it. Sleeping pages reload on selection.

Automatic suspension checks Chromium's online status and page unload handlers. A missing or negative check keeps the page loaded. These signals cannot prove every edit has reached Figma. Check sync before leaving work unattended. Chromium uses a persistent profile with a 1 GiB disk HTTP cache target and default code caching.

## Diagnostics and acceptance checks

Run `easel --diagnose` to open `chrome://gpu`. For a compositor smoke test try `cage -- ./target/release/easel --diagnose` as a regular user with working user namespaces. Easel selects Wayland when WAYLAND_DISPLAY is present and otherwise uses Chromium's default. It keeps Chromium's graphics defaults. Check the renderer, compositing, Canvas, WebGL and WebGPU status on the UHD 620. Chromium and Mesa may block features or fall back to software. An HD 4000 smoke test cannot establish target acceleration.

Test cold sign-in, popup return, restart, deep links while running, uploads, exports, paste and fullscreen. Open multiple large designs, switch between them and compare renderer count and memory after the idle interval. Verify that a discarded file reloads and that restoring a session starts only the selected file. No latency or memory improvement has been measured.

## Fonts, permissions and limits

* On launch Easel scans regular TTF, OTF, TTC and OTC files up to 128 MiB in `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts` and `~/.fonts`. Restart after changes. Symlinks are skipped. Variable axes are reported without expanding named instances.
* A background HTTP listener on 127.0.0.1 port 44950 implements listing and retrieval using the [font-agent HTTP schema](https://github.com/sudosubin/figma-agent). Only requests with the exact https://www.figma.com origin and local Host are served. Opaque catalog keys and content hashes restrict downloads to scanned fonts. A local process can forge HTTP headers. If the port is occupied, Easel logs an error and its listener stays off. There is no HTTPS listener. Live compatibility remains unverified. Easel uses a Windows Chrome user-agent string because [Linux detection can suppress discovery](https://github.com/Figma-Linux/figma-linux-font-helper).
* Clipboard and loopback permission prompts are granted automatically only for the www.figma.com HTTPS origin inside that same top-level site. This gives the site clipboard and loopback access. Other permission prompts are denied. Standard paste, uploads and save dialogs depend on Chromium and the desktop. Native clipboard formats, screen sharing, camera and microphone support are absent.
* Figma web plugins run subject to the site's web restrictions. There is no injected desktop bridge or general-purpose IPC. Dedicated offline editing and automatic updates are absent.
* User-initiated external HTTP(S) links use xdg-open. Automatic external redirects are blocked. Google accounts and selected authentication popups stay inside CEF to preserve the opener. Google may reject embedded sign-in. Other SSO flows, blank-window redirects and popup-dependent plugins may fail. Single-page navigation can stay in the current tab.

## 0.2 smoke testing

Headless Wayland on Debian 13 reached the login screen. The smoke test exercised the strip, new tab, pointer reorder, tear-off, F11, and closing both windows. A zero-minute sleep test kept a tab with a blocking unload handler open while discarding an unguarded hidden login page. Cage keeps windows maximised. Verify resizing, double-click and maximise/restore on GNOME, along with the dock icon. Signed-in editing, actual sync failures and recovery on large files still need testing.

## Previous 0.1 testing

On Debian 13 (Intel HD 4000, headless Wayland): start, hardware WebGL, the Figma login page, the Google sign-in popup, the font service from a figma.com page, new and close tab shortcuts, and a `figma://` link handed to the running app. **Not tested:** anything behind a Figma login, and Ubuntu 26.04 or a UHD 620.

* The package and live browser flows need validation on Ubuntu 26.04. Review bundled third-party licenses and notices before redistribution.

## Uninstall

Run `sudo apt purge easel`. This leaves your login, cache and tabs in `~/.local/share/easel`. After closing Easel, delete that directory manually only if you want to erase the profile.

## Dock icon and window identity

GNOME groups a running window under `easel.desktop` by its Wayland `app_id` or X11 `WM_CLASS`; both must be `easel`.

Up to 0.2.0 both were blank, so the dock showed a generic gear. Easel did implement CEF's `get_linux_window_properties`, but the Rust binding (`cef` 158.1.1, also the upstream `dev` branch on 2027-01-01) converts *owned* `CefString` values to empty strings when it writes an output structure back to CEF (`WrapParamRef::drop`). Only borrowed strings survive, so `app_id()` in `src/main.rs` returns a borrowed, static one. Sign-in popups used CEF's default window, which sets no identity; Easel now creates their window itself.

`cargo test` covers the write-back. To check at runtime:

* Wayland: `WAYLAND_DEBUG=client easel 2>&1 | grep set_app_id` (quit any running Easel first) must show `"easel"`.
* X11 or XWayland: `xprop WM_CLASS`, then click the window: `"easel", "easel"`.
