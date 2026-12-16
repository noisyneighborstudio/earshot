//! CoreGraphics + AppKit drawing routines for Earshot's borderless floating HUD panels
//! (`SplashPill`, dictation `OverlayPanel`, `RecordingPill`, and `DockPreviewPanel`).

#![cfg(target_os = "macos")]

use crate::hud_anim::{pulse_dot_opacity, PillPresence, SplashFrame};
use crate::macos_ffi::imp::{
    cls, msg0, msg1, msg2, nsstring, sel, CGPoint, CGRect, CGSize, Id, Sel,
};
use crate::macos_hud::{HitRegion, HudOverlayState, HudPillState};
use crate::model::PillDock;
use std::f64::consts::PI;
use std::ptr;

extern "C" {
    fn objc_msgSend();
}

pub(crate) unsafe fn color_rgba(r: f64, g: f64, b: f64, a: f64) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(
        cls(c"NSColor"),
        sel(c"colorWithSRGBRed:green:blue:alpha:"),
        r,
        g,
        b,
        a,
    )
}

unsafe fn save_gfx() {
    let _: () = msg0(cls(c"NSGraphicsContext"), sel(c"saveGraphicsState"));
}

unsafe fn restore_gfx() {
    let _: () = msg0(cls(c"NSGraphicsContext"), sel(c"restoreGraphicsState"));
}

unsafe fn apply_shadow(r: f64, g: f64, b: f64, a: f64, blur: f64, offset_y: f64) {
    let sh: Id = msg0(msg0(cls(c"NSShadow"), sel(c"alloc")), sel(c"init"));
    let col = color_rgba(r, g, b, a);
    let _: () = msg1(sh, sel(c"setShadowColor:"), col);
    let _: () = msg1(sh, sel(c"setShadowBlurRadius:"), blur);
    // In flipped NSView coordinates, positive shadowOffset.height shifts visually downward in AppKit shadow space
    // (AppKit NSShadow offset is in base screen coords: negative height = downward!).
    let f_off: unsafe extern "C" fn(Id, Sel, CGSize) =
        std::mem::transmute(objc_msgSend as *const ());
    f_off(
        sh,
        sel(c"setShadowOffset:"),
        CGSize {
            width: 0.0,
            height: -offset_y,
        },
    );
    let _: () = msg0(sh, sel(c"set"));
}

unsafe fn rounded_rect_path(rect: CGRect, radius: f64) -> Id {
    let r = radius
        .min(rect.size.width * 0.5)
        .min(rect.size.height * 0.5)
        .max(0.0);
    let f: unsafe extern "C" fn(Id, Sel, CGRect, f64, f64) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(
        cls(c"NSBezierPath"),
        sel(c"bezierPathWithRoundedRect:xRadius:yRadius:"),
        rect,
        r,
        r,
    )
}

pub(crate) unsafe fn fill_rounded_rect(rect: CGRect, radius: f64, color: Id) {
    let path = rounded_rect_path(rect, radius);
    let _: () = msg0(color, sel(c"setFill"));
    let _: () = msg0(path, sel(c"fill"));
}

pub(crate) unsafe fn stroke_rounded_rect(rect: CGRect, radius: f64, line_width: f64, color: Id) {
    let inset = line_width * 0.5;
    let r = CGRect {
        origin: CGPoint {
            x: rect.origin.x + inset,
            y: rect.origin.y + inset,
        },
        size: CGSize {
            width: (rect.size.width - line_width).max(1.0),
            height: (rect.size.height - line_width).max(1.0),
        },
    };
    let path = rounded_rect_path(r, (radius - inset).max(0.0));
    let _: () = msg1(path, sel(c"setLineWidth:"), line_width);
    let _: () = msg0(color, sel(c"setStroke"));
    let _: () = msg0(path, sel(c"stroke"));
}

unsafe fn stroke_dashed_rounded_rect(rect: CGRect, radius: f64, line_width: f64, color: Id) {
    let inset = line_width * 0.5;
    let r = CGRect {
        origin: CGPoint {
            x: rect.origin.x + inset,
            y: rect.origin.y + inset,
        },
        size: CGSize {
            width: (rect.size.width - line_width).max(1.0),
            height: (rect.size.height - line_width).max(1.0),
        },
    };
    let path = rounded_rect_path(r, (radius - inset).max(0.0));
    let _: () = msg1(path, sel(c"setLineWidth:"), line_width);
    let pattern: [f64; 2] = [6.0, 4.0];
    let set_dash: unsafe extern "C" fn(Id, Sel, *const f64, isize, f64) =
        std::mem::transmute(objc_msgSend as *const ());
    set_dash(
        path,
        sel(c"setLineDash:count:phase:"),
        pattern.as_ptr(),
        2,
        0.0,
    );
    let _: () = msg0(color, sel(c"setStroke"));
    let _: () = msg0(path, sel(c"stroke"));
}

/// Strokes a capsule border with a horizontal cyan (#59c7fa) -> purple (#c78cff) gradient
/// matching `SplashPill.swift:61, 79`.
unsafe fn stroke_gradient_capsule(rect: CGRect, line_width: f64, alpha: f64) {
    if alpha <= 0.01 {
        return;
    }
    save_gfx();
    let outer = rounded_rect_path(rect, rect.size.height * 0.5);
    let inner_rect = CGRect {
        origin: CGPoint {
            x: rect.origin.x + line_width,
            y: rect.origin.y + line_width,
        },
        size: CGSize {
            width: (rect.size.width - line_width * 2.0).max(1.0),
            height: (rect.size.height - line_width * 2.0).max(1.0),
        },
    };
    let inner = rounded_rect_path(inner_rect, inner_rect.size.height * 0.5);
    let rev: Id = msg0(inner, sel(c"bezierPathByReversingPath"));
    let _: () = msg1(outer, sel(c"appendBezierPath:"), rev);
    // NSWindingRuleEvenOdd = 1
    let _: () = msg1(outer, sel(c"setWindingRule:"), 1usize);
    let _: () = msg0(outer, sel(c"addClip"));

    let c1 = color_rgba(0.35, 0.78, 0.98, alpha);
    let c2 = color_rgba(0.78, 0.55, 1.0, alpha);
    let grad: Id = msg2(
        msg0(cls(c"NSGradient"), sel(c"alloc")),
        sel(c"initWithStartingColor:endingColor:"),
        c1,
        c2,
    );
    if !grad.is_null() {
        let draw_g: unsafe extern "C" fn(Id, Sel, CGRect, f64) =
            std::mem::transmute(objc_msgSend as *const ());
        draw_g(grad, sel(c"drawInRect:angle:"), rect, 0.0);
    }
    restore_gfx();
}

unsafe fn make_font(size: f64, weight: f64, tabular: bool) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, f64, f64) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    if tabular {
        f(
            cls(c"NSFont"),
            sel(c"monospacedDigitSystemFontOfSize:weight:"),
            size,
            weight,
        )
    } else {
        f(
            cls(c"NSFont"),
            sel(c"systemFontOfSize:weight:"),
            size,
            weight,
        )
    }
}

unsafe fn text_attrs_mode(font: Id, color: Id, line_break_mode: Option<usize>) -> Id {
    let dict: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
    let _: () = msg2(dict, sel(c"setObject:forKey:"), font, nsstring("NSFont"));
    let _: () = msg2(dict, sel(c"setObject:forKey:"), color, nsstring("NSColor"));
    if let Some(mode) = line_break_mode {
        let pstyle: Id = msg0(
            msg0(cls(c"NSMutableParagraphStyle"), sel(c"alloc")),
            sel(c"init"),
        );
        let _: () = msg1(pstyle, sel(c"setLineBreakMode:"), mode);
        let _: () = msg2(
            dict,
            sel(c"setObject:forKey:"),
            pstyle,
            nsstring("NSParagraphStyle"),
        );
    }
    dict
}

pub(crate) struct OverlayLayoutResult {
    pub target_w: f64,
    pub target_h: f64,
    pub target_expand: f64,
    pub hits: Vec<HitRegion>,
}

unsafe fn text_attrs_wrapped(font: Id, color: Id, line_spacing: f64) -> Id {
    let dict: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
    let _: () = msg2(dict, sel(c"setObject:forKey:"), font, nsstring("NSFont"));
    let _: () = msg2(dict, sel(c"setObject:forKey:"), color, nsstring("NSColor"));
    let pstyle: Id = msg0(
        msg0(cls(c"NSMutableParagraphStyle"), sel(c"alloc")),
        sel(c"init"),
    );
    // NSLineBreakByWordWrapping = 0
    let _: () = msg1(pstyle, sel(c"setLineBreakMode:"), 0usize);
    let _: () = msg1(pstyle, sel(c"setLineSpacing:"), line_spacing);
    let _: () = msg2(
        dict,
        sel(c"setObject:forKey:"),
        pstyle,
        nsstring("NSParagraphStyle"),
    );
    dict
}

unsafe fn measure_wrapped_height(text: &str, max_width: f64, attrs: Id) -> f64 {
    let ns = nsstring(text);
    let f: unsafe extern "C" fn(Id, Sel, CGSize, usize, Id, Id) -> CGRect =
        std::mem::transmute(objc_msgSend as *const ());
    // NSStringDrawingUsesLineFragmentOrigin (1) | NSStringDrawingUsesFontLeading (2) = 3
    let r = f(
        ns,
        sel(c"boundingRectWithSize:options:attributes:context:"),
        CGSize {
            width: max_width.max(20.0),
            height: 2000.0,
        },
        3usize,
        attrs,
        ptr::null_mut(),
    );
    r.size.height.ceil()
}

unsafe fn draw_vertical_fade(rect: CGRect, top_color: Id, bottom_color: Id) {
    let grad: Id = msg2(
        msg0(cls(c"NSGradient"), sel(c"alloc")),
        sel(c"initWithStartingColor:endingColor:"),
        top_color,
        bottom_color,
    );
    if !grad.is_null() {
        save_gfx();
        let clip_path = rounded_rect_path(rect, 0.0);
        let _: () = msg0(clip_path, sel(c"addClip"));
        let draw_pts: unsafe extern "C" fn(Id, Sel, CGPoint, CGPoint, usize) =
            std::mem::transmute(objc_msgSend as *const ());
        draw_pts(
            grad,
            sel(c"drawFromPoint:toPoint:options:"),
            CGPoint {
                x: rect.origin.x,
                y: rect.origin.y,
            },
            CGPoint {
                x: rect.origin.x,
                y: rect.origin.y + rect.size.height,
            },
            0usize,
        );
        restore_gfx();
    }
}

unsafe fn text_attrs(font: Id, color: Id, truncate_tail: bool) -> Id {
    text_attrs_mode(font, color, truncate_tail.then_some(4usize))
}

unsafe fn measure_text(text: &str, attrs: Id) -> CGSize {
    let ns = nsstring(text);
    let f: unsafe extern "C" fn(Id, Sel, Id) -> CGSize =
        std::mem::transmute(objc_msgSend as *const ());
    f(ns, sel(c"sizeWithAttributes:"), attrs)
}

unsafe fn draw_text_in_rect(text: &str, rect: CGRect, attrs: Id) {
    let ns = nsstring(text);
    let f: unsafe extern "C" fn(Id, Sel, CGRect, Id) =
        std::mem::transmute(objc_msgSend as *const ());
    f(ns, sel(c"drawInRect:withAttributes:"), rect, attrs);
}

unsafe fn draw_sf_symbol(name: &str, rect: CGRect, pt_size: f64, weight: f64, color: Id) {
    let img: Id = msg2(
        cls(c"NSImage"),
        sel(c"imageWithSystemSymbolName:accessibilityDescription:"),
        nsstring(name),
        ptr::null_mut() as Id,
    );
    if img.is_null() {
        return;
    }
    let cfg_cls = cls(c"NSImageSymbolConfiguration");
    let mut styled = img;
    if !cfg_cls.is_null() {
        let f_size: unsafe extern "C" fn(Id, Sel, f64, f64) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let cfg_sz = f_size(
            cfg_cls,
            sel(c"configurationWithPointSize:weight:"),
            pt_size,
            weight,
        );
        let cfg_col: Id = msg1(cfg_cls, sel(c"configurationWithHierarchicalColor:"), color);
        let cfg: Id = if !cfg_sz.is_null() && !cfg_col.is_null() {
            msg1(
                cfg_sz,
                sel(c"configurationByApplyingConfiguration:"),
                cfg_col,
            )
        } else if !cfg_col.is_null() {
            cfg_col
        } else {
            cfg_sz
        };
        if !cfg.is_null() {
            let s: Id = msg1(img, sel(c"imageWithSymbolConfiguration:"), cfg);
            if !s.is_null() {
                styled = s;
            }
        }
    }
    let sz: CGSize = msg0(styled, sel(c"size"));
    let draw_w = sz.width.min(rect.size.width);
    let draw_h = sz.height.min(rect.size.height);
    let draw_rect = CGRect {
        origin: CGPoint {
            x: rect.origin.x + (rect.size.width - draw_w) * 0.5,
            y: rect.origin.y + (rect.size.height - draw_h) * 0.5,
        },
        size: CGSize {
            width: draw_w,
            height: draw_h,
        },
    };
    let f_draw: unsafe extern "C" fn(Id, Sel, CGRect) =
        std::mem::transmute(objc_msgSend as *const ());
    f_draw(styled, sel(c"drawInRect:"), draw_rect);
}

/// Draws a crisp 12-spoke rotating macOS small white activity spinner matching
/// `ProgressView().controlSize(.small).tint(.white)`.
unsafe fn draw_spinner(cx: f64, cy: f64, radius: f64, elapsed: f64, alpha: f64) {
    let active_spoke = ((elapsed * 12.0) as usize) % 12;
    for i in 0..12 {
        let age = (active_spoke + 12 - i) % 12;
        let spoke_alpha = (1.0 - (age as f64) / 12.0).clamp(0.18, 1.0) * alpha;
        let angle = (i as f64) * (2.0 * PI / 12.0) - PI * 0.5;
        let r0 = radius * 0.45;
        let r1 = radius;
        let p: Id = msg0(cls(c"NSBezierPath"), sel(c"bezierPath"));
        let move_to: unsafe extern "C" fn(Id, Sel, CGPoint) =
            std::mem::transmute(objc_msgSend as *const ());
        let line_to: unsafe extern "C" fn(Id, Sel, CGPoint) =
            std::mem::transmute(objc_msgSend as *const ());
        move_to(
            p,
            sel(c"moveToPoint:"),
            CGPoint {
                x: cx + angle.cos() * r0,
                y: cy + angle.sin() * r0,
            },
        );
        line_to(
            p,
            sel(c"lineToPoint:"),
            CGPoint {
                x: cx + angle.cos() * r1,
                y: cy + angle.sin() * r1,
            },
        );
        let _: () = msg1(p, sel(c"setLineWidth:"), 1.5_f64);
        // NSLineCapStyleRound = 1
        let _: () = msg1(p, sel(c"setLineCapStyle:"), 1usize);
        let col = color_rgba(1.0, 1.0, 1.0, spoke_alpha);
        let _: () = msg0(col, sel(c"setStroke"));
        let _: () = msg0(p, sel(c"stroke"));
    }
}

unsafe fn draw_level_meter(x: f64, mid_y: f64, bars: &[f64; 5], color: Id, scale: f64) {
    for (i, &v) in bars.iter().enumerate() {
        let h = (4.0 + 16.0 * v.clamp(0.0, 1.0)).clamp(4.0, 20.0) * scale;
        let w = 3.0 * scale;
        let rect = CGRect {
            origin: CGPoint {
                x: x + (i as f64) * 6.0 * scale,
                y: mid_y - h * 0.5,
            },
            size: CGSize {
                width: w,
                height: h,
            },
        };
        fill_rounded_rect(rect, w * 0.5, color);
    }
}

unsafe fn draw_drag_grip(x: f64, mid_y: f64, alpha: f64) {
    let grip = color_rgba(1.0, 1.0, 1.0, 0.35 * alpha);
    for row in 0..3 {
        for col in 0..2 {
            let r = CGRect {
                origin: CGPoint {
                    x: x + (col as f64) * 5.0,
                    y: mid_y - 6.25 + (row as f64) * 5.0,
                },
                size: CGSize {
                    width: 2.5,
                    height: 2.5,
                },
            };
            fill_rounded_rect(r, 1.25, grip);
        }
    }
}

/// Applies centered scale + vertical offset transform around `(cx, cy)` inside a graphics save/restore.
unsafe fn apply_centered_transform(cx: f64, cy: f64, scale: f64, offset_y: f64) {
    if (scale - 1.0).abs() < 0.001 && offset_y.abs() < 0.05 {
        return;
    }
    let xf: Id = msg0(cls(c"NSAffineTransform"), sel(c"transform"));
    let translate: unsafe extern "C" fn(Id, Sel, f64, f64) =
        std::mem::transmute(objc_msgSend as *const ());
    let scale_fn: unsafe extern "C" fn(Id, Sel, f64) =
        std::mem::transmute(objc_msgSend as *const ());
    translate(xf, sel(c"translateXBy:yBy:"), cx, cy + offset_y);
    scale_fn(xf, sel(c"scaleBy:"), scale);
    translate(xf, sel(c"translateXBy:yBy:"), -cx, -cy);
    let _: () = msg0(xf, sel(c"concat"));
}

/// Draws the animated `SplashPill` ("Earshot is on") matching `SplashPill.swift` frame-for-frame.
pub(crate) unsafe fn draw_splash(bounds: CGRect, t: f64) {
    let f = SplashFrame::evaluate(t);
    if f.opacity <= 0.005 {
        return;
    }
    let pill_h = 44.0_f64;
    let cx = bounds.size.width * 0.5;
    let pill_bottom = bounds.size.height - 22.0;
    let cy = pill_bottom - pill_h * 0.5;

    let font = make_font(14.0, 0.3, false);
    let measure_attrs = text_attrs(font, color_rgba(1.0, 1.0, 1.0, 1.0), false);
    let lbl_sz = measure_text("Earshot is on", measure_attrs);
    let full_w = (18.0 + 18.0 + 10.0 + lbl_sz.width + 18.0).max(166.0);
    let cur_w = (pill_h + (full_w - pill_h) * f.stretch).max(pill_h * 0.9);
    let x0 = cx - cur_w * 0.5;
    let y0 = cy - pill_h * 0.5;
    let cap_rect = CGRect {
        origin: CGPoint { x: x0, y: y0 },
        size: CGSize {
            width: cur_w,
            height: pill_h,
        },
    };

    save_gfx();
    apply_centered_transform(cx, cy, f.size, 0.0);

    // Dual shadow matching SplashPill.swift:84-85 (soft cyan glow + black elevation shadow)
    if f.glow > 0.02 {
        save_gfx();
        apply_shadow(0.35, 0.78, 0.98, 0.50 * f.glow * f.opacity, 6.0, 0.0);
        fill_rounded_rect(
            cap_rect,
            pill_h * 0.5,
            color_rgba(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 0.86 * f.opacity),
        );
        restore_gfx();
    }
    save_gfx();
    apply_shadow(0.0, 0.0, 0.0, 0.30 * f.opacity, 6.0, 3.0);
    fill_rounded_rect(
        cap_rect,
        pill_h * 0.5,
        color_rgba(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 0.86 * f.opacity),
    );
    restore_gfx();

    // Base white 14% stroke + animated cyan->purple gradient border driven by `glow`
    stroke_rounded_rect(
        cap_rect,
        pill_h * 0.5,
        1.0,
        color_rgba(1.0, 1.0, 1.0, 0.14 * f.opacity),
    );
    stroke_gradient_capsule(cap_rect, 1.5, f.glow * f.opacity);

    // Capsule-masked label + waveform glyph (SplashPill.swift:69-73, 91-101)
    if f.label > 0.01 {
        save_gfx();
        let clip_path = rounded_rect_path(cap_rect, pill_h * 0.5);
        let _: () = msg0(clip_path, sel(c"addClip"));

        let content_w = 18.0 + 10.0 + lbl_sz.width;
        let lx = cx - content_w * 0.5;
        let alpha = f.label * f.opacity;
        // Blend waveform color gently between cyan and purple as a variable-color shimmer
        let shimmer = 0.5 + 0.5 * (t * 5.0).sin();
        let sym_col = color_rgba(
            0.35 + (0.78 - 0.35) * shimmer,
            0.78 + (0.55 - 0.78) * shimmer,
            0.98 + (1.0 - 0.98) * shimmer,
            alpha,
        );
        draw_sf_symbol(
            "waveform",
            CGRect {
                origin: CGPoint { x: lx, y: cy - 9.0 },
                size: CGSize {
                    width: 18.0,
                    height: 18.0,
                },
            },
            15.0,
            0.3,
            sym_col,
        );
        let txt_attrs = text_attrs(font, color_rgba(1.0, 1.0, 1.0, alpha), false);
        // Subtle soft-focus glow halo while f.label < 1 (simulating blur dissolve 6pt -> 0pt)
        let blur_rem = (1.0 - f.label) * 6.0;
        if blur_rem > 0.25 {
            save_gfx();
            apply_shadow(1.0, 1.0, 1.0, 0.45 * alpha, blur_rem, 0.0);
            draw_text_in_rect(
                "Earshot is on",
                CGRect {
                    origin: CGPoint {
                        x: lx + 28.0,
                        y: cy - lbl_sz.height * 0.5,
                    },
                    size: CGSize {
                        width: lbl_sz.width + 4.0,
                        height: lbl_sz.height + 2.0,
                    },
                },
                txt_attrs,
            );
            restore_gfx();
        } else {
            draw_text_in_rect(
                "Earshot is on",
                CGRect {
                    origin: CGPoint {
                        x: lx + 28.0,
                        y: cy - lbl_sz.height * 0.5,
                    },
                    size: CGSize {
                        width: lbl_sz.width + 4.0,
                        height: lbl_sz.height + 2.0,
                    },
                },
                txt_attrs,
            );
        }
        restore_gfx();
    }

    restore_gfx();
}

/// Computes target capsule/drawer layout and draws the dictation / command / processing / notice
/// pill with smooth spring entrance/exit, smooth width/height lerp, upward-sliding multi-line
/// transcript drawer when dictation would truncate, 80ms smoothed bars, and crisp spinner.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_overlay_pill(
    bounds: CGRect,
    ov: &HudOverlayState,
    bars: &[f64; 5],
    presence: PillPresence,
    smoothed_width: f64,
    smoothed_height: f64,
    expand: f64,
    drawer_open: bool,
    spinner_t: f64,
    pressed_hit_idx: Option<usize>,
) -> OverlayLayoutResult {
    let mut hits = Vec::new();
    let alpha = presence.opacity.clamp(0.0, 1.0);
    if alpha <= 0.005 {
        return OverlayLayoutResult {
            target_w: smoothed_width,
            target_h: smoothed_height.max(44.0),
            target_expand: expand,
            hits,
        };
    }

    let bar_h = 44.0_f64;
    let cx = bounds.size.width * 0.5;
    let pill_bottom = bounds.size.height - 22.0;
    let bar_cy = pill_bottom - bar_h * 0.5;
    let bg = color_rgba(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 0.86 * alpha);
    let border = color_rgba(1.0, 1.0, 1.0, 0.14 * alpha);
    let white = color_rgba(1.0, 1.0, 1.0, alpha);
    let muted = color_rgba(1.0, 1.0, 1.0, 0.82 * alpha);
    let cyan = color_rgba(0.35, 0.78, 0.98, alpha);
    const UPDATE_ACTIONS: [(&str, &str); 2] =
        [("Later", "dismiss_update"), ("Review", "check_updates")];
    let purple = color_rgba(0.78, 0.55, 1.0, alpha);

    let hands_free = ov.phase == "handsFree";
    let listening = ov.phase == "listening" || hands_free;
    let font14 = make_font(14.0, 0.0, false);
    let font12_med = make_font(12.0, 0.23, false);
    let font11_sb = make_font(11.0, 0.3, false);
    let font11_med = make_font(11.0, 0.23, false);

    // Measure desired width, height, and overflow drawer expansion for current state
    let (target_w, target_h, target_expand): (f64, f64, f64) = if listening {
        let text_str = if !ov.partial.is_empty() {
            ov.partial.as_str()
        } else if hands_free {
            "Hands-free"
        } else {
            "Listening…"
        };
        let attrs = text_attrs_mode(font14, white, Some(3usize));
        let txt_sz = measure_text(text_str, attrs);
        let cmd_w = if ov.is_command { 76.0 } else { 0.0 };
        let lock_w = if hands_free { 22.0 } else { 0.0 };
        let right_reserve = if hands_free { 126.0 + 12.0 + 8.0 } else { 18.0 };
        let max_single_line_w =
            (480.0_f64 - 14.0 - 27.0 - 12.0 - cmd_w - lock_w - right_reserve).max(80.0);

        // A recognition correction can shorten a line. Keep the drawer open
        // until listening ends, even while the opening animation is in flight.
        if !ov.partial.is_empty() && (drawer_open || txt_sz.width > max_single_line_w) {
            let wrapped_attrs = text_attrs_wrapped(font14, white, 3.0);
            let wrapped_h = measure_wrapped_height(&ov.partial, 480.0 - 32.0, wrapped_attrs);
            let drawer_h = (wrapped_h + 24.0).clamp(52.0, 176.0);
            (480.0, bar_h + drawer_h, 1.0)
        } else {
            let text_w = txt_sz.width.min(max_single_line_w);
            let single_w =
                (14.0 + 27.0 + 12.0 + cmd_w + lock_w + text_w + right_reserve).clamp(136.0, 480.0);
            (single_w, bar_h, 0.0)
        }
    } else if ov.phase == "processing" {
        let label = if ov.asking_claude {
            "Asking Claude…"
        } else if ov.is_command {
            "Working…"
        } else {
            "Writing…"
        };
        let sz = measure_text(label, text_attrs(font14, muted, true));
        (
            (16.0 + 18.0 + 10.0 + sz.width + 18.0).clamp(130.0, 320.0),
            bar_h,
            0.0,
        )
    } else if !ov.notice_kind.is_empty() {
        let btn_attrs = text_attrs(font11_sb, white, false);
        let mut btns_w = 0.0;
        if ov.notice_kind == "update" {
            for (label, _) in UPDATE_ACTIONS {
                btns_w += measure_text(label, btn_attrs).width + 20.0 + 8.0;
            }
        }
        if !ov.offer_phrase.is_empty() {
            let lbl = format!("Remember “{}”", ov.offer_phrase);
            btns_w += measure_text(&lbl, btn_attrs).width + 20.0 + 8.0;
        }
        if ov.has_edit {
            btns_w += 44.0 + 8.0;
        }
        if ov.has_learned_undo {
            btns_w += 48.0 + 8.0;
        }
        for opt in &ov.options {
            btns_w += measure_text(opt, btn_attrs).width + 20.0 + 8.0;
        }
        if !ov.options.is_empty() {
            btns_w += 48.0 + 8.0;
        }
        let txt_sz = measure_text(&ov.notice_text, text_attrs(font14, white, true));
        let max_tw = (520.0_f64 - 16.0 - 22.0 - 10.0 - btns_w - 16.0).max(90.0);
        (
            (16.0 + 22.0 + 10.0 + txt_sz.width.min(max_tw) + btns_w + 16.0).clamp(150.0, 540.0),
            bar_h,
            0.0,
        )
    } else {
        return OverlayLayoutResult {
            target_w: smoothed_width,
            target_h: bar_h,
            target_expand: 0.0,
            hits,
        };
    };

    let w = if smoothed_width > 1.0 {
        smoothed_width
    } else {
        target_w
    };
    let cur_h = if smoothed_height > 1.0 {
        smoothed_height.max(bar_h)
    } else {
        target_h
    };
    let x0 = cx - w * 0.5;
    let y0 = pill_bottom - cur_h;
    let rect = CGRect {
        origin: CGPoint { x: x0, y: y0 },
        size: CGSize {
            width: w,
            height: cur_h,
        },
    };
    // Radius stays 22pt (exact capsule at 44pt height, seamless rounded glass card as it slides up)
    let corner_r = 22.0_f64;

    save_gfx();
    apply_centered_transform(cx, bar_cy, presence.scale, presence.offset_y);

    // Custom soft shadow matching OverlayPanel.swift:80 (.shadow(color: .black.opacity(0.25), radius: 15, y: 8))
    save_gfx();
    apply_shadow(0.0, 0.0, 0.0, 0.25 * alpha, 15.0, 8.0);
    fill_rounded_rect(rect, corner_r, bg);
    restore_gfx();
    stroke_rounded_rect(rect, corner_r, 1.0, border);

    // Clip interior cleanly while width & drawer height smoothly animate
    let clip_path = rounded_rect_path(rect, corner_r);
    let _: () = msg0(clip_path, sel(c"addClip"));

    // Animated upward-expanding transcript drawer above the 44pt control bar
    let drawer_vis = expand.clamp(0.0, 1.0);
    if (cur_h > bar_h + 1.0 || drawer_vis > 0.01) && !ov.partial.is_empty() {
        let bar_top = pill_bottom - bar_h;
        // Subtle hairline divider separating sliding transcript drawer from bottom control bar
        if drawer_vis > 0.02 {
            fill_rounded_rect(
                CGRect {
                    origin: CGPoint {
                        x: x0 + 14.0,
                        y: bar_top - 0.5,
                    },
                    size: CGSize {
                        width: (w - 28.0).max(1.0),
                        height: 1.0,
                    },
                },
                0.5,
                color_rgba(1.0, 1.0, 1.0, 0.11 * drawer_vis * alpha),
            );
        }

        let drawer_top = y0 + 12.0;
        let drawer_bottom = bar_top - 12.0;
        let avail_h = (drawer_bottom - drawer_top).max(0.0);
        let text_w = (w - 32.0).max(40.0);
        if avail_h > 4.0 && drawer_vis > 0.01 {
            let drawer_col = color_rgba(1.0, 1.0, 1.0, 0.96 * drawer_vis * alpha);
            let wrapped_attrs = text_attrs_wrapped(font14, drawer_col, 3.0);
            let wrapped_h = measure_wrapped_height(&ov.partial, text_w, wrapped_attrs);
            let scrolled = wrapped_h > avail_h + 1.0;
            let scroll_offset = if scrolled { wrapped_h - avail_h } else { 0.0 };
            let slide_lift = (1.0 - drawer_vis) * 8.0;

            save_gfx();
            let text_clip = rounded_rect_path(
                CGRect {
                    origin: CGPoint {
                        x: x0 + 16.0,
                        y: y0 + 6.0,
                    },
                    size: CGSize {
                        width: text_w,
                        height: (bar_top - (y0 + 6.0) - 6.0).max(0.0),
                    },
                },
                0.0,
            );
            let _: () = msg0(text_clip, sel(c"addClip"));
            draw_text_in_rect(
                &ov.partial,
                CGRect {
                    origin: CGPoint {
                        x: x0 + 16.0,
                        y: drawer_top - scroll_offset + slide_lift,
                    },
                    size: CGSize {
                        width: text_w,
                        height: wrapped_h + 10.0,
                    },
                },
                wrapped_attrs,
            );
            restore_gfx();

            // Gentle top-edge glass fade when long dictation scrolls inside the drawer
            if scrolled {
                draw_vertical_fade(
                    CGRect {
                        origin: CGPoint { x: x0, y: y0 },
                        size: CGSize {
                            width: w,
                            height: 26.0,
                        },
                    },
                    color_rgba(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 0.92 * alpha),
                    color_rgba(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 0.0),
                );
            }
        }
    }

    if listening {
        let mut cur_x = x0 + 14.0;
        draw_level_meter(
            cur_x,
            bar_cy,
            bars,
            if ov.is_command { purple } else { cyan },
            1.0,
        );
        cur_x += 27.0 + 12.0;

        if ov.is_command {
            let badge = CGRect {
                origin: CGPoint {
                    x: cur_x,
                    y: bar_cy - 11.0,
                },
                size: CGSize {
                    width: 66.0,
                    height: 22.0,
                },
            };
            fill_rounded_rect(badge, 11.0, color_rgba(0.78, 0.55, 1.0, 0.30 * alpha));
            let a = text_attrs(font11_sb, white, false);
            let s = measure_text("Command", a);
            draw_text_in_rect(
                "Command",
                CGRect {
                    origin: CGPoint {
                        x: cur_x + (66.0 - s.width) * 0.5,
                        y: bar_cy - s.height * 0.5,
                    },
                    size: CGSize {
                        width: s.width + 2.0,
                        height: s.height + 2.0,
                    },
                },
                a,
            );
            cur_x += 76.0;
        }
        if hands_free {
            draw_sf_symbol(
                "lock.fill",
                CGRect {
                    origin: CGPoint {
                        x: cur_x,
                        y: bar_cy - 7.0,
                    },
                    size: CGSize {
                        width: 14.0,
                        height: 14.0,
                    },
                },
                11.5,
                0.3,
                white,
            );
            cur_x += 22.0;
        }

        let right_reserve = if hands_free { 126.0 + 12.0 + 8.0 } else { 18.0 };
        let avail_w = (x0 + w - cur_x - right_reserve).max(20.0);

        // Single-line caption cross-fades cleanly out as the transcript drawer slides open
        let single_alpha = (1.0 - drawer_vis * 1.45).clamp(0.0, 1.0) * alpha;
        if single_alpha > 0.01 {
            let text_str = if !ov.partial.is_empty() {
                ov.partial.as_str()
            } else if hands_free {
                "Hands-free"
            } else {
                "Listening…"
            };
            let text_col = if ov.partial.is_empty() || hands_free {
                color_rgba(1.0, 1.0, 1.0, 0.82 * single_alpha)
            } else {
                color_rgba(1.0, 1.0, 1.0, single_alpha)
            };
            // NSLineBreakByTruncatingHead = 3 while transitioning
            let attrs = text_attrs_mode(font14, text_col, Some(3usize));
            let txt_sz = measure_text(text_str, attrs);
            draw_text_in_rect(
                text_str,
                CGRect {
                    origin: CGPoint {
                        x: cur_x,
                        y: bar_cy - txt_sz.height * 0.5,
                    },
                    size: CGSize {
                        width: avail_w + 2.0,
                        height: txt_sz.height + 2.0,
                    },
                },
                attrs,
            );
        }

        // Compact live status / word-count caption fades into the bottom control bar once expanded
        let status_alpha = ((drawer_vis - 0.25) / 0.75).clamp(0.0, 1.0) * alpha;
        if status_alpha > 0.01 {
            let words = ov.partial.split_whitespace().count();
            let unit = if words == 1 { "word" } else { "words" };
            let status_lbl = if ov.is_command {
                if hands_free {
                    format!("Hands-free · {words} {unit}")
                } else {
                    format!("{words} {unit}")
                }
            } else if hands_free {
                format!("Hands-free · {words} {unit}")
            } else {
                format!("Dictating · {words} {unit}")
            };
            let status_attrs = text_attrs(
                font12_med,
                color_rgba(1.0, 1.0, 1.0, 0.56 * status_alpha),
                true,
            );
            let s_sz = measure_text(&status_lbl, status_attrs);
            draw_text_in_rect(
                &status_lbl,
                CGRect {
                    origin: CGPoint {
                        x: cur_x,
                        y: bar_cy - s_sz.height * 0.5,
                    },
                    size: CGSize {
                        width: avail_w + 2.0,
                        height: s_sz.height + 2.0,
                    },
                },
                status_attrs,
            );
        }

        if hands_free {
            let finish_w = 126.0;
            let key_label = if ov.hotkey_short.is_empty() {
                "fn"
            } else {
                &ov.hotkey_short
            };
            let fx = x0 + w - 8.0 - finish_w;
            let pill_f = CGRect {
                origin: CGPoint {
                    x: fx,
                    y: bar_cy - 14.0,
                },
                size: CGSize {
                    width: finish_w,
                    height: 28.0,
                },
            };
            fill_rounded_rect(pill_f, 14.0, border);
            let a_med = text_attrs(font11_med, white, false);
            let a_sb = text_attrs(font11_sb, white, false);
            let s1 = measure_text("Press", a_med);
            let sk = measure_text(key_label, a_sb);
            let s2 = measure_text("to finish", a_med);
            let key_box_w = (sk.width + 10.0).max(20.0);
            let total_in = s1.width + 5.0 + key_box_w + 5.0 + s2.width;
            let mut tx = fx + (finish_w - total_in) * 0.5;
            draw_text_in_rect(
                "Press",
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: bar_cy - s1.height * 0.5,
                    },
                    size: CGSize {
                        width: s1.width + 2.0,
                        height: s1.height + 2.0,
                    },
                },
                a_med,
            );
            tx += s1.width + 5.0;
            fill_rounded_rect(
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: bar_cy - 9.0,
                    },
                    size: CGSize {
                        width: key_box_w,
                        height: 18.0,
                    },
                },
                4.0,
                color_rgba(1.0, 1.0, 1.0, 0.20 * alpha),
            );
            draw_text_in_rect(
                key_label,
                CGRect {
                    origin: CGPoint {
                        x: tx + (key_box_w - sk.width) * 0.5,
                        y: bar_cy - sk.height * 0.5,
                    },
                    size: CGSize {
                        width: sk.width + 2.0,
                        height: sk.height + 2.0,
                    },
                },
                a_sb,
            );
            tx += key_box_w + 5.0;
            draw_text_in_rect(
                "to finish",
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: bar_cy - s2.height * 0.5,
                    },
                    size: CGSize {
                        width: s2.width + 2.0,
                        height: s2.height + 2.0,
                    },
                },
                a_med,
            );
        }
    } else if ov.phase == "processing" {
        let label = if ov.asking_claude {
            "Asking Claude…"
        } else if ov.is_command {
            "Working…"
        } else {
            "Writing…"
        };
        draw_spinner(x0 + 24.0, bar_cy, 6.5, spinner_t, alpha);
        let attrs = text_attrs(font14, muted, true);
        let sz = measure_text(label, attrs);
        draw_text_in_rect(
            label,
            CGRect {
                origin: CGPoint {
                    x: x0 + 40.0,
                    y: bar_cy - sz.height * 0.5,
                },
                size: CGSize {
                    width: (w - 56.0).max(20.0),
                    height: sz.height + 2.0,
                },
            },
            attrs,
        );
    } else if !ov.notice_kind.is_empty() {
        let (sym, tint) = match ov.notice_kind.as_str() {
            "clipboard" => ("doc.on.clipboard", color_rgba(1.0, 0.58, 0.0, alpha)),
            "error" => ("exclamationmark.circle", color_rgba(1.0, 0.41, 0.38, alpha)),
            "question" => ("questionmark.circle.fill", purple),
            "update" => ("arrow.down.circle.fill", cyan),
            _ => ("checkmark.circle.fill", purple),
        };
        let attrs = text_attrs(font14, white, true);
        let btn_attrs = text_attrs(font11_sb, white, false);
        let mut btns: Vec<(String, String, String, f64)> = Vec::new();
        if ov.notice_kind == "update" {
            for (label, op) in UPDATE_ACTIONS {
                let bw = measure_text(label, btn_attrs).width + 20.0;
                btns.push((label.into(), op.into(), String::new(), bw));
            }
        }
        if !ov.offer_phrase.is_empty() {
            let lbl = format!("Remember “{}”", ov.offer_phrase);
            let bw = measure_text(&lbl, btn_attrs).width + 20.0;
            btns.push((lbl, "overlay_remember".into(), String::new(), bw));
        }
        if ov.has_edit {
            btns.push(("Edit".into(), "overlay_edit".into(), String::new(), 44.0));
        }
        if ov.has_learned_undo {
            btns.push((
                "Undo".into(),
                "overlay_undo_learned".into(),
                String::new(),
                48.0,
            ));
        }
        for (idx, opt) in ov.options.iter().enumerate() {
            let bw = measure_text(opt, btn_attrs).width + 20.0;
            btns.push((opt.clone(), "overlay_choose".into(), idx.to_string(), bw));
        }
        if !ov.options.is_empty() {
            btns.push((
                "None".into(),
                "overlay_dismiss_question".into(),
                String::new(),
                48.0,
            ));
        }
        let btns_w: f64 = btns.iter().map(|b| b.3 + 8.0).sum();
        let txt_sz = measure_text(&ov.notice_text, attrs);
        let avail_tw = (w - 42.0 - btns_w - 16.0).max(40.0);
        let tw = txt_sz.width.min(avail_tw);
        draw_sf_symbol(
            sym,
            CGRect {
                origin: CGPoint {
                    x: x0 + 15.0,
                    y: bar_cy - 8.5,
                },
                size: CGSize {
                    width: 17.0,
                    height: 17.0,
                },
            },
            15.0,
            0.3,
            tint,
        );
        let mut cur_x = x0 + 42.0;
        draw_text_in_rect(
            &ov.notice_text,
            CGRect {
                origin: CGPoint {
                    x: cur_x,
                    y: bar_cy - txt_sz.height * 0.5,
                },
                size: CGSize {
                    width: tw + 4.0,
                    height: txt_sz.height + 2.0,
                },
            },
            attrs,
        );
        cur_x += tw + 10.0;
        for (idx, (lbl, op, arg, bw)) in btns.into_iter().enumerate() {
            let brect = CGRect {
                origin: CGPoint {
                    x: cur_x,
                    y: bar_cy - 13.0,
                },
                size: CGSize {
                    width: bw,
                    height: 26.0,
                },
            };
            let pressed = pressed_hit_idx == Some(idx);
            let (fill, btn_attrs) = if op == "check_updates" {
                let fill = if pressed {
                    color_rgba(0.27, 0.65, 0.85, alpha)
                } else {
                    cyan
                };
                (
                    fill,
                    text_attrs(font11_sb, color_rgba(0.08, 0.1, 0.12, alpha), false),
                )
            } else {
                let opacity = if pressed { 0.28 } else { 0.16 };
                (color_rgba(1.0, 1.0, 1.0, opacity * alpha), btn_attrs)
            };
            fill_rounded_rect(brect, 13.0, fill);
            let s = measure_text(&lbl, btn_attrs);
            draw_text_in_rect(
                &lbl,
                CGRect {
                    origin: CGPoint {
                        x: cur_x + (bw - s.width) * 0.5,
                        y: bar_cy - s.height * 0.5,
                    },
                    size: CGSize {
                        width: s.width + 2.0,
                        height: s.height + 2.0,
                    },
                },
                btn_attrs,
            );
            hits.push(HitRegion {
                rect: brect,
                op,
                arg,
            });
            cur_x += bw + 8.0;
        }
    }

    restore_gfx();
    OverlayLayoutResult {
        target_w,
        target_h,
        target_expand,
        hits,
    }
}

/// Draws the floating `RecordingPill` (horizontal `460×48` or vertical `240×108`) inside its
/// shadow-padded panel canvas with cosine pulsing dot, smoothed red level meter, and spinner.
pub(crate) unsafe fn draw_recording_pill(
    bounds: CGRect,
    pill: &HudPillState,
    bars: &[f64; 5],
    presence: PillPresence,
    pulse_t: f64,
) -> Vec<HitRegion> {
    let mut hits = Vec::new();
    let alpha = presence.opacity.clamp(0.0, 1.0);
    if alpha <= 0.005 {
        return hits;
    }

    let is_horiz = pill.dock == PillDock::Top || pill.dock == PillDock::Bottom;
    let body_w = if is_horiz { 460.0 } else { 240.0 };
    let body_h = if is_horiz { 48.0 } else { 108.0 };
    let cx = bounds.size.width * 0.5;
    let cy = bounds.size.height * 0.5;
    let bx = cx - body_w * 0.5;
    let by = cy - body_h * 0.5;
    let body = CGRect {
        origin: CGPoint { x: bx, y: by },
        size: CGSize {
            width: body_w,
            height: body_h,
        },
    };
    let radius = if is_horiz { body_h * 0.5 } else { 20.0 };

    let bg = color_rgba(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 0.88 * alpha);
    let border = color_rgba(1.0, 1.0, 1.0, 0.14 * alpha);
    let white = color_rgba(1.0, 1.0, 1.0, alpha);
    let sub = color_rgba(1.0, 1.0, 1.0, 0.70 * alpha);
    let red = color_rgba(1.0, 0.23, 0.19, alpha);
    let green = color_rgba(0.20, 0.78, 0.35, alpha);
    let font13_sb = make_font(13.0, 0.3, false);
    let font12_sb = make_font(12.0, 0.3, false);
    let font12_reg = make_font(12.0, 0.0, false);
    let font11_tab = make_font(11.0, 0.0, true);

    let is_call = pill.mode == "callPrompt";
    let is_sum = pill.mode == "summarizing";
    let subtitle = if is_call {
        if is_horiz {
            "Record and summarize it? Let others know you're transcribing.".to_string()
        } else {
            "Record and summarize it?".to_string()
        }
    } else if is_sum {
        "Writing notes…".to_string()
    } else if !pill.elapsed.is_empty() && !pill.detail.is_empty() {
        format!("{} · {}", pill.elapsed, pill.detail)
    } else if !pill.elapsed.is_empty() {
        pill.elapsed.clone()
    } else {
        pill.detail.clone()
    };
    let title = if is_call {
        let plat = if pill.call_platform.is_empty() {
            "Zoom"
        } else {
            &pill.call_platform
        };
        format!("{plat} call detected")
    } else if pill.title.is_empty() {
        "Recording".to_string()
    } else {
        pill.title.clone()
    };

    let title_attrs = text_attrs(font13_sb, white, true);
    let sub_attrs = text_attrs(font11_tab, sub, true);
    let btn_white = text_attrs(font12_sb, white, false);
    let btn_sub = text_attrs(font12_reg, sub, false);

    save_gfx();
    apply_centered_transform(cx, cy, presence.scale, presence.offset_y);

    // Shadow matching RecordingPill.swift:271 (.shadow(color: .black.opacity(0.25), radius: 14, y: 6))
    save_gfx();
    apply_shadow(0.0, 0.0, 0.0, 0.25 * alpha, 14.0, 6.0);
    fill_rounded_rect(body, radius, bg);
    restore_gfx();
    stroke_rounded_rect(body, radius, 1.0, border);

    if is_horiz {
        draw_drag_grip(bx + 14.0, cy, alpha);
        if is_call {
            draw_sf_symbol(
                "phone.fill",
                CGRect {
                    origin: CGPoint {
                        x: bx + 30.0,
                        y: cy - 8.0,
                    },
                    size: CGSize {
                        width: 16.0,
                        height: 16.0,
                    },
                },
                14.0,
                0.23,
                green,
            );
            let rec_rect = CGRect {
                origin: CGPoint {
                    x: bx + body_w - 10.0 - 82.0,
                    y: cy - 14.0,
                },
                size: CGSize {
                    width: 82.0,
                    height: 28.0,
                },
            };
            let not_rect = CGRect {
                origin: CGPoint {
                    x: rec_rect.origin.x - 68.0,
                    y: cy - 14.0,
                },
                size: CGSize {
                    width: 64.0,
                    height: 28.0,
                },
            };
            let tx = bx + 54.0;
            let tw = (not_rect.origin.x - tx - 8.0).max(60.0);
            draw_text_in_rect(
                &title,
                CGRect {
                    origin: CGPoint { x: tx, y: by + 8.0 },
                    size: CGSize {
                        width: tw,
                        height: 17.0,
                    },
                },
                title_attrs,
            );
            draw_text_in_rect(
                &subtitle,
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: by + 25.0,
                    },
                    size: CGSize {
                        width: tw,
                        height: 15.0,
                    },
                },
                sub_attrs,
            );

            let s_not = measure_text("Not Now", btn_sub);
            draw_text_in_rect(
                "Not Now",
                CGRect {
                    origin: CGPoint {
                        x: not_rect.origin.x + (not_rect.size.width - s_not.width) * 0.5,
                        y: cy - s_not.height * 0.5,
                    },
                    size: CGSize {
                        width: s_not.width + 2.0,
                        height: s_not.height + 2.0,
                    },
                },
                btn_sub,
            );
            hits.push(HitRegion {
                rect: not_rect,
                op: "dismiss_call_prompt".into(),
                arg: String::new(),
            });

            fill_rounded_rect(rec_rect, 14.0, red);
            draw_sf_symbol(
                "record.circle",
                CGRect {
                    origin: CGPoint {
                        x: rec_rect.origin.x + 12.0,
                        y: cy - 6.5,
                    },
                    size: CGSize {
                        width: 13.0,
                        height: 13.0,
                    },
                },
                12.0,
                0.3,
                white,
            );
            let s_rec = measure_text("Record", btn_white);
            draw_text_in_rect(
                "Record",
                CGRect {
                    origin: CGPoint {
                        x: rec_rect.origin.x + 30.0,
                        y: cy - s_rec.height * 0.5,
                    },
                    size: CGSize {
                        width: s_rec.width + 2.0,
                        height: s_rec.height + 2.0,
                    },
                },
                btn_white,
            );
            hits.push(HitRegion {
                rect: rec_rect,
                op: "record_start".into(),
                arg: String::new(),
            });
        } else {
            let ind_x = bx + 30.0;
            if is_sum {
                draw_spinner(ind_x + 7.0, cy, 6.5, pulse_t, alpha);
            } else if pill.is_note {
                draw_level_meter(ind_x, cy, bars, red, 1.0);
            } else {
                let p_alpha = pulse_dot_opacity(pulse_t) * alpha;
                fill_rounded_rect(
                    CGRect {
                        origin: CGPoint {
                            x: ind_x + 2.0,
                            y: cy - 5.0,
                        },
                        size: CGSize {
                            width: 10.0,
                            height: 10.0,
                        },
                    },
                    5.0,
                    color_rgba(1.0, 0.23, 0.19, p_alpha),
                );
            }
            let stop_w = if is_sum { 0.0 } else { 70.0 };
            let tx = if pill.is_note && !is_sum {
                bx + 66.0
            } else {
                bx + 50.0
            };
            let tw = (bx + body_w - tx - stop_w - 20.0).max(80.0);
            draw_text_in_rect(
                &title,
                CGRect {
                    origin: CGPoint { x: tx, y: by + 8.0 },
                    size: CGSize {
                        width: tw,
                        height: 17.0,
                    },
                },
                title_attrs,
            );
            draw_text_in_rect(
                &subtitle,
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: by + 25.0,
                    },
                    size: CGSize {
                        width: tw,
                        height: 15.0,
                    },
                },
                sub_attrs,
            );

            if !is_sum {
                let stop_rect = CGRect {
                    origin: CGPoint {
                        x: bx + body_w - 10.0 - 70.0,
                        y: cy - 14.0,
                    },
                    size: CGSize {
                        width: 70.0,
                        height: 28.0,
                    },
                };
                fill_rounded_rect(stop_rect, 14.0, red);
                fill_rounded_rect(
                    CGRect {
                        origin: CGPoint {
                            x: stop_rect.origin.x + 14.0,
                            y: cy - 4.5,
                        },
                        size: CGSize {
                            width: 9.0,
                            height: 9.0,
                        },
                    },
                    1.5,
                    white,
                );
                let s_st = measure_text("Stop", btn_white);
                draw_text_in_rect(
                    "Stop",
                    CGRect {
                        origin: CGPoint {
                            x: stop_rect.origin.x + 28.0,
                            y: cy - s_st.height * 0.5,
                        },
                        size: CGSize {
                            width: s_st.width + 2.0,
                            height: s_st.height + 2.0,
                        },
                    },
                    btn_white,
                );
                hits.push(HitRegion {
                    rect: stop_rect,
                    op: "record_stop".into(),
                    arg: String::new(),
                });
            }
        }
    } else {
        draw_drag_grip(bx + body_w - 22.0, by + 32.0, alpha);
        if is_call {
            draw_sf_symbol(
                "phone.fill",
                CGRect {
                    origin: CGPoint {
                        x: bx + 14.0,
                        y: by + 24.0,
                    },
                    size: CGSize {
                        width: 16.0,
                        height: 16.0,
                    },
                },
                14.0,
                0.23,
                green,
            );
            draw_text_in_rect(
                &title,
                CGRect {
                    origin: CGPoint {
                        x: bx + 38.0,
                        y: by + 15.0,
                    },
                    size: CGSize {
                        width: body_w - 66.0,
                        height: 17.0,
                    },
                },
                title_attrs,
            );
            draw_text_in_rect(
                &subtitle,
                CGRect {
                    origin: CGPoint {
                        x: bx + 38.0,
                        y: by + 33.0,
                    },
                    size: CGSize {
                        width: body_w - 66.0,
                        height: 15.0,
                    },
                },
                sub_attrs,
            );

            let bw = (body_w - 28.0 - 10.0) * 0.5;
            let not_rect = CGRect {
                origin: CGPoint {
                    x: bx + 14.0,
                    y: by + 66.0,
                },
                size: CGSize {
                    width: bw,
                    height: 28.0,
                },
            };
            let rec_rect = CGRect {
                origin: CGPoint {
                    x: bx + 24.0 + bw,
                    y: by + 66.0,
                },
                size: CGSize {
                    width: bw,
                    height: 28.0,
                },
            };
            fill_rounded_rect(not_rect, 14.0, color_rgba(1.0, 1.0, 1.0, 0.10 * alpha));
            let s_not = measure_text("Not Now", btn_sub);
            draw_text_in_rect(
                "Not Now",
                CGRect {
                    origin: CGPoint {
                        x: not_rect.origin.x + (bw - s_not.width) * 0.5,
                        y: by + 80.0 - s_not.height * 0.5,
                    },
                    size: CGSize {
                        width: s_not.width + 2.0,
                        height: s_not.height + 2.0,
                    },
                },
                btn_sub,
            );
            hits.push(HitRegion {
                rect: not_rect,
                op: "dismiss_call_prompt".into(),
                arg: String::new(),
            });

            fill_rounded_rect(rec_rect, 14.0, red);
            let s_rec = measure_text("Record", btn_white);
            draw_text_in_rect(
                "Record",
                CGRect {
                    origin: CGPoint {
                        x: rec_rect.origin.x + (bw - s_rec.width) * 0.5,
                        y: by + 80.0 - s_rec.height * 0.5,
                    },
                    size: CGSize {
                        width: s_rec.width + 2.0,
                        height: s_rec.height + 2.0,
                    },
                },
                btn_white,
            );
            hits.push(HitRegion {
                rect: rec_rect,
                op: "record_start".into(),
                arg: String::new(),
            });
        } else {
            if is_sum {
                draw_spinner(bx + 21.0, by + 32.0, 6.5, pulse_t, alpha);
            } else if pill.is_note {
                draw_level_meter(bx + 14.0, by + 32.0, bars, red, 0.85);
            } else {
                let p_alpha = pulse_dot_opacity(pulse_t) * alpha;
                fill_rounded_rect(
                    CGRect {
                        origin: CGPoint {
                            x: bx + 16.0,
                            y: by + 27.0,
                        },
                        size: CGSize {
                            width: 10.0,
                            height: 10.0,
                        },
                    },
                    5.0,
                    color_rgba(1.0, 0.23, 0.19, p_alpha),
                );
            }
            let tx = if pill.is_note && !is_sum {
                bx + 46.0
            } else {
                bx + 34.0
            };
            draw_text_in_rect(
                &title,
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: by + 15.0,
                    },
                    size: CGSize {
                        width: (bx + body_w - tx - 28.0).max(60.0),
                        height: 17.0,
                    },
                },
                title_attrs,
            );
            draw_text_in_rect(
                &subtitle,
                CGRect {
                    origin: CGPoint {
                        x: tx,
                        y: by + 33.0,
                    },
                    size: CGSize {
                        width: (bx + body_w - tx - 28.0).max(60.0),
                        height: 15.0,
                    },
                },
                sub_attrs,
            );
            if !is_sum {
                let stop_rect = CGRect {
                    origin: CGPoint {
                        x: bx + 14.0,
                        y: by + 66.0,
                    },
                    size: CGSize {
                        width: body_w - 28.0,
                        height: 28.0,
                    },
                };
                fill_rounded_rect(stop_rect, 14.0, red);
                let s_st = measure_text("Stop", btn_white);
                let content_w = 9.0 + 6.0 + s_st.width;
                let sx = stop_rect.origin.x + (stop_rect.size.width - content_w) * 0.5;
                fill_rounded_rect(
                    CGRect {
                        origin: CGPoint {
                            x: sx,
                            y: by + 75.5,
                        },
                        size: CGSize {
                            width: 9.0,
                            height: 9.0,
                        },
                    },
                    1.5,
                    white,
                );
                draw_text_in_rect(
                    "Stop",
                    CGRect {
                        origin: CGPoint {
                            x: sx + 15.0,
                            y: by + 80.0 - s_st.height * 0.5,
                        },
                        size: CGSize {
                            width: s_st.width + 2.0,
                            height: s_st.height + 2.0,
                        },
                    },
                    btn_white,
                );
                hits.push(HitRegion {
                    rect: stop_rect,
                    op: "record_stop".into(),
                    arg: String::new(),
                });
            }
        }
    }

    // Buttons take precedence over the body in both dock orientations.
    hits.extend(pill.body_hit(body));
    restore_gfx();
    hits
}

/// Draws the translucent dashed drop-zone preview ghost matching `DockPreviewView` in `RecordingPill.swift:211-252`.
pub(crate) unsafe fn draw_dock_preview(bounds: CGRect, dock: PillDock) {
    let is_horiz = dock == PillDock::Top || dock == PillDock::Bottom;
    let body_w = if is_horiz { 460.0 } else { 240.0 };
    let body_h = if is_horiz { 48.0 } else { 108.0 };
    let cx = bounds.size.width * 0.5;
    let cy = bounds.size.height * 0.5;
    let body = CGRect {
        origin: CGPoint {
            x: cx - body_w * 0.5,
            y: cy - body_h * 0.5,
        },
        size: CGSize {
            width: body_w,
            height: body_h,
        },
    };
    let radius = if is_horiz { body_h * 0.5 } else { 20.0 };

    save_gfx();
    apply_shadow(0.0, 0.0, 0.0, 0.18, 10.0, 4.0);
    fill_rounded_rect(body, radius, color_rgba(1.0, 1.0, 1.0, 0.12));
    restore_gfx();
    stroke_dashed_rounded_rect(body, radius, 1.5, color_rgba(1.0, 1.0, 1.0, 0.55));

    let (label, sym) = match dock {
        PillDock::Top => ("Dock Top", "rectangle.topthird.inset.filled"),
        PillDock::Bottom => ("Dock Bottom", "rectangle.bottomthird.inset.filled"),
        PillDock::Left => ("Dock Left", "rectangle.leadingthird.inset.filled"),
        PillDock::Right => ("Dock Right", "rectangle.trailingthird.inset.filled"),
    };
    let white90 = color_rgba(1.0, 1.0, 1.0, 0.90);
    let attrs = text_attrs(make_font(12.0, 0.3, false), white90, false);
    let sz = measure_text(label, attrs);
    let total_w = 16.0 + 6.0 + sz.width;
    let sx = cx - total_w * 0.5;
    draw_sf_symbol(
        sym,
        CGRect {
            origin: CGPoint { x: sx, y: cy - 8.0 },
            size: CGSize {
                width: 16.0,
                height: 16.0,
            },
        },
        13.0,
        0.3,
        white90,
    );
    draw_text_in_rect(
        label,
        CGRect {
            origin: CGPoint {
                x: sx + 22.0,
                y: cy - sz.height * 0.5,
            },
            size: CGSize {
                width: sz.width + 2.0,
                height: sz.height + 2.0,
            },
        },
        attrs,
    );
}
