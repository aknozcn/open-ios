# Conformance oracle: layout numbers from a real iPhone

Most layout rules in the engine (`crates/openios-engine`) are *believed*, not
checked, because there is no Mac. The oracle turns an iPhone into ground
truth: the layout fixtures (`fixtures/NN-name.swift`) become **one iOS app**,
the app writes the frame of every view as JSON, and the engine is compared
with those numbers within 0.5 pt.

**State:** the device-free half is done and tested (generator, JSON reader,
comparison). **Nothing has run on a phone yet.** Every device step below is
started by you.

## 1. Generate the harness (no device needed)

```powershell
openios debug oracle-gen --out C:\work\oracle-harness
```

Options: `--fixtures DIR` (default `fixtures`), `--bundle-id ID` (default
`dev.openios.oracleharness`; use one your Apple account may register).

The command prints, per fixture, `included NN-name: K probes` or `SKIPPED
NN-name` with a diagnostic (`OI2301`) at the line it could not instrument. A
skipped fixture is left out of the app and listed in `manifest.json`; it is
never half instrumented. Nothing is built, signed or installed.

The output is an ordinary Xcode project (`OracleHarness.xcodeproj`, Swift
sources, Inter font files, `OFL.txt`). It was written for `openios build`;
it has **not** been opened in Xcode.

## 2. Build, sign, install (you, with the device)

These are the existing commands; use your own SDK and the iPhone's UDID
(`openios devices`):

```powershell
$env:OPENIOS_SDK = "<your Xcode.app>\Contents\Developer"
openios build C:\work\oracle-harness\OracleHarness.xcodeproj -o OracleHarness.ipa --bundle-id dev.openios.oracleharness
openios sign OracleHarness.ipa --bundle-id dev.openios.oracleharness --udid <UDID>
openios install <the .ipa that sign wrote, under openios-signed by default> --udid <UDID>
```

Not verified: the generated Swift has only been *parsed* (`swiftc -parse`,
Windows toolchain) and the project has been read by the `openios build`
project reader in a test. It has **not been compiled against an iOS SDK**; the
first `openios build` may report a Swift error that needs a fix in
`crates/openios-cli/src/oracle/swift/`.

## 3. On the phone

Set these first; they change the numbers:

- Settings → Display & Brightness → **Display Zoom: Standard** (a zoomed
  display has a different size in points).
- Settings → Accessibility → Display & Text Size → **Bold Text: off**.
- Settings → Accessibility → Display & Text Size → Larger Text: any value is
  fine for the harness (text is fixed-size), but leave it at the default.
- Portrait, screen unlocked, Low Power Mode off.

Then open **Oracle Harness** and tap **Run all fixtures**. Each fixture is
shown full screen for about a second and the screen returns to the list when
all are done. The list shows `NN-name: K frames` lines and a **Share N result
files** button. One fixture can be run alone by tapping its name. (A launch
argument `-oracle-all` or `-oracle-fixture NN-name` does the same on start.)
If the list says `FONTS MISSING`, stop: the numbers would not be comparable.

## 4. Get the JSON to the PC

The app writes `NN-name.ios.json` into its Documents folder and the project
sets `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace`, so:

- **Share** button → AirDrop, "Save to Files", mail to yourself; or
- Files app → On My iPhone → Oracle Harness → select all → share.

Copy the files next to the fixtures: `fixtures/NN-name.ios.json`. They hold
numbers, the device model identifier (for example `iPhone17,3`) and the iOS
version. No screenshots, no device name.

### What `openios` would need to pull them itself (not done)

Reading an app's Documents folder over USB needs the `house_arrest` service
of the `idevice` crate. The workspace pins `idevice = 0.1.68` with `afc`
enabled but **not** `house_arrest` (`Cargo.toml`, `[workspace.dependencies]`);
the crate has that feature (`house_arrest = ["afc"]`). Adding it, plus a
command such as `openios debug oracle-pull --udid ID --out fixtures`, is a
small change, but it changes dependency features, so it waits for your OK.

## 5. Compare

```powershell
openios debug oracle-compare
```

or `cargo test -p openios-cli recorded_fixtures`, which runs the same check
over the repository's fixtures. For each fixture:

- no `NN-name.ios.json` → `skipped NN-name: …` (never a failure);
- a recording from a screen size the engine has no device for (it knows
  iphone-16 393x852 and iphone-se 375x667) → skipped with the reason;
- otherwise every probe is paired with the engine node of the same source
  line and kind, and any x, y, width or height that differs by more than
  0.5 pt is listed as `fixture: node: expected … (device), actual …
  (engine)`. A probe with no engine node is a difference too. Engine nodes
  with no probe (the label `Text` inside `Button("t")`, the implicit `ZStack`
  of a multi-view `.background { }`) are printed as notes.

The exit code is non-zero when anything differs.

## Design choices (to be confirmed)

- **Probe.** `.background(GeometryReader { … preference … })` after the base
  view and after every modifier that makes an engine layout node (`padding`,
  `frame`, `background`, `overlay`, `offset`, `opacity`, `clipShape`,
  `cornerRadius`). A background gets the size of the view it sits behind and
  does not change it, so it is meant to be layout neutral; the frame is read
  in the window coordinate space (`.global`) and collected with a
  `PreferenceKey`, so no state changes during layout. *Believed neutral,
  not proven.* The alternative, `onGeometryChange`, adds no view but needs a
  recent SDK; it can be added later behind a flag.
  A bare `Color.blue` given to `.background`/`.overlay` is not probed, because
  wrapping it would select another `background` overload.
- **Fonts.** The four Inter files are bundled and registered at launch.
  Every `.font(…)`, `.fontWeight(…)` and `.bold()` in a fixture is rewritten
  to `oiFont(size, weight)` / `oiWeight(w)`, which keep the engine's model
  (the font of the nearest `.font`, plus a weight override) and set
  `Font.custom("Inter-…", fixedSize:)` for the subtree. The root sets Inter
  Regular 17 pt, so a `Text` with no `.font` also uses Inter. The size and
  weight tables are the engine's own (a test compares them). Only the
  forms the engine reads are accepted (`.title`, `.system(size:weight:design:)`,
  weight names); anything else skips the fixture with a diagnostic. This tests
  *layout under the engine's font model*, not how SwiftUI resolves fonts.
- **Dynamic Type.** `fixedSize:` ignores Dynamic Type, and the root also sets
  `.dynamicTypeSize(.large)` (iOS's default, the size at which the engine's
  17 pt body is correct). The engine assumes exactly this base size.
- **One namespace per fixture.** Each fixture is wrapped in `enum
  Fixture_NN_name { … }` on its `import` line, so equal type names in two
  fixtures do not clash and line numbers do not change. Top-level `#Preview`
  blocks are blanked.
- **Not instrumented (skipped with a diagnostic):** views and modifiers the
  engine itself does not place (`Image`, `TextField`, `.shadow`,
  `.buttonStyle`, …), a missing `struct ContentView`, syntax errors.

## Limits

- Only iPhone sizes the engine has are compared; other phones are skipped.
- Frames from the device are not snapped to pixels, the engine's are; that is
  inside the 0.5 pt tolerance at 2x and 3x.
- A mismatch says "the engine differs from this phone"; whether the engine or
  the probe is wrong still has to be judged from the fixture.
