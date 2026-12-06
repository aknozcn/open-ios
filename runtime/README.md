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

## Live run

`openios live <project> --run` watches a project folder and, on every save,
compiles the app against these runtime modules (`crates/openios-cli/src/sim_build.rs`,
the Rust port of `build.ps1`) and relaunches it in a new window at the same
position. Runtime modules are cached by a hash of their sources and rebuilt
only when those change; the app is built whole-module below 16 files and
incrementally above. `state.json` in `.openios-live/` reports `mode`
(`preview` or `run`), `build_ms` and the compiler diagnostics. State inside the
app is lost on every relaunch. This is a simulator build, not an iOS app.
