import SwiftUI

struct ContentView: View {
    @State private var confirm = true

    var body: some View {
        VStack(spacing: 16) {
            Text("Photos")
                .font(.largeTitle)
            Button("Delete all") {}
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .alert("Delete 12 photos?", isPresented: $confirm) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) {}
        } message: {
            Text("This cannot be undone.")
        }
    }
}
