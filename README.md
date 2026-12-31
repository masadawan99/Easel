# Easel

A Rust desktop client for Ubuntu amd64, **unofficial, not affiliated with Figma**. Easel embeds Chromium through the cef crate and uses CEF Views for tab controls. Figma runs as the web app.

## Install

From the folder containing the locally built package, run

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

The first command exercises routing, session transitions and fonts without Chromium. DejaVu Sans enables the positive font test. The second checks Rust types without linking. The package build uses thin LTO, one codegen unit and stripped symbols. The script expects the default Cargo build directory and writes `easel_0.1.0_amd64.deb` here. It uses t64 library names with older alternatives where appropriate. Verify dependencies on a clean target and check `ldd /opt/easel/libcef.so` for missing libraries.

The executable uses an origin-relative library search path. The package includes a per-executable AppArmor user namespace allowance for Ubuntu. The profile otherwise runs unconfined. Chromium's sandbox stays enabled. When supplied by CEF, the Linux sandbox helper is installed root-owned with mode 4755. **Only package trusted CEF artifacts.** Without the helper the kernel must permit unprivileged user namespaces. Keep the sandbox enabled when diagnosing launch failures. Easel configures no remote debugging port.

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

The strip displays up to seven titles around the selection. Arrows cycle through all tabs. Closing the last tab opens Files. When the file browser tab turns into a file, a Home tab is added beside it (it loads when clicked). Close the window to preserve the session. Login data and a plain-text list of titles and URLs live under `~/.local/share/easel`. Treat this directory as private.

Restored tabs load on selection. Hidden views stay live for fast switching. Every 30 seconds Easel requests closure of views hidden for 20 minutes, or two minutes when Linux reports less than 1500 MiB available. Selecting a discarded tab reloads its URL. In-page state, unfinished operations and unsynced edits may be lost. Check sync before leaving work unattended.

## Diagnostics and acceptance checks

Run `easel --diagnose` to open `chrome://gpu`. For a compositor smoke test try `cage -- ./target/release/easel --diagnose` as a regular user with working user namespaces. Easel selects Wayland when WAYLAND_DISPLAY is present and otherwise uses Chromium's default. It requests GPU rasterization and otherwise keeps Chromium's graphics defaults. Check the renderer, compositing, Canvas, WebGL and WebGPU status on the UHD 620. Chromium and Mesa may block features or fall back to software. An HD 4000 smoke test cannot establish target acceleration.

Test cold sign-in, popup return, restart, deep links while running, uploads, exports, paste and fullscreen. Open multiple large designs, switch between them and compare renderer count and memory after the idle interval. Verify that a discarded file reloads and that restoring a session starts only the selected file. No latency or memory improvement has been measured.

## Fonts, permissions and limits

* On launch Easel scans regular TTF, OTF, TTC and OTC files up to 128 MiB in `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts` and `~/.fonts`. Restart after changes. Symlinks are skipped. Variable axes are reported without expanding named instances.
* A background HTTP listener on 127.0.0.1 port 44950 implements listing and retrieval using the [font-agent HTTP schema](https://github.com/sudosubin/figma-agent). Only requests with the exact https://www.figma.com origin and local Host are served. Opaque catalog keys and content hashes restrict downloads to scanned fonts. A local process can forge HTTP headers. If the port is occupied, Easel logs an error and its listener stays off. There is no HTTPS listener. Live compatibility remains unverified. Easel uses a Windows Chrome user-agent string because [Linux detection can suppress discovery](https://github.com/Figma-Linux/figma-linux-font-helper).
* Clipboard and loopback permission prompts are granted automatically only for the www.figma.com HTTPS origin inside that same top-level site. This gives the site clipboard and loopback access. Other permission prompts are denied. Standard paste, uploads and save dialogs depend on Chromium and the desktop. Native clipboard formats, screen sharing, camera and microphone support are absent.
* Figma web plugins run subject to the site's web restrictions. There is no injected desktop bridge or general-purpose IPC. Desktop-only features including local manifest development plugins, dedicated offline editing, native notifications and automatic updates are absent.
* User-initiated external HTTP(S) links use xdg-open. Automatic external redirects are blocked. Google accounts and selected authentication popups stay inside CEF to preserve the opener. Google may reject embedded sign-in. Other SSO flows, blank-window redirects and popup-dependent plugins may fail. Single-page navigation can stay in the current tab. Reorder uses the keyboard. There is no tab dragging or independent multi-window session management.
## Tested

On Debian 13 (Intel HD 4000, headless Wayland): start, hardware WebGL, the Figma login page, the Google sign-in popup, the font service from a figma.com page, new and close tab shortcuts, and a `figma://` link handed to the running app. **Not tested:** anything behind a Figma login, and Ubuntu 26.04 or a UHD 620.

* The package and live browser flows need validation on Ubuntu 26.04. Review bundled third-party licenses and notices before redistribution.

## Uninstall

Run `sudo apt purge easel`. This leaves your login, cache and tabs in `~/.local/share/easel`. After closing Easel, delete that directory manually only if you want to erase the profile.
