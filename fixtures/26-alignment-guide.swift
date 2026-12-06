import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Plain leading edge")
            Text("Guide at thirty points")
                .alignmentGuide(.leading) { _ in 30 }
            Text("Guide at half its width")
                .alignmentGuide(.leading) { d in d.width / 2 }
            Color.orange
                .frame(width: 80, height: 20)
                .alignmentGuide(.leading) { d in d[.trailing] }
        }
        .padding(16)
        .background(Color.gray.opacity(0.2))
    }
}
