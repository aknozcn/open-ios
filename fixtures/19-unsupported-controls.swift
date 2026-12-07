import SwiftUI

struct ContentView: View {
    @State private var email = ""
    @State private var password = ""

    var body: some View {
        VStack(spacing: 16) {
            TextField("Email", text: $email)
            SecureField("Password", text: $password)
            Image(systemName: "lock")
                .frame(width: 120, height: 60)
            Text("Shadow is ignored")
                .shadow(radius: 4)
            Button("Bordered style is ignored") { }
                .buttonStyle(.borderedProminent)
            Button("Destructive role is red", role: .destructive) { }
            Text("Light and rounded are approximated")
                .font(.system(size: 17, weight: .light, design: .rounded))
        }
        .padding()
    }
}
