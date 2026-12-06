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
logs once to stderr, and key types expose `isOpenIOSSimulatorStub`.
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
the Rust port of `build.ps1`) and relaunches it in a new window at the same
position. Runtime modules are cached by a hash of their sources and rebuilt
only when those change; the app is built whole-module below 16 files and
incrementally above. `state.json` in `.openios-live/` reports `mode`
(`preview` or `run`), `build_ms` and the compiler diagnostics. State inside the
app is lost on every relaunch. This is a simulator build, not an iOS app.

## SwiftUI surface

The module also accepts what a typical app uses: `@Environment`
(key paths and `@Observable` objects), `@Bindable`, `@AppStorage`, `@State`
identity across rebuilds, `.task/.onAppear/.onChange`, controls (`Image`,
`Label`, `Toggle`, `Picker`, `Slider`, `TextField`, `ProgressView`, `Link`,
`Menu`), containers (`Form`, `List`, `Section`, `ScrollView`, `TabView`,
`NavigationStack`, `GeometryReader`), sheets and alerts, gradients and many
modifiers. Layout and drawing stay basic: unsupported things become a
labelled placeholder plus a diagnostic (`NOTE|kind|detail` lines in headless
output). `Image(systemName:)` never draws a symbol (SF Symbols are Apple
assets): it is a rounded square with the first letter and the note
`unsupported-symbol|<name>`.

Hooks for other shim modules: `Color(_oiLight:dark:)` and `Font._oiMake(...)`
(for `Color(uiColor:)` and `Font(UIFont)`), `_OIPlaceholderView(label:)` (for
`VideoPlayer`), `EnvironmentKey`/`EnvironmentValues` (for `\.modelContext`).
`UIViewRepresentable` and `String(localized:)` are not provided here.
