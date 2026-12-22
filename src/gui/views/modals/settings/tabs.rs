use super::SettingsModal;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_ACCENT_ORANGE, COLOR_BG_ELEVATED, COLOR_BG_INPUT, COLOR_BORDER, COLOR_TEXT_MUTED,
    COLOR_TEXT_PRIMARY,
};
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};
use gpui_component::switch::Switch;
use gpui_component::{Sizable, Size, h_flex, v_flex};

impl SettingsModal {
    fn render_working_dir_card(&self, current_cwd: &str) -> AnyElement {
        let pick_input = self.default_working_dir_input.clone();
        let clear_input = self.default_working_dir_input.clone();

        v_flex()
            .p_3p5()
            .gap_2p5()
            .rounded_lg()
            .bg(COLOR_BG_ELEVATED)
            .border_1()
            .border_color(COLOR_BORDER)
            .child(
                div()
                    .text_size(rems(0.85))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child("Рабочая папка по умолчанию (проект)"),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child("Стартовая папка, в которой запускаются инструменты модели (exec, read_file, glob_files и др.). Это не изоляция — модель всё ещё может работать с другими путями."),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .bg(COLOR_BG_INPUT)
                            .rounded_md()
                            .child(Input::new(&self.default_working_dir_input)),
                    )
                    .child(
                        Button::new("pick-default-working-dir-btn")
                            .outline()
                            .with_size(Size::Small)
                            .icon(icons::folder_open())
                            .label("Выбрать…")
                            .on_click(move |_, window, cx| {
                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                    files: false,
                                    directories: true,
                                    multiple: false,
                                    prompt: Some("Выберите рабочую папку по умолчанию".into()),
                                });
                                let input = pick_input.clone();
                                window
                                    .spawn(cx, async move |cx: &mut AsyncWindowContext| {
                                        if let Ok(Ok(Some(mut paths))) = rx.await
                                            && let Some(dir) = paths.pop()
                                        {
                                            let clean =
                                                crate::tools::security::strip_verbatim_prefix(dir);
                                            let val = clean.to_string_lossy().into_owned();
                                            let _ = cx.update(|window, cx| {
                                                input.update(cx, |s, cx| {
                                                    s.set_value(val, window, cx);
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                            }),
                    )
                    .child(
                        Button::new("clear-default-working-dir-btn")
                            .ghost()
                            .with_size(Size::Small)
                            .label("Сбросить")
                            .on_click(move |_, window, cx| {
                                clear_input.update(cx, |s, cx| {
                                    s.set_value(String::new(), window, cx);
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(rems(0.72))
                    .text_color(COLOR_TEXT_MUTED)
                    .child(format!("Сейчас активна: {current_cwd}")),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_general_tab(
        &mut self,
        personas: &[crate::persona::Persona],
        language: &str,
        auto_check_updates: bool,
        current_persona: &str,
        current_cwd: &str,
        auto_scroll: bool,
        stream_reasoning: bool,
        state_entity: &Entity<AppState>,
        cx: &App,
    ) -> AnyElement {
        let tr = crate::i18n::Strs::new(crate::i18n::Lang::from_code(language));
        let (avail_update, update_checking, update_installing, update_status) = {
            let st = state_entity.read(cx);
            (
                st.available_update.as_ref().map(|u| u.version.clone()),
                st.update_checking,
                st.update_installing,
                st.update_status.clone(),
            )
        };

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .p_3p5()
                    .gap_2()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.85))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child(tr.language_title()),
                    )
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(COLOR_TEXT_MUTED)
                            .child(tr.language_desc()),
                    )
                    .child(
                        h_flex().gap_2().children([
                            ("ru", "Русский"),
                            ("en", "English"),
                        ].into_iter().map(|(code, label)| {
                            let is_sel = language.eq_ignore_ascii_case(code);
                            let shared = self.shared.clone();
                            let state_entity = state_entity.clone();
                            let btn = Button::new(format!("lang-opt-{code}"))
                                .with_size(Size::Small)
                                .label(label)
                                .on_click(move |_, _, cx| {
                                    shared.borrow_mut().language = code.to_string();
                                    state_entity.update(cx, |s, cx| {
                                        s.cfg.ui.language = code.to_string();
                                        let _ = s.cfg.save(&s.paths.config_file());
                                        cx.notify();
                                    });
                                });
                            if is_sel {
                                btn.primary()
                            } else {
                                btn.outline()
                            }
                        })),
                    ),
            )
            .child(
                v_flex()
                    .p_3p5()
                    .gap_2p5()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(rems(0.85))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(COLOR_TEXT_PRIMARY)
                                    .child(format!(
                                        "{} (v{})",
                                        tr.updates_title(),
                                        crate::updater::CURRENT_VERSION
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("check-app-update-btn")
                                            .outline()
                                            .with_size(Size::Small)
                                            .icon(icons::refresh())
                                            .label(if update_checking {
                                                tr.updates_checking()
                                            } else {
                                                tr.updates_check_now()
                                            })
                                            .on_click({
                                                let state_entity = state_entity.clone();
                                                move |_, _, cx| {
                                                    state_entity.update(cx, |s, cx| {
                                                        s.start_update_check();
                                                        cx.notify();
                                                    });
                                                }
                                            }),
                                    )
                                    .children(avail_update.map(|ver| {
                                        Button::new("install-app-update-btn")
                                            .primary()
                                            .with_size(Size::Small)
                                            .label(if update_installing {
                                                tr.updates_downloading().to_string()
                                            } else {
                                                format!("{} v{ver}", tr.updates_install())
                                            })
                                            .on_click({
                                                let state_entity = state_entity.clone();
                                                move |_, _, cx| {
                                                    state_entity.update(cx, |s, cx| {
                                                        s.start_update_install();
                                                        cx.notify();
                                                    });
                                                }
                                            })
                                    })),
                            ),
                    )
                    .children(update_status.map(|msg| {
                        div()
                            .text_size(rems(0.75))
                            .text_color(COLOR_TEXT_MUTED)
                            .child(msg)
                    }))
                    .child(Self::render_bool_row(
                        "toggle-auto-updates",
                        tr.updates_check_auto(),
                        tr.updates_check_auto_desc(),
                        auto_check_updates,
                        {
                            let shared = self.shared.clone();
                            let state_entity = state_entity.clone();
                            move |cx| {
                                let mut s = shared.borrow_mut();
                                s.auto_check_updates = !s.auto_check_updates;
                                drop(s);
                                state_entity.update(cx, |_, cx| cx.notify());
                            }
                        },
                    )),
            )
            .child(self.render_working_dir_card(current_cwd))
            .child(
                v_flex()
                    .p_3p5()
                    .gap_2()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.85))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Персона по умолчанию"),
                    )
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(COLOR_TEXT_MUTED)
                            .child("Активная персона, загружаемая при старте новой сессии"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .children(personas.iter().map(|p| {
                                let is_sel = p.name == current_persona;
                                let pname = p.name.clone();
                                let shared = self.shared.clone();
                                let state_entity = state_entity.clone();
                                let btn = Button::new(format!("persona-opt-{}", p.name))
                                    .with_size(Size::Small)
                                    .label(p.display_name.clone())
                                    .on_click(move |_, _, cx| {
                                        shared.borrow_mut().default_persona = pname.clone();
                                        state_entity.update(cx, |_, cx| cx.notify());
                                    });
                                if is_sel {
                                    btn.primary()
                                } else {
                                    btn.outline()
                                }
                            })),
                    ),
            )
            .child(Self::render_bool_row(
                "toggle-autoscroll",
                tr.autoscroll_title(),
                tr.autoscroll_desc(),
                auto_scroll,
                {
                    let shared = self.shared.clone();
                    let state_entity = state_entity.clone();
                    move |cx| {
                        let mut s = shared.borrow_mut();
                        s.auto_scroll = !s.auto_scroll;
                        drop(s);
                        state_entity.update(cx, |_, cx| cx.notify());
                    }
                },
            ))
            .child(Self::render_bool_row(
                "toggle-reasoning",
                tr.stream_reasoning_title(),
                tr.stream_reasoning_desc(),
                stream_reasoning,
                {
                    let shared = self.shared.clone();
                    let state_entity = state_entity.clone();
                    move |cx| {
                        let mut s = shared.borrow_mut();
                        s.stream_reasoning = !s.stream_reasoning;
                        drop(s);
                        state_entity.update(cx, |_, cx| cx.notify());
                    }
                },
            ))
            .child(
                v_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.9))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Лимиты агента и памяти"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_field(
                                "Потолок токенов долговременной памяти",
                                "Максимум токенов из life/memory.md в системном промпте",
                                &self.memory_token_limit_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Порог сжатия контекста (%)",
                                "Процент заполнения контекста для предупреждения (1–100)",
                                &self.compact_threshold_pct_input,
                            ))),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_field(
                                "Максимум шагов инструментов за ход",
                                "Ограничение вызовов инструментов агентом (0 = без лимита)",
                                &self.max_tool_steps_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Лимит чтения файла (байты)",
                                "Максимальный размер файла для чтения (262144 = 256 КБ)",
                                &self.max_read_file_bytes_input,
                            ))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_server_tab(&mut self) -> AnyElement {
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.9))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Локальный сервер llama-server"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_field(
                                "Хост llama-server",
                                "IP-адрес локального бэкенда",
                                &self.host_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Порт",
                                "TCP порт локального сервера (по умолчанию 8089)",
                                &self.port_input,
                            ))),
                    )
                    .child(Self::render_field(
                        "Таймаут проверки здоровья (сек)",
                        "Максимальное время ожидания ответа /health при запуске модели",
                        &self.health_timeout_input,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_search_tab(
        &mut self,
        search_provider: &str,
        state_entity: &Entity<AppState>,
    ) -> AnyElement {
        let providers = [
            ("cascade", "Каскад"),
            ("tavily", "Tavily"),
            ("parallel", "Parallel"),
            ("exa", "Exa"),
            ("firecrawl", "Firecrawl"),
        ];

        v_flex()
            .gap_4()
            .pb_4()
            .child(
                v_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.9))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Веб-поиск"),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(rems(0.8))
                                    .text_color(COLOR_TEXT_MUTED)
                                    .child("Активный провайдер (Каскад пробует по очереди при ошибке)"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .children(providers.iter().map(|(val, label)| {
                                        let is_sel = search_provider == *val;
                                        let val_str = (*val).to_string();
                                        let shared = self.shared.clone();
                                        let state_entity = state_entity.clone();
                                        let btn = Button::new(format!("search-prov-{}", val))
                                            .with_size(Size::Small)
                                            .label(*label)
                                            .on_click(move |_, _, cx| {
                                                shared.borrow_mut().search_provider =
                                                    val_str.clone();
                                                state_entity.update(cx, |_, cx| cx.notify());
                                            });
                                        if is_sel {
                                            btn.primary()
                                        } else {
                                            btn.outline()
                                        }
                                    })),
                            ),
                    )
                    .child(Self::render_secret_field(
                        "Ключ API Tavily",
                        "Ключ API для поисковика Tavily (скрыт)",
                        &self.tavily_api_key_input,
                    ))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_secret_field(
                                "Ключ API Parallel",
                                "Ключ API для поисковика Parallel",
                                &self.parallel_api_key_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Режим Parallel",
                                "Режим поиска Parallel (fast, basic, advanced, turbo)",
                                &self.parallel_mode_input,
                            ))),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_secret_field(
                                "Ключ API Exa",
                                "Ключ API для поисковика Exa",
                                &self.exa_api_key_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Режим Exa",
                                "Режим поиска Exa (auto, fast, neural, deep)",
                                &self.exa_mode_input,
                            ))),
                    ),
            )
            .child(
                v_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.9))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Firecrawl и база знаний Alexandria"),
                    )
                    .child(Self::render_secret_field(
                        "Ключ API Firecrawl",
                        "Ключ API для скрапинга и базы знаний Alexandria",
                        &self.firecrawl_api_key_input,
                    ))
                    .child(Self::render_field(
                        "Адрес Firecrawl API",
                        "Базовый URL эндпоинта Firecrawl API",
                        &self.firecrawl_api_url_input,
                    ))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_field(
                                "Формат Firecrawl по умолчанию",
                                "Формат скрапинга (auto/markdown, html, links, summary)",
                                &self.firecrawl_mode_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Лимит кредитов в месяц",
                                "Максимальный расход кредитов Firecrawl за месяц",
                                &self.firecrawl_credit_limit_input,
                            ))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_vram_tab(&mut self) -> AnyElement {
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded_lg()
                    .bg(COLOR_BG_ELEVATED)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(
                        div()
                            .text_size(rems(0.9))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Лимиты и защита видеопамяти (VRAM)"),
                    )
                    .child(Self::render_field(
                        "Потолок контекста VRAM (токены)",
                        "Верхний предел контекста в токенах при расчёте нагрузки на видеопамять",
                        &self.max_ctx_ceiling_input,
                    ))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(Self::render_field(
                                "Резерв VRAM для ОС и DWM (МиБ)",
                                "Гарантированный запас видеопамяти под интерфейс Windows",
                                &self.reserve_mib_input,
                            )))
                            .child(div().flex_1().child(Self::render_field(
                                "Порог переполнения в RAM (МиБ)",
                                "Порог предупреждения об утечке весов в системную память",
                                &self.shared_spill_threshold_mib_input,
                            ))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_bool_row(
        id: &'static str,
        title: &'static str,
        hint: &'static str,
        enabled: bool,
        on_toggle: impl Fn(&mut App) + 'static,
    ) -> AnyElement {
        h_flex()
            .justify_between()
            .items_center()
            .p_3()
            .rounded_lg()
            .bg(COLOR_BG_ELEVATED)
            .border_1()
            .border_color(COLOR_BORDER)
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(rems(0.85))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(COLOR_TEXT_MUTED)
                            .child(hint),
                    ),
            )
            .child(
                Switch::new(id)
                    .checked(enabled)
                    .color(COLOR_ACCENT_ORANGE)
                    .with_size(Size::Medium)
                    .on_change(move |_checked, _window, cx| {
                        on_toggle(cx);
                    }),
            )
            .into_any_element()
    }

    pub(super) fn render_field(
        title: &'static str,
        hint: &'static str,
        input: &Entity<InputState>,
    ) -> AnyElement {
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(rems(0.85))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child(title),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child(hint),
            )
            .child(
                div()
                    .rounded_md()
                    .bg(COLOR_BG_INPUT)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(Input::new(input)),
            )
            .into_any_element()
    }

    pub(super) fn render_secret_field(
        title: &'static str,
        hint: &'static str,
        input: &Entity<InputState>,
    ) -> AnyElement {
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(rems(0.85))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child(title),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child(hint),
            )
            .child(
                div()
                    .rounded_md()
                    .bg(COLOR_BG_INPUT)
                    .border_1()
                    .border_color(COLOR_BORDER)
                    .child(Input::new(input).mask_toggle()),
            )
            .into_any_element()
    }
}
