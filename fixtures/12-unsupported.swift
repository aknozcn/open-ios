import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 20) {
            Text("Supported")
            Image(systemName: "star")
                .frame(width: 160, height: 80)
                .background(.yellow)
            Text("Still here")
                .shadow(radius: 4)
        }
    }
}
