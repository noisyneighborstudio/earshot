//! Pure-Rust 60fps animation math for Earshot's onscreen pills (`SplashPill`, dictation
//! `OverlayPanel` entrance/exit/width/level-meter smoothing, and `RecordingPill` pulse).
//! Portable across native and Wasm and unit-tested in `tests.rs`.

use std::f64::consts::PI;

/// Exact 5-track keyframe state matching SwiftUI `SplashPill.swift` (`2.4s` total).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplashFrame {
    pub size: f64,
    pub stretch: f64,
    pub label: f64,
    pub glow: f64,
    pub opacity: f64,
}

/// Underdamped spring interpolation from `0 -> 1` with tunable overshoot (`extra_bounce`).
fn spring_curve(u: f64, extra_bounce: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    // Critically/underdamped spring response matching SwiftUI `.bouncy` / `.snappy`
    let zeta = (0.72 - extra_bounce * 1.1).clamp(0.32, 0.95);
    let omega = 2.0 * PI * (1.25 + extra_bounce * 0.6);
    let wd = omega * (1.0 - zeta * zeta).sqrt();
    let decay = (-zeta * omega * u).exp();
    let raw = 1.0 - decay * ((wd * u).cos() + (zeta * omega / wd) * (wd * u).sin());
    // Blend cleanly to exact 1.0 at u=1 so adjacent tracks join C0 smoothly
    let end_blend = if u > 0.85 {
        let b = (u - 0.85) / 0.15;
        b * b * (3.0 - 2.0 * b)
    } else {
        0.0
    };
    raw * (1.0 - end_blend) + end_blend
}

fn cubic_ease_in_out(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

impl SplashFrame {
    pub const DURATION_SECS: f64 = 2.4;

    pub fn evaluate(t: f64) -> Self {
        let t = t.clamp(0.0, Self::DURATION_SECS);

        // Track 1: size (dot 0.3 -> spring 1.12 @0.22 -> spring 1.0 @0.42 -> hold @2.02 -> spring 1.08 @2.14 -> cubic 0.2 @2.40)
        let size = if t < 0.22 {
            lerp(0.3, 1.12, spring_curve(t / 0.22, 0.30))
        } else if t < 0.42 {
            lerp(1.12, 1.0, spring_curve((t - 0.22) / 0.20, 0.15))
        } else if t < 2.02 {
            1.0
        } else if t < 2.14 {
            lerp(1.0, 1.08, spring_curve((t - 2.02) / 0.12, 0.08))
        } else {
            lerp(1.08, 0.20, cubic_ease_in_out((t - 2.14) / 0.26))
        };

        // Track 2: stretch (0 @0..0.18 -> bouncy spring 1.0 @0.18..0.60 -> hold @0.60..1.84 -> snappy spring 0.0 @1.84..2.14)
        let stretch = if t < 0.18 {
            0.0
        } else if t < 0.60 {
            spring_curve((t - 0.18) / 0.42, 0.14)
        } else if t < 1.84 {
            1.0
        } else if t < 2.14 {
            1.0 - spring_curve((t - 1.84) / 0.30, 0.04)
        } else {
            0.0
        };

        // Track 3: label (0 @0..0.30 -> cubic 1 @0.30..0.50 -> hold @0.50..1.70 -> cubic 0 @1.70..1.84)
        let label = if t < 0.30 {
            0.0
        } else if t < 0.50 {
            cubic_ease_in_out((t - 0.30) / 0.20)
        } else if t < 1.70 {
            1.0
        } else if t < 1.84 {
            1.0 - cubic_ease_in_out((t - 1.70) / 0.14)
        } else {
            0.0
        };

        // Track 4: glow (0 @0..0.18 -> 1 @0.18..0.43 -> 0.35 @0.43..1.23 -> 1 @1.23..1.53 -> 0 @1.53..2.03)
        let glow = if t < 0.18 {
            0.0
        } else if t < 0.43 {
            cubic_ease_in_out((t - 0.18) / 0.25)
        } else if t < 1.23 {
            lerp(1.0, 0.35, cubic_ease_in_out((t - 0.43) / 0.80))
        } else if t < 1.53 {
            lerp(0.35, 1.0, cubic_ease_in_out((t - 1.23) / 0.30))
        } else if t < 2.03 {
            lerp(1.0, 0.0, cubic_ease_in_out((t - 1.53) / 0.50))
        } else {
            0.0
        };

        // Track 5: opacity (0->1 @0..0.08 -> hold @0.08..2.18 -> 1->0 @2.18..2.38)
        let opacity = if t < 0.08 {
            t / 0.08
        } else if t < 2.18 {
            1.0
        } else {
            (1.0 - (t - 2.18) / 0.20).clamp(0.0, 1.0)
        };

        Self {
            size,
            stretch,
            label,
            glow,
            opacity,
        }
    }
}

/// Smooth entrance / exit spring state for the dictation overlay pill and recording pill.
#[derive(Debug, Clone, Copy)]
pub struct PillPresence {
    /// Current animated scale (`0.84..1.02` during spring pop-in, `1.0` at rest).
    pub scale: f64,
    /// Vertical slide offset in points (`+10` below rest at start, `0` at rest).
    pub offset_y: f64,
    /// Current opacity (`0.0..1.0`).
    pub opacity: f64,
    /// True once exit animation finishes and the panel can safely `orderOut`.
    pub finished_exit: bool,
}

impl PillPresence {
    pub const ENTER_SECS: f64 = 0.22;
    pub const EXIT_SECS: f64 = 0.16;

    pub fn entering(elapsed: f64) -> Self {
        let u = (elapsed / Self::ENTER_SECS).clamp(0.0, 1.0);
        let s = spring_curve(u, 0.16);
        let ease = cubic_ease_in_out(u);
        Self {
            scale: lerp(0.84, 1.0, s),
            offset_y: lerp(10.0, 0.0, ease),
            opacity: (elapsed / 0.11).clamp(0.0, 1.0),
            finished_exit: false,
        }
    }

    pub fn exiting(elapsed: f64) -> Self {
        let u = (elapsed / Self::EXIT_SECS).clamp(0.0, 1.0);
        let ease = cubic_ease_in_out(u);
        Self {
            scale: lerp(1.0, 0.90, ease),
            offset_y: lerp(0.0, 8.0, ease),
            opacity: 1.0 - ease,
            finished_exit: u >= 1.0,
        }
    }

    pub fn resting() -> Self {
        Self {
            scale: 1.0,
            offset_y: 0.0,
            opacity: 1.0,
            finished_exit: false,
        }
    }
}

/// Smooths 5-bar `LevelMeter` values with an 80ms ease-out exponential response matching
/// SwiftUI `Theme.swift:130` (`.animation(.easeOut(duration: 0.08), value: level)`).
pub fn smooth_bars(current: &mut [f64; 5], target: &[f64; 5], dt_secs: f64) {
    let dt = dt_secs.clamp(0.001, 0.1);
    // Exponential smoothing with ~80ms settling window (fast attack, smooth release)
    let alpha_up = 1.0 - (-dt / 0.035).exp();
    let alpha_down = 1.0 - (-dt / 0.080).exp();
    for i in 0..5 {
        let tgt = target[i].clamp(0.0, 1.0);
        let a = if tgt >= current[i] {
            alpha_up
        } else {
            alpha_down
        };
        current[i] += (tgt - current[i]) * a;
    }
}

/// Smoothly interpolates capsule width toward target width (`~120ms` ease-out).
pub fn smooth_width(current: f64, target: f64, dt_secs: f64) -> f64 {
    if current <= 1.0 || (target - current).abs() < 0.5 {
        return target;
    }
    let dt = dt_secs.clamp(0.001, 0.1);
    let alpha = 1.0 - (-dt / 0.055).exp();
    current + (target - current) * alpha
}

/// Smoothly interpolates expanded dictation drawer height (`44..224pt`) and normalized progress
/// (`0.0..1.0`) with a crisp macOS spring-like ease-out (~85ms time constant).
pub fn smooth_height(current: f64, target: f64, dt_secs: f64) -> f64 {
    if current <= 1.0 || (target - current).abs() < 0.35 {
        return target;
    }
    let dt = dt_secs.clamp(0.001, 0.1);
    let alpha = 1.0 - (-dt / 0.068).exp();
    current + (target - current) * alpha
}

/// Smoothly interpolates a `0.0..1.0` expansion progress factor (`~90ms` ease-out).
pub fn smooth_progress(current: f64, target: f64, dt_secs: f64) -> f64 {
    if (target - current).abs() < 0.005 {
        return target;
    }
    let dt = dt_secs.clamp(0.001, 0.1);
    let alpha = 1.0 - (-dt / 0.075).exp();
    (current + (target - current) * alpha).clamp(0.0, 1.0)
}

/// Pulsing red recording dot opacity: `1.0 -> 0.45 -> 1.0` over `1.8s` cosine ease-in-out
/// matching SwiftUI `.easeInOut(duration: 0.9).repeatForever(autoreverses: true)`.
pub fn pulse_dot_opacity(elapsed_secs: f64) -> f64 {
    let phase = (elapsed_secs / 1.8) * 2.0 * PI;
    0.45 + 0.55 * 0.5 * (1.0 + phase.cos())
}
