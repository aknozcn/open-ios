import SwiftUI

struct ContentView: View {
    @State private var color = "green"
    @State private var size = "M"

    var body: some View {
        Form {
            Section("Segmented") {
                Picker("Color", selection: $color) {
                    Text("Red").tag("red")
                    Text("Green").tag("green")
                    Text("Blue").tag("blue")
                }
                .pickerStyle(.segmented)
            }
            Section("Menu") {
                Picker("Size", selection: $size) {
                    Text("S").tag("S")
                    Text("M").tag("M")
                    Text("L").tag("L")
                }
            }
        }
    }
}
