/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import CryptoKit
import SwiftUI
import UIKit

/// One icon a page offered in its `<link>` tags, scored by the largest side it declares.
struct IconCandidate: Hashable {
    let url: URL
    let score: Int
}

/// Site icons, one per origin, in the app's own data folder with a size cap and an expiry; a private tab never writes.
@MainActor
final class IconStore: ObservableObject {
    static let shared = IconStore()
    /// Bumps when an icon lands, so the views showing letter tiles look again.
    @Published private(set) var revision = 0

    private let directory: URL
    private let memory = NSCache<NSString, UIImage>()
    private static let maxEntries = 300
    private static let maxBytes = 12 * 1024 * 1024
    private static let maxAge: TimeInterval = 14 * 24 * 3600

    private init() {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        directory = base.appendingPathComponent("profile/icons", isDirectory: true)
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    /// `scheme://host[:port]` for a web address, which is what an icon belongs to.
    static func origin(of urlString: String) -> String? {
        guard let url = URL(string: urlString), let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https", let host = url.host?.lowercased() else { return nil }
        if let port = url.port { return "\(scheme)://\(host):\(port)" }
        return "\(scheme)://\(host)"
    }

    private func file(for origin: String) -> URL {
        let digest = SHA256.hash(data: Data(origin.utf8)).map { String(format: "%02x", $0) }.joined()
        return directory.appendingPathComponent(String(digest.prefix(32)) + ".png")
    }

    /// The cached icon for the origin of an address, or nil: never stored, expired, or a private session's.
    func image(forURL urlString: String) -> UIImage? {
        guard let origin = Self.origin(of: urlString) else { return nil }
        if let hit = memory.object(forKey: origin as NSString) { return hit }
        let path = file(for: origin)
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: path.path),
              let written = attributes[.modificationDate] as? Date else { return nil }
        if Date().timeIntervalSince(written) > Self.maxAge {
            try? FileManager.default.removeItem(at: path)
            return nil
        }
        guard let data = try? Data(contentsOf: path), let image = UIImage(data: data) else { return nil }
        memory.setObject(image, forKey: origin as NSString)
        return image
    }

    private func store(_ image: UIImage, origin: String) {
        guard let data = image.pngData() else { return }
        try? data.write(to: file(for: origin), options: .atomic)
        memory.setObject(image, forKey: origin as NSString)
        prune()
        revision += 1
    }

    /// Oldest first, until both caps hold.
    private func prune() {
        let keys: [URLResourceKey] = [.contentModificationDateKey, .fileSizeKey]
        guard let urls = try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: keys) else { return }
        var entries = urls.compactMap { url -> (URL, Date, Int)? in
            guard let values = try? url.resourceValues(forKeys: Set(keys)),
                  let date = values.contentModificationDate else { return nil }
            return (url, date, values.fileSize ?? 0)
        }.sorted { $0.1 < $1.1 }
        var total = entries.reduce(0) { $0 + $1.2 }
        while !entries.isEmpty && (entries.count > Self.maxEntries || total > Self.maxBytes) {
            let oldest = entries.removeFirst()
            total -= oldest.2
            try? FileManager.default.removeItem(at: oldest.0)
        }
    }

    /// The icon for a page: the cache first (not for a private tab), else a link-tag candidate, else the favicon.
    func icon(for pageURL: URL, candidates: [IconCandidate], isPrivate: Bool) async -> UIImage? {
        guard let origin = Self.origin(of: pageURL.absoluteString) else { return nil }
        if !isPrivate, let cached = image(forURL: pageURL.absoluteString) { return cached }
        var urls = candidates.sorted { $0.score > $1.score }.map(\.url)
        if let fallback = URL(string: origin + "/favicon.ico"), !urls.contains(fallback) { urls.append(fallback) }
        for url in urls {
            guard let image = await Self.download(url) else { continue }
            if !isPrivate { store(image, origin: origin) }
            return image
        }
        return nil
    }

    /// One request, with no cookies and no cache of its own, at most 1 MB, scaled down to 128 pt on a side.
    nonisolated private static func download(_ url: URL) async -> UIImage? {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 6
        configuration.httpCookieStorage = nil
        let session = URLSession(configuration: configuration)
        guard let (data, response) = try? await session.data(from: url),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              data.count <= 1_000_000, let image = UIImage(data: data),
              image.size.width >= 1, image.size.height >= 1 else { return nil }
        let longest = max(image.size.width, image.size.height)
        guard longest > 128 else { return image }
        let scale = 128 / longest
        let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
        let format = UIGraphicsImageRendererFormat.default()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in image.draw(in: CGRect(origin: .zero, size: size)) }
    }

    /// The icon the link tags declare, from the script's message: `{page, links: [{rel, href, sizes, type}]}`.
    static func candidates(fromMessage body: Any) -> (page: URL, candidates: [IconCandidate])? {
        guard let dictionary = body as? [String: Any], let pageText = dictionary["page"] as? String,
              let page = URL(string: pageText), let links = dictionary["links"] as? [[String: String]] else { return nil }
        var found: [IconCandidate] = []
        for link in links {
            guard let href = link["href"], let url = URL(string: href, relativeTo: page)?.absoluteURL,
                  url.scheme == "http" || url.scheme == "https" else { continue }
            let type = (link["type"] ?? "").lowercased()
            if type.contains("svg") || url.path.lowercased().hasSuffix(".svg") { continue }
            let rel = (link["rel"] ?? "").lowercased()
            let declared = (link["sizes"] ?? "").lowercased().split(separator: " ").compactMap { size -> Int? in
                let sides = size.split(separator: "x")
                return sides.count == 2 ? Int(sides[0]) : nil
            }.max()
            // A touch icon with no size is 180, a plain icon with none is unknown and counts as small.
            let score = (declared ?? (rel.contains("apple-touch-icon") ? 180 : 16)) * 2 + (rel.contains("apple-touch-icon") ? 1 : 0)
            found.append(IconCandidate(url: url, score: score))
        }
        return (page, found)
    }
}

/// The script that reads a page's icon link tags and posts them; it is the only way a page's own answer reaches us.
enum IconScript {
    static let handlerName = "lnIcons"
    static let source = """
    (function () {
      function send() {
        var out = [];
        document.querySelectorAll('link[rel]').forEach(function (l) {
          var r = (l.getAttribute('rel') || '').toLowerCase();
          if (r.indexOf('icon') >= 0) {
            out.push({ rel: r, href: l.href, sizes: l.getAttribute('sizes') || '', type: l.getAttribute('type') || '' });
          }
        });
        window.webkit.messageHandlers.lnIcons.postMessage({ page: location.href, links: out });
      }
      if (document.readyState === 'complete') { send(); } else { window.addEventListener('load', send); }
    })();
    """
}

/// What a site is drawn as: its own icon when there is one, and a letter tile in the theme's colours when not.
struct SiteIcon: View {
    let urlString: String
    /// The icon a private tab holds in memory, since it never writes the cache.
    var held: UIImage?
    let size: CGFloat
    @EnvironmentObject private var store: IconStore
    var body: some View {
        let host = displayHost(urlString)
        Group {
            if let image = held ?? store.image(forURL: urlString) {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(width: size, height: size)
                    .background(Color.primary.opacity(0.08))
                    .clipShape(RoundedRectangle(cornerRadius: size * 0.24, style: .continuous))
                    .accessibilityIdentifier("siteIcon.image.\(host)")
            } else {
                SiteMark(text: host, size: size)
                    .accessibilityIdentifier("siteIcon.letter.\(host)")
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(host)
    }
}
