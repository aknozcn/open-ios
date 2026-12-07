<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/openios-wordmark-white.svg">
    <img alt="OpeniOS" src=".github/assets/openios-wordmark-dark.svg" width="420">
  </picture>
</h1>

A Windows-first toolkit, written in Rust, for previewing a documented subset of SwiftUI without a Mac.

**Preview output is an approximation. It is not real iOS** and may differ from what a device or the
Apple simulator shows.

**Early project:** `openios preview` renders `Text` literals (text styles,
`.system(size:weight:)`, `.fontWeight`, `.bold`, wrapping, `.multilineTextAlignment`,
`.lineLimit`), `Button` (default style; actions are never run), `Divider`, `VStack`, `HStack`,
`ZStack`, `Spacer`, `Rectangle`, `RoundedRectangle`, `Circle`, `Capsule` and colors, with
`.padding`, `.frame`, `.background`, `.overlay`, `.fill`, `.foregroundColor`/`.foregroundStyle`,
`.tint`, `.cornerRadius`, `.clipShape`, `.opacity` and `.offset`. `@State` properties with a literal
value are treated as constants. A status bar is drawn for both devices (`--device iphone-16`, the
default, or `iphone-se`). Text uses the bundled Inter font (regular, medium, semibold and bold).
Other views are drawn as dashed placeholders and other modifiers are ignored, each with a diagnostic
([codes](crates/openios-preview/src/diag.rs)).

## Preview command

```
openios preview <file.swift> [-o <out.png>] [--device iphone-16|iphone-se] [--view <Name>]
                [--json] [--dump-layout <out.json>] [--watch]
```

The exit code is 0 if everything asked for was written (warnings allowed), 1 on failure and 2 on a
usage error. Without `--json`, diagnostics are printed to stderr:

```
warning[OI2002]: unsupported modifier '.shadow' (ignored)
  --> ContentView.swift:12:9
```

- `--json` prints one JSON object on a single line to stdout, and diagnostics only inside it, not on
  stderr. Usage errors (exit code 2) print no JSON.

  ```
  {"ok":true,"output":"preview.png","device":{"name":"iphone-16","width_pt":393,"height_pt":852,"scale":3},
   "view":"ContentView","diagnostics":[],"duration_ms":41}
  ```

  Each diagnostic has `severity`, `code`, `message`, `file`, `line` and `col`. On failure `ok` is
  `false` and every key is still present:
  - `output` is the PNG written by this render, or `null` if none was. It is set if only the layout
    file could not be written.
  - `view` is the rendered view, or `null` if nothing was rendered (unreadable file, syntax error,
    view not found). It is set if only writing an output failed.
  - `diagnostics` says why. Problems with a whole file (it cannot be read, written or watched) point
    at line 1, column 1 of that file.
- `--dump-layout <out.json>` writes `{"device": {...}, "root": node}`, where each node is
  `{"kind", "frame": {"x", "y", "w", "h"}, "line", "children"}`, in points from the top left of the
  screen.
- `--watch` renders once, then again whenever the file is saved, until Ctrl+C. A failed render is
  reported and leaves the previous PNG in place. With `--json`, each render prints its own line.
  Status messages go to stderr.

The PNG and the layout file are replaced atomically, so a reader never sees a partial file. An `-o`
or `--dump-layout` path that names the input file, or the same file for both, is refused with exit
code 1 before anything is written.

## MCP server

`openios mcp [--root <dir>]` is a stdio MCP server, so that an AI agent can edit SwiftUI and see the
result. It offers three read-only tools: `preview_diagnostics`, `preview_layout` (frames in points)
and `preview_render` (a PNG). Each takes `path` (a `.swift` file inside the root, by default the
current directory) or `source` (inline Swift), and optionally `view` and `device`; `preview_render`
also takes `scale` (1, 2 by default, or 3). Previews are an approximation, not real iOS.

To use it from Claude Code, build the binary and register its absolute path:

```
cargo build --release -p openios-cli
claude mcp add openios -- C:\path\to\OpeniOS\target\release\openios.exe mcp --root C:\path\to\project
```

The server writes no files and refuses UNC and device paths from the client. Sources are limited to 1 MiB and a call to 10 seconds.

## Experimental: iPhone builds on Windows

```
openios build <file.swift>... [-o <out>] [--sdk <Developer dir>] [--min-ios 17.0]
              [--module-name <Name>]
```

Compiles SwiftUI sources into an **unsigned iPhone arm64 Mach-O executable**. It is not an
installable app: there is no signature, and the output has not been run on a device (see below for
`.app` and `.ipa` outputs).

**You supply Apple's SDK yourself.** OpenIOS ships no Apple files and downloads none. Apple's SDK
license restricts its use on non-Apple hardware; read it and decide whether you may use it.

You need:

- the `Xcode.app/Contents/Developer` folder of your own unpacked copy of Xcode, given with `--sdk`
  or `OPENIOS_SDK`;
- a Swift toolchain with `swiftc` on `PATH` (or `OPENIOS_SWIFTC`);
- a Mach-O linker: the `rust-lld` of your Rust toolchain, found through `rustc` (or `OPENIOS_LLD`).

Apple ships most SwiftUI macro plugins only for macOS. Temporary copies of your sources (never the
originals) are therefore rewritten, and each rewrite is reported: `@State` becomes an alias of the
`SwiftUI.State` property wrapper, and top-level `#Preview` blocks are removed. `@Entry`,
`@Animatable` and SwiftData's `@Model` are not handled and fail to compile. The default output name
is the module name (`OpenIOSApp`). Exit codes are as for `preview`.

### SwiftPM packages

```
openios build <package-dir | Package.swift> [-o <out>] [--sdk <Developer dir>]
              [--product <Name>] [--release]
```

**Building a package runs its manifest and build plugins, and those of its dependencies,
unsandboxed on your machine.** Build only packages you trust.

SwiftPM from the folder of `swiftc` does the build, with `swift` and `llvm-ar` taken from there and
a Swift SDK bundle that `openios` generates for your Apple SDK. It uses
`--build-system native`, which SwiftPM has deprecated and may remove. On Windows `SDKROOT` must name
the toolchain's Windows SDK (the Swift installer sets it), because the manifest is compiled for your
machine. SwiftPM may also warn that it cannot create a `debug` or `release` symbolic link.

- Your files are not modified. A copy of the package, the SDK bundle and SwiftPM's build folder live
  in `<package>/.build/openios/`. The same `@State` and `#Preview` rewrites are applied to that copy
  and to SwiftPM's dependency checkouts there; manifests are never rewritten. A dependency that
  declares its own attribute named `State` would be rewritten wrongly and fail to compile.
- SwiftPM fetches remote dependencies over the network. Your `Package.resolved` is used if present;
  otherwise the one in the copy is kept between builds.
- `.git`, `.build`, symbolic links and junctions are not copied; skipped links are reported.
- The output is the executable of the one executable product (`--product` if there are several),
  named after it unless `-o` says otherwise. Resource `*.bundle` folders are copied next to it.
- Not supported, with an error: packages without an executable product, local path dependencies
  outside the package folder (or given as absolute paths), registry dependencies, and `--min-ios` or
  `--module-name` (the manifest decides).

### Unsigned `.app` and `.ipa`

```
openios build <sources | package> -o <Name.app | Name.ipa> --bundle-id <ID>
              [--app-version 1.0] [--build-number 1]
```

An `-o` ending in `.app` writes an app folder, one ending in `.ipa` an archive of it. Both are
**unsigned: they will not install on an iPhone until you sign them, and have never been run on a
device.** They hold the executable, a generated `Info.plist`, `PkgInfo` and, for a package, its
resource bundles. The app is declared for iPhone only (`UIDeviceFamily` 1), because iPad support is
unverified. There is no icon.

An existing `.app` is replaced only if it is an unchanged earlier output of `openios build`,
recognized by the `.openios-output` file list inside it; after signing or editing it, remove it
yourself.

### Paths of your machine

Every executable `openios build` writes is linked without debug symbols, so it cannot be debugged or
symbolicated. Remaining paths of your machine (the home, package, source, temporary, SDK and
toolchain folders, as in `#filePath` or the build-folder fallback of `Bundle.module`) are then
overwritten in the binary with a neutral text of the same length, and the count is reported. A user
name that is still part of some path afterwards is reported as a warning. Resource files are your
content and are copied unchanged; check them yourself.

## Build

```
cargo run -p openios-cli -- doctor
cargo run -p openios-cli -- preview fixtures/18-login.swift -o preview.png --dump-layout layout.json
cargo run -p openios-cli -- preview fixtures/18-login.swift --json --watch
```

## License

MIT, see [LICENSE](LICENSE). The bundled Inter fonts are under the SIL Open Font License, see
[OFL.txt](crates/openios-engine/assets/fonts/OFL.txt).
