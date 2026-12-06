import SwiftUI

struct Child: View {
    @State private var n = 0
    var body: some View {
        Button("Child \(n)") { n += 1 }
    }
}

@main
struct NestedApp: App {
    @State private var parent = 0
    var body: some Scene {
        WindowGroup {
            VStack {
                Text("Parent \(parent)")
                Child()
                Button("Poke") { parent += 1 }
            }
        }
    }
}
