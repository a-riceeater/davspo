# Detecting timeline playback in DaVinci Resolve

Measured on 29 December 2026 with **DaVinci Resolve Free 21.2.1**, macOS 26.6.1
(Apple silicon) and Spotify 1.3.14.

## Summary

| Method | Works in Free? | Verdict |
|---|---|---|
| Scripting API, external process | No | Rejected |
| Scripting API, script inside Resolve | Runs, but cannot send data out | Rejected |
| **Power assertion (macOS)** | **Yes, no permission needed** | **Used on macOS** |
| **Accessibility / UI Automation** | macOS: yes. Windows: untested | **Used on Windows** |
| Keyboard monitoring | – | Not used |
| Audio activity | macOS: no signal | Fallback on Windows only |

## 1. Scripting API

Checked against `Developer/Scripting/README.md`, `CHANGELOG.md` and
`DaVinciResolveScript.pyi` as installed with 21.2.1.

- There is no "is playing" call, no transport control and no playback callback.
  The only relevant method is `Timeline.GetCurrentTimecode()`, so playback would
  have to be inferred by polling.
- The Workflow Integration callbacks are `RenderStart`, `RenderStop` and
  `ResolveQuit`, and those plugins are documented as a Studio feature.
- External scripting is documented as a preference in Studio. In Free, connecting
  from `fuscript` returned `nil`.
- A Lua script started from Workspace > Scripts does run in Free, but `require` is
  `nil` there, so it has no FFI or sockets. A second script that tried to write a
  file with `io.open` left no file. We did not try to work around these limits.

Timecode polling in **Studio** was not tested. It would be a new `ResolveMonitor`.

## 2. Power assertion (macOS)

While its transport runs, Resolve holds a `NoDisplaySleepAssertion` so the screen
stays on. `IOPMCopyAssertionsByProcess` is public API and needs no permission.

Time from a real mouse click on the transport button until the assertion changed:

| Page | Play | Play Reverse | Stop |
|---|---|---|---|
| Cut | 147 ms | 6 ms | 10–11 ms |
| Edit | 135 ms | 139 ms | 17–25 ms |
| Color | 54 ms | 53 ms | 55–118 ms |
| Fairlight | 18 ms | no such button found | 1 ms |
| Deliver | 63 ms | 55 ms | 44–51 ms |

- It followed rapid toggling and stayed on through J and L shuttle speeds.
- It stayed off in the part of a manual test that covered dragging the playhead and
  holding an arrow key. So **scrubbing does not trigger the automation**.
- End to end, Spotify's volume began to change 114–252 ms after the click.

This is observed behaviour, not a documented contract. Blackmagic could change it.

## 3. Accessibility

Resolve exposes checkboxes named `Play Reverse`, `Stop` and `Play` whose values
follow the transport. Not used on macOS because it needs the Accessibility
permission, was no faster in practice, was not found on the Fusion page, and can
go stale: `AXPress` flips the value without starting playback. Finding the buttons
took about 0.1 s while stopped but 14 s during playback, so on Windows detection
runs on its own thread. If that is as slow there, playback that is already running
when davspo starts, or a page change during playback, will be noticed late.

Windows does not let an ordinary process read another app's power requests, so
there we read the same buttons through UI Automation. **This has only been
type-checked, never run on Windows.** Names are matched in English, so other
interface languages use the audio fallback.

## 4. Keyboard

Not used. The signals above already cover the keyboard, the mouse and control
surfaces, and watching keys would need another sensitive permission.

## 5. Audio

- macOS: Resolve keeps its audio output running even when stopped, so "is this
  process producing audio" is always true. Measuring real levels would need the
  audio capture permission.
- Windows: the per-application peak meter is used only when the transport buttons
  cannot be found. Silent passages longer than 1.5 s look like a stop.

## Not verified

- Clip playback in the Media page or source viewer, and playback on the Fusion page.
- Whether rendering holds the same assertion, which would lower the music.
- The App Store build and Resolve Studio.
- Anything on Windows.

`davspo-platform/examples/probe.rs` prints the live signal, for checking any of these.

## Spotify on macOS

- Spotify handles one Apple event per frame, so each read takes about 16 ms. Commands
  are sent without waiting for a reply.
- After setting volume `v`, Spotify reports `v - 1`, except at multiples of 20.
  Saving and restoring raw readings took the volume from 50 to 42 in eight cycles.
  The adapter corrects for this and has a test for it.
- When Spotify plays on another device through Spotify Connect, these commands may
  affect that device. Not tested.
