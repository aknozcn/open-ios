# OpenIOS

A Windows-first toolkit, written in Rust, for previewing a documented subset of SwiftUI without a Mac.

**Preview output is an approximation. It is not real iOS** and may differ from what a device or the
Apple simulator shows.

**Early project:** `openios preview` can only render a view whose body is a single
`Text("literal")` (default body font, centered in the safe area). Other views are drawn as dashed
placeholders and other modifiers are ignored, each with a diagnostic
([codes](crates/openios-preview/src/diag.rs)). `--json`, `--dump-layout` and `--watch` are not implemented yet.

## Build

```
cargo run -p openios-cli -- doctor
cargo run -p openios-cli -- preview fixtures/01-hello.swift -o preview.png
```

## License

MIT, see [LICENSE](LICENSE). The bundled Inter fonts are under the SIL Open Font License, see
[OFL.txt](crates/openios-preview/assets/fonts/OFL.txt).
