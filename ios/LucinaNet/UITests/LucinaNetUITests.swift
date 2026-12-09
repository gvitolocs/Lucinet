/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import Network
import XCTest

/// A page on this device's loopback that has no icon: `/favicon.ico` is a 404 and the page names no link tag.
private final class LocalPage {
    static let port: UInt16 = 38417
    private let listener: NWListener
    private let queue = DispatchQueue(label: "local-page")

    init() throws {
        listener = try NWListener(using: .tcp, on: NWEndpoint.Port(rawValue: Self.port)!)
        listener.newConnectionHandler = { [queue] connection in
            connection.start(queue: queue)
            connection.receive(minimumIncompleteLength: 1, maximumLength: 4096) { data, _, _, _ in
                let request = String(decoding: data ?? Data(), as: UTF8.self)
                let ok = request.hasPrefix("GET / ")
                let body = ok ? "<html><head><title>Local page</title></head><body><h1>Local page</h1></body></html>" : "not found"
                let head = "HTTP/1.1 \(ok ? "200 OK" : "404 Not Found")\r\nContent-Type: text/html\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n"
                connection.send(content: Data((head + body).utf8), completion: .contentProcessed { _ in connection.cancel() })
            }
        }
        listener.start(queue: queue)
    }

    deinit { listener.cancel() }
}

/// Drives the app on a device the way a person does, and attaches a screenshot of every screen it reaches.
final class LucinaNetUITests: XCTestCase {
    private var app: XCUIApplication!

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launch()
    }

    override func tearDownWithError() throws {
        app?.terminate()
    }

    // MARK: Helpers

    private func shot(_ name: String) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private var pill: XCUIElement { app.buttons["addressPill"] }
    private var topMaterial: XCUIElement { app.descendants(matching: .any)["topMaterial"] }
    private var dockTabs: XCUIElement { app.buttons["barTabs"] }

    /// Types an address into the pill and waits for the pill to say where the page is.
    private func open(_ address: String, host: String) {
        XCTAssertTrue(pill.waitForExistence(timeout: 10), "address pill")
        pill.tap()
        let field = app.textFields["addressField"]
        XCTAssertTrue(field.waitForExistence(timeout: 5), "address field")
        let clear = app.buttons["Clear"]
        if clear.exists { clear.tap() }
        field.typeText(address + "\n")
        let loaded = app.buttons["Address, \(host)"]
        XCTAssertTrue(loaded.waitForExistence(timeout: 30), "pill shows \(host)")
    }

    private func page() -> XCUIElement { app.webViews.firstMatch }

    private func openMenu() {
        app.buttons["barMenu"].tap()
        XCTAssertTrue(app.buttons["History"].waitForExistence(timeout: 5), "menu sheet")
    }

    private func closeMenu() {
        app.swipeDown(velocity: .fast)
        XCTAssertTrue(pill.waitForExistence(timeout: 5))
    }

    // MARK: Tests

    func testExamplePageAndInsets() throws {
        shot("00-start")
        open("https://example.com", host: "example.com")
        let heading = page().otherElements["Example Domain"]
        XCTAssertTrue(heading.waitForExistence(timeout: 30), "page title Example Domain")
        // The first element is below the status area, and the last is above the bar once scrolled to the end.
        XCTAssertGreaterThanOrEqual(heading.frame.minY, 44, "page starts below the top safe area")
        shot("01-example")
        for _ in 0..<3 { page().swipeUp(velocity: .fast) }
        let link = page().links.firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 5))
        // The bar may be collapsed after the scroll; show it again to measure against its full height.
        if app.buttons["barReveal"].exists { app.buttons["barReveal"].tap() }
        XCTAssertTrue(pill.waitForExistence(timeout: 5))
        XCTAssertLessThanOrEqual(link.frame.maxY, pill.frame.minY, "content ends above the bar")
    }

    func testWikipediaPage() throws {
        open("https://en.wikipedia.org/wiki/Rust_(programming_language)", host: "en.wikipedia.org")
        let title = page().staticTexts["Rust (programming language)"]
        XCTAssertTrue(title.waitForExistence(timeout: 40), "page title")
        shot("02-wikipedia")
        // Scroll to the end: the last thing on the page must be reachable above the bars.
        for _ in 0..<12 { page().swipeUp(velocity: .fast) }
        shot("03-wikipedia-end")
        XCTAssertTrue(pill.waitForExistence(timeout: 5), "the bar is back at the end of the page")
    }

    func testTabGridAddAndClose() throws {
        open("https://example.com", host: "example.com")
        XCTAssertTrue(page().otherElements["Example Domain"].waitForExistence(timeout: 30))
        dockTabs.tap()
        let done = app.buttons["Done"]
        XCTAssertTrue(done.waitForExistence(timeout: 5), "tab grid")
        shot("04-tab-grid")
        app.buttons["New tab"].tap()
        XCTAssertTrue(app.buttons["Tabs, 2"].waitForExistence(timeout: 5), "two tabs")
        dockTabs.tap()
        let close = app.buttons["Close New tab"]
        XCTAssertTrue(close.waitForExistence(timeout: 5), "card for the new tab")
        shot("05-tab-grid-two")
        close.tap()
        done.tap()
        XCTAssertTrue(app.buttons["Tabs, 1"].waitForExistence(timeout: 5), "back to one tab")
    }

    func testMenuAndHistory() throws {
        open("https://example.com", host: "example.com")
        openMenu()
        shot("05-menu")
        app.buttons["History"].tap()
        XCTAssertTrue(app.navigationBars["History"].waitForExistence(timeout: 5), "history sheet")
        shot("06-history")
        app.buttons["Done"].tap()
        XCTAssertTrue(pill.waitForExistence(timeout: 5))
    }

    func testPrivateTab() throws {
        openMenu()
        app.buttons["Private tab"].tap()
        XCTAssertTrue(app.staticTexts["Private tab"].waitForExistence(timeout: 5), "private start page")
        shot("07-private-start")
        dockTabs.tap()
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 5))
        shot("08-private-grid")
        app.buttons["Done"].tap()
    }

    func testSingleBarCollapsesOnScroll() throws {
        open("https://en.wikipedia.org/wiki/Rust_(programming_language)", host: "en.wikipedia.org")
        XCTAssertTrue(page().staticTexts["Rust (programming language)"].waitForExistence(timeout: 40))
        // One bar: the pill with back, tabs and menu in the same row, and no second bar.
        XCTAssertTrue(pill.exists)
        XCTAssertTrue(app.buttons["barBack"].exists)
        XCTAssertTrue(dockTabs.exists)
        XCTAssertTrue(app.buttons["barMenu"].exists)
        XCTAssertFalse(app.buttons["dockMenu"].exists, "no second bar")
        XCTAssertLessThan(abs(pill.frame.midY - dockTabs.frame.midY), 4, "pill and tabs share a row")
        XCTAssertTrue(topMaterial.exists, "top blur present while the interface is shown")
        shot("20-bar-full")
        for _ in 0..<3 { page().swipeUp(velocity: .fast) }
        let reveal = app.buttons["barReveal"]
        XCTAssertTrue(reveal.waitForExistence(timeout: 5), "bar hides on scroll down")
        XCTAssertFalse(pill.exists, "the pill is gone while hidden")
        XCTAssertFalse(app.buttons["barStrip"].exists, "no strip")
        XCTAssertFalse(app.staticTexts["en.wikipedia.org"].exists, "no small URL while scrolled down")
        XCTAssertFalse(app.staticTexts["wikipedia.org"].exists)
        XCTAssertFalse(topMaterial.exists, "top is clear while the interface is hidden")
        shot("21-bar-hidden")
        page().swipeDown(velocity: .fast)
        XCTAssertTrue(pill.waitForExistence(timeout: 5), "bar returns on scroll up")
        XCTAssertTrue(topMaterial.exists, "top blur is back with the interface")
        shot("23-bar-back")
        // Higher up the page again (so this scroll is not the last screenful), then down once more.
        for _ in 0..<3 { page().swipeDown(velocity: .fast) }
        page().swipeUp(velocity: .fast)
        XCTAssertTrue(reveal.waitForExistence(timeout: 5), "hidden again")
        reveal.tap()
        XCTAssertTrue(pill.waitForExistence(timeout: 5), "a tap at the bottom edge brings it back")
        XCTAssertTrue(app.buttons["barBack"].exists && dockTabs.exists && app.buttons["barMenu"].exists, "the full bar is back")
        // A tap at the top edge brings the interface back too.
        for _ in 0..<3 { page().swipeDown(velocity: .fast) }
        page().swipeUp(velocity: .fast)
        let revealTop = app.buttons["barRevealTop"]
        XCTAssertTrue(revealTop.waitForExistence(timeout: 5), "hidden again")
        XCTAssertFalse(topMaterial.exists)
        revealTop.tap()
        XCTAssertTrue(pill.waitForExistence(timeout: 5), "a tap at the top edge brings it back")
        XCTAssertTrue(topMaterial.exists)
        // Back, tabs and the menu still work from the bar.
        openMenu()
        shot("22-menu")
        closeMenu()
    }

    private func icon(_ kind: String, _ host: String) -> XCUIElement {
        app.descendants(matching: .any)["siteIcon.\(kind).\(host)"].firstMatch
    }

    func testSiteIconsAndLetterTiles() throws {
        let local = try LocalPage()
        open("https://en.wikipedia.org/wiki/Rust_(programming_language)", host: "en.wikipedia.org")
        XCTAssertTrue(icon("image", "en.wikipedia.org").waitForExistence(timeout: 40), "the address pill shows the site's own icon")
        // A second tab for the page that has no icon.
        dockTabs.tap()
        app.buttons["New tab"].tap()
        open("127.0.0.1:\(LocalPage.port)", host: "127.0.0.1")
        withExtendedLifetime(local) {}
        XCTAssertTrue(icon("letter", "127.0.0.1").waitForExistence(timeout: 15), "an icon-less page shows a letter tile")
        XCTAssertFalse(icon("image", "127.0.0.1").exists)
        shot("30-pill-letter")
        // The tab grid: an icon for one card, a letter for the other.
        dockTabs.tap()
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 5))
        XCTAssertTrue(icon("image", "en.wikipedia.org").exists, "tab card with the site icon")
        XCTAssertTrue(icon("letter", "127.0.0.1").exists, "tab card with a letter tile")
        shot("31-tab-grid-icons")
        // The start page: recents show the same two.
        app.buttons["New tab"].tap()
        XCTAssertTrue(icon("image", "en.wikipedia.org").waitForExistence(timeout: 10), "start page tile with the site icon")
        XCTAssertTrue(icon("letter", "127.0.0.1").exists, "start page tile with a letter")
        shot("32-start-icons")
    }

    func testLightAppearanceScreens() throws {
        // A second launch of the app, in light: the same on every supported iOS, and no system setting changes.
        app.terminate()
        app = XCUIApplication()
        app.launchArguments += ["-LNForceColorScheme", "light"]
        app.launch()
        shot("10-light-start")
        open("https://example.com", host: "example.com")
        XCTAssertTrue(page().otherElements["Example Domain"].waitForExistence(timeout: 30))
        shot("11-light-example")
        dockTabs.tap()
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 5))
        shot("12-light-grid")
        app.buttons["Done"].tap()
        openMenu()
        shot("13-light-menu")
        app.buttons["History"].tap()
        XCTAssertTrue(app.navigationBars["History"].waitForExistence(timeout: 5))
        shot("14-light-history")
    }
}
