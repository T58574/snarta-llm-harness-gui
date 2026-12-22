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

    pub fn code(self) -> &'static str {
        match self {
            Self::Ru => "ru",
            Self::En => "en",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ru => "Русский",
            Self::En => "English",
        }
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

    // Topbar & status
    pub fn no_model(self) -> &'static str { self.pick("Модель не выбрана", "No model selected") }
    pub fn srv_running(self) -> &'static str { self.pick("Сервер", "Server") }
    pub fn srv_starting(self) -> &'static str { self.pick("Запуск…", "Starting…") }
    pub fn srv_error(self) -> &'static str { self.pick("Ошибка", "Error") }
    pub fn srv_stopped(self) -> &'static str { self.pick("Офлайн", "Offline") }
    pub fn update_available_short(self) -> &'static str { self.pick("Обновление", "Update") }

    // Sidebar
    pub fn new_chat(self) -> &'static str { self.pick("Новый чат", "New chat") }
    pub fn chats(self) -> &'static str { self.pick("Чаты", "Chats") }
    pub fn no_chats(self) -> &'static str { self.pick("Чатов пока нет", "No chats yet") }
    pub fn working_dir(self) -> &'static str { self.pick("Рабочая папка", "Working folder") }
    pub fn delete_confirm(self) -> &'static str { self.pick("Удалить?", "Delete?") }
    pub fn settings(self) -> &'static str { self.pick("Настройки", "Settings") }
    pub fn models(self) -> &'static str { self.pick("Модели", "Models") }
    pub fn personas(self) -> &'static str { self.pick("Персоны", "Personas") }
    pub fn prepare(self) -> &'static str { self.pick("Подготовка", "Prepare") }
    pub fn stop_server(self) -> &'static str { self.pick("Остановить", "Stop") }
    pub fn start_server(self) -> &'static str { self.pick("Запустить", "Start") }

    // Chat / Input
    pub fn input_placeholder(self) -> &'static str {
        self.pick("Напишите сообщение… (Enter — отправить, Shift+Enter — новая строка)", "Type a message… (Enter to send, Shift+Enter for newline)")
    }
    pub fn send(self) -> &'static str { self.pick("Отправить", "Send") }
    pub fn stop(self) -> &'static str { self.pick("Стоп", "Stop") }
    pub fn reasoning(self) -> &'static str { self.pick("Рассуждения", "Reasoning") }
    pub fn copy(self) -> &'static str { self.pick("Копировать", "Copy") }
    pub fn copied(self) -> &'static str { self.pick("Скопировано", "Copied") }
    pub fn edit(self) -> &'static str { self.pick("Изменить", "Edit") }
    pub fn retry(self) -> &'static str { self.pick("Повторить", "Retry") }
    pub fn attach_image(self) -> &'static str { self.pick("Изображение", "Image") }

    // Settings modal & tabs
    pub fn tab_general(self) -> &'static str { self.pick("Общие", "General") }
    pub fn tab_models(self) -> &'static str { self.pick("Модель", "Model") }
    pub fn tab_server(self) -> &'static str { self.pick("Сервер", "Server") }
    pub fn tab_runtime(self) -> &'static str { self.pick("Среда", "Runtime") }
    pub fn tab_doctor(self) -> &'static str { self.pick("Диагностика", "Diagnostics") }
    pub fn tab_search(self) -> &'static str { self.pick("Поиск и API", "Search & API") }
    pub fn tab_vram(self) -> &'static str { self.pick("Память", "VRAM") }
    pub fn save(self) -> &'static str { self.pick("Сохранить", "Save") }
    pub fn save_and_restart(self) -> &'static str { self.pick("Сохранить и перезапустить", "Save & restart") }
    pub fn close(self) -> &'static str { self.pick("Закрыть", "Close") }
    pub fn saved_notice(self) -> &'static str { self.pick("Настройки сохранены", "Settings saved") }
    pub fn choose_ellipsis(self) -> &'static str { self.pick("Выбрать…", "Browse…") }
    pub fn reset(self) -> &'static str { self.pick("Сбросить", "Reset") }
    pub fn language_title(self) -> &'static str { self.pick("Язык интерфейса", "Interface language") }
    pub fn language_desc(self) -> &'static str { self.pick("Язык меню, кнопок и системных сообщений Snarta", "Language for Snarta menus, buttons, and status messages") }
    pub fn working_dir_title(self) -> &'static str { self.pick("Рабочая папка по умолчанию (проект)", "Default working folder (project)") }
    pub fn working_dir_desc(self) -> &'static str {
        self.pick(
            "Стартовая папка, в которой запускаются инструменты модели (exec, read_file, glob_files и др.). Это не изоляция — модель всё ещё может работать с другими путями.",
            "Starting folder for model tools (exec, read_file, glob_files, etc.). This is not a sandbox; the model can still access other paths.",
        )
    }
    pub fn active_now(self) -> &'static str { self.pick("Сейчас активна", "Currently active") }
    pub fn default_persona_title(self) -> &'static str { self.pick("Персона по умолчанию", "Default persona") }
    pub fn default_persona_desc(self) -> &'static str { self.pick("Активная персона, загружаемая при старте новой сессии", "Persona loaded when starting a new session") }
    pub fn autoscroll_title(self) -> &'static str { self.pick("Автопрокрутка чата", "Auto-scroll chat") }
    pub fn autoscroll_desc(self) -> &'static str { self.pick("Автоматически следовать за новыми токенами стриминга", "Automatically follow incoming streamed tokens") }
    pub fn stream_reasoning_title(self) -> &'static str { self.pick("Показывать рассуждения", "Show reasoning") }
    pub fn stream_reasoning_desc(self) -> &'static str { self.pick("Отображать блок размышлений модели во время и после ответа", "Display the model's thinking block during and after responses") }

    // Updater
    pub fn updates_title(self) -> &'static str { self.pick("Обновления Snarta", "Snarta Updates") }
    pub fn updates_check_auto(self) -> &'static str { self.pick("Проверять обновления при запуске", "Check for updates on startup") }
    pub fn updates_check_auto_desc(self) -> &'static str { self.pick("Фоновая проверка последних релизов на GitHub", "Background check for new releases on GitHub") }
    pub fn updates_check_now(self) -> &'static str { self.pick("Проверить обновления", "Check for updates") }
    pub fn updates_checking(self) -> &'static str { self.pick("Проверка…", "Checking…") }
    pub fn updates_up_to_date(self) -> &'static str { self.pick("Установлена последняя версия", "You are on the latest version") }
    pub fn updates_install(self) -> &'static str { self.pick("Установить обновление", "Install update") }
    pub fn updates_downloading(self) -> &'static str { self.pick("Загрузка и проверка SHA-256…", "Downloading & verifying SHA-256…") }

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
    pub fn rt_no_old(self) -> &'static str { self.pick("Старых сборок для удаления не найдено", "No old builds to remove") }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lang_codes_safely() {
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code("EN"), Lang::En);
        assert_eq!(Lang::from_code("ru"), Lang::Ru);
        assert_eq!(Lang::from_code("unknown"), Lang::Ru);
        assert_eq!(Strs::new(Lang::En).settings(), "Settings");
        assert_eq!(Strs::new(Lang::Ru).settings(), "Настройки");
    }
}
