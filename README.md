# OpenIOS

A Windows-first toolkit, written in Rust, for previewing a documented subset of SwiftUI without a Mac.

**Preview output is an approximation. It is not real iOS** and may differ from what a device or the
Apple simulator shows.

**Early project:** `openios preview` is not implemented yet. Only the workspace skeleton,
`openios --version` and `openios doctor` work today.

## Build

```
cargo run -p openios-cli -- doctor
```

## License

MIT, see [LICENSE](LICENSE). The bundled Inter fonts are under the SIL Open Font License, see
[OFL.txt](crates/openios-preview/assets/fonts/OFL.txt).
