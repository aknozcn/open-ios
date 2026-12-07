import SwiftUI

struct ContentView: View {
    @State private var airplane = true

    var body: some View {
        List {
            Section("Connections") {
                Toggle("Airplane Mode", isOn: $airplane)
                Label("Wi-Fi", systemImage: "wifi")
                Label("Bluetooth", systemImage: "bolt")
            }
            Section {
                Text("Notifications")
                Text("Sounds")
            } header: {
                Text("General")
            } footer: {
                Text("Changes apply to this device only.")
            }
            Section {
                Text("About")
            }
        }
    }
}
