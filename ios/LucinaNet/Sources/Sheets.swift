/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI
import UIKit

/// The menu: icon-over-label actions, the tunnel's state, and the one destructive row.
struct MenuSheet: View {
    @ObservedObject var model: BrowserModel
    @Environment(\.dismiss) private var dismiss

    private var tab: BrowserTab { model.active }
    private var shareURL: URL? { tab.isStart ? nil : URL(string: tab.url) }
    private let columns = [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)]
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                HStack(spacing: 12) {
                    if !tab.isStart { SiteIcon(urlString: tab.url, held: tab.icon, size: 40) }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(tab.isStart ? "Lucinet" : tab.displayTitle)
                            .font(.headline)
                            .lineLimit(1)
                        Text(tab.isStart ? "New tab" : displayHost(tab.url))
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
                .padding(.top, 20)

                LazyVGrid(columns: columns, spacing: 12) {
                    tile("History", "clock.arrow.circlepath") {
                        dismiss()
                        model.showHistory = true
                    }
                    if let shareURL {
                        ShareLink(item: shareURL) { tileLabel("Share", "square.and.arrow.up") }
                            .buttonStyle(.plain)
                    } else {
                        tileLabel("Share", "square.and.arrow.up").opacity(0.35)
                    }
                    tile("Find in page", "text.magnifyingglass", enabled: !tab.isStart) {
                        dismiss()
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { tab.engine.presentFind() }
                    }
                    tile("New tab", "plus") {
                        dismiss()
                        model.newTab(isPrivate: tab.isPrivate)
                    }
                    tile("Private tab", "eye.slash") {
                        dismiss()
                        model.newTab(isPrivate: true)
                    }
                    tile("Forward", "chevron.forward", enabled: tab.canGoForward) {
                        tab.engine.goForward()
                        dismiss()
                    }
                    tile("Copy link", "link", enabled: !tab.isStart) {
                        UIPasteboard.general.string = tab.url
                        dismiss()
                    }
                    tile("Reload", "arrow.clockwise", enabled: !tab.isStart) {
                        tab.engine.reload()
                        dismiss()
                    }
                }

                VStack(spacing: 0) {
                    Button(role: .destructive) {
                        model.closeAll(isPrivate: tab.isPrivate)
                        dismiss()
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "xmark.square").frame(width: 24)
                            Text("Close all \(tab.isPrivate ? "private " : "")tabs").font(.body)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 12)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
                .glass(RoundedRectangle(cornerRadius: Theme.radiusCard, style: .continuous), strong: true)
            }
            .padding(.horizontal, 16)
            .padding(.bottom, 24)
        }
    }

    private func tile(_ title: String, _ system: String, enabled: Bool = true, action: @escaping () -> Void) -> some View {
        Button(action: action) { tileLabel(title, system) }
            .buttonStyle(.plain)
            .disabled(!enabled)
            .opacity(enabled ? 1 : 0.35)
    }

    private func tileLabel(_ title: String, _ system: String) -> some View {
        VStack(spacing: 8) {
            Image(systemName: system)
                .font(.title2)
                .foregroundStyle(Theme.accent)
                .frame(height: 28)
            Text(title)
                .font(.footnote)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .foregroundStyle(.primary)
        }
        .frame(maxWidth: .infinity, minHeight: 78)
        .padding(.vertical, 6)
        .glass(RoundedRectangle(cornerRadius: Theme.radiusCard, style: .continuous), strong: true)
        .contentShape(Rectangle())
    }
}

/// What the store says, and the one button that takes it away.
struct HistorySheet: View {
    @ObservedObject var model: BrowserModel
    @Environment(\.dismiss) private var dismiss
    @State private var filter = ""

    private var rows: [HistoryItem] {
        let text = filter.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return model.history }
        return model.history.filter {
            $0.url.localizedCaseInsensitiveContains(text) || ($0.title ?? "").localizedCaseInsensitiveContains(text)
        }
    }
    var body: some View {
        NavigationStack {
            Group {
                if model.incognito {
                    message("Private tabs keep nothing, so there is nothing to show.")
                } else if model.history.isEmpty {
                    message("Nothing visited yet.")
                } else {
                    List(rows) { item in
                        Button {
                            model.load(item.url)
                            dismiss()
                        } label: {
                            HStack(spacing: 12) {
                                SiteIcon(urlString: item.url, held: nil, size: 36)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(item.label).font(.body).lineLimit(1)
                                    Text(item.url).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                }
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .listRowBackground(Color.clear)
                    }
                    .listStyle(.plain)
                    .scrollContentBackground(.hidden)
                    .searchable(text: $filter, placement: .navigationBarDrawer(displayMode: .automatic), prompt: "Search history")
                }
            }
            .navigationTitle("History")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }.tint(Theme.accent)
                }
                ToolbarItem(placement: .cancellationAction) {
                    Button("Clear", role: .destructive) { model.clearHistory() }
                        .disabled(model.incognito || model.history.isEmpty)
                }
            }
            .onAppear { model.refreshHistory() }
        }
    }

    private func message(_ text: String) -> some View {
        Text(text)
            .font(.subheadline)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
