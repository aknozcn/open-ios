import SwiftUI

struct ContentView: View {
    @State private var query = "swift"
    @State private var empty = ""

    var body: some View {
        VStack(spacing: 16) {
            TextField("Search", text: $query)
                .textFieldStyle(.roundedBorder)
            TextField("Placeholder only", text: $empty)
                .textFieldStyle(.roundedBorder)
        }
        .padding()
    }
}
