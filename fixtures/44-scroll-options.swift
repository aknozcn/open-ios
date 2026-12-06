import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 16) {
            ScrollView {
                Color.blue.frame(height: 220)
                Color.green.frame(height: 220)
            }
            .scrollDisabled(true)
            .frame(height: 200)
            ScrollView {
                Color.orange.frame(height: 220)
                Color.red.frame(height: 220)
            }
            .scrollIndicators(.hidden)
            .frame(height: 200)
            ScrollView(showsIndicators: false) {
                Color.purple.frame(height: 400)
            }
            .frame(height: 120)
        }
        .padding(16)
    }
}
