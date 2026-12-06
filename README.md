# OpenIOS

A Windows-first toolkit, written in Rust, for previewing a documented subset of SwiftUI without a Mac.

**Preview output is an approximation. It is not real iOS** and may differ from what a device or the
Apple simulator shows.

**Early project:** `openios preview` renders `Text` literals (default body font), `VStack`,
`HStack`, `ZStack`, `Spacer`, `Rectangle`, `RoundedRectangle`, `Circle`, `Capsule` and colors
(system colors and `Color(red:green:blue:)`), with `.padding`, `.frame`, `.background`,
`.overlay`, `.fill` and `.foregroundColor`/`.foregroundStyle`. Other views are drawn as dashed
placeholders and other modifiers are ignored, each with a diagnostic
([codes](crates/openios-preview/src/diag.rs)). `--dump-layout` writes the frames of every view as JSON;
`--json` and `--watch` are not implemented yet.

## Build

```
cargo run -p openios-cli -- doctor
cargo run -p openios-cli -- preview fixtures/11-card.swift -o preview.png --dump-layout layout.json
```

## License

MIT, see [LICENSE](LICENSE). The bundled Inter fonts are under the SIL Open Font License, see
[OFL.txt](crates/openios-preview/assets/fonts/OFL.txt).
