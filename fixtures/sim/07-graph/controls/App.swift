import SwiftUI

@main
struct ControlsApp: App {
    @State private var on = false
    @State private var level = 0.0
    @State private var count = 0

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 12) {
                Toggle("Enabled", isOn: $on)
                Text(on ? "State: on" : "State: off")
                Slider(value: $level)
                Text("Level \(Int(level * 100))")
                Stepper("Count", value: $count, in: 0...5)
                Text("Count \(count)")
                Label("Home", systemImage: "house")
                Image(systemName: "no.such.symbol")
                ProgressView(value: level)
            }
            .padding()
        }
    }
}
