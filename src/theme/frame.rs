//! The decorated window frame of the Aero look (C# `HexFrameDecoration` and the caption looks of
//! `HexFrame`): the glass or `frame_basic` backing painted below the title bar and the workbench,
//! and the two [`CaptionLook`]s a [`TitleBar`](horizon_ui::panels::TitleBar) takes over it.

use glam::{Vec2, vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_ui::panels::CaptionLook;
use horizon_ui::skin::{SurfaceState, paint_style};
use horizon_ui::{Paint, Widget};

/// How tall the caption rail is (C# `HexFrameDecoration.Rail`).
pub const FRAME_RAIL: f32 = 30.0;
/// The border of the frame left showing round the client while the window is restored (C#
/// `HexFrameDecoration.Reveal`).
pub const FRAME_REVEAL: f32 = 8.0;
/// How tall the command strip under the caption rail is (C# `HexFrame.DressCommandStrip`).
pub const COMMAND_STRIP_H: f32 = 26.0;
/// How far the command strip keeps its menu from its ends.
pub const COMMAND_STRIP_PAD: f32 = 4.0;

/// How round the restored frame's corners are.
const FRAME_RADIUS: f32 = 7.0;
/// How far a reflection leans: width gained per unit of height.
const SLOPE: f32 = 0.59;
/// How many soft slices a reflection band is cut into.
const BANDS: usize = 16;
/// Reflection bands: where along the frame (fraction of its width), how wide, how opaque, and how
/// far on from that place.
const REFLECTION_BANDS: [[f32; 4]; 3] = [
    [0.13, 86.0, 0.09, 0.0],
    [0.13, 22.0, 0.064, 67.0],
    [0.52, 58.0, 0.072, 0.0],
];

/// The caption look over glass: the C# `GlassCaption`, a soft halo round the title and the caption
/// glyphs so they read over whatever the glass shows.
#[must_use]
pub fn glass_caption() -> CaptionLook {
    CaptionLook {
        height: FRAME_RAIL,
        buttons: [27.0, 26.0, 46.0],
        button_height: 20.0,
        end_inset: 0.0,
        button_role: "caption_button".to_owned(),
        close_role: "caption_close".to_owned(),
        ink: Color::rgba(0.063, 0.094, 0.125, 1.0),
        halo: 8.0,
    }
}

/// The caption look over the opaque `frame_basic` surface: the C# `SolidCaption`, [`glass_caption`]
/// without the halo.
#[must_use]
pub fn solid_caption() -> CaptionLook {
    CaptionLook {
        halo: 0.0,
        ..glass_caption()
    }
}

/// The caption look for a frame, glass or solid.
#[must_use]
pub fn caption_look(glass: bool) -> CaptionLook {
    if glass { glass_caption() } else { solid_caption() }
}

/// What the frame is painted with; the shell sets it from the theme and the window's state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameLook {
    /// A see-through frame tinted with the Aero colour, over the plain `frame_basic` surface.
    pub glass: bool,
    /// The window is not the active one.
    pub inactive: bool,
    /// The window fills the screen: square corners, no border, no reflections on the sides.
    pub maximized: bool,
    /// The colour of the glass while the window is active (C# `ActiveTint`, alpha is its strength).
    pub active_tint: Color,
    /// The colour of the glass while the window is not (C# `InactiveTint`).
    pub inactive_tint: Color,
    /// How tall the caption rail is, in the UI's units ([`FRAME_RAIL`] at the default scale).
    pub rail: f32,
}

impl FrameLook {
    /// The Aero look for a swatch colour and its intensity (C# `HexBackdropLook.For`).
    #[must_use]
    pub fn aero(color: Color, intensity: u8, glass: bool, inactive: bool, maximized: bool) -> Self {
        let alpha = f32::from(intensity) * 0.0092;
        let frost = color.lerp(Color::rgb(0.84, 0.89, 0.93), 0.60);
        Self {
            glass,
            inactive,
            maximized,
            active_tint: Color::rgba(color.r, color.g, color.b, alpha),
            inactive_tint: Color::rgba(frost.r, frost.g, frost.b, alpha * 0.55),
            rail: FRAME_RAIL,
        }
    }
}

/// The frame's backing: a widget filling the window under everything else, never hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameDecoration {
    look: FrameLook,
}

impl FrameDecoration {
    #[must_use]
    pub fn new(look: FrameLook) -> Self {
        Self { look }
    }

    /// The look it is painted with.
    #[must_use]
    pub const fn look(&self) -> FrameLook {
        self.look
    }

    /// Paints with another look; says whether that changed anything.
    pub fn set_look(&mut self, look: FrameLook) -> bool {
        if self.look == look {
            return false;
        }
        self.look = look;
        true
    }

    fn paint_frame(&self, ctx: &mut Paint<'_>, frame: Rect) {
        let look = self.look;
        let radius = if look.maximized { 0.0 } else { FRAME_RADIUS };
        let opacity = 1.0 - if look.inactive { 0.6 } else { 0.0 };

        if look.glass {
            let tint = if look.inactive { look.inactive_tint } else { look.active_tint };
            ctx.canvas.rounded_rect(frame, radius, tint);
        } else {
            let state = if look.inactive { SurfaceState::Inactive } else { SurfaceState::Normal };
            if !paint_style(ctx, "frame_basic", state, frame, Color::WHITE, Some(radius), false) {
                let fill = ctx.theme.surface;
                ctx.canvas.rounded_rect(frame, radius, fill);
            }
        }

        // The strip the menu sits in, under the caption rail.
        let reveal = if look.maximized { 0.0 } else { FRAME_REVEAL };
        let strip = Rect::new(
            frame.x + reveal,
            frame.y + look.rail,
            (frame.width - reveal * 2.0).max(0.0),
            COMMAND_STRIP_H,
        );
        if !strip.is_empty() {
            let _ = paint_style(ctx, "command_strip", SurfaceState::Normal, strip, Color::WHITE, None, false);
        }

        let c = &mut *ctx.canvas;
        if look.glass {
            let rail = look.rail.min(frame.height);
            let top = Rect::new(frame.x, frame.y, frame.width, rail);
            c.clipped(frame, |c| {
                reflections(c, frame, top, opacity);
                if !look.maximized {
                    let bottom_h = reveal.min((frame.height - rail).max(0.0));
                    let bottom = Rect::new(frame.x, frame.bottom() - bottom_h, frame.width, bottom_h);
                    reflections(c, frame, bottom, opacity);
                    let side_w = reveal.min(frame.width * 0.5);
                    let side_h = (frame.height - rail - bottom_h).max(0.0);
                    let left = Rect::new(frame.x, frame.y + rail, side_w, side_h);
                    let right = Rect::new(frame.right() - side_w, frame.y + rail, side_w, side_h);
                    reflections_at_side(c, frame, left, opacity);
                    reflections_at_side(c, frame, right, opacity);
                }
            });
        }

        if !look.maximized {
            c.stroke_rect(frame, radius, 1.0, Color::rgba(0.15, 0.27, 0.39, 0.76));
            let inner = Rect::new(frame.x + 1.0, frame.y + 1.0, (frame.width - 2.0).max(0.0), (frame.height - 2.0).max(0.0));
            c.stroke_rect(inner, (radius - 1.0).max(0.0), 1.0, Color::rgba(1.0, 1.0, 1.0, 0.70));
        }
    }
}

impl Widget for FrameDecoration {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let frame = ctx.bounds;
        if frame.is_empty() {
            return;
        }
        self.paint_frame(ctx, frame);
    }
}

/// One slice of a reflection band: white, strongest at the middle of the band.
fn reflection_ink(part: usize, opacity: f32) -> Color {
    let strength = 1.0 - ((part as f32 + 0.5) / BANDS as f32 * 2.0 - 1.0).abs();
    Color::rgba(1.0, 1.0, 1.0, strength * strength * (3.0 - 2.0 * strength) * opacity)
}

/// A parallelogram: `area` sheared about its middle so its top edge leans right by `slope * height`.
fn slanted_rect(c: &mut Canvas, area: Rect, slope: f32, color: Color) {
    if color.a <= 0.0 || area.is_empty() {
        return;
    }
    let lean = slope * area.height * 0.5;
    c.fill_convex_polygon(
        &[
            vec2(area.x + lean, area.y),
            vec2(area.right() + lean, area.y),
            vec2(area.right() - lean, area.bottom()),
            vec2(area.x - lean, area.bottom()),
        ],
        color,
    );
}

/// The slanted light across a strip of the frame (the caption rail, the bottom border).
fn reflections(c: &mut Canvas, frame: Rect, strip: Rect, opacity: f32) {
    if strip.is_empty() {
        return;
    }
    let shift = -(strip.center().y - frame.y) * SLOPE;
    for [place, width, strength, offset] in REFLECTION_BANDS {
        let center = frame.x + frame.width * place + shift + offset;
        let start = center - width / 2.0;
        let step = width / BANDS as f32;
        for part in 0..BANDS {
            let left = start + step * part as f32;
            slanted_rect(
                c,
                Rect::new(left, strip.y, step, strip.height),
                SLOPE,
                reflection_ink(part, strength * opacity),
            );
        }
    }
}

/// The same bands across a narrow side border, sampled at its middle.
fn reflections_at_side(c: &mut Canvas, frame: Rect, edge: Rect, opacity: f32) {
    if edge.is_empty() {
        return;
    }
    for [place, width, strength, offset] in REFLECTION_BANDS {
        let center = frame.x + frame.width * place + offset;
        let step = width / (BANDS as f32 * SLOPE);
        // Down the frame the bands lean left, so the band's upper end is where it meets the edge's middle.
        let upper = frame.y - (edge.center().x - center + width / 2.0) / SLOPE;
        for part in 0..BANDS {
            let top = upper + part as f32 * step;
            let area = Rect::new(edge.x, top, edge.width, step);
            if let Some(area) = area.intersection(edge) {
                c.fill_rect(area, reflection_ink(part, strength * opacity));
            }
        }
    }
}
