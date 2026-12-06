import SwiftUI

@main
struct ScrollApp: App {
    @State private var n = 0
    var body: some Scene {
        WindowGroup {
            ScrollView {
                VStack(spacing: 0) {
                    Color.blue.frame(height: 300)
                    Button("Increment") { n += 1 }
                    Text("Count: \(n)")
                    Color.green.frame(height: 2000)
                }
            }
        }
    }
}
