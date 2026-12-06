// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Notes",
    platforms: [.iOS(.v17)],
    targets: [
        .executableTarget(name: "Notes", dependencies: ["NotesCore"]),
        .target(name: "NotesCore", resources: [.process("greeting.txt")]),
    ],
    swiftLanguageModes: [.v5]
)
