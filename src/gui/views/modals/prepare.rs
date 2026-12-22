use crate::config::Config;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_ACCENT_GREEN, COLOR_ACCENT_ORANGE, COLOR_BG_CANVAS, COLOR_BG_ELEVATED,
    COLOR_BG_ELEVATED_HOVER, COLOR_BORDER, COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY,
};
use crate::sysmon::optimize::CandidateReason;
use gpui::InteractiveElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::{Sizable, Size, h_flex, v_flex};

pub struct PrepareModal;

impl PrepareModal {
    pub fn new(_cfg: &Config) -> Self {
        Self
    }

    pub fn render(
        &mut self,
        state_entity: &Entity<AppState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let state = state_entity.read(cx);
        let tr = state.strs();
        let candidates = &state.prepare_candidates;
        let vram_used = state.vram.used_mib;
        let vram_total = state.vram.total_mib;
        let vram_free = vram_total.saturating_sub(vram_used);
        let ram_used = state.prepare_ram_used_mib;
        let ram_total = state.prepare_ram_total_mib;
        let ram_free = ram_total.saturating_sub(ram_used);
        let last_result = state.prepare_last_result.clone();

        let selected_groups = candidates.iter().filter(|(_, sel)| *sel).count();
        let total_ram_mib: u64 = candidates
            .iter()
            .filter(|(_, sel)| *sel)
            .map(|(c, _)| c.ram_mib)
            .sum();
        let total_vram_mib: u64 = candidates
            .iter()
            .filter(|(_, sel)| *sel)
            .map(|(c, _)| c.vram_mib)
            .sum();

        let has_candidates = !candidates.is_empty();

        v_flex()
            .w(rems(44.0))
            .p_5()
            .rounded_2xl()
            .bg(crate::gui::theme::COLOR_GLASS_MODAL)
            .border_1()
            .border_color(crate::gui::theme::COLOR_BORDER_GLASS_STRONG)
            .shadow_2xl()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                icons::broom()
                                    .with_size(Size::Medium)
                                    .text_color(COLOR_ACCENT_ORANGE),
                            )
                            .child(
                                div()
                                    .text_size(rems(1.1))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(COLOR_TEXT_PRIMARY)
                                    .child(tr.pick("Освобождение памяти", "Free Memory")),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("refresh-prepare-btn")
                                    .ghost()
                                    .with_size(Size::Small)
                                    .icon(icons::refresh())
                                    .tooltip(tr.pick(
                                        "Обновить список процессов и телеметрию",
                                        "Refresh process list and telemetry",
                                    ))
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            state_entity.update(cx, |s, cx| {
                                                s.refresh_vram();
                                                s.rescan_prepare();
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("close-prepare")
                                    .ghost()
                                    .with_size(Size::Small)
                                    .icon(icons::close())
                                    .tooltip("Закрыть")
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            state_entity.update(cx, |s, cx| {
                                                s.active_modal = None;
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    ),
            )
            // Live system VRAM & RAM summary strip
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(COLOR_BG_CANVAS)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.78))
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child(if vram_total > 0 {
                                if tr.is_en() {
                                    format!("VRAM: {vram_used} / {vram_total} MB ({vram_free} MB free)")
                                } else {
                                    format!("VRAM: {vram_used} / {vram_total} MB (свободно {vram_free} MB)")
                                }
                            } else {
                                tr.pick("VRAM: н/д", "VRAM: N/A").to_string()
                            }),
                    )
                    .child(
                        div()
                            .text_size(rems(0.78))
                            .text_color(COLOR_TEXT_MUTED)
                            .child(if ram_total > 0 {
                                if tr.is_en() {
                                    format!(
                                        "RAM: {:.1} / {:.1} GB ({:.1} GB free)",
                                        ram_used as f64 / 1024.0,
                                        ram_total as f64 / 1024.0,
                                        ram_free as f64 / 1024.0
                                    )
                                } else {
                                    format!(
                                        "RAM: {:.1} / {:.1} GB (свободно {:.1} GB)",
                                        ram_used as f64 / 1024.0,
                                        ram_total as f64 / 1024.0,
                                        ram_free as f64 / 1024.0
                                    )
                                }
                            } else {
                                tr.pick("RAM: н/д", "RAM: N/A").to_string()
                            }),
                    ),
            )
            // Quick selection presets
            .when(has_candidates, |this| {
                this.child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(rems(0.78))
                                .text_color(COLOR_TEXT_MUTED)
                                .child(tr.pick(
                                    "Рабочие IDE и системные хосты сняты по умолчанию.",
                                    "IDEs and system hosts are unchecked by default.",
                                )),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("prep-sel-rec")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .label(tr.pick("Реком.", "Rec."))
                                        .on_click({
                                            let state_entity = state_entity.clone();
                                            move |_, _, cx| {
                                                state_entity.update(cx, |s, cx| {
                                                    for (c, sel) in &mut s.prepare_candidates {
                                                        *sel = c.recommended;
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("prep-sel-vram")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .label(tr.pick("Только VRAM", "VRAM only"))
                                        .on_click({
                                            let state_entity = state_entity.clone();
                                            move |_, _, cx| {
                                                state_entity.update(cx, |s, cx| {
                                                    for (c, sel) in &mut s.prepare_candidates {
                                                        *sel = c.vram_mib > 0;
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("prep-sel-all")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .label(tr.pick("Все", "All"))
                                        .on_click({
                                            let state_entity = state_entity.clone();
                                            move |_, _, cx| {
                                                state_entity.update(cx, |s, cx| {
                                                    for (_, sel) in &mut s.prepare_candidates {
                                                        *sel = true;
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("prep-sel-none")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .label("Снять")
                                        .on_click({
                                            let state_entity = state_entity.clone();
                                            move |_, _, cx| {
                                                state_entity.update(cx, |s, cx| {
                                                    for (_, sel) in &mut s.prepare_candidates {
                                                        *sel = false;
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                ),
                        ),
                )
            })
            // Last cleanup outcome banner
            .when_some(last_result, |this, msg| {
                this.child(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .rounded_lg()
                        .bg(COLOR_ACCENT_GREEN.opacity(0.12))
                        .border_1()
                        .border_color(COLOR_ACCENT_GREEN.opacity(0.35))
                        .child(
                            icons::check()
                                .with_size(Size::Small)
                                .text_color(COLOR_ACCENT_GREEN),
                        )
                        .child(
                            div()
                                .text_size(rems(0.8))
                                .text_color(COLOR_TEXT_PRIMARY)
                                .child(msg),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("prepare-scroll")
                    .max_h(rems(19.0))
                    .overflow_y_scroll()
                    .gap_1p5()
                    .children(if !has_candidates {
                        vec![
                            h_flex()
                                .p_4()
                                .gap_2()
                                .items_center()
                                .rounded_lg()
                                .bg(COLOR_BG_ELEVATED)
                                .border_1()
                                .border_color(COLOR_BORDER)
                                .child(
                                    icons::check()
                                        .with_size(Size::Medium)
                                        .text_color(COLOR_ACCENT_GREEN),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.88))
                                        .text_color(COLOR_TEXT_MUTED)
                                        .child(
                                            "Фоновые процессы не занимают заметный объём RAM или VRAM.",
                                        ),
                                )
                                .into_any_element(),
                        ]
                    } else {
                        candidates
                            .iter()
                            .enumerate()
                            .map(|(idx, (c, selected))| {
                                let name = c.name.clone();
                                let name_for_ignore = c.name.clone();
                                let pids_count = c.pids.len();
                                let ram = c.ram_mib;
                                let vram = c.vram_mib;
                                let shared = c.shared_vram_mib;
                                let reason = c.reason;
                                let sel = *selected;
                                let state_entity = state_entity.clone();

                                let mem_label = if shared >= 32 {
                                    format!("{ram} MB RAM · {vram} MB VRAM (+{shared} shared)")
                                } else {
                                    format!("{ram} MB RAM · {vram} MB VRAM")
                                };

                                h_flex()
                                    .id(format!("cand-item-{}", idx))
                                    .justify_between()
                                    .items_center()
                                    .px_3()
                                    .py_2()
                                    .gap_2p5()
                                    .rounded_lg()
                                    .bg(COLOR_BG_ELEVATED)
                                    .border_1()
                                    .border_color(if sel {
                                        COLOR_ACCENT_ORANGE.opacity(0.45)
                                    } else {
                                        COLOR_BORDER
                                    })
                                    .hover(|s| s.bg(COLOR_BG_ELEVATED_HOVER))
                                    .cursor_pointer()
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            state_entity.update(cx, |s, cx| {
                                                if let Some(item) =
                                                    s.prepare_candidates.get_mut(idx)
                                                {
                                                    item.1 = !item.1;
                                                    cx.notify();
                                                }
                                            });
                                        }
                                    })
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                Checkbox::new(format!("cand-chk-{}", idx))
                                                    .checked(sel)
                                                    .with_size(Size::Small)
                                                    .on_change({
                                                        let state_entity = state_entity.clone();
                                                        move |next, _, cx| {
                                                            let next_val = *next;
                                                            state_entity.update(cx, |s, cx| {
                                                                if let Some(item) = s
                                                                    .prepare_candidates
                                                                    .get_mut(idx)
                                                                {
                                                                    item.1 = next_val;
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_size(rems(0.85))
                                                    .text_color(COLOR_TEXT_PRIMARY)
                                                    .child(name),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(COLOR_BG_CANVAS)
                                                    .text_size(rems(0.68))
                                                    .text_color(COLOR_TEXT_MUTED)
                                                    .child(format_proc_count(pids_count)),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(if reason == CandidateReason::OrphanServer {
                                                        COLOR_ACCENT_ORANGE.opacity(0.22)
                                                    } else {
                                                        COLOR_BG_CANVAS
                                                    })
                                                    .text_size(rems(0.68))
                                                    .text_color(
                                                        if reason == CandidateReason::OrphanServer {
                                                            COLOR_ACCENT_ORANGE
                                                        } else {
                                                            COLOR_TEXT_MUTED
                                                        },
                                                    )
                                                    .child(reason.label()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_size(rems(0.76))
                                                    .text_color(COLOR_TEXT_MUTED)
                                                    .child(mem_label),
                                            )
                                            .child(
                                                Button::new(format!("cand-ignore-{}", idx))
                                                    .ghost()
                                                    .with_size(Size::XSmall)
                                                    .icon(icons::close())
                                                    .tooltip(
                                                        "Не показывать (добавить в never_list)",
                                                    )
                                                    .on_click({
                                                        let state_entity = state_entity.clone();
                                                        move |_, _, cx| {
                                                            cx.stop_propagation();
                                                            state_entity.update(cx, |s, cx| {
                                                                s.ignore_prepare_process(
                                                                    &name_for_ignore,
                                                                );
                                                                cx.notify();
                                                            });
                                                        }
                                                    }),
                                            ),
                                    )
                                    .into_any_element()
                            })
                            .collect()
                    }),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .pt_3()
                    .border_t_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.82))
                            .text_color(COLOR_TEXT_MUTED)
                            .child(if selected_groups > 0 {
                                if tr.is_en() {
                                    format!("Selected {selected_groups} · ~{total_ram_mib} MB RAM · ~{total_vram_mib} MB VRAM")
                                } else {
                                    format!("Выбрано {selected_groups} · ~{total_ram_mib} MB RAM · ~{total_vram_mib} MB VRAM")
                                }
                            } else if has_candidates {
                                tr.pick("Ничего не выбрано", "Nothing selected").to_string()
                            } else {
                                tr.pick("Активных целей нет", "No active targets").to_string()
                            }),
                    )
                    .child(if has_candidates {
                        Button::new("terminate-hogs-btn")
                            .danger()
                            .disabled(selected_groups == 0)
                            .with_size(Size::Medium)
                            .icon(icons::trash())
                            .label(tr.pick("Закрыть выбранные", "Close selected"))
                            .on_click({
                                let state_entity = state_entity.clone();
                                move |_, _, cx| {
                                    state_entity.update(cx, |s, cx| {
                                        s.run_prepare_cleanup();
                                        cx.notify();
                                    });
                                }
                            })
                    } else {
                        Button::new("done-prepare-btn")
                            .secondary()
                            .outline()
                            .with_size(Size::Medium)
                            .icon(icons::check())
                            .label(tr.pick("Готово", "Done"))
                            .on_click({
                                let state_entity = state_entity.clone();
                                move |_, _, cx| {
                                    state_entity.update(cx, |s, cx| {
                                        s.active_modal = None;
                                        cx.notify();
                                    });
                                }
                            })
                    }),
            )
    }
}

fn format_proc_count(n: usize) -> String {
    let rem100 = n % 100;
    let rem10 = n % 10;
    let word = if (11..=14).contains(&rem100) {
        "процессов"
    } else if rem10 == 1 {
        "процесс"
    } else if (2..=4).contains(&rem10) {
        "процесса"
    } else {
        "процессов"
    };
    format!("{n} {word}")
}
