use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Ru,
    En,
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        if code.trim().eq_ignore_ascii_case("en") {
            Self::En
        } else {
            Self::Ru
        }
    }

    #[cfg(test)]
    pub fn is_en(self) -> bool {
        self == Self::En
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Strs(pub Lang);

impl Strs {
    pub fn new(lang: Lang) -> Self {
        Self(lang)
    }

    pub fn pick(self, ru: &'static str, en: &'static str) -> &'static str {
        match self.0 {
            Lang::Ru => ru,
            Lang::En => en,
        }
    }

    pub fn is_en(self) -> bool {
        self.0 == Lang::En
    }

    // Topbar & system menu
    pub fn no_model(self) -> &'static str { self.pick("Модель не выбрана", "No model selected") }
    pub fn srv_running(self) -> &'static str { self.pick("Сервер", "Server") }
    pub fn srv_starting(self) -> &'static str { self.pick("Запуск…", "Starting…") }
    pub fn srv_error(self) -> &'static str { self.pick("Ошибка", "Error") }
    pub fn srv_stopped(self) -> &'static str { self.pick("Офлайн", "Offline") }
    pub fn update_available_short(self) -> &'static str { self.pick("Обновление", "Update") }
    pub fn srv_control(self) -> &'static str { self.pick("Управление сервером", "Server control") }
    pub fn srv_stop_port(self, port: u16) -> String {
        match self.0 {
            Lang::Ru => format!("Остановить сервер (:{port})"),
            Lang::En => format!("Stop server (:{port})"),
        }
    }
    pub fn srv_start(self) -> &'static str { self.pick("Запустить сервер", "Start server") }
    pub fn srv_starting_long(self) -> &'static str { self.pick("Запуск сервера…", "Starting server…") }
    pub fn srv_reset_error(self) -> &'static str { self.pick("Сбросить ошибку сервера", "Clear server error") }
    pub fn srv_error_prefix(self) -> &'static str { self.pick("Ошибка сервера", "Server error") }
    pub fn prepare_mem(self) -> &'static str { self.pick("Очистить память", "Free memory") }
    pub fn vram_label(self) -> &'static str { self.pick("Видеопамять (VRAM)", "Video memory (VRAM)") }
    pub fn ram_label(self) -> &'static str { self.pick("ОЗУ (RAM)", "Memory (RAM)") }

    // Sidebar
    pub fn new_chat(self) -> &'static str { self.pick("Новая сессия", "New chat") }
    pub fn chats(self) -> &'static str { self.pick("Сессии", "Chats") }
    pub fn no_chats(self) -> &'static str { self.pick("Диалогов пока нет", "No chats yet") }
    pub fn working_dir(self) -> &'static str { self.pick("Рабочая папка", "Working folder") }
    pub fn pick_workspace_prompt(self) -> &'static str {
        self.pick("Выберите рабочую папку проекта", "Select project working folder")
    }
    pub fn pick_dir_err(self) -> &'static str { self.pick("Ошибка выбора папки", "Folder selection error") }
    pub fn delete(self) -> &'static str { self.pick("Удалить", "Delete") }
    pub fn settings(self) -> &'static str { self.pick("Настройки", "Settings") }
    pub fn msg_count(self, n: usize) -> String {
        match self.0 {
            Lang::Ru => {
                let rem100 = n % 100;
                let rem10 = n % 10;
                let word = if (11..=14).contains(&rem100) {
                    "сообщений"
                } else if rem10 == 1 {
                    "сообщение"
                } else if (2..=4).contains(&rem10) {
                    "сообщения"
                } else {
                    "сообщений"
                };
                format!("{n} {word}")
            }
            Lang::En => {
                if n == 1 {
                    "1 message".to_string()
                } else {
                    format!("{n} messages")
                }
            }
        }
    }

    // Input & chat
    pub fn send(self) -> &'static str { self.pick("Отправить", "Send") }
    pub fn stop(self) -> &'static str { self.pick("Стоп", "Stop") }

    // Settings modal & tabs
    pub fn settings_title(self) -> &'static str { self.pick("Настройки и диагностика", "Settings & Diagnostics") }
    pub fn back_to_chat(self) -> &'static str { self.pick("Вернуться в чат", "Back to chat") }
    pub fn tab_general(self) -> &'static str { self.pick("Общие", "General") }
    pub fn tab_models(self) -> &'static str { self.pick("Модель", "Model") }
    pub fn tab_server(self) -> &'static str { self.pick("Сервер", "Server") }
    pub fn tab_runtime(self) -> &'static str { self.pick("Движок", "Runtime") }
    pub fn tab_doctor(self) -> &'static str { self.pick("Диагностика", "Diagnostics") }
    pub fn tab_search(self) -> &'static str { self.pick("Инструменты", "Tools") }
    pub fn tab_vram(self) -> &'static str { self.pick("VRAM", "VRAM") }
    pub fn save(self) -> &'static str { self.pick("Сохранить настройки", "Save settings") }
    pub fn language_title(self) -> &'static str { self.pick("Язык интерфейса", "Interface language") }
    pub fn language_desc(self) -> &'static str {
        self.pick(
            "Язык меню, кнопок и системных сообщений Snarta",
            "Language for Snarta menus, buttons, and status messages",
        )
    }
    pub fn autoscroll_title(self) -> &'static str { self.pick("Автопрокрутка чата", "Auto-scroll chat") }
    pub fn autoscroll_desc(self) -> &'static str {
        self.pick(
            "Автоматически следовать за новыми токенами стриминга",
            "Automatically follow incoming streamed tokens",
        )
    }
    pub fn stream_reasoning_title(self) -> &'static str { self.pick("Показывать рассуждения", "Show reasoning") }
    pub fn stream_reasoning_desc(self) -> &'static str {
        self.pick(
            "Отображать блок размышлений модели во время и после ответа",
            "Display the model's thinking block during and after responses",
        )
    }

    // Updater
    pub fn updates_title(self) -> &'static str { self.pick("Обновления Snarta", "Snarta Updates") }
    pub fn updates_check_auto(self) -> &'static str { self.pick("Проверять обновления при запуске", "Check for updates on startup") }
    pub fn updates_check_auto_desc(self) -> &'static str {
        self.pick(
            "Фоновая проверка последних релизов на GitHub",
            "Background check for new releases on GitHub",
        )
    }
    pub fn updates_check_now(self) -> &'static str { self.pick("Проверить обновления", "Check for updates") }
    pub fn updates_checking(self) -> &'static str { self.pick("Проверка…", "Checking…") }
    pub fn updates_up_to_date(self) -> &'static str { self.pick("Установлена последняя версия", "You are on the latest version") }
    pub fn updates_install(self) -> &'static str { self.pick("Установить обновление", "Install update") }
    pub fn updates_downloading(self) -> &'static str {
        self.pick("Загрузка и проверка SHA-256…", "Downloading & verifying SHA-256…")
    }

    // Doctor / GPU
    pub fn gpu_heading(self) -> &'static str { self.pick("Графический ускоритель", "Graphics Accelerator") }
    pub fn gpu_card(self) -> &'static str { self.pick("Видеокарта", "GPU") }
    pub fn gpu_backend(self) -> &'static str { self.pick("Поддерживаемые бэкенды", "Supported backends") }
    pub fn gpu_vram(self) -> &'static str { self.pick("Выделенная VRAM", "Dedicated VRAM") }
    pub fn gpu_gfx(self) -> &'static str { self.pick("Архитектура GFX (AMD)", "GFX target (AMD)") }
    pub fn gpu_not_found(self) -> &'static str { self.pick("Совместимый GPU не обнаружен", "No compatible GPU detected") }
    pub fn no_data(self) -> &'static str { self.pick("Нет данных", "N/A") }
    pub fn gfx_na(self) -> &'static str { self.pick("Не применимо / не определена", "N/A") }
    pub fn paths_heading(self) -> &'static str { self.pick("Рабочие папки и файлы", "Folders & Files") }
    pub fn path_models(self) -> &'static str { self.pick("Модели", "Models") }
    pub fn path_life(self) -> &'static str { self.pick("Память и сессии", "Memory & Sessions") }
    pub fn path_cfg(self) -> &'static str { self.pick("Конфигурация", "Config") }
    pub fn path_logs(self) -> &'static str { self.pick("Журналы и логи", "Logs") }

    // Runtime modal
    pub fn rt_installed(self) -> &'static str { self.pick("Установленные сборки", "Installed builds") }
    pub fn rt_clean_old(self) -> &'static str { self.pick("Очистить старые", "Clean old") }
    pub fn rt_none_installed(self) -> &'static str { self.pick("Нет установленных сборок llama.cpp.", "No llama.cpp builds installed.") }
    pub fn rt_last_good(self) -> &'static str { self.pick("Последняя рабочая", "Last known good") }
    pub fn rt_active(self) -> &'static str { self.pick("Активная", "Active") }
    pub fn rt_set_active(self) -> &'static str { self.pick("Сделать активным", "Set active") }
    pub fn rt_available(self) -> &'static str { self.pick("Доступные релизы (GitHub)", "Available releases (GitHub)") }
    pub fn rt_searching(self) -> &'static str { self.pick("Поиск…", "Searching…") }
    pub fn rt_check(self) -> &'static str { self.pick("Проверить обновления", "Check updates") }
    pub fn rt_hint(self) -> &'static str {
        self.pick(
            "Нажмите «Проверить обновления», чтобы найти свежие сборки CUDA (NVIDIA), ROCm HIP (AMD) или Vulkan.",
            "Click \"Check updates\" to fetch the latest CUDA (NVIDIA), ROCm HIP (AMD), or Vulkan builds.",
        )
    }
    pub fn rt_installed_badge(self) -> &'static str { self.pick("Установлена", "Installed") }
    pub fn rt_install(self) -> &'static str { self.pick("Установить", "Install") }
    pub fn rt_installing(self) -> &'static str { self.pick("Установка…", "Installing…") }

    // Shared status helpers
    pub fn working_dir_title(self) -> &'static str { self.pick("Рабочая папка по умолчанию (проект)", "Default working folder (project)") }
    pub fn working_dir_desc(self) -> &'static str {
        self.pick(
            "Стартовая папка, в которой запускаются инструменты модели (exec, read_file, glob_files и др.). Это не изоляция — модель всё ещё может работать с другими путями.",
            "Starting folder for model tools (exec, read_file, glob_files, etc.). This is not a sandbox; the model can still access other paths.",
        )
    }
    pub fn choose_ellipsis(self) -> &'static str { self.pick("Выбрать…", "Browse…") }
    pub fn reset(self) -> &'static str { self.pick("Сбросить", "Reset") }
    pub fn active_now(self) -> &'static str { self.pick("Сейчас активна", "Currently active") }
    pub fn default_persona_title(self) -> &'static str { self.pick("Персона по умолчанию", "Default persona") }
    pub fn default_persona_desc(self) -> &'static str {
        self.pick(
            "Активная персона, загружаемая при старте новой сессии",
            "Persona loaded when starting a new session",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lang_codes_safely() {
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code("EN"), Lang::En);
        assert!(Lang::from_code("en").is_en());
        assert_eq!(Lang::from_code("ru"), Lang::Ru);
        assert_eq!(Lang::from_code("unknown"), Lang::Ru);
        assert_eq!(Strs::new(Lang::En).settings(), "Settings");
        assert_eq!(Strs::new(Lang::Ru).settings(), "Настройки");
        assert_eq!(Strs::new(Lang::En).msg_count(1), "1 message");
        assert_eq!(Strs::new(Lang::En).msg_count(3), "3 messages");
        assert_eq!(Strs::new(Lang::Ru).msg_count(1), "1 сообщение");
        assert_eq!(Strs::new(Lang::Ru).msg_count(2), "2 сообщения");
        assert_eq!(Strs::new(Lang::Ru).msg_count(5), "5 сообщений");
    }
}
