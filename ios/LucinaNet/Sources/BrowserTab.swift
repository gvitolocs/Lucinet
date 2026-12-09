/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI
import UIKit
import WebKit

// MARK: - One seam for the page

/// The whole WebKit surface of the app: what the chrome drives, the view it shows, what the page reports.
@MainActor
protocol WebEngine: AnyObject {
    /// A tab owns its engine, so an engine holds its tab weakly.
    var delegate: (any WebEngineDelegate)? { get set }
    var view: UIView { get }
    func load(_ url: URL)
    func goBack()
    func goForward()
    func reload()
    func stop()
    /// Space the glass bars take at the bottom, so the page scrolls clear of them.
    func setBottomInset(_ inset: CGFloat)
    /// The page as an image `width` points across, or its top `top` points when given; nil out of a window.
    func snapshot(width: CGFloat, top: CGFloat?) async -> UIImage?
    func presentFind()
    func teardown()
}

/// What the page reports, each case carrying the value that changed.
enum WebEngineEvent {
    case url(String), title(String?), history(back: Bool, forward: Bool), loading(Bool), progress(Double)
    /// Where a load got to; `failed` carries the engine's code and words, which Rust judges together.
    case committed, arrived(title: String?), failed(code: Int, detail: String)
}

/// What a tab is told about its page: what the WebKit callbacks carried, at the same moments.
@MainActor
protocol WebEngineDelegate: AnyObject {
    func webEngine(_ engine: any WebEngine, reported event: WebEngineEvent)
    func webEngine(_ engine: any WebEngine, didScrollTo y: CGFloat, byHand: Bool, atEnd: Bool)
    /// A page that asked for a window of its own; answer nil to refuse it.
    func webEngine(_ engine: any WebEngine, didOpen opened: any WebEngine) -> (any WebEngine)?
    func webEngine(_ engine: any WebEngine, didReceiveIconMessage body: Any)
    /// alert, confirm and prompt as one: `field` is a text field's starting text, a nil answer is Cancel.
    func webEngine(_ engine: any WebEngine, asked message: String, origin: String, field: String?, cancellable: Bool) async -> String?
}

/// What the tabs of one mode share: for WebKit a website data store, so private tabs keep one session's cookies.
@MainActor
final class EngineSession {
    fileprivate let webKitStore: WKWebsiteDataStore
    init(isPrivate: Bool) { webKitStore = isPrivate ? .nonPersistent() : .default() }
}

/// The one place an engine is chosen, so the engine is a build setting and not a fork.
@MainActor
enum WebEngines {
    static func make(session: EngineSession) -> any WebEngine {
        #if LUCINA_ENGINE_EU
        return LucinaEnginePlaceholder()
        #else
        return WebKitEngine(session: session)
        #endif
    }
}

// MARK: - The tab

/// One tab: its engine, the page state published from what the engine reports, and the grid's snapshot.
@MainActor
final class BrowserTab: NSObject, ObservableObject, Identifiable {
    let id = UUID()
    let isPrivate: Bool
    let engine: any WebEngine
    @Published private(set) var url = ""
    @Published private(set) var title = ""
    @Published private(set) var canGoBack = false
    @Published private(set) var canGoForward = false
    @Published private(set) var isLoading = false
    @Published private(set) var progress = 0.0
    @Published private(set) var snapshot: UIImage?
    /// The icon a private tab holds in memory, since it never writes the cache.
    @Published private(set) var icon: UIImage?
    @Published private(set) var barCollapsed = false { didSet { owner?.refreshStatusStyle() } }
    /// Whether the page is light under the status bar, which picks the clock's colour while the bars are hidden.
    @Published private(set) var pageIsLight = true { didSet { owner?.refreshStatusStyle() } }
    private var sampleTask: Task<Void, Never>?
    private var iconTask: Task<Void, Never>?
    private var lastOffset: CGFloat = 0
    weak var owner: BrowserModel?
    /// A tab with no page shows the start page, and `about:blank` is no page.
    var isStart: Bool { url.isEmpty || url == "about:blank" }
    var chromeShown: Bool { isStart || !barCollapsed }
    var displayTitle: String { title.isEmpty ? (isStart ? "New tab" : displayHost(url)) : title }

    init(owner: BrowserModel?, engine: any WebEngine, isPrivate: Bool) {
        self.owner = owner
        self.isPrivate = isPrivate
        self.engine = engine
        super.init()
        engine.delegate = self
    }

    func load(_ urlString: String) {
        guard let target = URL(string: urlString) else { owner?.show(notice: "That is not an address we can load."); return }
        engine.load(target)
    }

    func expandBar() { barCollapsed = false }

    /// Which way a scroll moves the bar is Rust's rule; what that does to the clock is the tab's.
    private func scrolled(to y: CGFloat, byHand: Bool, atEnd: Bool) {
        defer { lastOffset = y }
        let action = owner?.bridge.barAction(y: Double(y), last: Double(lastOffset), byHand: byHand, atEnd: atEnd) ?? 0
        if action == 1 { barCollapsed = true } else if action == -1 { barCollapsed = false }
        if barCollapsed { sampleTop(after: 350_000_000) }
    }

    /// The page's brightness in its top 60 pt, once the scrolling has settled.
    func sampleTop(after delay: UInt64) {
        sampleTask?.cancel()
        sampleTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: delay)
            guard !Task.isCancelled, let self, let image = await self.engine.snapshot(width: 32, top: 60),
                  let luma = Self.averageLuma(of: image) else { return }
            self.pageIsLight = luma > 0.55
        }
    }
    private static func averageLuma(of image: UIImage) -> Double? {
        guard let cg = image.cgImage else { return nil }
        var pixel = [UInt8](repeating: 0, count: 4)
        let drawn = pixel.withUnsafeMutableBytes { raw -> Bool in
            guard let context = CGContext(data: raw.baseAddress, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                                          space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            context.interpolationQuality = .medium
            context.draw(cg, in: CGRect(x: 0, y: 0, width: 1, height: 1))
            return true
        }
        guard drawn else { return nil }
        return (0.2126 * Double(pixel[0]) + 0.7152 * Double(pixel[1]) + 0.0722 * Double(pixel[2])) / 255
    }

    /// Called before a tab leaves the screen: a page out of a window cannot be drawn, a start page need not be.
    func captureSnapshot() async {
        guard !isStart, let image = await engine.snapshot(width: 420, top: nil) else { return }
        snapshot = image
    }
    func teardown() {
        iconTask?.cancel()
        engine.teardown()
    }
}

extension BrowserTab: WebEngineDelegate {
    func webEngine(_ engine: any WebEngine, reported event: WebEngineEvent) {
        switch event {
        case .url(let address):
            if IconStore.origin(of: url) != IconStore.origin(of: address) { icon = nil }
            url = address
            owner?.refreshStatusStyle()
        case .title(let text):
            title = text ?? ""
        case .history(let back, let forward):
            canGoBack = back
            canGoForward = forward
        case .loading(let busy):
            isLoading = busy
        case .progress(let value):
            progress = value
        case .committed:
            barCollapsed = false
        case .arrived(let text):
            barCollapsed = false
            sampleTop(after: 300_000_000)
            if !url.isEmpty { owner?.recordVisit(url, title: text, from: self) }
        case .failed(let code, let detail):
            if let notice = owner?.bridge.loadErrorText(code: code, detail: detail) { owner?.show(notice: notice) }
        }
    }

    func webEngine(_ engine: any WebEngine, didScrollTo y: CGFloat, byHand: Bool, atEnd: Bool) { scrolled(to: y, byHand: byHand, atEnd: atEnd) }
    func webEngine(_ engine: any WebEngine, didOpen opened: any WebEngine) -> (any WebEngine)? { owner?.adopt(opened: opened, from: self).engine }
    func webEngine(_ engine: any WebEngine, asked message: String, origin: String, field: String?, cancellable: Bool) async -> String? {
        await Self.ask(title: displayHost(origin), message: message, field: field, cancellable: cancellable)
    }
    func webEngine(_ engine: any WebEngine, didReceiveIconMessage body: Any) {
        guard let (page, candidates) = IconStore.candidates(fromMessage: body) else { return }
        iconTask?.cancel()
        let isPrivate = self.isPrivate
        iconTask = Task { [weak self] in
            let image = await IconStore.shared.icon(for: page, candidates: candidates, isPrivate: isPrivate)
            guard !Task.isCancelled, let self, let image, IconStore.origin(of: self.url) == IconStore.origin(of: page.absoluteString) else { return }
            self.icon = image
        }
    }

    /// The page's own words under its origin. Nil is Cancel; an alert, which cannot be cancelled, answers "".
    private static func ask(title: String, message: String, field: String?, cancellable: Bool) async -> String? {
        await withCheckedContinuation { (go: CheckedContinuation<String?, Never>) in
            let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
            if let field { alert.addTextField { $0.text = field } }
            if cancellable { alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in go.resume(returning: nil) }) }
            alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in go.resume(returning: alert.textFields?.first?.text ?? "") })
            guard let top = topViewController() else { return go.resume(returning: nil) }
            top.present(alert, animated: true)
        }
    }
    private static func topViewController() -> UIViewController? {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first { $0.activationState == .foregroundActive }
        var controller = scene?.keyWindow?.rootViewController
        while let shown = controller?.presentedViewController { controller = shown }
        return controller
    }
}

// MARK: - WebKit, behind the seam

/// Apple's engine, the only one Guideline 2.5.6 lets an app browse with outside the EU; it judges nothing.
@MainActor
final class WebKitEngine: NSObject, WebEngine {
    weak var delegate: (any WebEngineDelegate)?
    private let webView: WKWebView
    private var observations: [NSKeyValueObservation] = []
    var view: UIView { webView }

    /// A page of its own. Only the data store belongs to the mode, and media plays inside the page.
    convenience init(session: EngineSession) {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = session.webKitStore
        configuration.allowsInlineMediaPlayback = true
        self.init(configuration: configuration)
    }

    /// WebKit hands a pop-up the configuration the new view has to carry, which is why this one takes it.
    private init(configuration: WKWebViewConfiguration) {
        let controller = WKUserContentController()
        controller.addUserScript(WKUserScript(source: IconScript.source, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        configuration.userContentController = controller
        webView = WKWebView(frame: .zero, configuration: configuration)
        super.init()
        controller.add(IconMessageHandler(engine: self), name: IconScript.handlerName)
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.allowsBackForwardNavigationGestures = true
        webView.isFindInteractionEnabled = true
        observe()
    }

    func load(_ url: URL) { webView.load(URLRequest(url: url)) }
    func goBack() { webView.goBack() }
    func goForward() { webView.goForward() }
    func reload() { webView.reload() }
    func stop() { webView.stopLoading() }
    func presentFind() { webView.findInteraction?.presentFindNavigator(showingReplace: false) }
    func setBottomInset(_ inset: CGFloat) {
        let scroll = webView.scrollView
        scroll.contentInsetAdjustmentBehavior = .always
        scroll.contentInset.bottom = inset
        scroll.verticalScrollIndicatorInsets.bottom = inset
    }
    func snapshot(width: CGFloat, top: CGFloat?) async -> UIImage? {
        guard webView.window != nil else { return nil }
        let configuration = WKSnapshotConfiguration()
        if let top { configuration.rect = CGRect(x: 0, y: 0, width: webView.bounds.width, height: top) }
        configuration.snapshotWidth = NSNumber(value: Double(width))
        return try? await webView.takeSnapshot(configuration: configuration)
    }
    func teardown() {
        webView.configuration.userContentController.removeScriptMessageHandler(forName: IconScript.handlerName)
        observations = []
        webView.stopLoading()
        webView.navigationDelegate = nil
        webView.uiDelegate = nil
    }

    /// The web view watched as the tab watched it before: one report per key, the new value carried with it.
    private func observe() {
        observations = [
            webView.observe(\.url) { [weak self] view, _ in MainActor.assumeIsolated { self?.report(.url(view.url?.absoluteString ?? "")) } },
            webView.observe(\.title) { [weak self] view, _ in MainActor.assumeIsolated { self?.report(.title(view.title)) } },
            webView.observe(\.canGoBack) { [weak self] view, _ in MainActor.assumeIsolated { self?.report(.history(back: view.canGoBack, forward: view.canGoForward)) } },
            webView.observe(\.canGoForward) { [weak self] view, _ in MainActor.assumeIsolated { self?.report(.history(back: view.canGoBack, forward: view.canGoForward)) } },
            webView.observe(\.isLoading) { [weak self] view, _ in MainActor.assumeIsolated { self?.report(.loading(view.isLoading)) } },
            webView.observe(\.estimatedProgress) { [weak self] view, _ in MainActor.assumeIsolated { self?.report(.progress(view.estimatedProgress)) } },
            webView.scrollView.observe(\.contentOffset) { [weak self] scroll, _ in MainActor.assumeIsolated {
                let y = scroll.contentOffset.y + scroll.adjustedContentInset.top
                // The last screenful: nothing further down to read, so the bar is back.
                let atEnd = scroll.contentSize.height > 0 && scroll.contentOffset.y + scroll.bounds.height
                    >= scroll.contentSize.height + scroll.adjustedContentInset.bottom - 8
                self?.scrolled(y: y, byHand: scroll.isDragging || scroll.isDecelerating, atEnd: atEnd)
            } },
        ]
    }

    private func report(_ event: WebEngineEvent) { delegate?.webEngine(self, reported: event) }
    private func scrolled(y: CGFloat, byHand: Bool, atEnd: Bool) { delegate?.webEngine(self, didScrollTo: y, byHand: byHand, atEnd: atEnd) }
}

extension WebKitEngine: WKNavigationDelegate {
    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) { report(.committed) }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) { report(.arrived(title: webView.title)) }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { failed(error) }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { failed(error) }

    /// Whether a broken load is a failure at all, and what it is worth saying, is Rust's to answer.
    private func failed(_ error: Error) {
        let why = error as NSError
        report(.failed(code: why.code, detail: why.localizedDescription))
    }
}

extension WebKitEngine: WKUIDelegate {
    /// `target=_blank` and `window.open`: a new tab, and WebKit loads the request into whichever view is taken.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        let opened = WebKitEngine(configuration: configuration)
        guard delegate?.webEngine(self, didOpen: opened) != nil else { return nil }
        return opened.webView
    }
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async {
        _ = await panel(message, frame, field: nil, cancellable: false)
    }
    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async -> Bool {
        await panel(message, frame, field: nil, cancellable: true) != nil
    }
    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo) async -> String? {
        await panel(prompt, frame, field: defaultText ?? "", cancellable: true)
    }

    private func panel(_ text: String, _ frame: WKFrameInfo, field: String?, cancellable: Bool) async -> String? {
        await delegate?.webEngine(self, asked: text, origin: frame.request.url?.absoluteString ?? "", field: field, cancellable: cancellable)
    }
}

/// WebKit keeps a strong reference to its message handler, so the handler holds the engine weakly.
@MainActor
private final class IconMessageHandler: NSObject, WKScriptMessageHandler {
    weak var engine: WebKitEngine?
    init(engine: WebKitEngine) { self.engine = engine }
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let engine else { return }
        engine.delegate?.webEngine(engine, didReceiveIconMessage: message.body)
    }
}

#if LUCINA_ENGINE_EU
/// LucinaEngine is not wired in yet, so the EU target's page is one line of text saying so.
@MainActor
final class LucinaEnginePlaceholder: UILabel, WebEngine {
    weak var delegate: (any WebEngineDelegate)?
    var view: UIView { self }
    init() {
        super.init(frame: .zero)
        text = "LucinaEngine is not wired in yet."
        textAlignment = .center
        backgroundColor = .secondarySystemBackground
    }
    required init?(coder: NSCoder) { fatalError("the app never builds a page from a coder") }
    func load(_ url: URL) { delegate?.webEngine(self, reported: .url(url.absoluteString)) }
    func goBack() {}
    func goForward() {}
    func reload() {}
    func stop() {}
    func setBottomInset(_ inset: CGFloat) {}
    func snapshot(width: CGFloat, top: CGFloat?) async -> UIImage? { nil }
    func presentFind() {}
    func teardown() {}
}
#endif
