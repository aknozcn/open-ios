import SwiftUI

@Observable
final class Settings {
    var focusLine = false
    var speed = 2
}

struct Row: View {
    @State private var taps = 0
    let title: String

    var body: some View {
        Button {
            taps += 1
        } label: {
            Label("\(title): \(taps)", systemImage: "play.fill")
        }
        .buttonStyle(.plain)
    }
}

struct SettingsPane: View {
    @Environment(Settings.self) private var settings
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        @Bindable var settings = settings
        NavigationStack {
            Form {
                Section("Prompter") {
                    Toggle("Focus line", isOn: $settings.focusLine)
                    Picker("Speed", selection: $settings.speed) {
                        Text("Slow").tag(1)
                        Text("Normal").tag(2)
                    }
                    Row(title: "Row")
                }
                Section {
                    Link("Privacy", destination: URL(string: "https://example.com")!)
                    ProgressView()
                }
            }
            .navigationTitle("Settings")
        }
    }
}

@main
struct UIApp: App {
    @State private var settings = Settings()

    var body: some Scene {
        WindowGroup {
            TabView {
                SettingsPane()
                    .environment(settings)
                    .tabItem { Label("Settings", systemImage: "gearshape") }
                ZStack {
                    LinearGradient(colors: [.blue, .purple], startPoint: .top, endPoint: .bottom)
                    Text("Gradient")
                        .foregroundStyle(.white)
                }
                .tabItem { Label("Other", systemImage: "star") }
            }
        }
    }
}
