use gpui::{App, Hsla, Pixels, hsla, px};
use gpui_component::theme::{Theme, ThemeMode};
use std::borrow::Cow;

/// Layout metrics for Snarta GUI.
pub const SIDEBAR_WIDTH: Pixels = px(256.0);
pub const TOPBAR_HEIGHT: Pixels = px(48.0);
pub const CHAT_MAX_WIDTH: Pixels = px(820.0);

/// Typography families & disciplined type scale (Onest UI + native monospace).
pub const FONT_UI: &str = "Onest";
pub const FONT_MONO: &str = "Cascadia Mono";

pub const TEXT_HERO: Pixels = px(24.0);
pub const TEXT_TITLE: Pixels = px(20.0);
pub const TEXT_BODY: Pixels = px(18.0);
pub const TEXT_UI: Pixels = px(15.0);
pub const TEXT_CODE: Pixels = px(14.0);
pub const TEXT_META: Pixels = px(13.0);

/// Core monochrome palette (#0B0B0D, #0F0F11, #17171A, #F2F2F4, #8E8E96).
pub const COLOR_BRAND_DARK: Hsla = hsla(240.0 / 360.0, 0.06, 0.063, 1.0); // #0F0F11
pub const COLOR_BRAND_LIGHT: Hsla = hsla(240.0 / 360.0, 0.08, 0.953, 1.0); // #F2F2F4
pub const COLOR_BRAND_MID_GRAY: Hsla = hsla(240.0 / 360.0, 0.04, 0.573, 1.0); // #8E8E96
pub const COLOR_BRAND_LIGHT_GRAY: Hsla = hsla(240.0 / 360.0, 0.05, 0.796, 1.0); // #C8C8CE

/// Surface tokens (neutral monochrome dark).
pub const COLOR_BG_SIDEBAR: Hsla = hsla(240.0 / 360.0, 0.06, 0.047, 1.0); // #0B0B0D
pub const COLOR_BG_CANVAS: Hsla = COLOR_BRAND_DARK; // #0F0F11
pub const COLOR_BG_ELEVATED: Hsla = hsla(240.0 / 360.0, 0.06, 0.098, 1.0); // #17171A
pub const COLOR_BG_ELEVATED_HOVER: Hsla = hsla(240.0 / 360.0, 0.06, 0.137, 1.0); // #212126
pub const COLOR_BG_INPUT: Hsla = hsla(240.0 / 360.0, 0.06, 0.084, 1.0); // #141417
pub const COLOR_BORDER: Hsla = hsla(240.0 / 360.0, 0.06, 0.175, 1.0); // #2A2A30
pub const COLOR_BORDER_SUBTLE: Hsla = hsla(240.0 / 360.0, 0.05, 0.125, 1.0); // #1E1E22

/// Translucent surface tokens (used sparingly for user pills, modals, popovers).
pub const COLOR_GLASS_SURFACE: Hsla = hsla(240.0 / 360.0, 0.06, 0.105, 0.76);
pub const COLOR_GLASS_SURFACE_USER: Hsla = hsla(240.0 / 360.0, 0.06, 0.135, 0.92);
pub const COLOR_GLASS_SIDEBAR: Hsla = hsla(240.0 / 360.0, 0.06, 0.047, 0.96);
pub const COLOR_GLASS_TOPBAR: Hsla = hsla(240.0 / 360.0, 0.06, 0.063, 0.94);
pub const COLOR_GLASS_INPUT: Hsla = hsla(240.0 / 360.0, 0.06, 0.092, 0.95);
pub const COLOR_GLASS_MODAL: Hsla = hsla(240.0 / 360.0, 0.06, 0.086, 0.98);
pub const COLOR_BORDER_GLASS: Hsla = hsla(240.0 / 360.0, 0.05, 0.85, 0.08);
pub const COLOR_BORDER_GLASS_STRONG: Hsla = hsla(240.0 / 360.0, 0.05, 0.85, 0.15);

/// Primary monochrome accent (crisp high-contrast ink on dark surfaces).
pub const COLOR_ACCENT: Hsla = COLOR_BRAND_LIGHT; // #F2F2F4
pub const COLOR_ACCENT_HOVER: Hsla = hsla(0.0, 0.0, 1.0, 1.0); // #FFFFFF
pub const COLOR_ACCENT_ACTIVE: Hsla = hsla(240.0 / 360.0, 0.05, 0.84, 1.0); // #D4D4D8
pub const COLOR_ACCENT_MUTED: Hsla = hsla(240.0 / 360.0, 0.06, 0.135, 1.0); // #202025
pub const COLOR_ACCENT_SELECTION: Hsla = hsla(0.0, 0.0, 1.0, 0.18);

/// Compatibility aliases for existing call sites (mapped to monochrome tokens).
pub const COLOR_ACCENT_ORANGE: Hsla = COLOR_ACCENT;
pub const COLOR_ACCENT_ORANGE_HOVER: Hsla = COLOR_ACCENT_HOVER;
pub const COLOR_ACCENT_ORANGE_ACTIVE: Hsla = COLOR_ACCENT_ACTIVE;
pub const COLOR_ACCENT_ORANGE_MUTED: Hsla = COLOR_ACCENT_MUTED;
pub const COLOR_ACCENT_ORANGE_SELECTION: Hsla = COLOR_ACCENT_SELECTION;

/// Restrained semantic accents (used only for real status indicators, never decoration).
pub const COLOR_ACCENT_BLUE: Hsla = hsla(214.0 / 360.0, 0.34, 0.64, 1.0); // #83A0C2
pub const COLOR_ACCENT_BLUE_MUTED: Hsla = hsla(214.0 / 360.0, 0.20, 0.14, 1.0);

pub const COLOR_ACCENT_GREEN: Hsla = hsla(135.0 / 360.0, 0.24, 0.56, 1.0); // #74AA81
pub const COLOR_ACCENT_GREEN_MUTED: Hsla = hsla(135.0 / 360.0, 0.18, 0.13, 1.0);

/// Semantic status colors.
pub const COLOR_DANGER: Hsla = hsla(0.0 / 360.0, 0.52, 0.62, 1.0); // #D16B6B
pub const COLOR_DANGER_HOVER: Hsla = hsla(0.0 / 360.0, 0.58, 0.68, 1.0);
pub const COLOR_DANGER_ACTIVE: Hsla = hsla(0.0 / 360.0, 0.52, 0.52, 1.0);
pub const COLOR_DANGER_MUTED: Hsla = hsla(0.0 / 360.0, 0.28, 0.14, 1.0);
pub const COLOR_WARNING: Hsla = hsla(40.0 / 360.0, 0.50, 0.58, 1.0); // #C9A45C

/// Typography tokens.
pub const COLOR_TEXT_PRIMARY: Hsla = COLOR_BRAND_LIGHT; // #F2F2F4
pub const COLOR_TEXT_MUTED: Hsla = COLOR_BRAND_MID_GRAY; // #8E8E96
pub const COLOR_TEXT_SUBTLE: Hsla = COLOR_BRAND_LIGHT_GRAY; // #C8C8CE
pub const COLOR_TEXT_ON_ACCENT: Hsla = COLOR_BG_SIDEBAR; // #0B0B0D

/// Embed and register the Onest font family (weights 400-700) into GPUI's text system.
pub fn register_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Onest-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Onest-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Onest-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Onest-Bold.ttf")),
    ];
    let _ = cx.text_system().add_fonts(fonts);
}

/// Apply the Snarta monochrome dark theme with Onest typography.
pub fn apply_brand_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);

    let sec_btn_bg = COLOR_BG_ELEVATED;
    let sec_btn_hover = COLOR_BG_ELEVATED_HOVER;
    let sec_btn_active = COLOR_BG_INPUT;

    Theme::update(cx, |theme| {
        theme.mode = ThemeMode::Dark;
        theme.radius = px(8.0);
        theme.radius_lg = px(12.0);
        theme.font_family = FONT_UI.into();
        theme.mono_font_family = FONT_MONO.into();
        theme.font_size = TEXT_UI;
        theme.mono_font_size = TEXT_CODE;
        theme.shadow = false;

        let c = &mut theme.colors;

        // Surfaces
        c.background = COLOR_BG_CANVAS;
        c.sidebar = COLOR_BG_SIDEBAR;
        c.sidebar_border = COLOR_BORDER_SUBTLE;
        c.sidebar_foreground = COLOR_TEXT_PRIMARY;
        c.sidebar_accent = COLOR_ACCENT_MUTED;
        c.sidebar_accent_foreground = COLOR_TEXT_PRIMARY;
        c.sidebar_primary = COLOR_ACCENT;
        c.sidebar_primary_foreground = COLOR_TEXT_ON_ACCENT;

        c.muted = COLOR_BG_ELEVATED;
        c.muted_foreground = COLOR_TEXT_MUTED;
        c.border = COLOR_BORDER;
        c.input = COLOR_BG_INPUT;
        c.popover = COLOR_BG_ELEVATED;
        c.popover_foreground = COLOR_TEXT_PRIMARY;
        c.accordion = COLOR_BG_ELEVATED;
        c.group_box = COLOR_BG_ELEVATED;
        c.group_box_foreground = COLOR_TEXT_PRIMARY;
        c.table = COLOR_BG_ELEVATED;
        c.table_active = COLOR_ACCENT_MUTED;
        c.table_active_border = COLOR_BORDER;
        c.table_even = COLOR_BG_CANVAS;
        c.table_head = COLOR_BG_SIDEBAR;
        c.table_head_foreground = COLOR_TEXT_MUTED;
        c.table_foot = COLOR_BG_SIDEBAR;
        c.table_foot_foreground = COLOR_TEXT_MUTED;
        c.table_hover = COLOR_ACCENT_MUTED;
        c.table_row_border = COLOR_BORDER_SUBTLE;
        c.list = COLOR_BG_ELEVATED;
        c.list_active = COLOR_ACCENT_MUTED;
        c.list_active_border = COLOR_BORDER;
        c.list_even = COLOR_BG_CANVAS;
        c.list_head = COLOR_BG_SIDEBAR;
        c.list_hover = COLOR_ACCENT_MUTED;
        c.title_bar = COLOR_BG_CANVAS;
        c.title_bar_border = COLOR_BORDER_SUBTLE;
        c.status_bar = COLOR_BG_SIDEBAR;
        c.status_bar_border = COLOR_BORDER_SUBTLE;
        c.window_border = COLOR_BORDER_SUBTLE;
        c.overlay = COLOR_BG_SIDEBAR.opacity(0.80);

        // Typography
        c.foreground = COLOR_TEXT_PRIMARY;

        // Primary monochrome accent
        c.primary = COLOR_ACCENT;
        c.primary_hover = COLOR_ACCENT_HOVER;
        c.primary_active = COLOR_ACCENT_ACTIVE;
        c.primary_foreground = COLOR_TEXT_ON_ACCENT;
        c.accent = COLOR_ACCENT_MUTED;
        c.accent_foreground = COLOR_TEXT_PRIMARY;

        // Primary buttons (high-contrast monochrome)
        c.button_primary = COLOR_ACCENT;
        c.button_primary_hover = COLOR_ACCENT_HOVER;
        c.button_primary_active = COLOR_ACCENT_ACTIVE;
        c.button_primary_foreground = COLOR_TEXT_ON_ACCENT;

        // Secondary buttons
        c.button_secondary = sec_btn_bg;
        c.button_secondary_hover = sec_btn_hover;
        c.button_secondary_active = sec_btn_active;
        c.button_secondary_foreground = COLOR_TEXT_PRIMARY;
        c.secondary = sec_btn_bg;
        c.secondary_hover = sec_btn_hover;
        c.secondary_active = sec_btn_active;
        c.secondary_foreground = COLOR_TEXT_PRIMARY;

        // Ghost / default buttons
        c.button = hsla(0.0, 0.0, 0.0, 0.0);
        c.button_hover = COLOR_BG_ELEVATED_HOVER;
        c.button_active = COLOR_BG_INPUT;
        c.button_foreground = COLOR_TEXT_PRIMARY;

        // Interactive controls
        c.caret = COLOR_ACCENT;
        c.ring = COLOR_BORDER;
        c.selection = COLOR_ACCENT_SELECTION;
        c.progress_bar = COLOR_ACCENT;
        c.slider_bar = COLOR_ACCENT;
        c.slider_thumb = COLOR_ACCENT_HOVER;
        c.switch = COLOR_BORDER;
        c.switch_thumb = COLOR_TEXT_PRIMARY;
        c.link = COLOR_TEXT_PRIMARY;
        c.link_hover = COLOR_ACCENT_HOVER;
        c.link_active = COLOR_TEXT_SUBTLE;

        // Tabs
        c.tab = COLOR_BG_ELEVATED;
        c.tab_active = COLOR_BG_CANVAS;
        c.tab_active_foreground = COLOR_TEXT_PRIMARY;
        c.tab_bar = COLOR_BG_SIDEBAR;
        c.tab_bar_segmented = COLOR_BG_SIDEBAR;
        c.tab_foreground = COLOR_TEXT_MUTED;

        // Scrollbar
        c.scrollbar = hsla(0.0, 0.0, 0.0, 0.0);
        c.scrollbar_thumb = COLOR_BRAND_MID_GRAY.opacity(0.24);
        c.scrollbar_thumb_hover = COLOR_BRAND_MID_GRAY.opacity(0.55);

        // Semantic statuses
        c.danger = COLOR_DANGER;
        c.danger_hover = COLOR_DANGER_HOVER;
        c.danger_active = COLOR_DANGER_ACTIVE;
        c.danger_foreground = COLOR_TEXT_ON_ACCENT;
        c.button_danger = COLOR_DANGER;
        c.button_danger_hover = COLOR_DANGER_HOVER;
        c.button_danger_active = COLOR_DANGER_ACTIVE;
        c.button_danger_foreground = COLOR_TEXT_ON_ACCENT;

        c.info = COLOR_ACCENT_BLUE;
        c.info_hover = COLOR_ACCENT_BLUE;
        c.info_active = COLOR_ACCENT_BLUE;
        c.info_foreground = COLOR_TEXT_ON_ACCENT;
        c.button_info = COLOR_ACCENT_BLUE;
        c.button_info_hover = COLOR_ACCENT_BLUE;
        c.button_info_active = COLOR_ACCENT_BLUE;
        c.button_info_foreground = COLOR_TEXT_ON_ACCENT;

        c.success = COLOR_ACCENT_GREEN;
        c.success_hover = COLOR_ACCENT_GREEN;
        c.success_active = COLOR_ACCENT_GREEN;
        c.success_foreground = COLOR_TEXT_ON_ACCENT;
        c.button_success = COLOR_ACCENT_GREEN;
        c.button_success_hover = COLOR_ACCENT_GREEN;
        c.button_success_active = COLOR_ACCENT_GREEN;
        c.button_success_foreground = COLOR_TEXT_ON_ACCENT;

        c.warning = COLOR_WARNING;
        c.warning_hover = COLOR_WARNING;
        c.warning_active = COLOR_WARNING;
        c.warning_foreground = COLOR_TEXT_ON_ACCENT;
        c.button_warning = COLOR_WARNING;
        c.button_warning_hover = COLOR_WARNING;
        c.button_warning_active = COLOR_WARNING;
        c.button_warning_foreground = COLOR_TEXT_ON_ACCENT;

        // Other tokens
        c.description_list_label = COLOR_BG_SIDEBAR;
        c.description_list_label_foreground = COLOR_TEXT_MUTED;
        c.drag_border = COLOR_ACCENT;
        c.drop_target = COLOR_ACCENT_MUTED;
        c.skeleton = COLOR_BG_ELEVATED;
        c.chart_1 = COLOR_ACCENT;
        c.chart_2 = COLOR_BRAND_LIGHT_GRAY;
        c.chart_3 = COLOR_BRAND_MID_GRAY;
        c.chart_4 = COLOR_ACCENT_GREEN;
        c.chart_5 = COLOR_ACCENT_BLUE;
        c.chart_bullish = COLOR_ACCENT_GREEN;
        c.chart_bearish = COLOR_DANGER;
        c.chart_grid = COLOR_BORDER_SUBTLE;

        theme.light_theme = theme.dark_theme.clone();
    });
}

/// VRAM utilization color helper using restrained semantic accents.
#[inline]
pub fn vram_status_color(used_mib: u64, total_mib: u64, spill_mib: u64) -> Hsla {
    if spill_mib > 0 {
        COLOR_DANGER
    } else if total_mib == 0 {
        COLOR_TEXT_MUTED
    } else {
        let pct = (used_mib as f32 / total_mib as f32) * 100.0;
        if pct > 90.0 {
            COLOR_DANGER
        } else if pct > 75.0 {
            COLOR_WARNING
        } else {
            COLOR_ACCENT_GREEN
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn vram_status_color_thresholds() {
        let green = vram_status_color(8000, 16000, 0); // 50%
        assert_eq!(green, COLOR_ACCENT_GREEN);

        let yellow = vram_status_color(13000, 16000, 0); // 81.25%
        assert_eq!(yellow, COLOR_WARNING);

        let red_high = vram_status_color(15000, 16000, 0); // 93.75%
        assert_eq!(red_high, COLOR_DANGER);

        let red_spill = vram_status_color(10000, 16000, 500); // has spill
        assert_eq!(red_spill, COLOR_DANGER);
    }

    #[core::prelude::v1::test]
    #[allow(clippy::assertions_on_constants)]
    fn brand_palette_invariants() {
        assert!(COLOR_BG_CANVAS.l < 0.10);
        assert!(COLOR_BG_SIDEBAR.l < COLOR_BG_CANVAS.l);
        assert!(COLOR_TEXT_PRIMARY.l > 0.90);
        assert!(COLOR_ACCENT.s < 0.10);
        assert!(TEXT_BODY >= px(18.0));
    }
}
