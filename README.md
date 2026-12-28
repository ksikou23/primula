# Primula

[日本語](README.ja.md)

Primula is a game library for Windows, made with visual novels in mind. It keeps track of the games you play, records how long you play them, fills in their details from ErogameScape and VNDB, and lets you launch and play them from a phone or tablet's browser.

## How Primula differs

### From game launchers

Store libraries and general game launchers center on managing and launching games bought from stores. Primula focuses on recording visual novels, which often come from outside the stores, with as little effort as possible.

- **Recording starts without registering**: Primula finds the game you are playing from its engine or title, registers it provisionally and records playtime from then on. There is no import step that needs install folders.
- **Information for visual novels**: Titles, brands, release dates and images come from ErogameScape and VNDB. Games can be browsed by brand, sorted by their Japanese reading and searched by it.
- **Time you actually played**: Playtime can be counted only while the window is active, and idle time can be left out, so time spent away or with auto mode running does not count. The review shows when you played on a timeline.
- **Help while playing**: Games are muted in the background, and their volume can be changed one by one.
- **The whole state of a game, saved**: Games played in Sandboxie boxes can be saved each time they end, save data included. You can return to an earlier state or continue on another PC.

### From game streaming

Steam Link and Sunshine (with Moonlight) mainly expect the whole PC screen to be played with a controller. Primula's remote play is for playing mouse-driven visual novels on a phone or tablet.

- **No app to install**: Open it in the device's browser. On iOS, add it to the home screen to open it like an app.
- **One library, registered once**: When a launcher is combined with a streaming service, every new game has to be added to both. Primula is the launcher and the streaming in one, so the games you register in Primula, or that it finds for you, appear in the list on the device as they are. Any of them, store or not, can be launched from there, and a game already running on the PC is streamed as it is.
- **A sharp game list and everyday search**: The game list and controls reach the device as a web page and are drawn by the device, not streamed as video. Unlike a launcher added to a streaming service, the list's text and images are never blurred by video compression. Searches are typed with the device's own keyboard, as on any web page, so there is no need to switch the remote PC's input method.
- **Only the game's window, with no setup**: Many streaming services capture a whole display, so a game that is not full screen is streamed with the whole desktop around it. Showing only the game takes a virtual display or scripts that change the resolution and other settings before and after the stream. Games the service did not launch itself may also behave differently, for example the stream may not end when the game is closed. Primula sends only the video of the game's window and the game's sound. Windowed games and games already running on the PC are streamed the same way without any setup, and the stream ends when the game is closed. The game's dialogs are shown separately.
- **Input made for touch**: Tap to click, hold to right-click and swipe to scroll. Taps on the black bars can be sent to the game, and text such as names can be typed in.
- **A mouse wheel that feels like Windows**: On iOS and iPadOS, the mouse wheel behaves very differently from Windows because of scroll acceleration. With some streaming services and remote desktops, one notch of the wheel is not taken as a scroll, while a larger turn often advances several of the game's messages at once. Primula sends the wheel to the game one Windows notch at a time, so you can move through messages one by one, just as when playing with a mouse on Windows. iOS and iPadOS also scroll in the opposite direction to Windows by default. Primula's remote settings can reverse the wheel for Primula alone, so it scrolls the Windows way without changing the device-wide setting that other apps rely on.
- **Silent PC**: The game's sound can be kept off the PC's speakers while you listen on the device.
- **Several PCs in one list**: With a hub, games on several PCs can be launched from one list.
- **Private network only**: Only devices registered with a PIN can connect, from within your Tailscale network. Passkey locking and a log of connections and operations are included.

Gamepads are not supported. For games played mainly with a keyboard or controller, and for latency-sensitive action games, these streaming services are a better fit.

## Features

### Library

- Register a game from its running window, from its exe file or shortcut (drag and drop works), or let Primula find it: games it detects from their engine or title are registered provisionally and start recording playtime, and you decide on the home screen whether to keep them.
- Link games to [ErogameScape](https://erogamescape.org/) and [VNDB](https://vndb.org/) to get titles, brands, release dates and cover images. A local copy of the ErogameScape game list is used for the search.
- Sort the list by registration, last played, title, reading, release date or total playtime, and browse games by brand. Local brands can be added for games without a database entry.
- Search games and brands by title or by their Japanese reading. The search also finds games on other PCs when this PC is their hub, and games in the archive when snapshots are in use.
- Thumbnails come from online images or the exe icon, in the order you choose.

### Playtime

- Counts playtime while the game is running, or only while its window is active, globally or per game.
- Optionally stops counting while there is no keyboard, click or scroll input, and lets you decide afterwards how much of an idle period to keep.
- The review shows when you played each game on a timeline, and how long you played each in a week, month or year.

### Launching and audio

- Launch a game, or bring it to the front if it is already running.
- Change each running game's volume from the home screen, and mute games automatically when their window goes to the background.
- Run games in [Sandboxie](https://sandboxie-plus.com/) boxes. Primula detects games that already have data in a box. Give it an installer or a game's folder, and it creates a box for the game, puts it there and registers it.

### Snapshots and archive

[Sandboxie](https://sandboxie-plus.com/) is a tool that runs apps in a "box" set apart from Windows. When a game runs in a box, the files it writes go into the box too, so Primula can save the whole box, save data included. This works for games launched in a box of their own.

- **Saved automatically**: A game saved once is saved as a new version each time it ends. Only changed files are stored, and no version is added if nothing changed. You can also save a version by hand and name it.
- **Return to an earlier version**: Versions are shown as a tree, and you can switch to any of them. The state before switching is kept as a version too, so you can go back and forth. Older automatic versions in between are deleted over time, but named and locked ones are kept.
- **Replace files**: Replace files in a box with your own files of the same names, such as the save data of a finished game. The state before is kept as a version, so you can undo it.
- **Archive**: Remove the box of a game you have finished from the PC and keep only its versions in the snapshot folder. Retrieve it later to play again. Boxes can be renamed at any time to keep them in order.
- **Continue on another PC**: With the snapshot folder on a shared folder, such as on a NAS, other PCs can retrieve the game. A retrieved game is brought up to the newer version from another PC before it launches, and its playtime is added up across PCs. If both PCs went on separately, you choose the version to launch from.

### Remote play

Launch a game on the PC from a phone or tablet's browser and play it with its video and sound.

- The connection goes through [Tailscale](https://tailscale.com/); devices are registered with a PIN and can be locked with a passkey. Connections and operations are kept in a log.
- Streams use WebRTC with GStreamer on the PC: 60 FPS up to 40 Mbps, or a data saver mode at 30 FPS up to 3 Mbps.
- Touch, mouse and text input are sent to the game. The game's sound can be kept off the PC's speakers while it is streamed.
- Several PCs can be gathered in one list, with one PC as the hub. An always-on Linux PC can be the hub with `primula-relay` (deb and rpm packages, with apt and dnf repositories). Video and sound go directly between the device and the PC with the game, not through the hub.

### Other

- English and Japanese.
- Light and dark themes with a choice of accent color.
- Backs up playtime and the other records by itself on each day they change.
- Stays in the tray, and can start when you sign in to Windows.
- Remembers the window position and size and opens the window the same way next time. In the settings, this can be turned off and the window reset to its default position and size.

## Requirements

- Windows 10 or 11 (x64)
- For remote play:
  - Tailscale on the PC and on the remote device
  - The [GStreamer](https://gstreamer.freedesktop.org/download/) MSVC x86_64 runtime on PCs that stream games (a hub-only PC does not need it)
- For snapshots and the archive:
  - [Sandboxie-Plus](https://sandboxie-plus.com/downloads/) (install Plus rather than Classic)
  - A folder to keep the versions in (a shared one, such as on a NAS, to use them from several PCs)

## Installation

Download the installer from [Releases](https://github.com/ksikou23/primula/releases). The same page has the `primula-relay` packages for a Linux hub; Primula's remote settings walk you through setting it up.

## Building

You need Node.js, pnpm, Rust and the GStreamer MSVC x86_64 development files, with `GSTREAMER_1_0_ROOT_MSVC_X86_64` set to the GStreamer folder.

```powershell
pnpm install
pnpm dev:remote   # Run Primula with the remote service
pnpm tauri dev    # Run Primula without building the remote service
pnpm test         # Run the TypeScript, UI and Rust tests, except those of primula-remote
pnpm test:ui      # Type-check and run only the TypeScript and UI tests
pnpm lint         # Check the TypeScript and JavaScript code with ESLint
pnpm build        # Build the installer into src-tauri\target\release\bundle
```

See [DEVELOPMENT.md](DEVELOPMENT.md) for details.

### Repository layout

| Path                    | Contents                                                        |
| ----------------------- | --------------------------------------------------------------- |
| `src`                   | The app's UI (React and TypeScript) and the remote browser page |
| `src-tauri`             | The Tauri app (Rust)                                            |
| `primula-remote`        | The remote streaming service, run as a sidecar                  |
| `primula-remote/core`   | Its parts without GStreamer, including the Linux hub `primula-relay` |

## License

Copyright (C) 2026 ksikou23

This program is licensed under the GNU General Public License v3.0 or later.
See [LICENSE](LICENSE) for details.

Some game information comes from VNDB, whose data is available under the [Open Database License](https://opendatacommons.org/licenses/odbl/).
