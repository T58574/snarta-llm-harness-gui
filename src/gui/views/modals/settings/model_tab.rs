use super::{SettingsModal, SettingsState};
use crate::gguf::ReasoningMode;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_ACCENT_BLUE, COLOR_ACCENT_BLUE_MUTED, COLOR_ACCENT_GREEN, COLOR_BG_ELEVATED,
    COLOR_BORDER, COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY,
};
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Sizable, Size, h_flex, v_flex};

impl SettingsModal {
    pub(super) fn render_models_tab(
        &mut self,
        state_entity: &Entity<AppState>,
        cx: &mut App,
    ) -> AnyElement {
        let (available_models, has_override, default_settings, models_dir) = {
            let st = state_entity.read(cx);
            let sel = self.shared.borrow().selected_model.clone();
            let has_ov = sel
                .as_deref()
                .is_some_and(|name| st.cfg.models.contains_key(name));
            (
                st.available_models.clone(),
                has_ov,
                st.cfg.model_defaults.clone(),
                st.paths.models_dir(),
            )
        };

        let (
            selected_model,
            kv_type,
            flash_attn,
            mlock,
            mmap,
            prompt_cache,
            reasoning_effort,
            reasoning_preserve,
            mmproj_mode,
            mtp_mode,
            lora_mode,
        ) = {
            let s = self.shared.borrow();
            (
                s.selected_model.clone(),
                s.kv_type.clone(),
                s.flash_attn,
                s.mlock,
                s.mmap,
                s.prompt_cache,
                s.reasoning_effort.clone(),
                s.reasoning_preserve,
                s.mmproj_mode.clone(),
                s.mtp_mode.clone(),
                s.lora_mode.clone(),
            )
        };

        let selected_meta = selected_model
            .as_deref()
            .and_then(|name| available_models.iter().find(|m| m.file_name == name))
            .cloned();

        v_flex()
            .gap_4()
            .child(self.render_model_target_selector(
                &available_models,
                selected_model.as_deref(),
                has_override,
                &default_settings,
                state_entity,
            ))
            .children(selected_meta.as_ref().map(Self::render_detected_info))
            .child(self.render_reasoning_section(
                &reasoning_effort,
                reasoning_preserve,
                selected_meta.as_ref().map(|m| m.reasoning_mode),
                state_entity,
            ))
            .child(self.render_sampling_section())
            .child(self.render_launch_section(
                &kv_type,
                flash_attn,
                mlock,
                mmap,
                prompt_cache,
                &mmproj_mode,
                &mtp_mode,
                &lora_mode,
                &models_dir,
                state_entity,
                cx,
            ))
            .into_any_element()
    }

    fn render_model_target_selector(
        &self,
        available_models: &[crate::gguf::GgufMeta],
        selected_model: Option<&str>,
        has_override: bool,
        default_settings: &crate::config::ModelSettings,
        state_entity: &Entity<AppState>,
    ) -> AnyElement {
        v_flex()
            .gap_2()
            .p_3()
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
                            .text_size(rems(0.9))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Локальные модели"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .children(if has_override {
                                let modal = self.clone();
                                let state_entity = state_entity.clone();
                                let defaults_copy = default_settings.clone();
                                Some(
                                    Button::new("reset-model-override-btn")
                                        .outline()
                                        .with_size(Size::Small)
                                        .label("Сбросить к общим")
                                        .on_click(move |_, window, cx| {
                                            let sel = modal.shared.borrow().selected_model.clone();
                                            if let Some(name) = sel {
                                                state_entity.update(cx, |s, cx| {
                                                    let mut next = s.cfg.clone();
                                                    next.models.remove(&name);
                                                    let restarted = s.apply_updated_config(next);
                                                    let _ = s.save_config();
                                                    modal.shared.borrow_mut().save_notice = Some(
                                                        if restarted {
                                                            "Индивидуальные настройки сброшены, сервер перезапускается"
                                                        } else {
                                                            "Индивидуальные настройки сброшены к общим"
                                                        }
                                                        .to_string(),
                                                    );
                                                    cx.notify();
                                                });
                                                modal.load_model_settings_into_inputs(
                                                    &defaults_copy,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                )
                            } else {
                                None
                            })
                            .child(
                                Button::new("rescan-models-settings-btn")
                                    .outline()
                                    .with_size(Size::Small)
                                    .icon(icons::refresh())
                                    .label("Обновить")
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            state_entity.update(cx, |s, cx| {
                                                s.rescan_models();
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child("Выберите общие настройки по умолчанию или конкретную модель"),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child({
                        let is_def = selected_model.is_none();
                        let modal = self.clone();
                        let state_entity = state_entity.clone();
                        let btn = Button::new("target-model-defaults")
                            .with_size(Size::Small)
                            .label("По умолчанию для всех")
                            .on_click(move |_, window, cx| {
                                modal.shared.borrow_mut().selected_model = None;
                                let ms = state_entity.read(cx).cfg.model_defaults.clone();
                                modal.load_model_settings_into_inputs(&ms, window, cx);
                                state_entity.update(cx, |_, cx| cx.notify());
                            });
                        if is_def { btn.primary() } else { btn.outline() }
                    })
                    .children(available_models.iter().map(|m| {
                        let fname = m.file_name.clone();
                        let is_sel = selected_model == Some(fname.as_str());
                        let label = fname.trim_end_matches(".gguf").to_string();
                        let modal = self.clone();
                        let state_entity = state_entity.clone();
                        let btn = Button::new(format!("target-model-{}", fname))
                            .with_size(Size::Small)
                            .label(label)
                            .on_click(move |_, window, cx| {
                                modal.shared.borrow_mut().selected_model = Some(fname.clone());
                                let ms = state_entity.read(cx).cfg.model_settings(&fname);
                                modal.load_model_settings_into_inputs(&ms, window, cx);
                                state_entity.update(cx, |_, cx| cx.notify());
                            });
                        if is_sel { btn.primary() } else { btn.outline() }
                    })),
            )
            .into_any_element()
    }

    fn render_detected_info(meta: &crate::gguf::GgufMeta) -> AnyElement {
        let size_gib = meta.total_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let ctx_k = meta.context_length / 1024;
        let has_mtp =
            meta.has_mtp() || crate::server::args::find_matching_mtp_layer(&meta.path).is_some();
        let has_mmproj = crate::server::args::find_matching_mmproj(&meta.path).is_some();
        let auto_ncmoe = crate::server::args::detect_optimal_ncmoe_from_name(&meta.file_name);

        let (reasoning_text, reasoning_accent) = match meta.reasoning_mode {
            ReasoningMode::Toggleable => (
                "Рассуждения: поддерживается переключение и выбор уровня",
                true,
            ),
            ReasoningMode::ForcedInTemplate => (
                "Рассуждения: зашиты в шаблон GGUF без переключателя enable_thinking",
                true,
            ),
            ReasoningMode::None => ("Рассуждения: маркеры в шаблоне GGUF не обнаружены", false),
        };

        v_flex()
            .gap_1p5()
            .p_3()
            .rounded_lg()
            .bg(COLOR_ACCENT_BLUE_MUTED)
            .border_1()
            .border_color(COLOR_ACCENT_BLUE.opacity(0.45))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(icons::cpu().size(px(14.0)).text_color(COLOR_ACCENT_BLUE))
                    .child(
                        div()
                            .text_size(rems(0.85))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child(format!(
                                "В файле: {} · {} · {:.2} ГБ · контекст {}k",
                                meta.architecture, meta.quant_label, size_gib, ctx_k
                            )),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .text_size(rems(0.78))
                    .child(
                        div()
                            .text_color(if reasoning_accent {
                                COLOR_ACCENT_BLUE
                            } else {
                                COLOR_TEXT_MUTED
                            })
                            .child(reasoning_text),
                    )
                    .child(
                        div()
                            .text_color(if has_mtp {
                                COLOR_ACCENT_GREEN
                            } else {
                                COLOR_TEXT_MUTED
                            })
                            .child(if has_mtp {
                                "MTP: обнаружен"
                            } else {
                                "MTP: нет"
                            }),
                    )
                    .child(
                        div()
                            .text_color(if has_mmproj {
                                COLOR_ACCENT_GREEN
                            } else {
                                COLOR_TEXT_MUTED
                            })
                            .child(if has_mmproj {
                                "Зрение mmproj: обнаружен"
                            } else {
                                "Зрение mmproj: нет"
                            }),
                    )
                    .children(auto_ncmoe.map(|nc| {
                        div()
                            .text_color(COLOR_ACCENT_BLUE)
                            .child(format!("Авто MoE: -ncmoe {nc}"))
                    })),
            )
            .into_any_element()
    }

    fn render_reasoning_section(
        &self,
        reasoning_effort: &str,
        reasoning_preserve: bool,
        detected_mode: Option<ReasoningMode>,
        state_entity: &Entity<AppState>,
    ) -> AnyElement {
        let levels = [
            ("off", "Выкл"),
            ("low", "Низкий"),
            ("medium", "Средний"),
            ("high", "Высокий"),
            ("xhigh", "Максимум"),
        ];

        let hint = match detected_mode {
            Some(ReasoningMode::ForcedInTemplate) if reasoning_effort == "off" => {
                "Внимание: в GGUF шаблоне этой модели тег рассуждений прописан без условия enable_thinking. Если модель продолжит думать после отключения, потребуется вернуть стандартный шаблон GGUF"
            }
            Some(ReasoningMode::Toggleable) => {
                "Доступные режимы: отключение и выбор глубины рассуждений через флаги сервера и параметры шаблона"
            }
            _ => "Управление глубиной рассуждений для поддерживающих моделей",
        };

        v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(COLOR_BG_ELEVATED)
            .border_1()
            .border_color(COLOR_BORDER)
            .child(
                div()
                    .text_size(rems(0.9))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child("Рассуждения"),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child(hint),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(levels.iter().map(|(val, label)| {
                        let is_sel = reasoning_effort == *val;
                        let val_str = (*val).to_string();
                        let shared = self.shared.clone();
                        let state_entity = state_entity.clone();
                        let btn = Button::new(format!("reasoning-opt-{}", val))
                            .with_size(Size::Small)
                            .label(*label)
                            .on_click(move |_, _, cx| {
                                shared.borrow_mut().reasoning_effort = val_str.clone();
                                state_entity.update(cx, |_, cx| cx.notify());
                            });
                        if is_sel { btn.primary() } else { btn.outline() }
                    })),
            )
            .child(self.render_model_bool_toggle(
                "toggle-reasoning-preserve",
                "Сохранять рассуждения в контексте",
                "Передавать прошлые размышления модели обратно в историю сообщений",
                reasoning_preserve,
                state_entity,
                |s| &mut s.reasoning_preserve,
            ))
            .into_any_element()
    }

    fn render_sampling_section(&self) -> AnyElement {
        v_flex()
            .gap_2p5()
            .p_3()
            .rounded_lg()
            .bg(COLOR_BG_ELEVATED)
            .border_1()
            .border_color(COLOR_BORDER)
            .child(
                div()
                    .text_size(rems(0.9))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child("Параметры генерации"),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child("Применяются сразу со следующего сообщения без перезапуска сервера"),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(Self::render_field(
                        "Температура",
                        "Случайность генерации, например 1.0",
                        &self.temperature_input,
                    )))
                    .child(div().flex_1().child(Self::render_field(
                        "Top K",
                        "Ограничение выборки по K лучшим токенам",
                        &self.top_k_input,
                    ))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(Self::render_field(
                        "Top P",
                        "Ядерная выборка, например 0.95",
                        &self.top_p_input,
                    )))
                    .child(div().flex_1().child(Self::render_field(
                        "Min P",
                        "Нижний порог вероятности, например 0.0",
                        &self.min_p_input,
                    ))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(Self::render_field(
                        "Штраф за повторы",
                        "Для моделей с MTP рекомендуется 1.0",
                        &self.repeat_penalty_input,
                    )))
                    .child(div().flex_1().child(Self::render_field(
                        "Максимум токенов ответа",
                        "Ограничение длины одного ответа модели",
                        &self.max_tokens_input,
                    ))),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_launch_section(
        &self,
        kv_type: &str,
        flash_attn: bool,
        mlock: bool,
        mmap: bool,
        prompt_cache: bool,
        mmproj_mode: &str,
        mtp_mode: &str,
        lora_mode: &str,
        models_dir: &std::path::Path,
        state_entity: &Entity<AppState>,
        cx: &App,
    ) -> AnyElement {
        let kv_types = ["f16", "q8_0", "q4_0"];
        let mmproj_files = crate::server::args::list_matching_aux_gguf(models_dir, "mmproj");
        let mtp_files = crate::server::args::list_matching_aux_gguf(models_dir, "mtp");
        let lora_files = crate::server::args::list_lora_gguf(models_dir);

        v_flex()
            .gap_2p5()
            .p_3()
            .rounded_lg()
            .bg(COLOR_BG_ELEVATED)
            .border_1()
            .border_color(COLOR_BORDER)
            .child(
                div()
                    .text_size(rems(0.9))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child("Параметры запуска движка"),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child("При изменении этих параметров сервер перезапускается автоматически"),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(Self::render_field(
                        "Размер контекста",
                        "Окно контекста в токенах, например 32000",
                        &self.ctx_input,
                    )))
                    .child(div().flex_1().child(Self::render_field(
                        "Слои на GPU",
                        "Количество слоев для выгрузки на видеокарту",
                        &self.ngl_input,
                    ))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(Self::render_field(
                        "Размер пакета",
                        "Логический размер батча, например 2048",
                        &self.batch_input,
                    )))
                    .child(div().flex_1().child(Self::render_field(
                        "Физический микробатч",
                        "Микробатч вычислений на GPU, например 512",
                        &self.ubatch_input,
                    ))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(rems(0.85))
                            .font_weight(FontWeight::BOLD)
                            .text_color(COLOR_TEXT_PRIMARY)
                            .child("Квантование KV-кэша"),
                    )
                    .child(
                        h_flex().gap_1p5().children(kv_types.iter().map(|kv| {
                            let is_sel = kv_type == *kv;
                            let kv_str = (*kv).to_string();
                            let shared = self.shared.clone();
                            let state_entity = state_entity.clone();
                            let btn = Button::new(format!("kv-type-{}", kv))
                                .with_size(Size::Small)
                                .label(*kv)
                                .on_click(move |_, _, cx| {
                                    shared.borrow_mut().kv_type = kv_str.clone();
                                    state_entity.update(cx, |_, cx| cx.notify());
                                });
                            if is_sel { btn.primary() } else { btn.outline() }
                        })),
                    ),
            )
            .child(self.render_model_bool_toggle(
                "toggle-flash-attn",
                "Flash Attention",
                "Ускорение и экономия памяти внимания на поддерживаемых GPU",
                flash_attn,
                state_entity,
                |s| &mut s.flash_attn,
            ))
            .child(self.render_model_bool_toggle(
                "toggle-mlock",
                "Удержание в памяти mlock",
                "Блокировать веса модели в оперативной памяти без выгрузки в файл подкачки",
                mlock,
                state_entity,
                |s| &mut s.mlock,
            ))
            .child(self.render_model_bool_toggle(
                "toggle-mmap",
                "Отображение файла mmap",
                "Быстрая загрузка весов через отображение файла в память",
                mmap,
                state_entity,
                |s| &mut s.mmap,
            ))
            .child(self.render_model_bool_toggle(
                "toggle-prompt-cache",
                "Кэширование промпта на диск",
                "Сохранять состояние KV-кэша системного промпта между запусками",
                prompt_cache,
                state_entity,
                |s| &mut s.prompt_cache,
            ))
            .child(self.render_aux_mode_selector(
                "mmproj",
                "Проектор зрения mmproj",
                "Вкл / Выкл / Автопоиск подходящего mmproj-*.gguf или выбор конкретного файла",
                mmproj_mode,
                &mmproj_files,
                &self.mmproj_input,
                state_entity,
                |s| &mut s.mmproj_mode,
                cx,
            ))
            .child(self.render_aux_mode_selector(
                "mtp",
                "Спекулятивный драфт MTP",
                "Вкл / Выкл (в т.ч. встроенного MTP) / Авто / Выбор файла mtp-*.gguf",
                mtp_mode,
                &mtp_files,
                &self.mtp_input,
                state_entity,
                |s| &mut s.mtp_mode,
                cx,
            ))
            .child(self.render_lora_selector(
                lora_mode,
                &lora_files,
                &self.lora_input,
                state_entity,
                cx,
            ))
            .child(Self::render_field(
                "Дополнительные аргументы сервера",
                "Произвольные флаги запуска, например -ncmoe 18",
                &self.extra_args_input,
            ))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_aux_mode_selector(
        &self,
        id_prefix: &'static str,
        title: &'static str,
        hint: &'static str,
        current_mode: &str,
        available_files: &[String],
        input: &Entity<gpui_component::input::InputState>,
        state_entity: &Entity<AppState>,
        field: fn(&mut SettingsState) -> &mut String,
        cx: &App,
    ) -> AnyElement {
        let modes = [
            ("on", "Вкл"),
            ("none", "Выкл"),
            ("auto", "Авто"),
            ("custom", "Выбор"),
        ];
        let current_val = input.read(cx).value().trim().to_string();

        let mut container = v_flex()
            .gap_1p5()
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
            .child(h_flex().gap_1p5().children(modes.iter().map(|(key, label)| {
                let is_sel = current_mode == *key;
                let key_str = (*key).to_string();
                let shared = self.shared.clone();
                let state_entity = state_entity.clone();
                let btn = Button::new(format!("{id_prefix}-mode-{key}"))
                    .with_size(Size::Small)
                    .label(*label)
                    .on_click(move |_, _, cx| {
                        let mut s = shared.borrow_mut();
                        *field(&mut s) = key_str.clone();
                        drop(s);
                        state_entity.update(cx, |_, cx| cx.notify());
                    });
                if is_sel { btn.primary() } else { btn.outline() }
            })));

        if current_mode == "custom" {
            if !available_files.is_empty() {
                container = container.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(available_files.iter().map(|fname| {
                            let is_sel = current_val == *fname;
                            let fname_clone = fname.clone();
                            let inp = input.clone();
                            let state_entity = state_entity.clone();
                            let btn = Button::new(format!("{id_prefix}-file-{fname}"))
                                .with_size(Size::Small)
                                .label(fname.clone())
                                .on_click(move |_, window, cx| {
                                    inp.update(cx, |s, cx| {
                                        s.set_value(fname_clone.clone(), window, cx);
                                    });
                                    state_entity.update(cx, |_, cx| cx.notify());
                                });
                            if is_sel { btn.primary() } else { btn.outline() }
                        })),
                );
            }
            container = container.child(gpui_component::input::Input::new(input));
        }

        container.into_any_element()
    }

    fn render_lora_selector(
        &self,
        current_mode: &str,
        available_files: &[String],
        input: &Entity<gpui_component::input::InputState>,
        state_entity: &Entity<AppState>,
        cx: &App,
    ) -> AnyElement {
        let modes = [("none", "Выкл"), ("custom", "Выбор")];
        let current_val = input.read(cx).value().trim().to_string();

        let mut container = v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_size(rems(0.85))
                    .font_weight(FontWeight::BOLD)
                    .text_color(COLOR_TEXT_PRIMARY)
                    .child("Адаптер LoRA"),
            )
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(COLOR_TEXT_MUTED)
                    .child("Дополнительные слои LoRA (.gguf из папки models; можно несколько через запятую или с весом file.gguf:0.8)"),
            )
            .child(h_flex().gap_1p5().children(modes.iter().map(|(key, label)| {
                let is_sel = if *key == "none" {
                    current_mode == "none"
                } else {
                    current_mode != "none"
                };
                let key_str = (*key).to_string();
                let shared = self.shared.clone();
                let state_entity = state_entity.clone();
                let btn = Button::new(format!("lora-mode-{key}"))
                    .with_size(Size::Small)
                    .label(*label)
                    .on_click(move |_, _, cx| {
                        shared.borrow_mut().lora_mode = key_str.clone();
                        state_entity.update(cx, |_, cx| cx.notify());
                    });
                if is_sel { btn.primary() } else { btn.outline() }
            })));

        if current_mode != "none" {
            if !available_files.is_empty() {
                container = container.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(available_files.iter().map(|fname| {
                            let is_sel = current_val == *fname;
                            let fname_clone = fname.clone();
                            let inp = input.clone();
                            let state_entity = state_entity.clone();
                            let btn = Button::new(format!("lora-file-{fname}"))
                                .with_size(Size::Small)
                                .label(fname.clone())
                                .on_click(move |_, window, cx| {
                                    inp.update(cx, |s, cx| {
                                        s.set_value(fname_clone.clone(), window, cx);
                                    });
                                    state_entity.update(cx, |_, cx| cx.notify());
                                });
                            if is_sel { btn.primary() } else { btn.outline() }
                        })),
                );
            }
            container = container.child(gpui_component::input::Input::new(input));
        }

        container.into_any_element()
    }

    fn render_model_bool_toggle(
        &self,
        id: &'static str,
        title: &'static str,
        hint: &'static str,
        enabled: bool,
        state_entity: &Entity<AppState>,
        field: fn(&mut SettingsState) -> &mut bool,
    ) -> AnyElement {
        let shared = self.shared.clone();
        let state_entity = state_entity.clone();
        Self::render_bool_row(id, title, hint, enabled, move |cx| {
            let mut s = shared.borrow_mut();
            let flag = field(&mut s);
            *flag = !*flag;
            drop(s);
            state_entity.update(cx, |_, cx| cx.notify());
        })
    }
}
