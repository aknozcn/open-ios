import SwiftUI

struct ContentView: View {
    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                NavigationLink("Profile") { Text("Profile") }
                NavigationLink("Notifications") { Text("Notifications") }
                NavigationLink("Privacy") { Text("Privacy") }
                Spacer()
            }
            .padding(16)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .navigationTitle("Settings")
        }
    }
}
