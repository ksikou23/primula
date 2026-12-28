# Development

On Windows x64, install Node.js, pnpm, Rust and the GStreamer MSVC x86_64 development files. Set `GSTREAMER_1_0_ROOT_MSVC_X86_64` to the GStreamer installation directory.

If the remote service reports a missing DLL, check the GStreamer runtime and its configuration as well as other required runtimes. If the configured GStreamer directory is invalid, correct `GSTREAMER_1_0_ROOT_MSVC_X86_64` and restart Primula.

To develop Primula and the remote service together:

```powershell
pnpm dev:remote
```

This builds the remote browser assets and a debug sidecar before starting Tauri. The first build can take time; subsequent Rust builds reuse the build cache. The application UI and Rust code use Tauri's usual development reload.

Debug builds print startup timings in the terminal with `[startup/native]`, `[startup/monitor]`, and `[startup/frontend]` prefixes. Native setup times are measured individually, with setup start and completion relative to `run`; monitor times cover the first running-game check. Frontend `origin` is the page navigation time in milliseconds since the Unix epoch, `module` and `app_commit` are elapsed from that origin, and the other frontend values are individual operation durations. Compare `origin` with the native `run started` timestamp to identify time before WebView navigation. `app_commit` is React's first application commit, not a guarantee that the window has been painted. Missing values mean a step had not completed when an error was reported. These logs do not include game names, paths, or credentials and are not enabled in release builds.

Changes to the remote sidecar or remote browser UI are not reloaded automatically. Stop the development command with Ctrl+C and run `pnpm dev:remote` again to rebuild and restart them. Refresh the browser after the service restarts.

To delete all debug and release builds, including the installers, stop the development command and run `pnpm clean:build`. Installed packages and app data are kept. The next build starts from scratch and takes longer.

On iOS, open the remote HTTPS address in Safari and use Share > Add to Home Screen to launch it as a standalone web app. The home-screen app may have separate browser storage, so register it with a new PIN if prompted. It does not work offline; the remote service and network connection must be available.

The remote page's mute button controls playback on that device only. Each connection starts muted and asks whether to enable audio when an audio track arrives, unless the remote settings enable audio when a stream opens; audio then plays at once, and the page still asks if the browser blocks it. A window opened from Primula plays audio at once. If playback fails, the retry button restarts it without changing the mute state. Where the browser offers `navigator.audioSession` (Safari 16.4 and later), a device setting plays the stream's audio along with other apps' audio, such as a video in picture-in-picture, so neither stops the other; it sets the session type to `ambient`, which silent mode mutes. The stream volume in the PC volume panel, 0 to 300% and saved on each device, is sent over the input data channel by the device with control whenever it gains control or changes it; the sidecar applies it with a `volume` element before the audio encoder, so it applies to every viewer and can make the stream louder than the game.

Input errors clear when a subsequent position-based operation succeeds; releasing a pressed button alone does not clear them.

The stream statistics overlay shows received video resolution, presentation FPS, separate video and audio receive bitrates, and the selected WebRTC remote candidate address when available. The address can be unavailable or obfuscated, and does not identify whether Tailscale uses a direct or relayed connection. FPS counts frames submitted to the device's compositor, not the game's source FPS; it may be unavailable in older browsers. Bitrates are calculated from WebRTC media payload bytes and exclude protocol overhead. Values update about once a second.

The stream quality is chosen by the device that starts the stream and applies to every device watching it until it ends. The remote settings hold the default; the quality button on the stream page restarts the current game's stream in the other quality, which stops it on other watching devices after confirmation, like switching games. A game is treated as streamed from just before its window is focused, which ends its background mute, and during a restart, for up to 30 seconds until the stream starts, so audio isolation applies first and the remote device's choice for it continues without the game being heard on the PC. A failed start stays treated as streamed until that time passes or the stream is stopped, as the remote device may retry. When a stream ends while its game is inactive on the PC, background muting applies at once, without its delay or fade. Standard requests 60 FPS game window capture with a WebRTC congestion control target bitrate of 4 to 40 Mbps; the minimum keeps the full resolution when the estimate drops as a still image starts to move, so connections slower than that need data saver. Data saver requests 30 FPS with a maximum of 3 Mbps; below 1.5 Mbps the existing adaptation lowers the resolution to 720p. Streams send no FEC, so the whole bitrate goes to the video, and lost packets are retransmitted on request. With NVIDIA's encoder, spatial adaptive quantization and two-pass encoding keep fades and the images after them sharper. Streams started from Primula use standard. Actual delivery depends on the game, hardware and network; bitrate adaptation may reduce the frame rate. While the window does not change, its latest frame is repeated at the requested rate. The maximum is not a hard cap on short-term received bitrate. The stream statistics overlay shows the quality of the current stream and, since the stream was opened, the video packets lost, retransmission and keyframe requests, freezes and dropped frames, which tell network losses apart from other stalls.

Opus audio uses a target bitrate of 256 kbps. Actual audio bitrate varies with the content.

The remote settings are stored in each device's browser and apply to that device only; they can be reset to their defaults there.

The remote settings have a mouse cursor movement setting for hover interactions, enabled by default. Movement is sent only within the video image while the device has control; it does not bring the game to the foreground. A mouse click can request foreground activation as usual. iOS mouse event support depends on the device and must be verified with the mouse in use.

Touch and mouse input on the black bars is sent into the game image by default: to the point saved for that game, or otherwise to the center or to the nearest edge, as chosen in the remote settings. A game's point is set by tapping its image from the settings opened during its stream. Forwarding can be turned off in the remote settings.

The remote settings can independently reverse mouse wheel and vertical swipe scrolling, including on the black bars. Both options are off by default. Each wheel event is sent as one Windows wheel notch, whatever its size.

Some games ignore injected wheel input when no mouse with a wheel is connected to the PC, such as on a tablet. The stream page shows a notice when Windows reports no mouse wheel; closing it hides it until the page reloads. Connect a mouse before starting the game.

The stream page can stop streaming and return to the game list without closing the game. It also offers a confirmation for exiting the currently streamed game. Normal exit sends a window close request and may require an in-game confirmation. Force exit terminates the captured window's process and can lose unsaved data; it does not terminate unrelated processes or the whole process tree. If the target changes before confirmation, the operation is rejected. The game list also offers a force exit for running games, for when the stream page cannot exit them; it terminates the processes of the game's executable and the processes they started from the game's folder.

Primula's remote settings list the required external software and its download pages, manage the service, connection settings and registered devices, and show the current stream without providing stream controls. To register a device, open the Tailscale HTTPS address on it and enter a PIN issued in the settings. Start or stop game streaming from a registered remote device, or open a game on another PC from Primula's game list.

The remote settings show a copyable Tailscale Serve command based on the active service's local port and HTTPS address, or the saved settings when stopped. Run it manually on the PC; it remains active until separately disabled.

When a game disables its main window for a visible, enabled, owned Windows dialog in the same process, the remote page displays the dialog separately while the game video and audio continue. Restarting a stream in this state captures the owning game window and focuses the dialog. Input is blocked during transitions and until the dialog image has loaded. Only standard Windows dialogs are supported; ambiguous, unsupported, oversized, or unresponsive dialogs show an error instead. Operate those on the PC, or force-close the game if needed.

Primula's remote settings can stop a stream after a chosen time without input from any device; this is off by default and applies from the next stream. Opening the stream, taking control and input from the controlling device count as use, and input on the PC itself does not. The game stays open, and the device is told why the stream stopped. If the game was kept off the PC's speakers during that stream, it is muted as its audio comes back to the PC, even in the foreground and without background muting, until the PC receives keyboard or mouse input or the game is streamed again; a game that was already heard on the PC is left as it is. A hub too old to pass on the reason shows a plain stop instead.

Multiple registered devices can watch the same stream. Only one connection controls it at a time; viewers can explicitly take control. Switching to another game warns if another device is watching, and disconnects the previous viewers without closing their game. The switching device has priority to claim control for 60 seconds after the new stream starts.

When launching a game after it closes, the remote page waits for a window or for the previous process to exit before launching it again. After launching, it retries a failed capture pipeline start up to three times. It does not repeat a successful launch or retry a request with an unknown outcome. If the game is already running, launching it focuses its window instead.

To develop without building the remote service, use `pnpm tauri dev`. If remote access is enabled, start with `pnpm dev:remote` at least once to prepare the development sidecar.

Primula backs up the game database, `primula.sqlite3`, to the `backups` folder next to it: once on each day it has changed, for the last 14 such days, and as `before-schema-<version>.sqlite3` before a newer version changes its schema. A version of Primula from before that change does not open the changed database; to go back to it, quit Primula and put the copy back as `primula.sqlite3`.

Development and installed builds use the same settings, game data and remote port. Exit the installed app, including from the system tray, before starting the development app. Starting the development app can automatically start the remote service if remote access is enabled.

Sandboxie is accessed through `primula-sandboxie.exe`, a helper built from `src-tauri/src/bin/primula-sandboxie` alongside Primula and installed next to `primula.exe`. Primula starts it for each request, so `SbieDll.dll` is never loaded into Primula itself; a crash or hang in the DLL fails only that request, and a DLL replaced by a Sandboxie update is used from the next request without restarting Primula.
