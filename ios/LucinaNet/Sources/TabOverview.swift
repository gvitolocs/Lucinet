/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI

/// Every open page as a card: Tabs and Private as two segments, the active card ringed in the accent.
struct TabOverview: View {
    @ObservedObject var model: BrowserModel
    @State private var showPrivate: Bool

    init(model: BrowserModel) {
        self.model = model
        _showPrivate = State(initialValue: model.active.isPrivate)
    }

    private var shown: [BrowserTab] { model.tabs.filter { $0.isPrivate == showPrivate } }
    var body: some View {
        ZStack {
            Backdrop(privateTint: showPrivate)
            VStack(spacing: 0) {
                segments
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                ScrollView {
                    if shown.isEmpty {
                        Text(showPrivate ? "No private tabs." : "No tabs.")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .padding(.top, 80)
                    } else {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 160), spacing: 14)], spacing: 14) {
                            ForEach(shown) { tab in
                                TabCard(tab: tab, isActive: tab === model.active) {
                                    model.select(tab)
                                    model.showOverview = false
                                } close: {
                                    model.close(tab)
                                }
                            }
                        }
                        .padding(.horizontal, 16)
                        .padding(.top, 16)
                    }
                    Color.clear.frame(height: 110)
                }
            }
            VStack {
                Spacer()
                dock.padding(.horizontal, 12).padding(.bottom, 6)
            }
        }
    }

    private var segments: some View {
        HStack(spacing: 0) {
            segment("Tabs", count: model.count(isPrivate: false), on: !showPrivate) { showPrivate = false }
            segment("Private", count: model.count(isPrivate: true), on: showPrivate) { showPrivate = true }
        }
        .padding(4)
        .glass(Capsule(), strong: false)
    }

    private func segment(_ title: String, count: Int, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(count > 0 ? "\(title) · \(count)" : title)
                .font(.headline)
                .foregroundStyle(on ? Color.primary : Color.secondary)
                .frame(maxWidth: .infinity, minHeight: 40)
                .background {
                    if on {
                        Capsule().fill(Theme.accent.opacity(0.22))
                        Capsule().strokeBorder(Theme.accent, lineWidth: 1.2)
                    }
                }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private var dock: some View {
        HStack(spacing: 0) {
            action("Close all", system: "xmark", enabled: !shown.isEmpty) {
                model.closeAll(isPrivate: showPrivate)
            }
            action("New tab", system: "plus", enabled: true) {
                model.newTab(isPrivate: showPrivate)
                model.showOverview = false
            }
            action("Done", system: "checkmark", enabled: true) {
                model.showOverview = false
            }
        }
        .padding(.vertical, 8)
        .glass(RoundedRectangle(cornerRadius: Theme.radiusSheet, style: .continuous), strong: true)
    }

    private func action(_ title: String, system: String, enabled: Bool, run: @escaping () -> Void) -> some View {
        Button(action: run) {
            VStack(spacing: 4) {
                Image(systemName: system)
                    .font(.title3)
                    .frame(width: 46, height: 46)
                    .background(Circle().fill(Color.primary.opacity(0.10)))
                Text(title).font(.footnote)
            }
            .frame(maxWidth: .infinity, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(.primary)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.35)
    }
}

private struct TabCard: View {
    @ObservedObject var tab: BrowserTab
    let isActive: Bool
    let open: () -> Void
    let close: () -> Void
    var body: some View {
        let card = RoundedRectangle(cornerRadius: Theme.radiusCard, style: .continuous)
        VStack(spacing: 8) {
            Button(action: open) {
                thumbnail
                    .aspectRatio(0.78, contentMode: .fit)
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusThumb, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(tab.displayTitle)
            HStack(spacing: 8) {
                if tab.isStart {
                    SiteMark(text: "N", size: 24)
                } else {
                    SiteIcon(urlString: tab.url, held: tab.icon, size: 24)
                }
                Text(tab.displayTitle)
                    .font(.footnote)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Button(action: close) {
                    Image(systemName: "xmark")
                        .font(.footnote.weight(.semibold))
                        .frame(width: 32, height: 32)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close \(tab.displayTitle)")
            }
        }
        .padding(8)
        .foregroundStyle(.primary)
        .glass(card, strong: true)
        .overlay {
            if isActive { card.strokeBorder(Theme.accent, lineWidth: 2.5) }
        }
    }

    @ViewBuilder private var thumbnail: some View {
        if let image = tab.snapshot, !tab.isStart {
            Image(uiImage: image)
                .resizable()
                .scaledToFill()
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        } else {
            ZStack {
                LinearGradient(colors: [Color(hex: 0x0D1330), Color(hex: 0x1B1F4A)], startPoint: .top, endPoint: .bottom)
                Text(tab.isPrivate ? "Private" : "New tab")
                    .font(.footnote)
                    .foregroundStyle(.white.opacity(0.7))
            }
        }
    }
}
