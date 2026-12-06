import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 40) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("Big").font(.largeTitle)
                Text("small").font(.caption)
                Text("Mid").font(.title3)
            }
            HStack(alignment: .lastTextBaseline, spacing: 8) {
                Text("Two lines of text that wrap")
                    .frame(width: 110)
                Text("Last").font(.largeTitle)
            }
            HStack(alignment: .center, spacing: 8) {
                Text("Big").font(.largeTitle)
                Text("small").font(.caption)
            }
        }
    }
}
