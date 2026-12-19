<p align="center"><img src="assets/icons/mimir-128.png" width="128" height="128" alt="Mimir"></p>

# Mimir

A plain, fast web browser for Linux and Windows. Tabs, a full menu bar, and nothing bolted on: no accounts, no telemetry, no built-in assistants, no sponsored content.

In Norse myth, Odin gave up an eye to drink from Mimir's well of wisdom. A browser is your well of knowledge.

Web pages are drawn by [Servo](https://servo.org).

## Status

Early development. Working today: one window with tabs, a menu bar, an address bar that takes addresses or search terms, back, forward, reload and full screen. Menu entries that are not built yet are shown greyed out.

## Building on Linux

Mimir builds against a local checkout of Servo:

    git clone --depth 1 https://github.com/servo/servo.git vendor/servo
    git clone https://github.com/servo/stylo.git vendor/stylo
    git -C vendor/stylo checkout 665509c410889aceb4efeb7aa986fa20306652d7
    git -C vendor/stylo apply ../../patches/stylo-color-scheme.patch
    cargo build --release

The Stylo patch keeps pages that only support a light colour scheme light when the desktop uses a dark theme. The first build also downloads the Chromium Embedded Framework (about 1.9 GB) into `vendor/cef` for the Chromium fallback.
    ./target-servo/release/mimir https://example.com

Servo's build needs Clang, CMake, Python 3, pkg-config and the GStreamer, fontconfig, freetype, harfbuzz, xkbcommon, Wayland and X11 development packages. The Rust version is set in `rust-toolchain.toml`.

## Licence

Mozilla Public License 2.0, the same licence as Servo. See `LICENSE`.
