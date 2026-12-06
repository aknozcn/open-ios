# OpenIOS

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
([codes](crates/openios-preview/src/diag.rs)). `--dump-layout` writes the frames of every view as JSON;
`--json` and `--watch` are not implemented yet.

## Build

```
cargo run -p openios-cli -- doctor
cargo run -p openios-cli -- preview fixtures/18-login.swift -o preview.png --dump-layout layout.json
```

## License

MIT, see [LICENSE](LICENSE). The bundled Inter fonts are under the SIL Open Font License, see
[OFL.txt](crates/openios-preview/assets/fonts/OFL.txt).
