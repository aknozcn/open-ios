import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 24) {
            HStack(spacing: 8) {
                Text("A long title that wants all the room it can get")
                    .lineLimit(1)
                Text("Second long title that also wants the room")
                    .lineLimit(1)
            }
            HStack(spacing: 8) {
                Text("A long title that wants all the room it can get")
                    .lineLimit(1)
                Text("Second long title that also wants the room")
                    .lineLimit(1)
                    .layoutPriority(1)
            }
        }
        .padding(16)
    }
}
