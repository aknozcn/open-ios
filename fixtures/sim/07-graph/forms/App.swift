import SwiftUI

@main
struct FormsApp: App {
    @State private var name = ""
    @State private var secret = ""
    @State private var color = "red"
    @State private var size = "M"

    var body: some Scene {
        WindowGroup {
            Form {
                Section("Profile") {
                    TextField("Name", text: $name)
                    SecureField("Password", text: $secret)
                }
                Section("Options") {
                    Picker("Color", selection: $color) {
                        Text("Red").tag("red")
                        Text("Green").tag("green")
                        Text("Blue").tag("blue")
                    }
                    .pickerStyle(.segmented)
                    Picker("Size", selection: $size) {
                        ForEach(["S", "M", "L"], id: \.self) { Text($0).tag($0) }
                    }
                }
                Section {
                    Text("Hello \(name)")
                    Text("Color \(color) size \(size)")
                }
            }
        }
    }
}
