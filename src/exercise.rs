//! Shared UI building blocks for the exercise modules.

use gpui_kit::{
    div, prelude::*, px, rgb, ClickEvent, Context, ElementId, FontWeight, SharedString, Window,
};

use crate::midi::MidiEvent;
use crate::piano::{self, PianoState};
use crate::theme;
use crate::theory::pretty_accidentals;

pub fn section_label(text: impl Into<SharedString>) -> impl IntoElement {
    let text: SharedString = text.into();
    div()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(pretty_accidentals(text.as_ref()))
}

pub fn page_header(
    title: &'static str,
    subtitle: &'static str,
    badge: String,
    highlight: bool,
) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_3xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT))
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_full()
                .bg(rgb(theme::SURFACE_RAISED))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .bg(rgb(if highlight {
                            theme::SUCCESS
                        } else {
                            theme::ACCENT
                        })),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT))
                        .child(pretty_accidentals(&badge)),
                ),
        )
}

pub fn feedback_panel(feedback: &str, hint: &str, success: bool) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_4()
        .p_4()
        .rounded_xl()
        .bg(rgb(if success {
            theme::SUCCESS_DIM
        } else {
            theme::SURFACE
        }))
        .border_1()
        .border_color(rgb(if success {
            theme::SUCCESS_BORDER
        } else {
            theme::BORDER
        }))
        .child(
            div()
                .w(px(40.0))
                .h(px(40.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(if success {
                    theme::SUCCESS
                } else {
                    theme::ACCENT_SOFT
                }))
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if success {
                    0x0b1f13
                } else {
                    theme::ACCENT_BRIGHT
                }))
                .child(if success { "✓" } else { "♪" }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if success {
                            theme::SUCCESS_BRIGHT
                        } else {
                            theme::TEXT
                        }))
                        .child(pretty_accidentals(feedback)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(pretty_accidentals(hint)),
                ),
        )
}

pub fn piano_card<T: 'static>(
    cx: &mut Context<T>,
    state: PianoState<'_>,
    handle: fn(&mut T, MidiEvent, &mut Context<T>),
    hint: &'static str,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_xl()
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_label("ON-SCREEN KEYBOARD"))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(hint),
                ),
        )
        .child(piano::render_piano(cx, state, handle))
}

/// Small selectable pill used for tabs, drills, options and actions.
pub fn pill<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
{
    let label: SharedString = label.into();
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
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
        .text_size(px(13.0))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(rgb(if selected {
            theme::TEXT
        } else {
            theme::TEXT_SECONDARY
        }))
        .on_click(on_click)
        .child(pretty_accidentals(label.as_ref()))
}

/// Small keyboard hint shown inside action buttons.
pub fn shortcut_badge(key: &'static str, primary: bool) -> impl IntoElement {
    div()
        .px(px(4.0))
        .py(px(1.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(if primary {
            theme::ACCENT
        } else {
            theme::BORDER_STRONG
        }))
        .text_size(px(9.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if primary {
            theme::ACCENT_BRIGHT
        } else {
            theme::TEXT_MUTED
        }))
        .child(key)
}

/// Primary / secondary action button.
pub fn action_button<F>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    shortcut: &'static str,
    primary: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
{
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(rgb(if primary {
            theme::ACCENT_SOFT
        } else {
            theme::SURFACE_RAISED
        }))
        .border_1()
        .border_color(rgb(if primary {
            theme::ACCENT
        } else {
            theme::BORDER
        }))
        .cursor_pointer()
        .hover(|s| {
            s.bg(rgb(if primary {
                0x33426f
            } else {
                theme::SURFACE_HOVER
            }))
        })
        .active(|s| s.opacity(0.85))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if primary {
            theme::ACCENT_BRIGHT
        } else {
            theme::TEXT_SECONDARY
        }))
        .on_click(on_click)
        .child(pretty_accidentals(label.as_ref()))
        .child(shortcut_badge(shortcut, primary))
}
