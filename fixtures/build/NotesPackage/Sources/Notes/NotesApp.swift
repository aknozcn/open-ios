import NotesCore
import SwiftUI

@main
struct NotesApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}

struct ContentView: View {
    @State private var count = 0

    var body: some View {
        VStack(spacing: 16) {
            Greeting()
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
