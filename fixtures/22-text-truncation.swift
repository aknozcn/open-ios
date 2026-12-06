import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 16) {
            Text("A sentence far too long for one line of this narrow frame")
                .lineLimit(1)
                .frame(width: 180)
            Text("A sentence far too long for two lines of this narrow frame, so the second line ends in an ellipsis")
                .lineLimit(2)
                .frame(width: 180)
            Text("A sentence far too long for the height it is given by its frame")
                .frame(width: 180, height: 44)
        }
    }
}
