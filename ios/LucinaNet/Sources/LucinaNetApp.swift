/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import Combine
import SwiftUI
import UIKit

/// The entry point iOS wants. Every question the browser asks is answered by `liblucinanet_ios.a`: the root is a
/// UIKit controller only so that it, not SwiftUI, owns the status bar's style.
@main
final class AppDelegate: UIResponder, UIApplicationDelegate {}

/// A hosting controller whose status bar style is whatever the model last asked for.
final class StatusHostingController<Content: View>: UIHostingController<Content> {
    var style: UIStatusBarStyle = .default
    override var preferredStatusBarStyle: UIStatusBarStyle { style }
}

/// The page's view, with `-LNForceColorScheme light|dark` on the launch line for a UI test that needs one look.
private struct RootView: View {
    @ObservedObject var model: BrowserModel
    private static var forcedColorScheme: ColorScheme? {
        switch UserDefaults.standard.string(forKey: "LNForceColorScheme") {
        case "light": return .light
        case "dark": return .dark
        default: return nil
        }
    }

    var body: some View {
        BrowserView(model: model)
            .environmentObject(IconStore.shared)
            .preferredColorScheme(Self.forcedColorScheme)
    }
}

@MainActor
final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private var model: BrowserModel?
    private var styleSubscription: AnyCancellable?

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options connectionOptions: UIScene.ConnectionOptions) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let model = BrowserModel()
        let host = StatusHostingController(rootView: RootView(model: model))
        let window = UIWindow(windowScene: windowScene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        self.window = window
        self.model = model
        styleSubscription = model.$statusStyle.removeDuplicates().sink { [weak host] style in
            host?.style = style
            UIView.animate(withDuration: 0.2) { host?.setNeedsStatusBarAppearanceUpdate() }
        }
    }
}
