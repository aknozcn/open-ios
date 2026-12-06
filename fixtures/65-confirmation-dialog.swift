import SwiftUI

struct ContentView: View {
    @State private var choosing = true

    var body: some View {
        VStack(spacing: 16) {
            Text("Document")
                .font(.largeTitle)
            Button("Share") {}
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .confirmationDialog("Share document", isPresented: $choosing, titleVisibility: .visible) {
            Button("Copy link") {}
            Button("Send by mail") {}
            Button("Delete", role: .destructive) {}
        }
    }
}
