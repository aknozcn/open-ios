import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 12) {
            Text("Above")
            Divider()
            Text("Below")
            HStack(spacing: 12) {
                Text("Left")
                Divider()
                Text("Middle")
                Divider()
                Text("Right")
            }
            .frame(height: 44)
            Divider()
                .padding(.leading, 40)
        }
        .padding()
    }
}
