#!/bin/sh
set -e
here=$(cd "$(dirname "$0")" && pwd)
prefix=${MIMIR_PREFIX:-$HOME/.local}
target="$prefix/opt/mimir"
sizes="16 24 32 48 64 128 256 512"
if [ "$1" = "--uninstall" ]; then
    rm -rf "$target" "$prefix/bin/mimir" "$prefix/share/applications/mimir.desktop"
    for size in $sizes; do
        rm -f "$prefix/share/icons/hicolor/${size}x${size}/apps/mimir.png"
    done
    echo "Mimir was removed. Your bookmarks, history and settings were kept."
    exit 0
fi
mkdir -p "$prefix/opt" "$prefix/bin" "$prefix/share/applications"
rm -rf "$target.new"
cp -a "$here/." "$target.new"
rm -rf "$target.old"
if [ -e "$target" ]; then
    mv "$target" "$target.old"
fi
mv "$target.new" "$target"
rm -rf "$target.old"
ln -sf "$target/mimir" "$prefix/bin/mimir"
for size in $sizes; do
    mkdir -p "$prefix/share/icons/hicolor/${size}x${size}/apps"
    cp "$here/icons/mimir-$size.png" "$prefix/share/icons/hicolor/${size}x${size}/apps/mimir.png"
done
sed "s|^Exec=mimir|Exec=$target/mimir|" "$here/mimir.desktop" > "$prefix/share/applications/mimir.desktop"
update-desktop-database "$prefix/share/applications" 2>/dev/null || true
gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true
touch "$prefix/share/icons/hicolor" 2>/dev/null || true
for tool in kbuildsycoca6 kbuildsycoca5; do
    if command -v "$tool" >/dev/null 2>&1; then
        "$tool" >/dev/null 2>&1 || true
        break
    fi
done
echo "Mimir $(cat "$here/VERSION") is installed. Start it from your applications menu, or run $prefix/bin/mimir"
