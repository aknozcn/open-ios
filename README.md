<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/openios-wordmark-white.svg">
    <img alt="OpeniOS" src=".github/assets/openios-wordmark-dark.svg" width="420">
  </picture>
</h1>

<p align="center"><b>Build, run and install iPhone apps from Windows. No Mac required.</b></p>

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="Platform: Windows" src="https://img.shields.io/badge/platform-Windows-0078D4.svg">
  <img alt="Status: experimental" src="https://img.shields.io/badge/status-experimental-orange.svg">
</p>

OpeniOS is a command-line toolkit written in Rust. On native Windows it compiles SwiftUI apps
(single files, SwiftPM packages or Xcode projects) for iPhone, signs them with your own Apple
developer account and installs them on a USB-connected iPhone. Its simulator runs your app in a
window on the PC and rebuilds it on every save, and AI agents can see and drive it over MCP.

<p align="center">
  <img alt="An AI agent edits a real SwiftUI app (86 files) while openios live rebuilds it on every save, about 2 seconds from save to new pixels on a desktop PC. Typing is sped up; the frames and timings are real simulator output, which is an approximation of iOS." src=".github/assets/openios-live-demo.gif" width="100%">
</p>

> [!WARNING]
> Early, experimental software. Building, signing and installing have been verified end to end on
> Windows 10 with a real iPhone (iOS 27), but they cover only part of what Xcode does. The simulator
> is an approximation: it is not real iOS and does not look exactly like a device. Read
> [Compatibility](#compatibility) before relying on it.

OpeniOS ships no Apple software. You provide Apple's SDK yourself, from your own copy of Xcode.

## Contents

- [Features](#features)
- [Simulator](#simulator)
- [Compatibility](#compatibility)
- [Requirements](#requirements)
- [Installation](#installation)
- [Quick start](#quick-start)
- [Mirror your app from the iPhone](#mirror-your-app-from-the-iphone)
- [Command reference](#command-reference)
- [Security and privacy](#security-and-privacy)
- [Architecture](#architecture)
- [Contributing](#contributing)
- [License](#license)

## Features

| Command | What it does |
|---|---|
| <code>openios&nbsp;build</code> | Compiles SwiftUI sources, a SwiftPM package or an Xcode project into an iPhone arm64 executable, `.app` or `.ipa`. |
| <code>openios&nbsp;run</code> | Builds, signs, installs and starts an app on a USB-connected iPhone in one step. |
| <code>openios&nbsp;sign</code> | Signs an app with an Apple development certificate, creating or reusing the certificate, App ID and provisioning profile through the App Store Connect API. |
| <code>openios&nbsp;install</code> | Installs a signed `.ipa` on a USB-connected iPhone. |
| <code>openios&nbsp;devices</code> | Lists connected iPhones (read-only). |
| <code>openios&nbsp;live</code> | Runs your app in the simulator (`--run`), or shows an instant preview, in a window that refreshes on every save. |
| <code>openios&nbsp;preview</code> | Renders a SwiftUI file to an **approximate** PNG, with an optional layout dump and watch mode. |
| <code>openios&nbsp;mcp</code> | Runs a stdio MCP server so AI agents can render previews and read a running simulator session. |
| <code>openios&nbsp;doctor</code> | Checks the local installation. |

Highlights:

- **Native Windows.** No WSL, no virtual machine, no cloud Mac.
- **Real Xcode projects.** Reads `.xcodeproj` files directly: targets, configurations, build
  settings, `Info.plist` variables, string catalogs and asset catalogs.
- **SwiftData on Windows.** Apple's SwiftData macro plugin exists only for macOS; OpeniOS ships its
  own compiler plugin (`@Model`, `@Relationship`, `@Attribute`, `@Transient`, `@Query`).
- **Third-party packages.** SwiftPM dependencies such as Alamofire and Moya resolve and build.
- **Your own account.** Signing uses your App Store Connect API key. The key never leaves your
  machine and is never copied.
- **Built for AI agents.** JSON output, layout dumps, a control channel and an MCP server let an
  agent edit code and check the result on its own.
- **Honest diagnostics.** Anything unsupported is reported with a stable code (`OIxxxx`) and is
  never dropped silently.

## Simulator

```powershell
openios live MyApp --run
```

`openios live` watches the app's source folder. On every save it first shows an instant preview of
the changed view, then compiles your unmodified app for Windows against OpeniOS's own
SwiftUI-compatible runtime and runs it in the window. The app keeps its `@State` across rebuilds,
so you stay on the screen you were editing.

What works today:

- Common SwiftUI: stacks, lists, forms, `ScrollView`, `NavigationStack`, `TabView`, sheets and
  alerts, `GeometryReader`, custom `Layout`, and many controls and modifiers.
- Mouse clicks, wheel and drag scrolling with inertia and rubber banding.
- SwiftData (`@Model`, `@Query`) over a local stand-in store.
- Apple frameworks without hardware behind them (camera, microphone, App Store, photo library) are
  inert stubs that report themselves. A scenario file can change their answers.
- A control channel (`--control`) for scripts and agents: tap, wheel, swipe, type, layout dump,
  screenshot.

Not yet: keyboard input into text fields, opening menus, the dark appearance, and exact iOS
styling. Icons are look-alikes (SF Symbols are Apple assets and are not included), and text uses
the bundled Inter font. Anything unsupported is drawn as a labelled placeholder with a diagnostic.

## Compatibility

Status of the iPhone build pipeline. ✅ supported · ⚠️ partial · ❌ not yet

| Area | Status | Notes |
|---|---|---|
| SwiftUI, UIKit and system frameworks | ✅ | Compiled against your SDK; runs on the device's real frameworks. |
| Observation (`@Observable`), `#Predicate` | ✅ | |
| SwiftData (`@Model`, `@Query`, relationships) | ✅ | `#Unique`, `#Index`, `@ModelActor` and transformable attributes are not yet supported. |
| SwiftUI `@State` | ⚠️ | Rewritten to the property wrapper, because the SwiftUI macro plugin is macOS-only. |
| `#Preview` | ⚠️ | Removed from build inputs. |
| SwiftPM packages and remote dependencies | ✅ | Executable products; see [SwiftPM packages](#swiftpm-packages). |
| Xcode projects (`.xcodeproj`) | ⚠️ | App target, sources, settings, `Info.plist`, resources. Xcode 16 synchronized folders are not yet supported. |
| String catalogs (`.xcstrings`) and `.strings` | ✅ | Plural variations that start with `%@` are skipped. |
| Asset catalogs (app icon, images, colors) | ⚠️ | Compiled without `actool`; not yet verified on a device. |
| Storyboards, XIBs, Core Data models | ❌ | Out of scope: OpeniOS targets SwiftUI apps. |
| Core ML, Metal | ❌ | |
| App extensions, widgets, App Clips | ❌ | The main app is built; extensions are reported as skipped. |
| Objective-C / C sources, binary frameworks | ❌ | |
| `@Entry`, App Intents, TipKit macros | ❌ | Their Apple plugins are macOS-only. |
| Development signing and USB install | ✅ | Verified on a real iPhone. |
| Starting the app from the PC | ⚠️ | `openios run` starts it and can print its output; there is no debugger. |
| App Store distribution | ❌ | Planned. |

## Requirements

| | Needed for |
|---|---|
| Windows 10 (19045+) or 11, x64 | everything |
| [Rust](https://rustup.rs) stable, MSVC toolchain | building OpeniOS; also provides `rust-lld`, used as the Mach-O linker |
| [Swift for Windows](https://www.swift.org/install/windows/) 6.x | `build`, `run`, `live --run` |
| Your own copy of Xcode, unpacked (its `Contents/Developer` folder) | `build`, `run` |
| A paid Apple Developer Program membership and an App Store Connect API key | `sign`, `run` |
| Apple Devices (Microsoft Store) or iTunes, opened once | `devices`, `install`, `run` |
| An iPhone with Developer Mode on | running apps on a device |

OpeniOS does not download Apple software. Obtaining and using Apple's SDK is your responsibility
under Apple's license terms.

## Installation

```powershell
git clone https://github.com/aknozcn/open-ios.git
cd open-ios
cargo build --release -p openios-cli -p openios-sim-host
.\target\release\openios.exe doctor
```

Then point OpeniOS at your SDK (or pass `--sdk` to each build):

```powershell
$env:OPENIOS_SDK = "C:\path\to\Xcode.app\Contents\Developer"
```

## Quick start

From an Xcode project to an app on your iPhone:

```powershell
# 1. Once: register your App Store Connect API key (Users and Access > Integrations > App Store Connect API)
openios signing setup --key-id ABC123XYZ9 --issuer-id <issuer-uuid> --key-path C:\keys\AuthKey_ABC123XYZ9.p8

# 2. Build, sign, install and start (--register-device only the first time Apple sees the phone)
openios run MyApp.xcodeproj --register-device
```

To work on the same app in the simulator instead:

```powershell
openios live MyApp --run
```

## Mirror your app from the iPhone

`openios mirror` shows the screen of your real app, running on your real iPhone, in a window on
your PC over Wi-Fi. Mouse, mouse wheel and keyboard drive the app. The app keeps running and
updating while you use other apps on the phone.

```powershell
# Build, sign, install and start with the mirror agent added (--mirror), then open the window
openios run MyApp.xcodeproj --mirror
openios mirror                      # the app last built with --mirror; or: openios mirror com.example.myapp
```

- **What you see is a software rendering.** The app draws its own screen into a picture, so blur
  and material effects, and some animations and effects of Core Animation, are missing; video,
  camera and Metal content may not show. It is the real app on the real phone, but not a
  pixel-exact copy of what the phone shows.
- **Input.** Left button = touch, wheel = a short drag (lists scroll), typing goes to the focused
  text field (Backspace and Enter work; arrow keys do not yet).
- **How it works.** `--mirror` adds a small agent to the app, adds `UIBackgroundModes: audio` (it
  plays silence to stay alive in the background), `NSBonjourServices` and a local-network
  description to its `Info.plist`, and a random token. The PC finds the phone with Bonjour (or
  `--host <ip>`).
- **Limits.** `--mirror` works for source files and Xcode projects (not SwiftPM packages yet) and
  needs a `.app`/`.ipa` output (`run` always has one). Phone and PC must be on the same Wi-Fi, and
  iOS asks for Local Network access on the first start. The window is Windows-only for now (other
  systems: `--no-window`). Not tested: a locked phone, long sessions, iPad, apps that use UIKit
  storyboards or several windows.
- **Security.** The agent listens on your local network only, accepts one PC at a time, and only
  after `hello <token>`; the token is made at build time and kept on this PC (`<out>/mirror-token`
  and under `%LOCALAPPDATA%\OpenIOS\signing\mirror\<bundle id>\`). Anyone who has the token and is
  on your network can see and drive the app, so keep it private.
- **Development builds only.** Touch injection uses private iOS API and the silent audio is a
  keep-alive trick; an app built with `--mirror` must never go to the App Store.
- **Headless.** `openios mirror --no-window --out <dir>` writes `screen.png` and `status.json` on
  every frame, for scripts and AI agents. `--scale 1-3` and `--fps 1-30` set the picture size and
  rate (defaults 2 and 10).

## Command reference

Run `openios <command> --help` for every option. Exit codes: `0` success (warnings allowed), `1`
failure, `2` usage error. Diagnostics print to stderr as:

```
warning[OI2002]: unsupported modifier '.shadow' (ignored)
  --> ContentView.swift:12:9
```

### build

```
openios build <file.swift>... | <package-dir> | <Project.xcodeproj>
              [-o <out | Name.app | Name.ipa>] [--sdk <Developer dir>] [--bundle-id <id>]
```

- **Swift files:** one file must declare the `@main` app. Options: `--module-name`, `--min-ios`.
- **Xcode project:** builds the application target (`--target` if there are several) in the
  `--configuration` (default `Debug`). Bundle id, version and `Info.plist` come from the project;
  `--bundle-id` overrides the bundle id.
- **Output:** a bare executable by default; an `-o` ending in `.app` or `.ipa` writes an unsigned
  app. `--bundle-id` is required for `.app`/`.ipa` built from sources or packages.
- Your source files are never modified; rewrites are applied to temporary copies and reported.

#### SwiftPM packages

`openios build <package>` uses SwiftPM from your Swift toolchain with a Swift SDK bundle generated
for your Apple SDK. Options: `--product`, `--release`. `SDKROOT` must name the toolchain's Windows
SDK (the Swift installer sets it), because manifests are compiled for the host.

- A copy of the package and SwiftPM's build folder live in `<package>/.build/openios/`.
- Dependencies are checked out with Git symbolic links disabled and long paths enabled, which some
  packages need on Windows.
- Not supported: packages without an executable product, registry dependencies, local path
  dependencies outside the package folder.

### run

```
openios run <sources | package | Project.xcodeproj> [--udid <UDID>] [--register-device]
            [--no-launch | --follow] [--out <dir>] [--json]
```

Builds, signs, installs and starts the app in one step, with the same inputs as `build`. Results go
to `./openios-run`. `--follow` prints the app's output until it stops; `--json` prints one report.

### mirror

```
openios mirror [<bundle id>] [--host <ip>] [--port 47011] [--scale 1-3] [--fps 1-30]
               [--no-window] [--out <dir>]
```

See [Mirror your app from the iPhone](#mirror-your-app-from-the-iphone). Errors: `OI7040` app not
found on the network, `OI7041` the app refused the token, `OI7042` protocol mismatch, `OI7043`
connection lost (it reconnects every second and keeps the last picture, dimmed), `OI7044` no token
known for the app (build it with `--mirror`), `OI7045` an error the app reported (for example an
iOS version without the private selectors touch injection needs), `OI7046` window cannot open.

### signing setup, sign

```
openios signing setup --key-id <id> --issuer-id <uuid> --key-path <AuthKey.p8>
openios sign <App.app | App.ipa> --bundle-id <id> --udid <UDID> [--register-device] [--out <dir>]
```

`sign` ensures, through the App Store Connect API, that your account has:

1. the device (registered only with `--register-device`),
2. an Apple Development certificate (its private key is generated and kept locally),
3. the App ID,
4. a development profile named `OpenIOS Dev <bundle id>`.

Existing items are reused, so repeated runs create nothing new. Nothing is ever revoked or deleted,
except an outdated `OpenIOS Dev` profile that OpeniOS itself created. The app is then signed, checked
by an independent structural verifier and written as `.app` and `.ipa` (default folder
`openios-signed`).

### devices, install

```
openios devices [--json]
openios install <App.ipa> [--udid <UDID>]
```

Both talk to Apple's USB service (`127.0.0.1:27015` on Windows). They never pair with the phone,
never uninstall anything and never change Developer Mode. If the phone is locked, untrusted or the
service is not running, you get one plain message saying what to do.

### live

```
openios live <project-dir | file.swift> [--run] [--device iphone-16|iphone-se] [--scale 1-3]
             [--state-dir <dir>] [--no-window] [--control]
```

Without `--run`, the window shows the instant preview only. On every update `screen.png`,
`layout.json` and `state.json` are written to the state folder (default `<project>/.openios-live`),
so a script or agent can read what is on screen. With `--control`, JSON-line commands on stdin
(`tap`, `wheel`, `swipe`, `type`, `dump`, `screenshot`, `state`, `wait`, `quit`) are answered on
stdout.

### preview

```
openios preview <file.swift> [-o out.png] [--device iphone-16|iphone-se] [--view <Name>]
                [--json] [--dump-layout layout.json] [--watch]
```

Renders an **approximation** of a SwiftUI view using the bundled Inter font. Unsupported views are
drawn as dashed placeholders, each with a diagnostic. `--json` prints one result object per render;
`--dump-layout` writes every view's frame in points; `--watch` re-renders on save. Outputs are
written atomically.

### mcp

```
openios mcp [--root <dir>]
```

A stdio MCP server with four read-only tools: `preview_render`, `preview_layout`,
`preview_diagnostics` and `live_state` (the state and picture of a running `live` session). To use
it with Claude Code:

```powershell
claude mcp add openios -- C:\path\to\openios.exe mcp --root C:\path\to\project
```

The server writes no files, refuses paths outside the root, UNC and device paths, and limits
sources to 1 MiB and calls to 10 seconds.

## Security and privacy

- **API key.** `signing setup` stores only the Key ID, the Issuer ID and the *path* to your `.p8`
  under `%LOCALAPPDATA%\OpenIOS\signing\`. Keys and state inside the current project folder are
  refused. Tokens and keys are never printed or logged.
- **Package builds run code.** Building a SwiftPM package runs its manifest and build plugins, and
  those of its dependencies, unsandboxed. Build only packages you trust.
- **No host paths in binaries.** Executables are linked without debug symbols, and remaining paths
  of your machine are overwritten with neutral text of the same length (reported as `OI2013`).
- **Read-only device access.** See [devices, install](#devices-install).
- **Mirror.** See [Mirror your app from the iPhone](#mirror-your-app-from-the-iphone): token, local
  network only, development builds only.
- **Local simulator.** The simulator talks to your app over `127.0.0.1` with a one-time token.

## Architecture

| Part | Role |
|---|---|
| `crates/openios-cli` | The `openios` binary: commands, build driver, Xcode project reader, packaging, live loop. |
| `crates/openios-engine` | Shared engine: scene tree, layout, text, rendering, compositor, simulator protocol. |
| `crates/openios-preview` | Instant preview: tree-sitter parse of SwiftUI into engine scenes. |
| `crates/openios-sim-host` | The simulator window and the host library the app talks to. |
| `crates/openios-deploy` | App Store Connect client, code signing (via `apple-codesign`), signature verifier, USB device access (via `idevice`). |
| `crates/openios-macros` | Compiler plugin that implements the SwiftData macros for the Swift compiler on Windows. |
| `runtime/` | The SwiftUI-compatible Swift modules and framework stubs your app is compiled against in the simulator. |

## Contributing

Issues and pull requests are welcome. Before opening a pull request:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

End-to-end build tests run only when `OPENIOS_SDK` is set. Commit messages follow
[Conventional Commits](https://www.conventionalcommits.org). The most useful contributions today
are the ❌ rows of the [compatibility table](#compatibility).

## License

MIT, see [LICENSE](LICENSE). The bundled Inter font is under the SIL Open Font License, see
[OFL.txt](crates/openios-engine/assets/fonts/OFL.txt). Simulator icons are drawn from
[Phosphor](https://phosphoricons.com) (MIT). OpeniOS uses
[apple-codesign](https://github.com/indygreg/apple-platform-rs) (MPL-2.0) and
[idevice](https://github.com/jkcoxson/idevice) (MIT).
