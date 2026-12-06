//! `openios-macros`: a Swift compiler plugin that expands the SwiftData macros.
//! Run it with `swiftc -load-plugin-executable <this exe>#SwiftDataMacros`.

fn main() {
    openios_macros::run();
}
