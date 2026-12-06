import SwiftUI

@main
struct CounterApp: App {
    @State private var n = 0

    var body: some Scene {
        WindowGroup {
            VStack {
                Text("Count: \(n)")
                Button("Increment") { n += 1 }
            }
        }
    }
}
