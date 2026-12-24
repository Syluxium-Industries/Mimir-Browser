#!/bin/sh
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1 | tr - .)
cef=$(dirname "$(find "$root/vendor/cef" -name libcef.so | head -n 1)")
name="mimir-$version-linux-x86_64"
stage="$out/$name"
rm -rf "$stage"
mkdir -p "$stage/icons"
strip -o "$stage/mimir" "$root/target-servo/release/mimir"
for file in libcef.so libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json icudtl.dat v8_context_snapshot.bin resources.pak chrome_100_percent.pak chrome_200_percent.pak chrome-sandbox; do
    cp -a "$cef/$file" "$stage/"
done
cp -a "$cef/locales" "$stage/"
cp -a "$root/vendor/ubo" "$stage/ubo"
cp "$root/assets/fonts/Inter-LICENSE.txt" "$stage/INTER-FONT-LICENSE.txt"
strip "$stage/libcef.so" "$stage/libvk_swiftshader.so" "$stage/libvulkan.so.1" 2>/dev/null || true
cp "$cef/CREDITS.html" "$stage/CHROMIUM-CREDITS.html"
cp "$root/LICENSE" "$root/README.md" "$stage/"
cp "$root/assets/linux/mimir.desktop" "$stage/"
cp "$root"/assets/icons/mimir-*.png "$stage/icons/"
cp "$root/packaging/linux/install.sh" "$stage/"
chmod 755 "$stage/install.sh" "$stage/mimir"
echo "$version" > "$stage/VERSION"
"$root/packaging/linux/check-private.sh" "$stage"
tar -C "$out" -cf - "$name" | xz -T0 -6 > "$out/$name.tar.xz"
(cd "$out" && sha256sum "$name.tar.xz" > "$name.tar.xz.sha256")
echo "$out/$name.tar.xz"
