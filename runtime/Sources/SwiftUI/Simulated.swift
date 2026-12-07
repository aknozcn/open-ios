import Foundation
import OpenIOSScenario

// The on-screen "SIMULATED" label. When a scenario file is loaded, the root of
// the app gets a banner that lists every simulated service the app has used
// and any problem found in the scenario file. Without a scenario file the tree
// is left exactly as the app built it. Built only from public views, so it
// follows whatever the view layer becomes.

struct _OISimulatedBanner: View {
    // Evaluated when the tree is resolved, after the app's own views, so a
    // service used while building this frame is listed in it.
    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(OpenIOSScenario.bannerLines.enumerated()), id: \.offset) { entry in
                Text(entry.element)
                    .font(.system(size: 10, weight: entry.offset == 0 ? .bold : .regular))
                    .foregroundColor(entry.element.hasPrefix("!") ? Color.red : Color.orange)
            }
            Spacer()
        }
    }
}

struct _OISimulatedRoot<Content: View>: View {
    let content: Content

    var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlay(_OISimulatedBanner())
    }
}

/// The app's root view, with the banner over it when a scenario is loaded.
func _oiSimulatedRoot(_ content: any View) -> any View {
    // Sheets and alerts are stacked over the whole app, banner included.
    // The keyboard stand-in is outside it all: the app shrinks above it.
    func host(_ content: any View) -> any View { _OIKeyboardHost(content: _OIPresentationHost(content: content)) }
    guard OpenIOSScenario.isLoaded else { return host(content) }
    _oiInstallScenarioHook()
    func wrap<V: View>(_ view: V) -> any View { _OISimulatedRoot(content: view) }
    return host(wrap(content))
}
