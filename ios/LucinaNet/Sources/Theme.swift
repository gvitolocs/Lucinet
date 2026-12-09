/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

import SwiftUI

/// The glass design's tokens (`lucina-glass/src/tokens.rs`) and what every screen draws with them; nothing here decides.
enum Theme {
    /// `ACCENT`: selection and activity, nothing else.
    static let accent = Color(hex: 0x7F8FE0)
    static let carbon = Color(hex: 0x1C1C1E)
    static let paper = Color(hex: 0xF2F2F7)

    static let radiusSheet: CGFloat = 28
    static let radiusCard: CGFloat = 18
    static let radiusThumb: CGFloat = 12
}

extension Color {
    init(hex: UInt32) {
        self.init(
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255
        )
    }
}

/// Glass: the system blur, the kit's tint over it, and the rim; `strong` is the thicker material for content read.
private struct GlassModifier<S: InsettableShape>: ViewModifier {
    let shape: S
    let strong: Bool
    @Environment(\.colorScheme) private var scheme
    func body(content: Content) -> some View {
        let dark = scheme == .dark
        let tint: Color = dark ? Theme.carbon.opacity(strong ? 0.62 : 0.42) : Theme.paper.opacity(strong ? 0.78 : 0.55)
        let rim: Color = dark ? Color.white.opacity(0.22) : Color.black.opacity(0.12)
        return content.background {
            ZStack {
                shape.fill(.ultraThinMaterial)
                shape.fill(tint)
                shape.strokeBorder(rim, lineWidth: 0.75)
            }
            .shadow(color: .black.opacity(dark ? 0.30 : 0.14), radius: 12, y: 5)
        }
    }
}

extension View {
    func glass<S: InsettableShape>(_ shape: S, strong: Bool) -> some View {
        modifier(GlassModifier(shape: shape, strong: strong))
    }
}

/// A small deterministic generator, so the stars are the same stars on every launch and every redraw.
private struct StarRandom: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}

/// The ground of the start page and the tab grid: the night sky in dark mode, paper in light mode.
struct Backdrop: View {
    @Environment(\.colorScheme) private var scheme
    var privateTint = false
    var body: some View {
        ZStack {
            if scheme == .dark {
                LinearGradient(
                    colors: [Color(hex: 0x05070F), Color(hex: 0x0D1330), Color(hex: 0x1B1F4A)],
                    startPoint: .top, endPoint: .bottom
                )
                Canvas { context, size in
                    var random = StarRandom(state: 7)
                    for _ in 0..<150 {
                        let x = Double.random(in: 0..<size.width, using: &random)
                        let y = Double.random(in: 0..<size.height, using: &random)
                        let r = Double.random(in: 0.5..<1.5, using: &random)
                        let a = Double.random(in: 0.25..<0.9, using: &random)
                        context.fill(Path(ellipseIn: CGRect(x: x, y: y, width: r, height: r)), with: .color(.white.opacity(a)))
                    }
                }
            } else {
                LinearGradient(
                    colors: [Theme.paper, Color(hex: 0xE4E7F8)],
                    startPoint: .top, endPoint: .bottom
                )
            }
            if privateTint {
                Color.indigo.opacity(scheme == .dark ? 0.22 : 0.10)
            }
        }
        .ignoresSafeArea()
    }
}

/// The initial in a circle that stands for a site, as the kit does: no favicons, no illustrations.
struct SiteMark: View {
    let text: String
    var size: CGFloat
    var body: some View {
        Text(String(text.first.map { String($0).uppercased() } ?? "·"))
            .font(.system(size: size * 0.45, weight: .semibold, design: .rounded))
            .foregroundStyle(.primary)
            .frame(width: size, height: size)
            .background(Circle().fill(Color.primary.opacity(0.12)))
    }
}

/// What a person reads of an address: the host without `www.`, or the whole text for anything that has no host.
func displayHost(_ urlString: String) -> String {
    guard let host = URL(string: urlString)?.host, !host.isEmpty else { return urlString }
    return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
}
