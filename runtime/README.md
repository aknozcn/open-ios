# OpenIOS simulator runtime (experimental, S0 spike)

This directory is the start of the OpenIOS **simulator**: our own
SwiftUI-compatible Swift module (`Sources/SwiftUI`) that a user's
unmodified SwiftUI app is compiled against for Windows
(`x86_64-unknown-windows-msvc`). The screen is drawn by the Rust host
(`crates/openios-sim-host`) in a window.

This is a **preview approximation**, not Apple's iOS Simulator and not
real SwiftUI. Only a tiny API subset exists today (App, WindowGroup,
VStack, HStack, Text, Button, Spacer, `@State`, a few modifiers).

Build and run the spike: `powershell -ExecutionPolicy Bypass -File runtime/build.ps1`.
The end-to-end test lives in `crates/openios-sim-host/tests/e2e.rs`.

## SwiftUI surface

The module also accepts what a real app such as Cue uses: `@Environment`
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
