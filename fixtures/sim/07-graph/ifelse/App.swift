import SwiftUI

struct Counter: View {
    let label: String
    @State private var n = 0
    var body: some View {
        Button("\(label) \(n)") { n += 1 }
    }
}

@main
struct IfElseApp: App {
    @State private var left = true
    var body: some Scene {
        WindowGroup {
            VStack {
                if left { Counter(label: "A") } else { Counter(label: "B") }
                Button("Flip") { left.toggle() }
            }
        }
    }
}
