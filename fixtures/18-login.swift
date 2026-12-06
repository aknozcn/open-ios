import SwiftUI

struct LoginView: View {
    @State private var emailHint = "Email address"
    @State private var passwordHint = "Password"

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Spacer()
            Text("Welcome back")
                .font(.largeTitle)
                .bold()
            Text("Sign in to continue to your OpenIOS workspace.")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .padding(.bottom, 16)
            Text(emailHint)
                .foregroundStyle(.secondary.opacity(0.7))
                .padding()
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 12).fill(.gray.opacity(0.12)))
            Text(passwordHint)
                .foregroundStyle(.secondary.opacity(0.7))
                .padding()
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 12).fill(.gray.opacity(0.12)))
            Button {
                print("sign in")
            } label: {
                Text("Sign In")
                    .font(.headline)
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                    .padding()
                    .background(Color.blue)
                    .cornerRadius(12)
            }
            .padding(.top, 8)
            Button("Forgot password?") { }
                .font(.footnote)
                .frame(maxWidth: .infinity)
            Spacer()
            Spacer()
            Divider()
            HStack(spacing: 4) {
                Text("New here?")
                    .foregroundStyle(.secondary)
                Button("Create an account") { }
                    .fontWeight(.semibold)
            }
            .font(.footnote)
            .frame(maxWidth: .infinity)
        }
        .padding(24)
    }
}
