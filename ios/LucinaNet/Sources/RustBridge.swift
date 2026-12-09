/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import Foundation

/// One row of the history sheet, exactly as `lucinanet_ios_list_history_json` returns it.
struct HistoryItem: Codable, Identifiable, Hashable {
    let url: String
    let title: String?
    let label: String
    var id: String { url }
}

/// The residential tunnel, as `lucinanet_ios_vpn_status_json` returns it.
struct VpnStatus: Codable, Hashable {
    let state: String
    let proxy: String?
    let exitIp: String?
    let country: String?
    let detail: String?
    let label: String

    static let off = VpnStatus(state: "off", proxy: nil, exitIp: nil, country: nil, detail: nil, label: "VPN off")
    var isConnected: Bool { state == "connected" }
}

/// The Rust core, and the only Swift in the app that names a `lucinanet_ios_*` function.
final class RustBridge {
    /// An incomplete C struct never reaches Swift as a type it can name, so only the pointer to it exists.
    private var state: OpaquePointer?

    init(dataDirectory: URL) {
        state = dataDirectory.path.withCString { lucinanet_ios_init($0) }
    }

    deinit {
        lucinanet_ios_free(state)
    }

    /// The switch the badge shows and the engine obeys. Rust decides it; nothing here decides it twice.
    var isIncognito: Bool {
        get { lucinanet_ios_is_incognito(state) }
        set { lucinanet_ios_set_incognito(state, newValue) }
    }

    /// A page the person was shown. Dropped while Incognito is on, and for an address the store refuses.
    func recordVisit(url: String, title: String?) {
        url.withCString { rawUrl in
            guard let title else {
                lucinanet_ios_record_visit(state, rawUrl, nil)
                return
            }
            title.withCString { lucinanet_ios_record_visit(state, rawUrl, $0) }
        }
    }

    func history(limit: Int) -> [HistoryItem] {
        guard limit > 0, let text = take(lucinanet_ios_list_history_json(state, limit)) else { return [] }
        return decode([HistoryItem].self, from: text) ?? []
    }

    /// The record and its file, gone. No-op while Incognito is on, so a private window cannot empty the normal one.
    func clearHistory() {
        lucinanet_ios_clear_history(state)
    }

    /// The address Enter loads, or `nil` when the bar would not act on the text at all.
    func resolve(input: String) -> String? {
        input.withCString { take(lucinanet_ios_resolve_input(state, $0)) }
    }

    /// What scrolling the page does to the bottom bar: 1 hides it, -1 brings it back, 0 leaves it alone.
    func barAction(y: Double, last: Double, byHand: Bool, atEnd: Bool) -> Int8 {
        lucinanet_ios_bar_action(y, last, byHand, atEnd)
    }

    /// The words a load that did not arrive deserves, or nil when it was replaced rather than broken.
    func loadErrorText(code: Int, detail: String) -> String? {
        detail.withCString { take(lucinanet_ios_load_error_text(Int32(code), $0)) }
    }

    var vpnStatus: VpnStatus {
        guard let text = take(lucinanet_ios_vpn_status_json(state)) else { return .off }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return (try? decoder.decode(VpnStatus.self, from: Data(text.utf8))) ?? .off
    }

    /// Copy a returned `char *` into a Swift String and hand the buffer back, the header's ownership rule.
    private func take(_ pointer: UnsafeMutablePointer<CChar>?) -> String? {
        guard let pointer else { return nil }
        defer { lucinanet_ios_string_free(pointer) }
        return String(cString: pointer)
    }

    private func decode<T: Decodable>(_ type: T.Type, from text: String) -> T? {
        try? JSONDecoder().decode(type, from: Data(text.utf8))
    }
}
