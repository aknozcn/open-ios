import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 24) {
            HStack {
                Text("Leading")
                Spacer()
                Text("Trailing")
            }
            HStack(alignment: .top, spacing: 12) {
                Rectangle()
                    .fill(.orange)
                    .frame(width: 60, height: 90)
                Text("A longer line of text that has to wrap next to the spacer")
                Spacer(minLength: 40)
            }
            HStack(alignment: .bottom) {
                Color.red.frame(width: 40, height: 40)
                Spacer()
                Color.green.frame(width: 40, height: 70)
                Spacer()
                Color.blue.frame(width: 40, height: 100)
            }
            Spacer()
        }
        .padding(.horizontal)
    }
}
