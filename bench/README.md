# Бенчмарки Snarta

В корне `bench/` оставлены запускаемые скрипты на стандартной библиотеке Python 3 (внешние пакеты не нужны; `matplotlib` опционален для PNG-графиков):

| Файл / папка | Назначение | Когда запускать |
|---|---|---|
| `bench/bench_tui.py` | Интерактивное меню (TUI) поверх всех режимов | Когда удобно выбрать модель, датасет, `-ncmoe` и ризонинг стрелками |
| `bench/bench_mmlu.py` | Оценка качества и скорости на датасетах (MMLU, RuMMLU, Hardcore, свои JSON/CSV) | Когда нужно сравнить точность моделей/квантов или проверить ризонинг |
| `bench/bench_ncmoe.py` | Подбор оптимального `-ncmoe` для MoE-моделей | Когда нужно найти максимальный `tok/s` для новой MoE-модели |
| `bench/bench_ctx_stress.py` | Стресс-тест максимального контекста (`-c`) с реальным заполнением KV и needle-проверкой | Когда нужно узнать реальный потолок контекста и скорость `pp/tg` на полном KV |
| `bench/data/` | Встроенные наборы вопросов (`.json`) и пользовательские тесты | Сюда класть свои датасеты |
| `bench/lib/` | Внутренние модули (парсер датасетов, графики, TUI, резолвер ризонинга) | Напрямую не запускаются |

Отчеты сохраняются в `bench/reports/` (`.md`, `.json`, `_dashboard.html`, опционально `_chart.png`).

---

## Быстрый старт для Qwen4 (с ризонингом и `-ncmoe`)

Шаблон Qwen4 принимает только уровни `reasoning_effort` из набора `xhigh`, `high`, `low`, `off` (значения `medium` и строка `none` вызывают HTTP 500 в Jinja). Все три скрипта автоматически читают шаблон из GGUF:
- при `--reasoning off` флаг `--reasoning-effort` не передается вообще;
- при `--reasoning on` и `--reasoning-effort auto` (по умолчанию) используется дефолт шаблона модели (`high` у Qwen4);
- при запросе неподдерживаемого уровня (например, `medium` на Qwen4) уровень автоматически маппится на ближайший поддерживаемый (`high`).

### 1. Проверка качества Qwen4 на RuMMLU с ризонингом и `-ncmoe 18`

```powershell
python bench/bench_mmlu.py `
  -m "target\release\models\Qwen4-35B-A3B-Q4_K_M.gguf" `
  --dataset rummlu `
  --ncmoe 18 `
  --reasoning on `
  --reasoning-effort high `
  --max-tokens 1024
```

(Для короткого дымового прогона на 5 вопросах добавьте `--limit 5`.)

### 2. Подбор оптимального `-ncmoe` для Qwen4 с ризонингом

```powershell
python bench/bench_ncmoe.py `
  -m "target\release\models\Qwen4-35B-A3B-Q4_K_M.gguf" `
  --ncmoe "14,16,18,20,22" `
  --reasoning on `
  --reasoning-effort high `
  --max-tokens 256 `
  --runs 2 `
  --cooldown 4
```

### 3. Стресс-тест максимального контекста Qwen4 (`bench_ctx_stress.py`)

Последовательно поднимает `llama-server` с растущим `-c`, заполняет ~85% окна калиброванным через `/tokenize` промптом со спрятанным кодом (`NEEDLE_CODE`), замеряет реальный `pp tok/s`, `tg tok/s`, время prefill и останавливается при первом OOM:

```powershell
python bench/bench_ctx_stress.py `
  -m "target\release\models\Qwen4-35B-A3B-Q4_K_M.gguf" `
  --contexts "32k,48k,64k,80k,96k,128k" `
  --ncmoe 18 `
  --kv-type q8_0 `
  --fill-ratio 0.85 `
  --reasoning off
```

(Для проверки в режиме с ризонингом добавьте `--reasoning on --reasoning-effort low --max-tokens 512`.)

### 4. Интерактивный TUI

```powershell
python bench/bench_tui.py
python bench/bench_tui.py --dataset rummlu
python bench/bench_tui.py --mock
```

В меню `Up/Down` переключают пункты, `Space` / `a` выбирают модели, `Left/Right` меняют датасет и настройки (`Reasoning Mode`: `off`, `auto`, `low`, `medium`, `high`, `xhigh`), а `O` на экране итогов открывает HTML-дашборд.

---

## Справочник по скриптам

### `bench/bench_mmlu.py` — качество и скорость

Встроенные датасеты (`--dataset`):
- `mmlu` (`bench/data/mmlu_sample.json`): 100 вопросов English MMLU (`STEM`, `Humanities`, `Social Sciences`, `Other`). Флаг `--download-official` загружает полный архив Hendrycks (57 предметов).
- `rummlu` (`bench/data/rummlu_sample.json`): 120 вопросов на русском (`STEM`, `Humanities`, `Social Sciences`, `Russian Language & Culture`, `IT Edge Cases`).
- `hardcore` (`bench/data/hardcore_stress_sample.json`): 100 сложных задач с логическими ловушками для сравнения квантов.
- Пользовательские файлы в `bench/data/` (например, `snarta_it_test_chatgpt`, `snarta_it_test_deepseek`).

Примеры:

```powershell
# Сравнение нескольких квантов с автоподбором -ncmoe
python bench/bench_mmlu.py `
  --models "target\release\models\*Q4*.gguf,target\release\models\*Q5*.gguf" `
  --ncmoe auto `
  --cooldown 5

# Подключение к уже запущенному llama-server
python bench/bench_mmlu.py --server-url "http://127.0.0.1:8089" --model-name "Qwen4-35B-A3B-Q4_K_M"
```

Основные флаги:
- `-s, --server`, `-m, --model`, `--models`, `--models-dir`, `--server-url`: выбор сервера и моделей.
- `--dataset`, `--download-official`, `--categories`, `--subjects`, `--limit`, `--limit-per-subject`: выбор и фильтрация вопросов.
- `--ncmoe`: число, `none` или `auto` (подбор по кванту: `Q3/Q4=6`, `Q5=10`, `Q6=14`, `Q8=17`).
- `--reasoning` (`off|on|auto`, по умолчанию `off`), `--reasoning-effort` (`auto|low|medium|high|xhigh`, по умолчанию `auto`), `--max-tokens` (по умолчанию `256`; с ризонингом рекомендуется `1024+`).
- `--cooldown`, `--no-plots`, `-o, --output-dir`, `-v, --verbose`.

### `bench/bench_ncmoe.py` — подбор `-ncmoe`

По очереди запускает `llama-server` с разными значениями `-ncmoe`, прогревает модель, замеряет скорость генерации и сохраняет сравнительную таблицу.

```powershell
# Диапазон 2..26 с шагом 2
python bench/bench_ncmoe.py --range 2 26 2 --cooldown 4 --runs 2 --max-tokens 256

# Точечный список значений
python bench/bench_ncmoe.py --ncmoe "none,4,12,18,24" --cooldown 5
```

Основные флаги:
- `-s, --server`, `-m, --model`: пути к `llama-server` и `.gguf` (если не заданы, ищутся автоматически в `runtime/` и `models/`).
- `--range START STOP [STEP]`, `--ncmoe "none,4,12,18"`, `--no-baseline`: перебираемые значения `-ncmoe`.
- `--mtp [FILE|auto|none]`: драфт-слой MTP (`-md <file> --spec-type draft-mtp`).
- `--reasoning` (`on|off|auto`, по умолчанию `on`), `--reasoning-effort` (`auto|low|medium|high|xhigh`, по умолчанию `auto`).
- `-r, --runs`, `--warmup`, `--max-tokens`, `--cooldown`, `--pre-unload-delay`, `-c, --ctx`, `-ngl`, `-b`, `-ub`, `--kv-type`, `--load-mode`, `--fa`, `--extra-args`, `-o, --output-dir`, `-v, --verbose`.

Лучший флаг затем можно прописать в `snarta.toml`:

```toml
[model_defaults]
extra_args = "-ncmoe 18"
```

---

## Пользовательские датасеты

Положите файл `.json`, `.jsonl` или `.csv` в `bench/data/`, и он автоматически появится в `bench_tui.py` и `--dataset <имя>`:
- JSON: массив объектов или словарь с ключом `questions`, `data` или `tests`. Поля элемента: `question`, `choices` (список или словарь `A..D`), `answer` (`A..D`, `А..Г`, индекс `0..3` или текст варианта); `subject` и `category` опциональны.
- CSV: колонки `question, a, b, c, d, answer`.
