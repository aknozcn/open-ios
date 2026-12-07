import SwiftUI

struct ContentView: View {
    @State private var quantity = 2
    @State private var guests = 4

    var body: some View {
        VStack(spacing: 16) {
            Stepper("Quantity: 2", value: $quantity, in: 0...10)
            Divider()
            Stepper(value: $guests, in: 1...12) {
                Label("Guests", systemImage: "person.2")
            }
            Divider()
            HStack(spacing: 12) {
                Toggle("Notifications", isOn: .constant(true))
                Image(systemName: "bell.badge")
                Text("Alerts")
                Spacer()
            }
        }
        .padding()
    }
}
