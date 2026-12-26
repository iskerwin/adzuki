import AppKit

MainActor.assumeIsolated {
    let app = App()
    NSApplication.shared.delegate = app
    NSApplication.shared.setActivationPolicy(.regular)
    NSApplication.shared.run()
}
