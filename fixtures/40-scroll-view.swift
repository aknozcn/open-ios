import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 0) {
            Text("Inbox")
                .font(.headline)
                .padding(12)
            ScrollView {
                VStack(spacing: 8) {
                    Color.red.frame(height: 120)
                    Color.orange.frame(height: 120)
                    Color.yellow.frame(height: 120)
                    Color.green.frame(height: 120)
                    Color.blue.frame(height: 120)
                    Color.purple.frame(height: 120)
                    Color.pink.frame(height: 120)
                    Color.gray.frame(height: 120)
                }
                .padding(16)
            }
        }
    }
}
