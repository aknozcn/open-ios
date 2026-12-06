import SwiftUI

struct ContentView: View {
    @State private var wifi = true
    @State private var bluetooth = false
    @State private var airplane = false

    var body: some View {
        VStack(spacing: 14) {
            Toggle("Wi-Fi", isOn: $wifi)
            Divider()
            Toggle("Bluetooth", isOn: $bluetooth)
            Divider()
            Toggle(isOn: $wifi) {
                Label("Personal Hotspot", systemImage: "wifi")
            }
            .tint(.orange)
            Divider()
            Toggle("Airplane Mode", isOn: $airplane)
                .tint(.red)
            Toggle("Always on", isOn: .constant(true))
        }
        .padding()
    }
}
