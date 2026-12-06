import SwiftUI

@main
struct AlertApp: App {
    @State private var asking = false
    @State private var deleted = false

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 16) {
                Text(deleted ? "Deleted" : "Kept")
                Button("Delete") { asking = true }
            }
            .alert("Delete it?", isPresented: $asking) {
                Button("Cancel", role: .cancel) {}
                Button("Delete", role: .destructive) { deleted = true }
            } message: {
                Text("This cannot be undone.")
            }
        }
    }
}
