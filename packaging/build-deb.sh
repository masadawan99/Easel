#!/usr/bin/env bash
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
[[ $(dpkg --print-architecture) == amd64 ]] || { echo 'Build on amd64' >&2; exit 1; }
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked --bin easel
src=$CARGO_TARGET_DIR/release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
stage=$(mktemp -d "$CARGO_TARGET_DIR/pkg.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
chmod 755 "$stage"
app=$stage/opt/easel
mkdir -p "$stage"/{DEBIAN,usr/bin} "$app/locales"
install -m755 "$src/easel" "$app/"
for name in libcef.so icudtl.dat resources.pak chrome_100_percent.pak chrome_200_percent.pak v8_context_snapshot.bin; do
    install -m644 "$src/$name" "$app/"
done
install -m644 "$src"/locales/*.pak "$app/locales/"
# CEF ships libcef with debug symbols (about 1.4 GB); they are not needed to run.
strip --strip-unneeded "$app/libcef.so"
for name in libEGL.so libGLESv2.so libvulkan.so.1 libvk_swiftshader.so vk_swiftshader_icd.json snapshot_blob.bin chrome_crashpad_handler; do
    if [[ -f $src/$name ]]; then
        install -m644 "$src/$name" "$app/"
    fi
done
if [[ -f $app/chrome_crashpad_handler ]]; then chmod 755 "$app/chrome_crashpad_handler"; fi
# CEF distributions use either spelling. dpkg --root-owner-group supplies root ownership.
for name in chrome-sandbox chrome_sandbox; do
    if [[ -f $src/$name ]]; then
        install -m4755 "$src/$name" "$app/chrome-sandbox"
        ln -s chrome-sandbox "$app/chrome_sandbox"
        break
    fi
done
if [[ ! -f $app/chrome-sandbox ]]; then echo 'No setuid helper supplied by CEF. User namespaces required.' >&2; fi
ln -s /opt/easel/easel "$stage/usr/bin/easel"
install -Dm644 packaging/easel.desktop "$stage/usr/share/applications/easel.desktop"
install -Dm644 packaging/easel.svg "$stage/usr/share/icons/hicolor/scalable/apps/easel.svg"
for size in 16 24 32 48 64 128 256 512; do
    install -Dm644 "packaging/easel-$size.png" "$stage/usr/share/icons/hicolor/${size}x${size}/apps/easel.png"
done
install -Dm644 THIRD_PARTY_NOTICES.md "$stage/usr/share/doc/easel/THIRD_PARTY_NOTICES.md"
install -Dm644 packaging/easel.apparmor "$stage/etc/apparmor.d/easel"
install -Dm644 README.md "$stage/usr/share/doc/easel/README.md"
for name in LICENSE.txt LICENSE CREDITS.html; do
    if [[ -f $src/$name ]]; then install -m644 "$src/$name" "$stage/usr/share/doc/easel/$name"; fi
done
echo /etc/apparmor.d/easel > "$stage/DEBIAN/conffiles"
cat > "$stage/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
if command -v gtk-update-icon-cache >/dev/null; then
    gtk-update-icon-cache -q -f -t /usr/share/icons/hicolor || true
fi
if [ "$1" = configure ] && [ -x /sbin/apparmor_parser ] && [ -d /sys/kernel/security/apparmor ]; then
    /sbin/apparmor_parser -r /etc/apparmor.d/easel
fi
SCRIPT
cat > "$stage/DEBIAN/prerm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = remove ] && [ -x /sbin/apparmor_parser ] && [ -d /sys/kernel/security/apparmor ] && [ -f /etc/apparmor.d/easel ]; then
    /sbin/apparmor_parser -R /etc/apparmor.d/easel || true
fi
SCRIPT
chmod 755 "$stage/DEBIAN/"{postinst,prerm}
cat > "$stage/DEBIAN/control" <<CONTROL
Package: easel
Version: $version
Architecture: amd64
Maintainer: Easel contributors <maintainers@example.invalid>
Section: graphics
Priority: optional
Installed-Size: $(du -sk "$stage/opt" | cut -f1)
Depends: libc6 (>= 2.41), libgcc-s1, libstdc++6, libasound2t64 | libasound2, libatk1.0-0t64 | libatk1.0-0, libatk-bridge2.0-0t64 | libatk-bridge2.0-0, libatspi2.0-0t64 | libatspi2.0-0, libcairo2, libcups2t64 | libcups2, libdbus-1-3, libdrm2, libexpat1, libfontconfig1, libgbm1, libglib2.0-0t64 | libglib2.0-0, libgtk-3-0t64 | libgtk-3-0, libnspr4, libnss3, libpango-1.0-0, libwayland-client0, libwayland-cursor0, libwayland-egl1, libx11-6, libxcb1, libxcomposite1, libxdamage1, libxext6, libxfixes3, libxkbcommon0, libxrandr2, libxshmfence1, libvulkan1, libegl1, libgl1, xdg-utils, zenity, libnotify-bin (>= 0.8), ca-certificates
Recommends: mesa-vulkan-drivers, xdg-desktop-portal, fonts-liberation
Description: Easel, unofficial Figma client for Linux
 A Rust and Chromium desktop shell with lazy tabs and a local font service.
CONTROL
dpkg-deb --root-owner-group -Zxz -z3 --build "$stage" "easel_${version}_amd64.deb"
