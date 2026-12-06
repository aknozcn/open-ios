import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 16) {
            Text("This text wraps at the width of its frame")
                .frame(width: 140)
            Text("Fixed on both axes")
                .fixedSize()
                .frame(width: 80)
            Text("Fixed vertically only: it still wraps but keeps its height")
                .fixedSize(horizontal: false, vertical: true)
                .frame(width: 140, height: 20)
        }
    }
}
