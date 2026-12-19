<p align="center"><img src="assets/icons/mimir-128.png" width="128" height="128" alt="Mimir"></p>

# Mimir

A free, open-source web browser for Linux, with Windows and macOS planned. Simple and sleek on the surface, with a full set of tools underneath: no accounts, no telemetry, no sponsored content.

In Norse myth, Odin gave up an eye to drink from Mimir's well of wisdom. A browser is your well of knowledge.

## What it does

- **Two engines.** Pages are drawn by [Servo](https://servo.org). Sites that need it open in Chromium through the [Chromium Embedded Framework](https://bitbucket.org/chromiumembedded/cef). Mimir picks the engine per site: your own rule first, then what it has learned, then a built-in list, then Servo.
- **Tabs, windows and split view.** Dock web pages, the code editor, terminals and file transfers to the left, right or bottom of the window, and drag tabs out into a new window.
- **Downloads.** Several connections per file, pause and resume that survive a restart, a queue, speed limits, sorting into folders, and optional BitTorrent.
- **Code editor.** Syntax colouring for 84 languages, folding, multiple cursors, find and replace with regular expressions, find in files, compare, macros and sessions.
- **Terminal and SSH.** Your own shell in a tab, SSH with keys, tunnels, jump hosts, agent and X11 forwarding, plus Telnet and raw TCP.
- **File transfer.** SFTP, FTP and FTPS with a site manager, transfer queue, resume, folder comparison and synchronised browsing.
- **Serial tools.** Several ports at once, hex view, checksums, quick buffers, rules, Python scripts, a Modbus client, a live plot, virtual ports, a hex editor and a USB device map.
- **Developer tools.** F12 on any page: elements with live editing of attributes and styles, console, network requests with headers and bodies, storage and sources.

## Status

Early development. No release has been published yet.

## Building on Linux

Mimir builds against local checkouts of Servo and Stylo:

    git clone https://github.com/servo/servo.git vendor/servo
    git -C vendor/servo checkout ffb86a05c7d70fd9d68a01b5220ad1aa428f739b
    git clone https://github.com/servo/stylo.git vendor/stylo
    git -C vendor/stylo checkout 665509c410889aceb4efeb7aa986fa20306652d7
    git -C vendor/stylo apply ../../patches/stylo-color-scheme.patch
    cargo build --release
    ./target-servo/release/mimir

The Stylo patch keeps pages that only support a light colour scheme light when the desktop uses a dark theme. The first build also downloads the Chromium Embedded Framework (about 1.9 GB) into `vendor/cef` for the Chromium engine.

Servo's build needs Clang, CMake, Python 3, pkg-config and the GStreamer, fontconfig, freetype, harfbuzz, xkbcommon, Wayland and X11 development packages. The Rust version is set in `rust-toolchain.toml`.

## Licence

Mozilla Public License 2.0, the same licence as Servo. See `LICENSE`.
