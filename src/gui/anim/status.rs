use super::DUR_BREATHING;
use crate::gui::theme::COLOR_ACCENT_GREEN;
use gpui::*;
use gpui_component::h_flex;

/// Renders a server online indicator with a gentle synchronized breathing green glow.
pub fn render_server_online_dot(id: &'static str) -> impl IntoElement {
    let green = COLOR_ACCENT_GREEN;
    h_flex()
        .items_center()
        .justify_center()
        .w(px(14.0))
        .h(px(14.0))
        .child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .rounded_full()
                .bg(green)
                .with_animation(
                    id,
                    Animation::new(DUR_BREATHING)
                        .repeat()
                        .with_easing(bounce(ease_in_out)),
                    move |dot, delta| {
                        let alpha = 0.35 + delta * 0.65;
                        dot.opacity(alpha)
                    },
                ),
        )
}
