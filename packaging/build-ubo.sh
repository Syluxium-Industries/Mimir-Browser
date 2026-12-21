#!/bin/sh
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
src=${1:?usage: build-ubo.sh UBLOCK_ORIGIN_SOURCE_FOLDER}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -a "$src/." "$work/"
rm -rf "$work/dist/build/uBlock0.chromium"
patch -d "$work" -p1 < "$root/patches/ubo-mimir.patch"
make -C "$work" chromium
rm -rf "$root/vendor/ubo.new"
cp -a "$work/dist/build/uBlock0.chromium" "$root/vendor/ubo.new"
rm -rf "$root/vendor/ubo"
mv "$root/vendor/ubo.new" "$root/vendor/ubo"
echo "$root/vendor/ubo"
