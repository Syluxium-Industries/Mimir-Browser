<p align="center"><img src="assets/icons/mimir-128.png" width="128" height="128" alt="Mimir"></p>

# Mimir

A free, open-source web browser for Linux, with Windows and macOS planned. Simple and sleek on the surface, with a full set of tools underneath: no telemetry and no sponsored content.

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
- Bookmarks with folders, a bookmarks bar and import and export as HTML (folders included). Drag bookmarks on the bar, in the Bookmarks menu or on the Manage Bookmarks page to rearrange them or move them into folders. Browsing history with search.
- Private windows, zoom per site, find in page, print to PDF, view source, and real full screen for videos.
- A right-click menu on pages with open in new tab, copy, save, and view source.
- Follows the system's light or dark theme. Each site can be set to always light, always dark or force dark, which also darkens sites that have no dark look.
- Hide the menu bar to get a single menu button on the top bar. Mimir then also drops the window's title bar and puts its minimise, maximise and close buttons on the top bar. Drag an empty part of the tab bar to move the window, drag its edges to resize it, and double-click an empty part of the tab bar or bookmarks bar to maximise or restore it.
- Middle-click a link to open it in a background tab, or middle-click on a page and move the mouse to scroll.
- Hold the left and right mouse buttons together and move the mouse sideways to zoom the page in and out.
- Settings are grouped into sections with a search box, and follow your desktop's accent colour.
- Built-in ad and tracker blocking using [uBlock Origin](https://github.com/gorhill/uBlock)'s engine and filter lists, in both Servo and Chromium tabs. Turn it on in Settings, pick filter lists, write your own filters, keep a list of trusted sites, or turn it off for one site from the Tools menu. Pages opened while Mimir starts wait until blocking is ready.
- WebGL in Servo tabs. Sites that ask for your location get a prompt, and Mimir remembers your answer for each site.
- Servo tabs keep their cookies and sign-ins after Mimir restarts.

### Extensions
- Install extensions from the Chrome Web Store, Firefox Add-ons, Edge Add-ons and Opera Add-ons: search both the Chrome Web Store and Firefox Add-ons from Mimir, paste a store link, or choose a `.crx`, `.xpi` or `.zip` file.
- Chrome and Firefox extensions run side by side, in both Servo and Chromium tabs, with their toolbar buttons, popups, options pages and side panels.
- A puzzle-piece button on the toolbar lists your extensions: open, pin, turn off or remove them, and search for new ones as you type.
- Extensions from the stores update themselves.
- Not every extension works yet; Mimir's extension support is new.

### Containers
- Keep sites apart in containers (Personal, Work, Banking, Shopping, or your own): each container has its own cookies, sign-ins and site data, in both Servo and Chromium tabs.
- Open a container tab from the File menu, or by right-clicking a link or tab. Container tabs show a coloured line, and sites can be set to always open in a container.
- Firefox Multi-Account Containers can see Mimir's containers.

### Passwords
- A password manager that keeps sign-ins encrypted with AES-256-GCM, with the key in the system keyring. Showing, copying or editing a saved password asks for your system password first.
- Fills saved sign-ins in Servo and Chromium tabs: pick one from the list under a login box, or right-click the box and choose Fill Password. The first fill in a session asks for your system password, and a sign-in only fills on the site it was saved for.
- After you sign in, Mimir offers to save a new password or update a changed one, with Never for This Site to stop asking.
- Import bookmarks from other browsers on the same computer (tested with Firefox).

### Profiles
- Each person using the computer can have their own profile with a name and password. Bookmarks, history, saved passwords, cookies, extensions and settings are encrypted with AES-256, and other user accounts can't read them.
- While a profile is open its data lives only in memory; it is never written to disk unencrypted.
- A recovery code, shown once when the profile is made, resets a forgotten password.
- A profile is optional: you can continue without one after a clear warning that your data stays unencrypted, and create one later from Settings, Profile.
- Each profile chooses when it locks: when Mimir closes, after a set idle time, or only when you sign out. Signing out or locking keeps your open tabs and unsaved code, encrypted, and brings them back when you sign in again.

### Tabs, windows and split view

![A Wikipedia page docked on the left, the code editor on the right and a serial terminal docked along the bottom](docs/screenshots/docked-panes.png)

*One window, three tools: a web page docked on the left, a C++ file in the code editor on the right, and the serial terminal showing the device's live output along the bottom. Each pane has its own bar to move it to another side, back to the tabs, or close it.*

- Drag tabs to reorder them, out of the window to open them in a new window, or into another Mimir window to move them there.
- Dock web pages, the code editor, terminals and file transfers to the left, right or bottom of the window, by dragging a tab onto the side or from the tab's menu. Show two web pages side by side.
- Resize docked panes with the dividers. The address bar and toolbar act on whichever pane you clicked last.

### Downloads
- Several connections per file for large downloads, with pause and resume that survive a restart.
- Automatic retry after network drops, and new links for expired download addresses.
- A queue with a limit on how many files download at once, speed limits for all downloads or per file, and optional sorting into folders by file type.
- Optional BitTorrent for magnet links and `.torrent` files, turned off until you enable it.

### Code editor

![The code editor with a Rust file open and the folder panel on the left](docs/screenshots/code-editor.png)

*The code editor in a tab: the folder panel on the left, the code toolbar along the top, the language picker on the right, folding markers beside the line numbers, and the status bar with the cursor position, indentation, line endings and text encoding.*

- Syntax colouring for 84 languages, folding, auto-completion, guided indentation, bracket matching and auto-closing.
- Multiple cursors and column selection, find and replace with regular expressions, find in all open tabs and in folders.
- Folder panel, Go to File, compare two files side by side, a document map, macros, text tools (JSON and markup formatting, Base64, URL and HTML encoding, hashes) and a code toolbar.
- Autosave, session restore and many text encodings.

### Terminal and SSH

![An SSH session to a home server in a Mimir tab](docs/screenshots/ssh-terminal.png)

*An SSH session in a tab, opened from the address bar with an `ssh://` address. The bar above the terminal opens the server's files, shows the connection details and manages the session's tunnels.*

- A terminal with your own shell (Ctrl+Alt+T).
- SSH with password, key and certificate sign-in, a key manager that creates and imports keys, agent forwarding, X11 forwarding, jump hosts, and local, remote and dynamic (SOCKS) tunnels.
- Choice of key exchange, cipher and MAC, a connection info panel, keep-alive and automatic reconnect, and shared connections so terminal and file tabs to the same server sign in once.
- Telnet with option negotiation, line or character mode, character sets (UTF-8, CP437, ISO-8859-1, EBCDIC), login scripts and session logging, plus raw TCP.

### File transfer

![SFTP with this computer on the left, the server on the right and the transfer queue below](docs/screenshots/file-transfer.png)

*SFTP with this computer on the left and the server on the right. Below them, the transfer queue shows two files downloading and three waiting, with a limit on how many run at once, a speed limit and a rule for files that already exist.*

- SFTP, FTP and FTPS, including IPv6 and connections through SOCKS5, HTTP and FTP proxies.
- A site manager with folders; passwords are kept only in the system keyring.
- A transfer queue with pause, reordering, speed limits, resume for large files, rules for files that already exist, and XML export and import.
- Colour-coded folder comparison, synchronised browsing, filters, remote search, permissions and editing files on the server.

### Remote desktop
- Connect to other computers over RDP (Windows Remote Desktop) or VNC in a Mimir tab, with no other software: Tools, Remote Desktop, or type an `rdp://` or `vnc://` address.
- Fit to tab or 1:1, resize the remote screen to the tab (RDP), text copy and paste both ways, Grab Keyboard for shortcuts such as Ctrl+W, Send Keys with Ctrl+Alt+Del, and saved sessions in folders.
- RDP connections are encrypted and Mimir asks before trusting an unknown certificate. Tested with Windows Server Remote Desktop.

### Serial tools

![A serial terminal reading a weather sensor, with the send panel on the right](docs/screenshots/serial-tools.png)

*A serial port opened with a `serial:` address, here a weather sensor sending readings at 115200 baud. On the right, the send panel adds a checksum (CRC-16/MODBUS here) and keeps quick buffers; the tabs above it hold the rules, line status, live plot, Modbus client, forwarding, scripts and logging.*

- Up to 32 serial ports at once, each in its own tab, with a terminal or hex view of sent and received packets.
- Quick buffers with counters and timed sending, 109 checksum types, RTS, DTR and Break control and line status lights.
- Rules that answer or raise alarms, Python scripts, a Modbus client (RTU and TCP), forwarding to TCP, UDP or HTTP, logging and export.
- A live plot of values, a hex editor, a USB device map and virtual serial port pairs.

### Developer tools
- F12 on any page. For Chromium pages this opens Chromium's own developer tools; for Servo pages Mimir has its own:
- Elements with live editing of attributes and styles, console with page messages and a JavaScript prompt, network requests with headers and bodies, cookies and storage, and the page's scripts and style sheets in the code editor.

## Status

Version 1.8.5.5 is the current release, for Linux. Windows and macOS are planned.

## Building on Linux

Mimir builds against local checkouts of Servo and Stylo:

    git clone https://github.com/servo/servo.git vendor/servo
    git -C vendor/servo checkout ffb86a05c7d70fd9d68a01b5220ad1aa428f739b
    git clone https://github.com/servo/stylo.git vendor/stylo
    git -C vendor/stylo checkout 665509c410889aceb4efeb7aa986fa20306652d7
    git -C vendor/stylo apply ../../patches/stylo-color-scheme.patch
    git -C vendor/servo apply ../../patches/servo-mimir.patch
    git clone https://github.com/gorhill/uBlock.git vendor/ublock-source
    packaging/build-ubo.sh vendor/ublock-source
    cargo build --release
    ./target-servo/release/mimir

The Stylo patch keeps pages that only support a light colour scheme light when the desktop uses a dark theme. The Servo patch lets Mimir's built-in content blocker serve its files to pages, run its page scripts on sites with a strict Content Security Policy, and use Web Crypto on its internal pages. `build-ubo.sh` builds uBlock Origin from its source with `patches/ubo-mimir.patch` into `vendor/ubo` (it needs Git, Make and Python 3, and downloads uBlock Origin's filter lists). The first build also downloads the Chromium Embedded Framework (about 1.9 GB) into `vendor/cef` for the Chromium engine.

Servo's build needs Clang, CMake, Python 3, pkg-config and the GStreamer, fontconfig, freetype, harfbuzz, xkbcommon, Wayland and X11 development packages. The Rust version is set in `rust-toolchain.toml`.

## Licence

Mozilla Public License 2.0, the same licence as Servo. See `LICENSE`.

The built-in content blocker ships uBlock Origin's files unchanged except for `patches/ubo-mimir.patch`, in the `ubo` folder next to Mimir. uBlock Origin is by Raymond Hill and contributors, under the GNU General Public License 3.0 (`ubo/LICENSE.txt`); its source is at https://github.com/gorhill/uBlock.

Settings headings use the Inter typeface by The Inter Project Authors, under the SIL Open Font License 1.1 (`assets/fonts/Inter-LICENSE.txt`, shipped as `INTER-FONT-LICENSE.txt`).
