//! Native vector icon primitives painted directly via `egui::Painter`.
//!
//! Avoids monochrome emoji font fallback outlines and renders crisp,
//! theme-colored, resolution-independent glyphs across 100%–200% DPI scaling.

use eframe::egui;
use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Stroke};

use crate::widgets::{apply_logical_accessibility_and_copy, MIN_TARGET_SIZE};

/// Semantic vector icons used across navigation tabs, cards, buttons, and modals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VectorIcon {
    Shield,
    Gamepad,
    Bolt,
    Broom,
    Globe,
    Palette,
    Trash,
    Package,
    Rocket,
    Wrench,
    Lock,
    Disk,
    Close,
    Warning,
    Check,
    Stop,
    Play,
    Refresh,
    Rollback,
    Download,
    Store,
    Printer,
    Clipboard,
    Info,
    Search,
    Folder,
    Clock,
    Cpu,
    Error,
    Diff,
    Chart,
    Document,
}

/// Paints a crisp monochrome vector icon centered within `rect` using `color`.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: VectorIcon, color: Color32) {
    let s = rect.width().min(rect.height()).max(8.0);
    let c = rect.center();
    let r = s * 0.5;
    let sw = (s * 0.115).clamp(1.25, 2.25);
    let stroke = Stroke::new(sw, color);

    // Helper: normalized coordinate in [-1.0, 1.0] mapped onto `rect`.
    let pt = |nx: f32, ny: f32| -> Pos2 { pos2(c.x + nx * r, c.y + ny * r) };

    match icon {
        VectorIcon::Close => {
            let d = 0.62;
            painter.line_segment([pt(-d, -d), pt(d, d)], stroke);
            painter.line_segment([pt(d, -d), pt(-d, d)], stroke);
        }
        VectorIcon::Shield => {
            let pts = vec![
                pt(0.0, -0.85),
                pt(0.75, -0.52),
                pt(0.70, 0.15),
                pt(0.0, 0.88),
                pt(-0.70, 0.15),
                pt(-0.75, -0.52),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.line_segment([pt(-0.26, 0.02), pt(-0.04, 0.26)], stroke);
            painter.line_segment([pt(-0.04, 0.26), pt(0.34, -0.22)], stroke);
        }
        VectorIcon::Gamepad => {
            let body = Rect::from_center_size(c, vec2(s * 0.90, s * 0.56));
            painter.rect_stroke(body, s * 0.22, stroke);
            // D-pad on left
            painter.line_segment([pt(-0.52, 0.0), pt(-0.18, 0.0)], stroke);
            painter.line_segment([pt(-0.35, -0.17), pt(-0.35, 0.17)], stroke);
            // Action buttons on right
            let dot_r = (s * 0.08).clamp(1.0, 2.0);
            painter.circle_filled(pt(0.28, -0.10), dot_r, color);
            painter.circle_filled(pt(0.46, 0.10), dot_r, color);
        }
        VectorIcon::Bolt => {
            let pts = vec![
                pt(0.14, -0.88),
                pt(-0.56, 0.08),
                pt(0.02, 0.08),
                pt(-0.14, 0.88),
                pt(0.56, -0.08),
                pt(-0.02, -0.08),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        VectorIcon::Broom => {
            // Handle
            painter.line_segment([pt(0.55, -0.78), pt(-0.08, 0.05)], stroke);
            // Bristle head
            let pts = vec![
                pt(-0.26, -0.08),
                pt(0.18, 0.22),
                pt(-0.32, 0.82),
                pt(-0.78, 0.50),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        VectorIcon::Globe => {
            let rad = r * 0.82;
            painter.circle_stroke(c, rad, stroke);
            painter.line_segment([pt(-0.82, 0.0), pt(0.82, 0.0)], stroke);
            painter.line_segment([pt(0.0, -0.82), pt(0.0, 0.82)], stroke);
            // Meridian arcs approximated with 3-point polylines
            painter.add(egui::Shape::line(
                vec![pt(0.0, -0.82), pt(-0.42, 0.0), pt(0.0, 0.82)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![pt(0.0, -0.82), pt(0.42, 0.0), pt(0.0, 0.82)],
                stroke,
            ));
        }
        VectorIcon::Palette => {
            painter.circle_stroke(c, r * 0.80, stroke);
            let dot_r = (s * 0.09).clamp(1.1, 2.2);
            painter.circle_filled(pt(-0.34, -0.22), dot_r, color);
            painter.circle_filled(pt(0.0, -0.40), dot_r, color);
            painter.circle_filled(pt(0.36, -0.18), dot_r, color);
            painter.circle_filled(pt(0.24, 0.26), dot_r, color);
        }
        VectorIcon::Trash => {
            // Lid
            painter.line_segment([pt(-0.68, -0.48), pt(0.68, -0.48)], stroke);
            painter.line_segment([pt(-0.26, -0.76), pt(0.26, -0.76)], stroke);
            painter.line_segment([pt(-0.26, -0.76), pt(-0.26, -0.48)], stroke);
            painter.line_segment([pt(0.26, -0.76), pt(0.26, -0.48)], stroke);
            // Bin body
            let bin = vec![
                pt(-0.54, -0.48),
                pt(0.54, -0.48),
                pt(0.44, 0.80),
                pt(-0.44, 0.80),
            ];
            painter.add(egui::Shape::closed_line(bin, stroke));
            painter.line_segment([pt(-0.18, -0.22), pt(-0.14, 0.54)], stroke);
            painter.line_segment([pt(0.18, -0.22), pt(0.14, 0.54)], stroke);
        }
        VectorIcon::Package => {
            let box_rect = Rect::from_min_max(pt(-0.72, -0.58), pt(0.72, 0.76));
            painter.rect_stroke(box_rect, s * 0.08, stroke);
            painter.line_segment([pt(-0.72, -0.14), pt(0.72, -0.14)], stroke);
            painter.line_segment([pt(0.0, -0.58), pt(0.0, -0.14)], stroke);
        }
        VectorIcon::Rocket => {
            // Nose & fuselage
            let body = vec![
                pt(0.0, -0.88),
                pt(0.42, -0.28),
                pt(0.38, 0.42),
                pt(-0.38, 0.42),
                pt(-0.42, -0.28),
            ];
            painter.add(egui::Shape::closed_line(body, stroke));
            // Fins
            painter.line_segment([pt(-0.38, 0.14), pt(-0.76, 0.58)], stroke);
            painter.line_segment([pt(-0.76, 0.58), pt(-0.38, 0.42)], stroke);
            painter.line_segment([pt(0.38, 0.14), pt(0.76, 0.58)], stroke);
            painter.line_segment([pt(0.76, 0.58), pt(0.38, 0.42)], stroke);
            // Exhaust flame
            painter.line_segment([pt(0.0, 0.52), pt(0.0, 0.88)], stroke);
            painter.circle_filled(pt(0.0, -0.18), (s * 0.09).clamp(1.1, 2.0), color);
        }
        VectorIcon::Wrench => {
            // Diagonal handle
            painter.line_segment([pt(-0.62, 0.62), pt(0.16, -0.16)], stroke);
            // Open jaw head at top-right
            painter.add(egui::Shape::line(
                vec![
                    pt(0.06, -0.68),
                    pt(0.42, -0.78),
                    pt(0.74, -0.46),
                    pt(0.64, -0.06),
                    pt(0.28, -0.16),
                    pt(0.40, -0.42),
                    pt(0.16, -0.40),
                ],
                stroke,
            ));
        }
        VectorIcon::Lock => {
            // Shackle
            painter.add(egui::Shape::line(
                vec![
                    pt(-0.40, -0.06),
                    pt(-0.40, -0.56),
                    pt(-0.18, -0.78),
                    pt(0.18, -0.78),
                    pt(0.40, -0.56),
                    pt(0.40, -0.06),
                ],
                stroke,
            ));
            // Body
            let body = Rect::from_min_max(pt(-0.66, -0.06), pt(0.66, 0.80));
            painter.rect_stroke(body, s * 0.10, stroke);
            painter.circle_filled(pt(0.0, 0.34), (s * 0.10).clamp(1.2, 2.2), color);
        }
        VectorIcon::Disk => {
            let outer = Rect::from_min_max(pt(-0.74, -0.74), pt(0.74, 0.74));
            painter.rect_stroke(outer, s * 0.10, stroke);
            let shutter = Rect::from_min_max(pt(-0.40, -0.74), pt(0.32, -0.18));
            painter.rect_stroke(shutter, 0.0, stroke);
            let label = Rect::from_min_max(pt(-0.46, 0.18), pt(0.46, 0.74));
            painter.rect_stroke(label, 0.0, stroke);
        }
        VectorIcon::Warning => {
            let tri = vec![pt(0.0, -0.82), pt(0.84, 0.74), pt(-0.84, 0.74)];
            painter.add(egui::Shape::closed_line(tri, stroke));
            painter.line_segment([pt(0.0, -0.32), pt(0.0, 0.24)], stroke);
            painter.circle_filled(pt(0.0, 0.50), (s * 0.085).clamp(1.1, 2.0), color);
        }
        VectorIcon::Check => {
            painter.line_segment([pt(-0.68, 0.04), pt(-0.16, 0.58)], stroke);
            painter.line_segment([pt(-0.16, 0.58), pt(0.74, -0.52)], stroke);
        }
        VectorIcon::Stop => {
            let sq = Rect::from_min_max(pt(-0.56, -0.56), pt(0.56, 0.56));
            painter.rect_filled(sq, s * 0.10, color);
        }
        VectorIcon::Play => {
            let tri = vec![pt(-0.46, -0.68), pt(0.72, 0.0), pt(-0.46, 0.68)];
            painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        VectorIcon::Refresh => {
            // Circular arc (270 degrees) + arrowhead
            let segments = 12;
            let rad = r * 0.72;
            let mut pts = Vec::with_capacity(segments + 1);
            let start_angle = -std::f32::consts::FRAC_PI_4;
            let sweep = std::f32::consts::PI * 1.55;
            for i in 0..=segments {
                let t = i as f32 / segments as f32;
                let a = start_angle + t * sweep;
                pts.push(pos2(c.x + a.cos() * rad, c.y + a.sin() * rad));
            }
            painter.add(egui::Shape::line(pts, stroke));
            // Arrowhead at start_angle
            let tip = pos2(c.x + start_angle.cos() * rad, c.y + start_angle.sin() * rad);
            painter.line_segment([tip, pos2(tip.x - r * 0.34, tip.y - r * 0.06)], stroke);
            painter.line_segment([tip, pos2(tip.x - r * 0.02, tip.y - r * 0.36)], stroke);
        }
        VectorIcon::Rollback => {
            // Counter-clockwise arc + arrowhead pointing left
            let segments = 12;
            let rad = r * 0.70;
            let mut pts = Vec::with_capacity(segments + 1);
            let start_angle = -std::f32::consts::PI * 0.78;
            let sweep = std::f32::consts::PI * 1.50;
            for i in 0..=segments {
                let t = i as f32 / segments as f32;
                let a = start_angle + t * sweep;
                pts.push(pos2(c.x + a.cos() * rad, c.y + a.sin() * rad));
            }
            painter.add(egui::Shape::line(pts, stroke));
            let tip = pos2(c.x + start_angle.cos() * rad, c.y + start_angle.sin() * rad);
            painter.line_segment([tip, pos2(tip.x + r * 0.36, tip.y - r * 0.02)], stroke);
            painter.line_segment([tip, pos2(tip.x + r * 0.04, tip.y - r * 0.36)], stroke);
        }
        VectorIcon::Download => {
            painter.line_segment([pt(0.0, -0.76), pt(0.0, 0.34)], stroke);
            painter.line_segment([pt(-0.42, -0.04), pt(0.0, 0.38)], stroke);
            painter.line_segment([pt(0.42, -0.04), pt(0.0, 0.38)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    pt(-0.74, 0.38),
                    pt(-0.74, 0.76),
                    pt(0.74, 0.76),
                    pt(0.74, 0.38),
                ],
                stroke,
            ));
        }
        VectorIcon::Store => {
            let bag = Rect::from_min_max(pt(-0.68, -0.26), pt(0.68, 0.78));
            painter.rect_stroke(bag, s * 0.08, stroke);
            painter.add(egui::Shape::line(
                vec![
                    pt(-0.34, -0.26),
                    pt(-0.34, -0.62),
                    pt(-0.16, -0.78),
                    pt(0.16, -0.78),
                    pt(0.34, -0.62),
                    pt(0.34, -0.26),
                ],
                stroke,
            ));
        }
        VectorIcon::Printer => {
            // Top paper tray
            painter.rect_stroke(
                Rect::from_min_max(pt(-0.46, -0.78), pt(0.46, -0.24)),
                0.0,
                stroke,
            );
            // Main body
            painter.rect_stroke(
                Rect::from_min_max(pt(-0.78, -0.24), pt(0.78, 0.38)),
                s * 0.08,
                stroke,
            );
            // Bottom paper
            painter.rect_stroke(
                Rect::from_min_max(pt(-0.46, 0.22), pt(0.46, 0.78)),
                0.0,
                stroke,
            );
        }
        VectorIcon::Clipboard => {
            let board = Rect::from_min_max(pt(-0.64, -0.62), pt(0.64, 0.82));
            painter.rect_stroke(board, s * 0.08, stroke);
            let clip = Rect::from_min_max(pt(-0.30, -0.82), pt(0.30, -0.44));
            painter.rect_stroke(clip, s * 0.06, stroke);
            painter.line_segment([pt(-0.36, -0.06), pt(0.36, -0.06)], stroke);
            painter.line_segment([pt(-0.36, 0.32), pt(0.24, 0.32)], stroke);
        }
        VectorIcon::Info => {
            painter.circle_stroke(c, r * 0.80, stroke);
            painter.circle_filled(pt(0.0, -0.36), (s * 0.09).clamp(1.1, 2.0), color);
            painter.line_segment([pt(0.0, -0.06), pt(0.0, 0.44)], stroke);
        }
        VectorIcon::Search => {
            let lens_c = pt(-0.16, -0.16);
            painter.circle_stroke(lens_c, r * 0.54, stroke);
            painter.line_segment([pt(0.24, 0.24), pt(0.76, 0.76)], stroke);
        }
        VectorIcon::Folder => {
            let pts = vec![
                pt(-0.78, -0.58),
                pt(-0.18, -0.58),
                pt(0.0, -0.34),
                pt(0.78, -0.34),
                pt(0.78, 0.68),
                pt(-0.78, 0.68),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        VectorIcon::Clock => {
            painter.circle_stroke(c, r * 0.80, stroke);
            painter.line_segment([pt(0.0, 0.0), pt(0.0, -0.46)], stroke);
            painter.line_segment([pt(0.0, 0.0), pt(0.36, 0.20)], stroke);
        }
        VectorIcon::Cpu => {
            let core = Rect::from_min_max(pt(-0.48, -0.48), pt(0.48, 0.48));
            painter.rect_stroke(core, s * 0.08, stroke);
            for offset in [-0.24, 0.24] {
                painter.line_segment([pt(offset, -0.78), pt(offset, -0.48)], stroke);
                painter.line_segment([pt(offset, 0.48), pt(offset, 0.78)], stroke);
                painter.line_segment([pt(-0.78, offset), pt(-0.48, offset)], stroke);
                painter.line_segment([pt(0.48, offset), pt(0.78, offset)], stroke);
            }
        }
        VectorIcon::Error => {
            painter.circle_stroke(c, r * 0.80, stroke);
            let d = 0.38;
            painter.line_segment([pt(-d, -d), pt(d, d)], stroke);
            painter.line_segment([pt(d, -d), pt(-d, d)], stroke);
        }
        VectorIcon::Diff => {
            let box_r = Rect::from_min_max(pt(-0.74, -0.72), pt(0.74, 0.72));
            painter.rect_stroke(box_r, s * 0.08, stroke);
            painter.line_segment([pt(0.0, -0.72), pt(0.0, 0.72)], stroke);
            painter.line_segment([pt(-0.50, -0.26), pt(-0.20, -0.26)], stroke);
            painter.line_segment([pt(-0.50, 0.22), pt(-0.20, 0.22)], stroke);
            painter.line_segment([pt(0.20, -0.26), pt(0.50, -0.26)], stroke);
            painter.line_segment([pt(0.20, 0.22), pt(0.50, 0.22)], stroke);
        }
        VectorIcon::Chart => {
            painter.line_segment([pt(-0.74, 0.72), pt(0.74, 0.72)], stroke);
            painter.line_segment([pt(-0.46, 0.72), pt(-0.46, 0.08)], stroke);
            painter.line_segment([pt(0.0, 0.72), pt(0.0, -0.58)], stroke);
            painter.line_segment([pt(0.46, 0.72), pt(0.46, -0.22)], stroke);
        }
        VectorIcon::Document => {
            let pts = vec![
                pt(-0.58, -0.80),
                pt(0.18, -0.80),
                pt(0.58, -0.40),
                pt(0.58, 0.80),
                pt(-0.58, 0.80),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.line_segment([pt(-0.32, -0.06), pt(0.32, -0.06)], stroke);
            painter.line_segment([pt(-0.32, 0.34), pt(0.22, 0.34)], stroke);
        }
    }
}

/// Allocates a non-interactive inline vector icon of `size x size` logical pixels.
pub fn inline_icon(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    size: f32,
    color: Color32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), rect, icon, color);
    }
    response
}

/// Renders the standardized modal/action close button using `VectorIcon::Close`,
/// enforcing `MIN_TARGET_SIZE` (`24x24`) and exposing a clean logical AccessKit name.
pub fn vector_close_button(
    ui: &mut egui::Ui,
    accessible_label: &str,
    color: Color32,
) -> egui::Response {
    let response = ui.add(egui::Button::new("").min_size(MIN_TARGET_SIZE));
    if ui.is_rect_visible(response.rect) {
        let icon_color = if response.is_pointer_button_down_on() {
            ui.style().visuals.widgets.active.fg_stroke.color
        } else if response.hovered() || response.has_focus() {
            ui.style().visuals.widgets.hovered.fg_stroke.color
        } else {
            color
        };
        let icon_rect = Rect::from_center_size(response.rect.center(), vec2(12.0, 12.0));
        paint_icon(ui.painter(), icon_rect, VectorIcon::Close, icon_color);
    }
    apply_logical_accessibility_and_copy(
        ui,
        &response,
        egui::WidgetType::Button,
        true,
        None,
        accessible_label,
    );
    response
}
