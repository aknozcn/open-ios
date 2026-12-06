import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 24) {
            ViewThatFits(in: .horizontal) {
                Text("This is the wide variant of the title")
                Text("Narrow variant")
            }
            .frame(width: 200)
            ViewThatFits {
                Text("Plenty of room for this one")
                Text("Short")
            }
        }
    }
}
