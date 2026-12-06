import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label("Settings", systemImage: "gear")
            Label("Favorites", systemImage: "heart.fill")
                .foregroundStyle(.red)
            Label("Inbox", systemImage: "tray")
                .font(.title2)
            Label {
                Text("Custom title")
                    .bold()
            } icon: {
                Image(systemName: "star.fill")
                    .foregroundStyle(.yellow)
            }
            Button {
            } label: {
                Label("Add item", systemImage: "plus.circle")
            }
            Label("Unknown icon", systemImage: "no.such.symbol")
        }
        .padding()
    }
}
