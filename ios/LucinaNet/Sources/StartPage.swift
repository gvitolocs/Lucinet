/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI

/// What a tab with no page shows: the sky, the name, one way in, and where the person has been.
struct StartPage: View {
    @ObservedObject var model: BrowserModel
    @ObservedObject var tab: BrowserTab
    let bottomInset: CGFloat
    let search: () -> Void

    /// The most recent distinct sites, from the record Rust keeps. A private tab lists nothing.
    private var recents: [HistoryItem] {
        var seen = Set<String>()
        return model.history.filter { seen.insert(displayHost($0.url)).inserted }.prefix(8).map { $0 }
    }
    var body: some View {
        ScrollView {
            VStack(spacing: 28) {
                VStack(spacing: 6) {
                    Text("Lucinet")
                        .font(.largeTitle.weight(.semibold))
                    if tab.isPrivate {
                        Label("Private tab", systemImage: "eye.slash.fill")
                            .font(.subheadline)
                            .foregroundStyle(Theme.accent)
                    }
                }
                .padding(.top, 64)

                Button(action: search) {
                    HStack(spacing: 10) {
                        Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                        Text("Search or enter address").foregroundStyle(.secondary)
                        Spacer(minLength: 0)
                    }
                    .font(.body)
                    .padding(.horizontal, 18)
                    .frame(minHeight: 52)
                    .glass(Capsule(), strong: false)
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Search or enter address")

                if tab.isPrivate {
                    Text("Private tabs keep no history and no cookies. Closing the last one forgets everything it did.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 12)
                } else if recents.isEmpty {
                    Text("Sites you visit show up here.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                } else {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Recent")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.secondary)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 76), spacing: 12)], spacing: 14) {
                            ForEach(recents) { item in
                                Button { model.load(item.url) } label: {
                                    VStack(spacing: 8) {
                                        SiteIcon(urlString: item.url, held: nil, size: 52)
                                        Text(displayHost(item.url))
                                            .font(.caption)
                                            .lineLimit(1)
                                            .foregroundStyle(.primary)
                                    }
                                    .frame(maxWidth: .infinity)
                                    .padding(.vertical, 12)
                                    .padding(.horizontal, 4)
                                    .glass(RoundedRectangle(cornerRadius: Theme.radiusCard, style: .continuous), strong: false)
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(item.label)
                            }
                        }
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.bottom, bottomInset + 20)
            .frame(maxWidth: 560)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .onAppear { model.refreshHistory() }
    }
}
