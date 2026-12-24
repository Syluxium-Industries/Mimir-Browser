#!/bin/sh
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/dist}
tool=${APPIMAGETOOL:-appimagetool}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1 | tr - .)
cef=$(dirname "$(find "$root/vendor/cef" -name libcef.so | head -n 1)")
app="$out/Mimir.AppDir"
rm -rf "$app"
lib="$app/usr/lib/mimir"
mkdir -p "$lib" "$app/usr/share/applications"
strip -o "$lib/mimir" "$root/target-servo/release/mimir"
for file in libcef.so libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json icudtl.dat v8_context_snapshot.bin resources.pak chrome_100_percent.pak chrome_200_percent.pak; do
    cp -a "$cef/$file" "$lib/"
done
cp -a "$cef/locales" "$lib/"
cp -a "$root/vendor/ubo" "$lib/ubo"
cp "$root/assets/fonts/Inter-LICENSE.txt" "$lib/INTER-FONT-LICENSE.txt"
strip "$lib/libcef.so" "$lib/libvk_swiftshader.so" "$lib/libvulkan.so.1" 2>/dev/null || true
cp "$cef/CREDITS.html" "$lib/CHROMIUM-CREDITS.html"
cp "$root/LICENSE" "$lib/"
for size in 16 24 32 48 64 128 256 512; do
    mkdir -p "$app/usr/share/icons/hicolor/${size}x${size}/apps"
    cp "$root/assets/icons/mimir-$size.png" "$app/usr/share/icons/hicolor/${size}x${size}/apps/mimir.png"
done
cp "$root/assets/linux/mimir.desktop" "$app/mimir.desktop"
cp "$root/assets/linux/mimir.desktop" "$app/usr/share/applications/mimir.desktop"
cp "$root/assets/icons/mimir-256.png" "$app/mimir.png"
ln -s mimir.png "$app/.DirIcon"
cat > "$app/AppRun" <<'RUN'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/lib/mimir/mimir" "$@"
RUN
chmod 755 "$app/AppRun" "$lib/mimir"
"$root/packaging/linux/check-private.sh" "$app"
target="$out/Mimir-$version-x86_64.AppImage"
rm -f "$target"
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$app" "$target" >/dev/null
rm -rf "$app"
echo "$target"
