<p align="center"><img src="assets/icons/mimir-128.png" width="128" height="128" alt="Mimir"></p>

# Mimir

A free, open-source web browser for Linux, with Windows and macOS planned. Simple and sleek on the surface, with a full set of tools underneath: no accounts, no telemetry, no sponsored content.

In Norse myth, Odin gave up an eye to drink from Mimir's well of wisdom. A browser is your well of knowledge.

## Download

Get the newest version from the [releases page](https://github.com/Syluxium-Industries/Mimir-Browser/releases/latest) or [mimir.syluxium.com](https://mimir.syluxium.com/download/). Two formats are offered for Linux x86-64:

- **AppImage**: one file. Make it executable and run it. Mimir adds itself to your applications menu the first time it starts.
- **Package** (`.tar.xz`): unpack it and run `install.sh`, which installs Mimir for your user in `~/.local/opt/mimir`.

Mimir checks for a new version once a day. When one is out, a small bubble offers **Update Now**: Mimir downloads the new version, checks its signature, replaces itself and asks you to restart. Your tabs come back after the restart.

## Features

### Browsing
- Pages are drawn by [Servo](https://servo.org). Sites that need it open in Chromium through the [Chromium Embedded Framework](https://bitbucket.org/chromiumembedded/cef).
- The engine is picked per site: your own rule first, then what Mimir has learned from earlier visits, then a built-in list, then Servo. A small badge on the tab shows when Chromium is used.
- Address bar for addresses and searches, with suggestions from your history and bookmarks.
- Bookmarks with a bookmarks bar and import and export as HTML, and browsing history with search.
- Private windows, zoom per site, find in page, print to PDF, view source, and real full screen for videos.
- A right-click menu on pages with open in new tab, copy, save, and view source.
- Follows the system's light or dark theme. Each site can be set to always light, always dark or force dark, which also darkens sites that have no dark look.
- Hide the menu bar to get a single menu button at the left of the tab bar.

### Tabs, windows and split view
- Drag tabs to reorder them, or out of the window to open them in a new window.
- Dock web pages, the code editor, terminals and file transfers to the left, right or bottom of the window, by dragging a tab onto the side or from the tab's menu. Show two web pages side by side.
- Resize docked panes with the dividers. The address bar and toolbar act on whichever pane you clicked last.

### Downloads
- Several connections per file for large downloads, with pause and resume that survive a restart.
- Automatic retry after network drops, and new links for expired download addresses.
- A queue with a limit on how many files download at once, speed limits for all downloads or per file, and optional sorting into folders by file type.
- Optional BitTorrent for magnet links and `.torrent` files, turned off until you enable it.

### Code editor
- Syntax colouring for 84 languages, folding, auto-completion, guided indentation, bracket matching and auto-closing.
- Multiple cursors and column selection, find and replace with regular expressions, find in all open tabs and in folders.
- Folder panel, Go to File, compare two files side by side, a document map, macros, text tools (JSON and markup formatting, Base64, URL and HTML encoding, hashes) and a code toolbar.
- Autosave, session restore and many text encodings.

### Terminal and SSH
- A terminal with your own shell (Ctrl+Alt+T).
- SSH with password, key and certificate sign-in, a key manager that creates and imports keys, agent forwarding, X11 forwarding, jump hosts, and local, remote and dynamic (SOCKS) tunnels.
- Choice of key exchange, cipher and MAC, a connection info panel, keep-alive and automatic reconnect, and shared connections so terminal and file tabs to the same server sign in once.
- Telnet with option negotiation, line or character mode, character sets (UTF-8, CP437, ISO-8859-1, EBCDIC), login scripts and session logging, plus raw TCP.

### File transfer
- SFTP, FTP and FTPS, including IPv6 and connections through SOCKS5, HTTP and FTP proxies.
- A site manager with folders; passwords are kept only in the system keyring.
- A transfer queue with pause, reordering, speed limits, resume for large files, rules for files that already exist, and XML export and import.
- Colour-coded folder comparison, synchronised browsing, filters, remote search, permissions and editing files on the server.

### Serial tools
- Up to 32 serial ports at once, each in its own tab, with a terminal or hex view of sent and received packets.
- Quick buffers with counters and timed sending, 109 checksum types, RTS, DTR and Break control and line status lights.
- Rules that answer or raise alarms, Python scripts, a Modbus client (RTU and TCP), forwarding to TCP, UDP or HTTP, logging and export.
- A live plot of values, a hex editor, a USB device map and virtual serial port pairs.

### Developer tools
- F12 on any page. For Chromium pages this opens Chromium's own developer tools; for Servo pages Mimir has its own:
- Elements with live editing of attributes and styles, console with page messages and a JavaScript prompt, network requests with headers and bodies, cookies and storage, and the page's scripts and style sheets in the code editor.

## Status

Version 1.8.1 is the current release, for Linux. Windows and macOS are planned.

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
