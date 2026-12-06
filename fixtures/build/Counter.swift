import SwiftUI

@main
struct CounterApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}

struct ContentView: View {
    @State private var count = 0
    @State private var name = ""

    var body: some View {
        VStack(spacing: 16) {
            Text("Hello, \(name.isEmpty ? "world" : name)")
            TextField("Your name", text: $name)
                .textFieldStyle(.roundedBorder)
            Button("Tapped \(count) times") {
                count += 1
            }
        }
        .padding()
    }
}

#Preview {
    ContentView()
}
