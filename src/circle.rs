//! Shared interactive circle-of-fifths root/key picker.

use gpui_kit::{div, prelude::*, px, rgb, AnyElement, Context, FontWeight};

use crate::theme;
use crate::theory::{pretty_accidentals, CIRCLE_OF_FIFTHS, FLAT_NAMES, SHARP_NAMES};

/// Sizing/typography for a circle widget instance.
#[derive(Clone, Copy)]
pub struct CircleStyle {
    pub diameter: f32,
    pub radius: f32,
    pub node: f32,
    pub natural_px: f32,
    pub accidental_px: f32,
    pub accidental_line: f32,
    pub center_px: f32,
    pub sublabel_px: f32,
}

/// Large widget used in the Scales & Modes root card.
pub const LARGE: CircleStyle = CircleStyle {
    diameter: 136.0,
    radius: 52.0,
    node: 26.0,
    natural_px: 11.0,
    accidental_px: 8.5,
    accidental_line: 9.0,
    center_px: 22.0,
    sublabel_px: 9.0,
};

/// Compact widget used beside the mode control in Chord Progressions.
pub const COMPACT: CircleStyle = CircleStyle {
    diameter: 120.0,
    radius: 46.0,
    node: 22.0,
    natural_px: 9.5,
    accidental_px: 7.5,
    accidental_line: 8.0,
    center_px: 19.0,
    sublabel_px: 8.0,
};

/// Render the shared circle of fifths.
///
/// - `selected_pc` is the currently selected tonic pitch class (0 = C).
/// - `on_select` is called with the clicked pitch class; pass a method with
///   the shape `fn(&mut T, u8, &mut Context<T>)`.
/// - `center_label` / `center_sublabel` are shown in the middle of the ring.
pub fn render_circle<T: 'static>(
    cx: &mut Context<T>,
    selected_pc: u8,
    style: CircleStyle,
    on_select: fn(&mut T, u8, &mut Context<T>),
    center_label: &str,
    center_sublabel: &str,
) -> impl IntoElement {
    render_circle_with(
        cx,
        selected_pc,
        style,
        on_select,
        center_label,
        center_sublabel,
    )
}

/// Same widget with a clonable closure callback, for callers that need to
/// capture surrounding state (such as a component id in the Teacher renderer).
pub fn render_circle_with<T: 'static, F>(
    cx: &mut Context<T>,
    selected_pc: u8,
    style: CircleStyle,
    on_select: F,
    center_label: &str,
    center_sublabel: &str,
) -> impl IntoElement
where
    F: Fn(&mut T, u8, &mut Context<T>) + Clone + 'static,
{
    let entity = cx.entity();
    let selected_pc = selected_pc % 12;
    let center = style.diameter / 2.0;
    let ring_inset = center - style.radius;
    let ring_size = style.radius * 2.0;

    let mut nodes: Vec<AnyElement> = Vec::with_capacity(12);
    for (i, &pc) in CIRCLE_OF_FIFTHS.iter().enumerate() {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 12.0;
        let left = center + style.radius * angle.cos() - style.node / 2.0;
        let top = center + style.radius * angle.sin() - style.node / 2.0;
        let selected = pc == selected_pc;
        let node_entity = entity.clone();
        let node_on_select = on_select.clone();
        let text_color = if selected {
            theme::ACCENT_BRIGHT
        } else {
            theme::TEXT_SECONDARY
        };
        let natural = matches!(pc, 0 | 2 | 4 | 5 | 7 | 9 | 11);
        let label: AnyElement = if natural {
            div()
                .text_size(px(style.natural_px))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(text_color))
                .child(pretty_accidentals(SHARP_NAMES[pc as usize]))
                .into_any()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .text_size(px(style.accidental_px))
                .line_height(px(style.accidental_line))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(text_color))
                .child(pretty_accidentals(SHARP_NAMES[pc as usize]))
                .child(pretty_accidentals(FLAT_NAMES[pc as usize]))
                .into_any()
        };
        nodes.push(
            div()
                .id(("circle-node", pc as usize))
                .debug_selector(move || format!("circle-root-{pc}"))
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(style.node))
                .h(px(style.node))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(rgb(if selected {
                    theme::ACCENT
                } else {
                    theme::BORDER
                }))
                .bg(rgb(if selected {
                    theme::ACCENT_SOFT
                } else {
                    theme::SURFACE_RAISED
                }))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                .active(|s| s.opacity(0.85))
                .on_click(move |_, _, cx| {
                    let on_select = node_on_select.clone();
                    node_entity.update(cx, |view, cx| on_select(view, pc, cx));
                })
                .child(label)
                .into_any(),
        );
    }

    div()
        .relative()
        .w(px(style.diameter))
        .h(px(style.diameter))
        .child(
            div()
                .absolute()
                .left(px(ring_inset))
                .top(px(ring_inset))
                .w(px(ring_size))
                .h(px(ring_size))
                .rounded_full()
                .border_1()
                .border_color(rgb(theme::BORDER_STRONG))
                .bg(rgb(0x121720)),
        )
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .w(px(style.diameter))
                .h(px(style.diameter))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(style.center_px))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT))
                        .child(pretty_accidentals(center_label)),
                )
                .child(
                    div()
                        .text_size(px(style.sublabel_px))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(pretty_accidentals(center_sublabel)),
                ),
        )
        .children(nodes)
}
