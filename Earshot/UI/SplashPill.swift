import SwiftUI

/// Plays once at launch where toasts appear: a dot of light stretches into a pill that says
/// Earshot is on, then folds back into the dot and fades.
struct SplashPill: View {
    static let duration: Duration = .seconds(2.4)

    private static let height: CGFloat = 44
    private static let live = Color(red: 0.35, green: 0.78, blue: 0.98)
    private static let command = Color(red: 0.78, green: 0.55, blue: 1)

    @State private var playing = false

    private struct Frame {
        var size: CGFloat = 0.3    // the dot, as a fraction of the pill's height
        var stretch: CGFloat = 0   // 0 = dot, 1 = full pill
        var label: Double = 0
        var glow: Double = 0
        var opacity: Double = 0
    }

    var body: some View {
        KeyframeAnimator(initialValue: Frame(), trigger: playing) { pill($0) }
        keyframes: { _ in
            KeyframeTrack(\.size) {
                SpringKeyframe(1.12, duration: 0.22, spring: .bouncy(duration: 0.3, extraBounce: 0.3))
                SpringKeyframe(1, duration: 0.2, spring: .bouncy)
                CubicKeyframe(1, duration: 1.6)
                SpringKeyframe(1.08, duration: 0.12)
                CubicKeyframe(0.2, duration: 0.26)
            }
            KeyframeTrack(\.stretch) {
                CubicKeyframe(0, duration: 0.18)
                SpringKeyframe(1, duration: 0.42, spring: .bouncy(duration: 0.4, extraBounce: 0.1))
                CubicKeyframe(1, duration: 1.24)
                SpringKeyframe(0, duration: 0.3, spring: .snappy(duration: 0.25))
            }
            KeyframeTrack(\.label) {
                CubicKeyframe(0, duration: 0.3)
                CubicKeyframe(1, duration: 0.2)
                CubicKeyframe(1, duration: 1.2)
                CubicKeyframe(0, duration: 0.14)
            }
            KeyframeTrack(\.glow) {
                CubicKeyframe(0, duration: 0.18)
                CubicKeyframe(1, duration: 0.25)
                CubicKeyframe(0.35, duration: 0.8)
                CubicKeyframe(1, duration: 0.3)
                CubicKeyframe(0, duration: 0.5)
            }
            KeyframeTrack(\.opacity) {
                LinearKeyframe(1, duration: 0.08)
                LinearKeyframe(1, duration: 2.1)
                LinearKeyframe(0, duration: 0.2)
            }
        }
        .onAppear { playing = true }
    }

    private func pill(_ frame: Frame) -> some View {
        let gradient = LinearGradient(colors: [Self.live, Self.command], startPoint: .leading, endPoint: .trailing)
        // The label keeps its natural size, so the pill fits it in any language; the capsule
        // grows from a dot to that size and masks the label as it goes.
        let capsule = { (size: CGSize) in
            Capsule()
                .frame(width: Self.height + (size.width - Self.height) * frame.stretch, height: Self.height)
        }
        return label
            .opacity(frame.label)
            .blur(radius: (1 - frame.label) * 6)
            .frame(minWidth: Self.height, minHeight: Self.height)
            .fixedSize()
            .mask { GeometryReader { capsule($0.size).position(x: $0.size.width / 2, y: $0.size.height / 2) } }
            .background {
                GeometryReader { geometry in
                    capsule(geometry.size)
                        .foregroundStyle(Color(white: 0.11, opacity: 0.86))
                        .overlay(Capsule().strokeBorder(.white.opacity(0.14)))
                        .overlay(Capsule().strokeBorder(gradient, lineWidth: 1.5).opacity(frame.glow))
                        // Centered, so a spring past full width spreads to both sides.
                        .position(x: geometry.size.width / 2, y: geometry.size.height / 2)
                }
                // Both shadows stay inside the overlay panel's ~14pt margin, so neither is clipped.
                .shadow(color: Self.live.opacity(0.5 * frame.glow), radius: 6)
                .shadow(color: .black.opacity(0.3), radius: 6, y: 3)
            }
            .scaleEffect(frame.size)
            .opacity(frame.opacity)
    }

    private var label: some View {
        HStack(spacing: 10) {
            Image(systemName: "waveform")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(LinearGradient(colors: [Self.live, Self.command], startPoint: .leading, endPoint: .trailing))
                .symbolEffect(.variableColor.iterative.dimInactiveLayers)
            Text("Earshot is on")
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(.white)
        }
        .padding(.horizontal, 18)
    }
}
