/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI
import UIKit

/// The window: the page in front, the glass bars over it, the tab grid and the sheets.
struct BrowserView: View {
    @ObservedObject var model: BrowserModel
    var body: some View {
        ZStack {
            TabScene(model: model, tab: model.active)
            if model.showOverview {
                TabOverview(model: model)
                    .transition(.opacity.combined(with: .scale(scale: 0.96)))
                    .zIndex(1)
            }
        }
        .animation(.easeOut(duration: 0.22), value: model.showOverview)
        .sheet(isPresented: $model.showMenu) {
            MenuSheet(model: model)
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.visible)
                .presentationBackground(.ultraThinMaterial)
                .presentationCornerRadius(Theme.radiusSheet)
        }
        .sheet(isPresented: $model.showHistory) {
            HistorySheet(model: model)
                .presentationDetents([.large])
                .presentationBackground(.ultraThinMaterial)
                .presentationCornerRadius(Theme.radiusSheet)
        }
    }
}

/// The measured height of the bar stack, which the page is inset by so nothing is hidden under the glass.
private struct BarHeightKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

/// One tab in front: its page (or the start page), and the bars. Its own view so it watches the tab itself.
private struct TabScene: View {
    @ObservedObject var model: BrowserModel
    @ObservedObject var tab: BrowserTab
    @State private var editing = false
    @FocusState private var focused: Bool
    @State private var barHeight: CGFloat = 0
    var body: some View {
        ZStack {
            Backdrop(privateTint: tab.isPrivate)
            PageHost(tab: tab, bottomInset: barHeight)
                .ignoresSafeArea()
                .opacity(tab.isStart ? 0 : 1)
            if tab.isStart {
                StartPage(model: model, tab: tab, bottomInset: barHeight) { beginEditing() }
            } else if shown {
                // The blur under the status bar belongs to the interface, so it is here when the bar is.
                VStack(spacing: 0) {
                    Color.clear.frame(height: 1)
                        .background(.ultraThinMaterial, ignoresSafeAreaEdges: .top)
                        .accessibilityElement(children: .ignore)
                        .accessibilityIdentifier("topMaterial")
                    Spacer()
                }
                .allowsHitTesting(false)
                .transition(.opacity)
            }
            if collapsed {
                // A tap at the top or bottom edge brings the interface back; a scroll up does too.
                VStack(spacing: 0) {
                    Button { tab.expandBar() } label: {
                        Color.clear.frame(height: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("barRevealTop")
                    .accessibilityLabel("Show toolbar")
                    Spacer()
                }
                VStack(spacing: 0) {
                    Spacer()
                    Button { tab.expandBar() } label: {
                        Color.clear.frame(height: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("barReveal")
                    .accessibilityLabel("Show toolbar")
                }
                .ignoresSafeArea(edges: .bottom)
            }
            VStack(spacing: 10) {
                Spacer()
                if let notice = model.notice {
                    Text(notice)
                        .font(.footnote)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 10)
                        .glass(Capsule(), strong: true)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                        .onTapGesture { model.show(notice: notice) }
                }
                if editing { suggestions }
                bottomBar
            }
            .padding(.horizontal, 12)
            .padding(.bottom, 6)
            .animation(.easeOut(duration: 0.2), value: editing)
            .animation(.easeOut(duration: 0.2), value: model.notice)
        }
        // One state, one animation: the bottom bar and the top blur come and go together.
        .animation(.easeOut(duration: 0.2), value: tab.chromeShown)
        .onPreferenceChange(BarHeightKey.self) { height in
            // Only the full bar reports; the page keeps that inset, so collapsing never moves the content.
            if height > 0 { barHeight = height + 6 }
        }
        .onChange(of: focused) { _, isFocused in
            if !isFocused { editing = false }
        }
    }

    private func beginEditing() {
        model.address = tab.isStart ? "" : tab.url
        editing = true
    }

    private func finishEditing() {
        focused = false
        editing = false
    }

    // MARK: Address

    /// Collapsed while the page scrolls down; never while typing, and never on the start page.
    private var shown: Bool { tab.chromeShown || editing }
    private var collapsed: Bool { !shown }

    /// Hidden entirely while collapsed, so the page keeps its inset whatever the bar does.
    @ViewBuilder private var bottomBar: some View {
        if !collapsed { fullBar }
    }

    /// The one bar: back, the address pill, tabs and the menu. Forward and the rest are in the menu.
    private var fullBar: some View {
        HStack(spacing: 2) {
            if !editing {
                BarButton(system: "chevron.backward", label: "Back", identifier: "barBack", enabled: tab.canGoBack) { tab.engine.goBack() }
            }
            AddressPill(model: model, tab: tab, editing: editing, focused: $focused, begin: beginEditing, finish: finishEditing)
            if editing {
                Button("Cancel") {
                    model.address = ""
                    finishEditing()
                }
                .font(.body)
                .foregroundStyle(Theme.accent)
                .padding(.horizontal, 8)
                .transition(.move(edge: .trailing).combined(with: .opacity))
            } else {
                Button { model.openOverview() } label: {
                    TabCountIcon(count: model.count(isPrivate: tab.isPrivate))
                        .frame(width: 40, height: 44)
                        .contentShape(Rectangle())
                }
                .accessibilityIdentifier("barTabs")
                .accessibilityLabel("Tabs, \(model.count(isPrivate: tab.isPrivate))")
                BarButton(system: "ellipsis", label: "Menu", identifier: "barMenu", enabled: true) { model.showMenu = true }
            }
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 4)
        .foregroundStyle(.primary)
        .glass(Capsule(), strong: false)
        .background(GeometryReader { Color.clear.preference(key: BarHeightKey.self, value: $0.size.height) })
    }

    /// History rows that match what is typed, with the first row standing for Enter itself.
    private var suggestions: some View {
        let typed = model.address.trimmingCharacters(in: .whitespacesAndNewlines)
        let unchanged = typed == tab.url
        let matches = model.history.filter { item in
            unchanged || typed.isEmpty
                || item.url.localizedCaseInsensitiveContains(typed)
                || (item.title ?? "").localizedCaseInsensitiveContains(typed)
        }.prefix(5)
        return VStack(spacing: 0) {
            if !typed.isEmpty && !unchanged {
                SuggestionRow(icon: "magnifyingglass", title: typed, subtitle: "Search or go to address") {
                    if model.go() { finishEditing() }
                }
            }
            ForEach(Array(matches)) { item in
                SuggestionRow(icon: "clock", title: item.label, subtitle: item.url) {
                    model.load(item.url)
                    finishEditing()
                }
            }
        }
        .padding(.vertical, 6)
        .glass(RoundedRectangle(cornerRadius: Theme.radiusCard, style: .continuous), strong: true)
    }
}

/// The pill: closed it says where you are, open it is the field. Enter asks Rust what the text means.
private struct AddressPill: View {
    @ObservedObject var model: BrowserModel
    @ObservedObject var tab: BrowserTab
    let editing: Bool
    var focused: FocusState<Bool>.Binding
    let begin: () -> Void
    let finish: () -> Void
    @ScaledMetric(relativeTo: .body) private var height: CGFloat = 44
    var body: some View {
        HStack(spacing: 8) {
            if tab.isPrivate {
                Image(systemName: "eye.slash.fill")
                    .font(.footnote)
                    .foregroundStyle(Theme.accent)
                    .accessibilityLabel("Private tab")
            }
            if editing { field } else { summary }
            trailing
        }
        .padding(.horizontal, 12)
        .frame(minHeight: height)
        .background(Capsule().fill(Color.primary.opacity(0.09)))
        .overlay(alignment: .bottom) { progress.clipShape(Capsule()) }
    }

    private var summary: some View {
        Button(action: begin) {
            HStack(spacing: 6) {
                Spacer(minLength: 0)
                if !tab.isStart {
                    SiteIcon(urlString: tab.url, held: tab.icon, size: 18)
                }
                Text(tab.isStart ? "Search or enter address" : displayHost(tab.url))
                    .font(.body)
                    .foregroundStyle(tab.isStart ? .secondary : .primary)
                    .lineLimit(1)
                if !tab.isStart && !tab.url.hasPrefix("https") {
                    Image(systemName: "lock.open.fill")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("Not secure")
                }
                Spacer(minLength: 0)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("addressPill")
        .accessibilityLabel(tab.isStart ? "Search or enter address" : "Address, \(displayHost(tab.url))")
    }

    private var field: some View {
        TextField("Search or enter address", text: $model.address)
            .textFieldStyle(.plain)
            .font(.body)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled(true)
            .keyboardType(.webSearch)
            .submitLabel(.go)
            .focused(focused)
            .accessibilityIdentifier("addressField")
            .onAppear {
                focused.wrappedValue = true
                // The address arrives selected, so typing replaces it and a tap can still edit it.
                DispatchQueue.main.async {
                    UIApplication.shared.sendAction(#selector(UIResponder.selectAll(_:)), to: nil, from: nil, for: nil)
                }
            }
            .onSubmit { if model.go() { finish() } }
    }

    @ViewBuilder private var trailing: some View {
        if editing {
            if !model.address.isEmpty {
                Button { model.address = "" } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                        .frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel("Clear")
            }
        } else if !tab.isStart {
            Button {
                if tab.isLoading { tab.engine.stop() } else { tab.engine.reload() }
            } label: {
                Image(systemName: tab.isLoading ? "xmark" : "arrow.clockwise")
                    .font(.body)
                    .foregroundStyle(.primary)
                    .frame(minWidth: 44, minHeight: 44)
            }
            .accessibilityLabel(tab.isLoading ? "Stop loading" : "Reload")
        }
    }

    private var progress: some View {
        GeometryReader { proxy in
            if tab.isLoading && !editing {
                Rectangle()
                    .fill(Theme.accent)
                    .frame(width: proxy.size.width * max(0.04, tab.progress), height: 2.5)
                    .frame(maxHeight: .infinity, alignment: .bottom)
                    .animation(.easeOut(duration: 0.2), value: tab.progress)
            }
        }
        .allowsHitTesting(false)
    }
}

private struct SuggestionRow: View {
    let icon: String
    let title: String
    let subtitle: String
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: icon)
                    .font(.body)
                    .foregroundStyle(Theme.accent)
                    .frame(width: 24)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(.body).lineLimit(1)
                    Text(subtitle).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(.primary)
    }
}

private struct BarButton: View {
    let system: String
    let label: String
    let identifier: String
    let enabled: Bool
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            Image(systemName: system)
                .font(.title3.weight(.regular))
                .frame(width: 40, height: 44)
                .contentShape(Rectangle())
        }
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.35)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(label)
    }
}

/// The tabs button: a rounded square with the count in it, as in the kit's dock.
struct TabCountIcon: View {
    let count: Int
    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 24
    var body: some View {
        Text("\(count)")
            .font(.caption.weight(.semibold))
            .minimumScaleFactor(0.6)
            .frame(width: side, height: side)
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(lineWidth: 1.8))
    }
}

/// The page: iOS wants a `UIView` for one, so this holds the front tab's engine view and tells it the glass height.
private struct PageHost: UIViewRepresentable {
    let tab: BrowserTab
    let bottomInset: CGFloat

    func makeUIView(context: Context) -> UIView {
        let container = UIView()
        container.backgroundColor = .clear
        return container
    }

    func updateUIView(_ container: UIView, context: Context) {
        let view = tab.engine.view
        if view.superview !== container {
            container.subviews.forEach { $0.removeFromSuperview() }
            view.translatesAutoresizingMaskIntoConstraints = false
            container.addSubview(view)
            NSLayoutConstraint.activate([
                view.leadingAnchor.constraint(equalTo: container.leadingAnchor),
                view.trailingAnchor.constraint(equalTo: container.trailingAnchor),
                view.topAnchor.constraint(equalTo: container.topAnchor),
                view.bottomAnchor.constraint(equalTo: container.bottomAnchor),
            ])
        }
        tab.engine.setBottomInset(bottomInset)
    }
}
