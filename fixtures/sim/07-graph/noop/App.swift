import SwiftUI

@main
struct NoopApp: App {
    @State private var n = 0
    var body: some Scene {
        WindowGroup {
            VStack {
                Text("Count: \(n)")
                Button("Real") { n += 1 }
                Button("Same") { n = n }
            }
        }
    }
}
