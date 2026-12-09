/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI
import UIKit

/// The window: its tabs, which one is in front, and the overlays. What the core can decide, the core decides.
@MainActor
final class BrowserModel: ObservableObject {
    @Published private(set) var tabs: [BrowserTab] = []
    @Published private(set) var active: BrowserTab {
        didSet { refreshStatusStyle() }
    }
    /// The status bar's style: the page's colour while the bars are hidden, the system's otherwise.
    @Published private(set) var statusStyle = UIStatusBarStyle.default
    @Published var address = ""
    @Published private(set) var history: [HistoryItem] = []
    @Published private(set) var vpn = VpnStatus.off
    /// The bar's refusal or a load's failure, in as many words as the reason deserves. It clears itself.
    @Published private(set) var notice: String?
    @Published var showOverview = false { didSet { refreshStatusStyle() } }
    @Published var showMenu = false { didSet { refreshStatusStyle() } }
    @Published var showHistory = false { didSet { refreshStatusStyle() } }
    /// How many rows the sheet asks for. The core caps nothing else: `limit` is the whole bound.
    private static let historyRows = 200

    let bridge: RustBridge
    /// The normal mode's shared engine state, made once; a private mode gets its own, gone with its last tab.
    private let normalSession: EngineSession
    private var privateSession: EngineSession?
    private var noticeTask: Task<Void, Never>?

    init() {
        let bridge = RustBridge(dataDirectory: Self.profileDirectory())
        self.bridge = bridge
        let normal = EngineSession(isPrivate: false)
        self.normalSession = normal
        self.privateSession = nil
        let first = BrowserTab(owner: nil, engine: WebEngines.make(session: normal), isPrivate: false)
        tabs = [first]
        active = first
        first.owner = self
        vpn = bridge.vpnStatus
        syncMode()
    }

    /// The app's own profile directory, with the desktop's file names inside it. Rust makes it if it is missing.
    private static func profileDirectory() -> URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        return base.appendingPathComponent("profile", isDirectory: true)
    }

    var incognito: Bool { active.isPrivate }
    func count(isPrivate: Bool) -> Int { tabs.filter { $0.isPrivate == isPrivate }.count }

    // MARK: Address

    /// Enter. The text goes to Rust first, and what loads is the address the omnibox chose, never the raw text.
    @discardableResult
    func go() -> Bool {
        let typed = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty else { return false }
        guard let resolved = bridge.resolve(input: typed) else {
            show(notice: "Lucinet will not open “\(typed)”.")
            return false
        }
        address = ""
        active.load(resolved)
        return true
    }

    func load(_ urlString: String) {
        address = ""
        active.load(urlString)
    }

    func show(notice text: String) {
        notice = text
        noticeTask?.cancel()
        noticeTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 4_500_000_000)
            guard !Task.isCancelled else { return }
            self?.notice = nil
        }
    }

    // MARK: Tabs

    /// A tab and its engine, in the mode asked for. Private tabs share one session, made with the first of them.
    private func makeTab(isPrivate: Bool) -> BrowserTab {
        BrowserTab(owner: self, engine: WebEngines.make(session: session(isPrivate: isPrivate)), isPrivate: isPrivate)
    }

    private func session(isPrivate: Bool) -> EngineSession {
        guard isPrivate else { return normalSession }
        if let privateSession { return privateSession }
        let session = EngineSession(isPrivate: true)
        privateSession = session
        return session
    }

    /// A tab, in front. The tab that was in front is photographed first, for the grid.
    @discardableResult
    func newTab(isPrivate: Bool) -> BrowserTab {
        let tab = makeTab(isPrivate: isPrivate)
        tabs.append(tab)
        bringToFront(tab)
        return tab
    }

    /// A page that asked for a window of its own: the opener's mode, on the engine the opener's engine made.
    func adopt(opened: any WebEngine, from opener: BrowserTab) -> BrowserTab {
        let tab = BrowserTab(owner: self, engine: opened, isPrivate: opener.isPrivate)
        tabs.append(tab)
        bringToFront(tab)
        return tab
    }

    func select(_ tab: BrowserTab) {
        guard tab !== active else { return }
        bringToFront(tab)
    }

    private func bringToFront(_ tab: BrowserTab) {
        let previous = active
        Task { [weak self] in
            await previous.captureSnapshot()
            guard let self, self.tabs.contains(where: { $0 === tab }) else { return }
            self.active = tab
            self.syncMode()
        }
    }

    func close(_ tab: BrowserTab) {
        guard let index = tabs.firstIndex(where: { $0 === tab }) else { return }
        tabs.remove(at: index)
        tab.teardown()
        if !tabs.contains(where: { $0.isPrivate }) { privateSession = nil }
        if tabs.isEmpty {
            let fresh = makeTab(isPrivate: false)
            tabs = [fresh]
            active = fresh
        } else if active === tab {
            let sameMode = tabs.filter { $0.isPrivate == tab.isPrivate }
            active = sameMode.isEmpty ? (tabs.last ?? active) : sameMode[min(index, sameMode.count - 1)]
        }
        syncMode()
    }

    func closeAll(isPrivate: Bool) {
        for tab in tabs.filter({ $0.isPrivate == isPrivate }) { close(tab) }
    }

    func openOverview() {
        Task { [weak self] in
            guard let self else { return }
            await self.active.captureSnapshot()
            self.refreshHistory()
            self.showOverview = true
        }
    }

    func refreshStatusStyle() {
        let style: UIStatusBarStyle
        if showOverview || showMenu || showHistory || active.chromeShown {
            style = .default
        } else {
            style = active.pageIsLight ? .darkContent : .lightContent
        }
        if style != statusStyle { statusStyle = style }
    }

    // MARK: Rust

    /// The Rust switch follows the tab in front, and the history it lists is that mode's.
    func syncMode() {
        bridge.isIncognito = active.isPrivate
        refreshHistory()
    }

    /// A page the person was shown, recorded under the mode of the tab that showed it.
    func recordVisit(_ address: String, title: String?, from tab: BrowserTab) {
        bridge.isIncognito = tab.isPrivate
        bridge.recordVisit(url: address, title: title)
        syncMode()
    }

    func refreshHistory() {
        history = bridge.history(limit: Self.historyRows)
    }

    func clearHistory() {
        bridge.clearHistory()
        refreshHistory()
    }

    func refreshVpnStatus() {
        vpn = bridge.vpnStatus
    }
}
