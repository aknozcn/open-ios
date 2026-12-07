import SwiftUI

struct ContentView: View {
    @State private var showing = true

    var body: some View {
        VStack(spacing: 16) {
            Text("Inbox")
                .font(.largeTitle)
            Button("New message") {}
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .sheet(isPresented: $showing) {
            NavigationStack {
                VStack(spacing: 12) {
                    Text("Write something")
                    Button("Send") {}
                }
                .navigationTitle("New message")
                .navigationBarTitleDisplayMode(.inline)
            }
        }
    }
}
