import SwiftUI

struct ContentView: View {
    @State private var name = "Ada Lovelace"
    @State private var password = "hunter2"
    @State private var email = ""

    var body: some View {
        Form {
            Section("Account") {
                TextField("Full name", text: $name)
                TextField("Email", text: $email)
                SecureField("Password", text: $password)
            }
            Section("Notes") {
                TextEditor(text: $name)
                    .frame(height: 80)
            }
        }
    }
}
