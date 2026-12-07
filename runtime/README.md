# OpenIOS simulator runtime (experimental, S0 spike)

This directory is the start of the OpenIOS **simulator**: our own
SwiftUI-compatible Swift module (`Sources/SwiftUI`) that a user's
unmodified SwiftUI app is compiled against for Windows
(`x86_64-unknown-windows-msvc`). The screen is drawn by the Rust host
(`crates/openios-sim-host`) in a window.

This is a **preview approximation**, not Apple's iOS Simulator and not
real SwiftUI. Only a tiny API subset exists today (App, WindowGroup,
VStack, HStack, Text, Button, Spacer, `@State`, a few modifiers).

## Framework stubs

`modules.txt` also lists stub modules for the Apple frameworks an app imports
(UIKit, AVFoundation, AVKit, Speech, StoreKit, Photos, NaturalLanguage,
CoreGraphics, CoreMedia, CoreVideo, QuartzCore, UniformTypeIdentifiers) plus
`FoundationCompat` (Foundation API missing on Windows, such as
`String(localized:)`). They exist so an app type-checks and links, not to
emulate iOS. Pure computation is real (`CGAffineTransform`, `CMTime`, `UTType`
hierarchy, pixel buffers). Hardware and services are inert: no camera,
microphone, speech model, App Store or photo library exists, authorization is
reported as denied, and operations fail with `OpenIOSStubError`. Each stub
logs once to stderr, and key types expose `isOpenIOSSimulatorStub`. A
[scenario file](#scenarios) changes those answers on purpose.
`@objc`, `#selector`, `class X: Bundle` and `NSAttributedString()` cannot
compile on Windows. `adapt.ps1` stages a copy of an app directory with minimal,
reported rewrites (`adapted: file:line: reason`; line numbers are kept, the
original is never touched): `#selector(x)` becomes an inert `Selector("x")`,
`@objc` is dropped, `class X: Bundle` inherits `OpenIOSBundleShim`,
`NSAttributedString()` becomes `NSAttributedString(string: "")`. What relied on
Objective-C dispatch (selector observers, display-link targets, re-classing
`Bundle.main` with `object_setClass`) is therefore inert, and says so on
stderr. `build.ps1 -App <dir>` and `compat.ps1` run the adaptation (add
`-NoAdapt` to compat to see the raw errors; `-List` prints every error).
Both compile with `-D DEBUG`, as a simulator run is a debug build.

`UserNotifications` is a stub too: permission is denied and nothing is ever shown.

`build.ps1` and `compat.ps1` import Foundation, CoreGraphics and UIKit
implicitly into the app, as Apple's SwiftUI re-exports them.

Build and run the spike: `powershell -ExecutionPolicy Bypass -File runtime/build.ps1`.
The end-to-end test lives in `crates/openios-sim-host/tests/e2e.rs`.

## Scene protocol (generated Swift encoder)

The Rust engine (`crates/openios-engine`) owns layout and drawing; a front-end
changes the screen by sending scene transactions (`Create`, `SetProps`,
`SetChildren`, `Remove`, `SetRoot`) as one byte buffer to the host
(`oi_scene_commit`, then `oi_scene_render`; see `crates/openios-sim-host/src/scene_abi.rs`).

`Sources/SwiftUI/Generated/SceneWire.swift` is **generated, do not edit**. It
holds the `Wire*` value types and `SceneWriter`, which appends ops and returns
the bytes with `finished()`. It comes from
`crates/openios-engine/schema/scene.schema`, the same file that generates the
Rust decoder, so the two cannot drift: a Rust unit test fails when either
checked-in file differs from what the schema produces.

After changing the schema (the comment at its top explains how to add a node
kind or property), regenerate with:

    cargo run -p openios-engine --example gen_scene_wire

and commit the schema, `src/wire/generated.rs` and `SceneWire.swift` together.

## Live run

`openios live <project> --run` watches a project folder and, on every save,
compiles the app against these runtime modules (`crates/openios-cli/src/sim_build.rs`,
the Rust port of `build.ps1`; sources go through the Rust port of `adapt.ps1`
first, see `adapt.rs`). Runtime modules are cached by a hash of their sources
and rebuilt only when those change; the app is built whole-module below 16
files and incrementally above. `state.json` in `.openios-live/` reports `mode`
(`preview` or `run`), `build_ms`, the compiler diagnostics, the app's notes and
how much state was kept. This is a simulator build, not an iOS app.

### Two processes

`openios live` owns the window, the banners and the rasterizer. The compiled
app is a separate process that is restarted on every successful build. It
sends the engine's `DisplayList` frames, its notes and its state reports to
`openios live` and receives pointer events, typed text and requests back. The
protocol and its codec are in `crates/openios-engine/src/pipe.rs` (the engine
crate, so a headless host can loop the same messages back in-process). Every
message is an 8-byte header (`u32` length, `u16` type, `u16` reserved) and a
body; every field is bounds-checked, and bytes that do not decode are an error,
never a panic. The transport is a TCP connection on `127.0.0.1` (port chosen
by the OS) with a one-time token the app must present in its hello
(`OPENIOS_SIM_PIPE`, `OPENIOS_SIM_PIPE_TOKEN`), not a named pipe: the app's
own stdout and stderr stay free for `print`, and they go to `app.log` in the
state folder. Without these variables an app opens its own window or, with
`OPENIOS_SIM_HEADLESS=1`, runs without one (tests and screenshots), as before.

What the protocol fixes now, so that scrolling and animation (a later phase)
are not a breaking change:

- Both sides start with a `Hello{proto, engine_build}`. A different protocol
  number or engine build ends the connection with a banner ("rebuild the app
  with this openios"); there is no partial compatibility.
- A `Frame{seq, time_us, flags, sections[]}` carries tagged sections. Only
  `DLST` (the display list) is filled today; `SCRL`, `ANIM` and `HITS` are
  reserved tags, and a window skips a section it does not know. Message
  numbers for a scroll request, a wheel event, a key, a time tick and a
  settled scroll offset are reserved and refused until they exist.
- The window process keeps the last decoded display list and draws it through
  one path, compose, rasterize, banner (`Session::redraw_app` and
  `Session::compose` in `live.rs`). Today compose is the list as it is; a redraw
  timer can run the same path without the app (`Session::wants_redraw`, always
  false today).
- The pointer is forwarded raw: down, move, up and cancel, each with a
  sequence number and a timestamp. The control channel's `tap` is a down and an
  up through the same path as a real click.
- Every timestamp is the window process's clock (microseconds). The app echoes
  the time of the input a frame answers to in `Frame.time_us`; it never reads a
  clock of its own for what is on screen.
- The app's pipe reader runs on its own thread and may lock the host scene
  (a layout dump is answered there). Only events that can run user closures
  (pointer, text, save, close) hop to the Swift main thread.

While a build runs the window shows the instant preview of the saved file
(approximate, not iOS) and the old app keeps running. When the build works the
old app writes its state snapshot, the new app starts and restores it, and the
old app ends only after the new one has sent its first frame; the window never
closes in between. When the build fails the old app stays on screen with the
compiler errors in a banner and still takes input.

### State across a restart

Before it is replaced, the app writes `app-state/snapshot.json` (in the state
folder): the `Codable` values of `@State` properties, keyed by identity path,
property name and type name. Navigation paths and tab selections are kept when
the app holds them in `@State` (`NavigationPath` is `Codable`). The new app
gives each value back to the property that matches and reports how many
matched and how many could not be kept (the view was renamed, moved or removed;
the banner says so for a few seconds). Values that are not `Codable` (an
`@Observable` model, a class) are not stored and are counted as skipped. The
SwiftData stand-in keeps its store in `app-state/swiftdata/`. Entries carry a
kind (`state` today; `scroll` is reserved for settled scroll offsets, keyed by
identity path alone) and never a node id. Scroll offsets are not saved in the
snapshot: the window process keeps them across a restart and matches regions by
their identity hash. A live session starts without the state of an earlier one.

### Control channel

`openios live <project> --run --control` reads one JSON object per line from
stdin and answers with one JSON object per line on stdout (`--no-window` makes
it work without a display):

| command | effect |
| --- | --- |
| `{"cmd":"tap","x":100,"y":200}` | press and release at that point (device points), answers when the app has drawn the result |
| `{"cmd":"wheel","x":200,"y":400,"dy":120}` | a wheel turn at that point (`"pixels":true` for a touchpad); answers when the scrolling came to rest, with the offset of every scroll region |
| `{"cmd":"swipe","x0":200,"y0":600,"x1":200,"y1":400,"ms":100}` | a drag, let go after `hold_ms` more: the window process decides if it scrolls (fling, rubber band) or the app gets it; answers like `wheel` |
| `{"cmd":"type","text":"hi"}` | keyboard text for the app (no text field takes keyboard input yet; the app notes that it ignored it) |
| `{"cmd":"dump"}` | the layout JSON of the frame on screen |
| `{"cmd":"screenshot","path":"shot.png"}` | the pixels of the window as a PNG |
| `{"cmd":"state"}` | the content of `state.json` |
| `{"cmd":"wait","phase":"running","after_seq":3}` | answers when the run reaches that phase after render number 3 |
| `{"cmd":"quit"}` | ends the session |

`id` is echoed in the answer. The session also ends when stdin closes. The
MCP tool `live_state` returns the same `state.json` (and optionally the
picture) of a running session to an agent.

### Scrolling runs in the window process

The app sends each frame as painted: scrolled content stays in content
coordinates between `PushScroll`/`PopScroll`, and a `SCRL` section lists the
regions. The window process keeps that frame and a `Compositor`
(`openios_engine::compose`): the mouse wheel and a pointer drag (past 10 pt
along a scrollable axis it becomes a scroll and the app gets a `Cancel`) move
it, a release flings with deceleration, an overscroll springs back, and a
redraw timer flattens the kept frame at the new offsets and rasterizes it, so a
long list scrolls without any call into the app. The app is told the offsets
(`ScrollChanged`) when a region settles and before a pointer event it gets,
only to mirror them for hit tests. A press that stops a moving region is not a
tap. All motion is a closed-form function of explicit times (microseconds).

Headless script steps (`OPENIOS_SIM_SCRIPT`, `;` separated) for this:
`swipe:x0,y0,x1,y1,ms[,hold_ms]` presses, drags in 16 ms steps and lets go on
a clock the script owns; `tick:ms` moves that clock on, advances the motion,
draws, and prints `TICK|clock_ms|active`; `swheel:x,y,dx,dy[,pixels]` is an
eased wheel turn; `offset:n` prints `OFFSET|n|x|y`. (`wheel:` is the immediate,
unanimated one.)

## SwiftUI surface

The module also accepts what a typical app uses: `@Environment`
(key paths and `@Observable` objects), `@Bindable`, `@AppStorage`, `@State`
identity across rebuilds, `.task/.onAppear/.onChange`, controls (`Image`,
`Label`, `Toggle`, `Picker`, `Slider`, `TextField`, `ProgressView`, `Link`,
`Menu`), containers (`Form`, `List`, `Section`, `ScrollView`, `TabView`,
`NavigationStack`, `GeometryReader`), sheets and alerts, gradients and many
modifiers. Layout and drawing stay basic: unsupported things become a
labelled placeholder plus a diagnostic (`NOTE|kind|detail` lines in headless
output). `Image(systemName:)` is drawn from look-alike icons (Phosphor, MIT; SF
Symbols are Apple assets, so the shapes differ) for the names in the engine's
mapping table; any other name is a labelled placeholder and an `OI3060`
diagnostic (`NOTE|layout|...`). `Toggle`, `Slider`, `ProgressView` (bar and one
static spinner frame) and `Stepper` are drawn by the engine; a tap or a drag
changes the binding here (windowed or with the `tapbutton:` / `dragbutton:`
script steps). Only the light appearance is drawn.

Hooks for other shim modules: `Color(_oiLight:dark:)` and `Font._oiMake(...)`
(for `Color(uiColor:)` and `Font(UIFont)`), `_OIPlaceholderView(label:)` (for
`VideoPlayer`), `EnvironmentKey`/`EnvironmentValues` (for `\.modelContext`).
`UIViewRepresentable` and `String(localized:)` are not provided here.

## Scenarios

By default every fake answers "denied" or "nothing there". A **scenario file**
makes them answer with scripted values instead, so screens that need a camera,
a transcript or a purchase can be previewed and screenshotted. The output is a
preview approximation: nothing here is real hardware, a real recognizer or the
App Store.

**Where the file is read from.** `openios.scenario.json` in the app's working
directory, read once when the app first needs it. `OPENIOS_SCENARIO=<path>`
names another file (a missing file is reported). Relative paths inside the file
(a camera image) are relative to the scenario file. No file means the safe
defaults above, and the screen is left exactly as the app built it.

**Everything simulated is labelled.** When a scenario file is loaded, the root
of the app gets an orange banner: `SIMULATED (preview approximation, not iOS)`,
then one line per fake the app has used (`- Camera: test pattern 160x120,
permission authorized`), then one red `!` line per problem in the file. The
camera's frames also carry the word SIMULATED in the picture (when the frame is
at least 58 x 12 pixels). `OpenIOSScenario.activeFakes` lists the same fakes in
Swift. With `OPENIOS_SIM_FAKES_FILE=<path>` set, the runtime rewrites that file
after every change so a window outside the device screen can show them:

```json
{"preview_approximation":true,"scenario":"granted","fakes":[{"id":"camera","label":"..."}],"diagnostics":[]}
```

**Mistakes are reported, never defaulted silently.** An unknown key, a wrong
type, an out-of-range number, a bad enum value or broken JSON (with line and
column) each produce one diagnostic on stderr and in the banner, written as
`scenario <file>: <path>: <message>`. The offending value then falls back to the
safe default.

### File format (version 1)

Every key is optional. Unknown keys are errors.

```json
{
  "version": 1,
  "name": "granted",
  "locale": "en_US",
  "clock": { "now": "2026-03-01T09:30:00Z", "frozen": true },
  "permissions": {
    "camera": "authorized",
    "microphone": "authorized",
    "speech": "authorized",
    "photos": "limited",
    "notifications": { "status": "notDetermined", "onRequest": "authorized" }
  },
  "camera": { "source": "testPattern", "width": 320, "height": 240, "frameRate": 10, "frames": 30 },
  "speech": {
    "locale": "en-US",
    "transcript": [
      { "atMs": 300, "text": "set a timer" },
      { "atMs": 900, "text": "set a timer for ten minutes", "final": true }
    ]
  },
  "store": {
    "currency": "USD",
    "purchase": "success",
    "entitled": ["pro.monthly"],
    "products": [
      { "id": "pro.monthly", "name": "Pro monthly", "description": "All features", "price": "4.99",
        "displayPrice": "$4.99", "period": { "unit": "month", "value": 1 },
        "freeTrial": { "unit": "week", "value": 1 } }
    ]
  },
  "photos": {
    "assets": [
      { "id": "a1", "kind": "image", "width": 3024, "height": 4032, "createdAt": "2026-02-01T10:00:00Z" },
      { "id": "a2", "kind": "video", "width": 1920, "height": 1080, "durationSeconds": 12.5 }
    ]
  }
}
```

| Key | Meaning |
|---|---|
| `version` | Must be `1` when present. |
| `name` | Shown in the banner. |
| `permissions.<kind>` | `camera`, `microphone`, `speech`, `photos`, `notifications`. A status string, or `{ "status", "onRequest" }`. Statuses: `notDetermined`, `denied`, `restricted`, `authorized`; `photos` also `limited`; `notifications` also `provisional`. A plain string answers a permission prompt with the same value (`notDetermined` and `restricted` answer `denied`). `onRequest` (`authorized`, `denied`, `limited`, `provisional`) is what the prompt returns when the status is `notDetermined`; after that the status stays. Missing kinds are `denied`. |
| `camera` | Adds a simulated back camera. `source`: `testPattern` (colour bars and a moving marker; `width` 64..4096, `height` 48..4096) or `image` with `"image": "path.bmp"` (an uncompressed 24- or 32-bit BMP: the runtime has no PNG or JPEG decoder, and says so if given one). `frameRate` 1..60, `frames` 1..600 per `startRunning()`. Frames reach the `AVCaptureVideoDataOutput` delegate as BGRA `CVPixelBuffer`s. They flow only when camera permission is granted and a camera input was added; with permission denied `AVCaptureDeviceInput(device:)` throws. Without this key there is no camera device. |
| `speech` | Gives `SFSpeechRecognizer(locale:)` a recognizer for `locale` (other locales still return nil). `transcript` lines are `{ atMs, text, final }`: results arrive `atMs` after `recognitionTask` starts, partial results first (skipped when the request does not ask for partials). The last line is final unless a line says `"final": true`. The audio the app appends is ignored. Needs speech permission, otherwise the task fails with an error. |
| `store` | `Product.products(for:)` returns the listed products whose ids were asked for; `purchase()` answers `purchase`: `success` (verified transaction), `cancelled`, `pending` or `failed` (throws). `entitled` ids, plus products bought in this run, come out of `Transaction.currentEntitlements`. `price` is decimal text; `displayPrice` overrides the formatted price (built-in for USD, EUR, GBP, TRY, JPY; otherwise `CODE 4.99`). `period` and `freeTrial` are `{ unit: day|week|month|year, value }`. Without this key products fail to load, as before. |
| `photos` | The assets `PHAsset.fetchAssets(with:options:)` returns (metadata only: there are no pixels). Assets the app adds through `PHAssetCreationRequest` join the list for the run. Needs photos permission. Sort descriptors are ignored. |
| `clock.now` | ISO 8601 time that the stub frameworks use for dates they create (transactions, added photos). `frozen` (default `true`) stops it; `false` lets it run from `now`. |
| `locale` | Locale identifier (`en_US`, `tr-TR`) exposed as `OpenIOSScenario.localeIdentifier`. |

**Limits worth knowing.** `Date()` and `Locale.current` in the app are the real
ones: Foundation cannot be replaced from the runtime, so `clock` and `locale`
only reach what the stub frameworks produce. Scripted speech timings are real
time in the window; in a headless run (`OPENIOS_SIM_HEADLESS`) nothing waits and
the results arrive at once, in order. Permissions are the scenario's, not the
user's: nothing here asks for real access.

The fixture `fixtures/sim/05-scenarios` (camera, speech, purchase, photo and
notification screens, with `granted`, `denied` and `bad` scenario files) is run
by `crates/openios-sim-host/tests/scenarios.rs`.
