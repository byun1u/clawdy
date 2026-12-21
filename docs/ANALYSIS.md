# Clawd на панелі задач: аналіз можливості, ресерч і план

> **Історичний документ** (початкове дослідження). Там, де він розходиться з [PROTOCOL.md](PROTOCOL.md), [windows.md](windows.md) чи [CLAUDE.md](../CLAUDE.md), правильні вони: наприклад, рендер через GDI, драбинка нагадувань 5/10/20/35 хв, атласи лише JSON, сповіщення з `wpndatabase.db`, назва `clawdy`, без звуку, автооновлення вже є, заявку в SignPath ще не подано.

Дата: 2026-12-16 · Спочатку Windows 11, потім macOS 27

---

## 0. Коротко

| Вимога | Чи можна зробити | Як |
|---|---|---|
| Маскот прямо на панелі задач Win11, зліва або справа | **Так** | Прозоре дочірнє вікно всередині `Shell_TrayWnd`, як у TrafficMonitor. Вільне місце рахується через UI Automation |
| Враховувати вирівнювання іконок (по центру чи зліва) | **Так** | Ключ реєстру `TaskbarAl` і зміна межі кнопок задач в UIA. Слухаємо зміни |
| Стани «працює», «чекає», «спить» для **CLI** і для вкладки **Code** у Desktop | **Так, надійно** | Офіційні хуки Claude Code → named pipe |
| Ті самі стани для **звичайного чату** і **Design** у Claude Desktop | **Частково** | Офіційного API немає. Best-effort: UI Automation вікна Claude, тости, процес |
| «Спить», коли Claude не запущений | **Так** | Перевірка процесів `claude.exe` (CLI і Desktop MSIX) |
| Хвилювання раз на 5 хв і «SMS»-бульбашка | **Так** | Таймер у стані «чекає» |
| Клік → модалка зі списком «чекає N хв» | **Так** (CLI і Code). Для чатів обмежено | Popup-вікно над маскотом |
| Клік по чату → відкрити **наявне** вікно, не нове | **CLI: так**. **Desktop-чат: так**, якщо відомий id. **Desktop Code-сесія: лише недокументовано** | Фокус вікна терміналу або вкладки WT через UIA, `claude://claude.ai/chat/{id}`, `claude://code/continue?session=last` |
| Мова: uk → укр, інакше англ | **Так** | `GetUserDefaultUILanguage()` |
| Мінімальна вага, GPU за наявності | **Так** | Нативний Win32 + Direct2D/DirectComposition. GPU береться автоматично через DWM, вендорний CUDA чи AMF не потрібен |
| Встановлення через exe | **Так** | Inno Setup або WiX. Бажано підписати сертифікатом, інакше буде SmartScreen |

Головний ризик один: у звичайних чатах і в Design Claude Desktop немає публічного способу дізнатися стан. Решта реалізується стандартними засобами.

---

## Рішення (2026-12-16)

| Питання | Рішення |
|---|---|
| Аудиторія | **Публічний універсальний застосунок** для будь-якого користувача, не лише для автора |
| Розміщення на Win11 | Користувач обирає «зліва» або «справа». Маскот **автоматично зсувається**, якщо там Widgets, пошук, трей чи інші елементи: зону рахуємо через UIA між реальними межами елементів. «Зліва» недоступне при `TaskbarAl=0` |
| Монітори | Тільки **основний** (`Shell_TrayWnd`) |
| Звук | Немає |
| Хуки | Універсально: інсталятор чи перший запуск **зливає** наші записи в `~/.claude/settings.json` поточного користувача. Чужі хуки не чіпаємо, свої позначаємо маркером, щоб повторний запуск нічого не дублював, а uninstall прибирав лише їх |
| Чат і Design у Desktop | Пробуємо. Результат PoC див. у 3.3a |
| Блукання | Після **першого** нагадування (5 хв без відповіді) маскот починає ходити туди-сюди в межах своєї вільної зони таскбара. Кожні наступні 5 хв знову маше й показує бульбашку. Зупиняється, щойно сесій, що чекають, не лишилося або користувач відповів |
| Стек Windows | **Rust + windows-rs** (Win32, Direct2D, DirectComposition, UIA). Окремий крихітний `*-hook.exe` для хуків. Інсталятор на **Inno Setup** |
| Стек macOS | **Rust + `objc2` (AppKit, Core Animation)**, змінено 2026-12-17 після замірів (див. 4.1). Спільні з Windows: протокол хуків (JSON), спрайт-атлас, рядки i18n і крейт `clawdy-core` з логікою (анімація, сцени, сесії, нагадування, встановлення хуків) |
| macOS: розміщення | Якщо є notch (`NSScreen.safeAreaInsets.top > 0` / `auxiliaryTopLeftArea`), у налаштуваннях можна вибрати «notch» або «menu bar», за замовчуванням notch. Якщо notch немає, лише menu bar. **Замінено 2026-12-18:** окремого місця біля notch немає (спробували на M4 і відмовились, рішення користувача), місць два: menu bar (за замовчуванням) і поруч із Dock; див. docs/macos.md §1 і §3 |
| Назва і арт | **Clawdy** (репозиторій `clawdy`). Без «Claude» у назві, з позначкою «unofficial fan project», кадри **власні** (не вирізані з застосунку Anthropic) |
| Підпис | Windows: заявка в SignPath Foundation. macOS: Apple Developer ID ($99/рік) |
| Документація | README.md та README.uk.md з GIF-демо (`docs/media/`), `CLAUDE.md` для агента, `docs/macos.md` — усе потрібне, щоб збирати на Mac |

---

## 1. Що в референсному відео

Референсний запис екрана (лише локально, у репозиторій не входить): 10.9 с, 2560×1440, 60 fps. Це запис вбудованого маскота Claude Desktop над полем вводу.

- Сам маскот піксельний Clawd: помаранчевий прямокутник з очима, «вушками» з боків і 4 ніжками. На екрані він займає приблизно 40×25 px, а логічна сітка десь 13×9 пікселів.
- Послідовність анімації «працює»: стоїть фронтально → кліпає (одне око) → повертається боком → з-за спини дістає **сірий ноутбук** (кілька кадрів, ноутбук «розгортається») → друкує, ніжки рухаються, ~6–8 кадрів у циклі → ховає ноутбук → повертається фронтально.
- Висновок для реалізації: **відео не програємо**. У ньому немає альфа-каналу, воно важке, і масштабувати його погано. Анімацію треба перемалювати як **спрайт-шит** у рідній сітці: ~16×16 або 24×16 логічних пікселів, ×2/×3 під DPI з nearest-neighbour. Тоді кадр важить кілька КБ, а рендер практично безкоштовний.

---

## 2. Ресерч: що вже існує

### 2.1 Схожі застосунки під Windows

| Проєкт | Стек | Розміщення | Детект Claude | Що корисно взяти |
|---|---|---|---|---|
| [ItzSkyeYT/clawd-pet](https://github.com/ItzSkyeYT/clawd-pet) (найзріліший, ~23★) | Python + PyQt6, Win/Linux | Ходить по таскбару й вікнах, shaped-вікно | **Хуки Claude Code** → named pipe `\\.\pipe\clawd-pet-<user>` | Повний набір подій хуків, стан «attention», бульбашка зі списком сесій, клік відкриває вкладку Code через `claude://code/continue?session=last` і `claude://code/needs-input` (недокументовано) |
| [wdnslp/clawd-taskbar](https://github.com/wdnslp/clawd-taskbar) | Python + PyQt6 + Win32 | «Shell_TrayWnd coordination», snap to taskbar, є інсталятор | Лише сканування процесів | Ідея з інсталятором і сном при AFK. Детект слабкий |
| [Zlaxrr/clawd-pet](https://github.com/Zlaxrr/clawd-pet) | PowerShell + WinForms | Ходить по таскбару | Хуки → файл у `%TEMP%` | Бульбашка статусу |
| [al3ksh/agent-pets](https://github.com/al3ksh/agent-pets) | ? | «Animated taskbar pets for Windows 11», по одному пету на сесію | Claude Code, Codex | Зараз 404, прочитати не вдалося |
| ZainulArkaanAlinsi/clawd, KebeliSamet0/clawd, jin3107/clawd-pet, HakimiDev/Clawd-Pet | Electron та інші | Desktop pet поверх екрана | Різне | Electron займає 100+ МБ RAM, нам це не підходить |

Чого немає ні в кого:
1. Маскот **вбудований** у вільну зону таскбара з урахуванням вирівнювання, а не бродить поверх екрана.
2. Список «чекає N хв» з переходом у **конкретну** сесію чи вікно.
3. Покриття звичайних чатів у Desktop.
4. Нативний легкий рантайм. Усі зрілі варіанти на Python, PowerShell або Electron.

Тобто ніша є. Окремо варто вирішити, чи не простіше форкнути ItzSkyeYT/clawd-pet: код там під MIT. Але його арт має статус «all rights reserved», Python важкий, і концепція інша. Рекомендація: **свій нативний застосунок**, а модель подій і стани запозичити з clawd-pet.

### 2.2 Схожі застосунки під macOS (для етапу 2)
Notch- і menu-bar-індикатори на хуках: [notch-agent](https://github.com/TeamNoSleepz/notch-agent), [claude-status](https://github.com/gmr/claude-status) (клік фокусує вікно, вкладку чи pane), [claude-notch](https://github.com/ConnorXTan/claude-notch), [NotchBar](https://github.com/rikenpatel02/notchbar), [claude-statistics](https://github.com/sj719045032/claude-statistics), [Claude Peek](https://www.alexkurkin.com/guides/claude-peek), [FB845/clawd](https://github.com/FB845/clawd) (Swift, піксельний Clawd, процедурний рендер через Core Animation).

### 2.3 Анімації маскота у вільному доступі

| Джерело | Ліцензія | Коментар |
|---|---|---|
| [Clawd 400 (khiqwq)](https://skillsmp.com/creators/khiqwq/clawd-400) | Арт **CC BY 4.0**, код MIT | 400 GIF 480×480 з прозорим фоном. Потрібна атрибуція «Clawd 400 by 風花叶 — CC BY 4.0». Сам персонаж і бренд належать Anthropic |
| [abderrahimghazali/clawd-pet](https://awesome.ecosyste.ms/projects/github.com%2Fabderrahimghazali%2Fclawd-pet) | MIT | Clawd на CSS/SVG |
| [ClawdMoji](https://kompozy.io/ai-tools/clawdmoji) | MIT | Генерує кадри процедурно з піксельної сітки. Зручна база для своїх кадрів |
| ItzSkyeYT/clawd-pet, Zlaxrr/clawd-pet | Арт не вільний | Обведено з офіційних GIF або тягнеться з claude.ai. **Не брати** |

**Юридичний момент.** Clawd — персонаж і торгова марка Anthropic. Для особистого використання все гаразд. Для публічного поширення варто:
- не використовувати «Claude» в назві продукту (краще «Clawd Buddy for …» або взагалі нейтральну назву) і явно писати «unofficial fan project»;
- малювати власні кадри або брати CC BY і давати атрибуцію;
- не вирізати кадри з застосунку Anthropic, у тому числі з цього відео.

Сітка 13×9 дуже проста, тож набір анімацій можна намалювати самостійно в Aseprite або LibreSprite: stand, blink, turn, laptop-out, type (loop), laptop-in, wave, lie-down, sleep (loop) + Zzz. Це 1–2 дні роботи.

---

## 3. Windows 11: технічний аналіз

### 3.1 Як «вставити» маскота в панель задач

На Windows 11 deskbands прибрано, офіційного API для свого контенту на таскбарі немає. Робочі варіанти:

| Варіант | Плюси | Мінуси |
|---|---|---|
| **A. Дочірнє вікно `Shell_TrayWnd`** (`SetParent`, `WS_CHILD`, layered або DirectComposition). Так робить TrafficMonitor | Автоматично ховається разом з таскбаром (auto-hide, fullscreen-ігри), Z-order правильний, не «блимає» | Неофіційно: після оновлень Explorer буває, що поламається вбудовування. Бувають артефакти прозорості (blur). На `TaskbarCreated` після рестарту Explorer треба перевбудовуватися |
| **B. Top-most popup поверх таскбара** (`WS_EX_TOPMOST\|TOOLWINDOW\|NOACTIVATE\|LAYERED`) | Простіше, документовані API | Таскбар при кліку стає вище. Треба постійно відновлювати Z-order, а для fullscreen і auto-hide логіку писати самому |

**Рекомендація:** основний режим A, з автоматичним фолбеком на B, якщо вбудовування не вдалося. Обидва використовують той самий рендер.

### 3.2 Зона розміщення і вирівнювання іконок (зона 1 — справа, зона 2 — зліва)

- **Вирівнювання:** `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl`. Значення 0 означає «зліва», 1 або відсутність — «по центру».
- **Реальні межі елементів** беремо з **UI Automation** дерева `Shell_TrayWnd`: кнопки Start, Search, Task View, Widgets, закріплені та запущені застосунки, системний трей і годинник. Реєстру одного не вистачає: ширина групи іконок змінюється, коли відкриваються й закриваються програми.
- **Режими в налаштуваннях:**
  - «Справа» (зона 1): між останньою іконкою і стрілкою трею `^`. Працює при обох вирівнюваннях.
  - «Зліва» (зона 2): між лівим краєм і Widgets або першою іконкою. **Доступно лише при центруванні.** Якщо `TaskbarAl=0`, пункт неактивний з підказкою, і маскот автоматично йде вправо.
  - Окремо враховуємо кнопку Widgets: при центруванні вона живе зліва і займає зону 2. Її видимість задає `TaskbarDa`, а точну позицію дає UIA.
  - Якщо вільної зони замало (багато відкритих вікон), маскот стискається до мінімального розміру або сідає ближче до трею.
- **На що підписуємося:** `RegNotifyChangeKeyValue` на ключ Advanced, `WM_SETTINGCHANGE` ("TraySettings"), `SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE)` на таскбар, повідомлення `TaskbarCreated` (рестарт Explorer), `WM_DPICHANGED`, зміна моніторів. Варто вирішити, чи показувати маскота й на `Shell_SecondaryTrayWnd`.

### 3.3 Визначення стану Claude

| Джерело | Що покриває | Надійність |
|---|---|---|
| **Процеси** (`claude.exe` з `%USERPROFILE%\.local\bin` — CLI; з `WindowsApps\Claude_*` — Desktop MSIX). Перевірка снапшотом раз на 3–5 с або через WMI-події | «Claude взагалі запущений» → стан сну | Висока |
| **Хуки Claude Code** у `~/.claude/settings.json`: `SessionStart`, `UserPromptSubmit`, `PreToolUse`/`PostToolUse` → *працює*; `Stop` → *чекає на тебе* (старт таймера); `Notification` (`permission_prompt`, `elicitation_dialog`) і `PermissionRequest` → *терміново чекає*; `SessionEnd` → прибрати сесію. Хук запускає крихітний `clawd-hook.exe`, який за кілька мс шле JSON у named pipe (`async: true`, `timeout: 5`) | CLI, VS Code extension, **вкладка Code у Desktop** (Desktop запускає вбудований Claude Code, папки `claude-code`, `claude-code-sessions`; працездатність перевірити в PoC) | Висока. Payload містить `session_id`, `cwd`, `transcript_path` |
| **UI Automation вікна Claude Desktop** (Chromium віддає дерево доступності на запит): наявність кнопки «Stop response» або індикатора генерації, назва поточного чату | Звичайний чат і Design, але **лише видимої розмови** | Середня або низька: ламається з оновленнями UI. Хоч трохи коштує CPU, тому опитувати рідко і тільки коли вікно Claude існує |
| **Тости Claude Desktop** («Task complete», «Questions», «Permission requests») через `UserNotificationListener` | Завершення відповіді в чаті | Низька. Потрібні package identity (MSIX або sparse package) і дозвіл користувача. До того ж на Windows є відомий баг, коли тост із Chat не приходить |
| `local-agent-mode-sessions` (Cowork) у `%LOCALAPPDATA%\Claude-Data\…` | Cowork-сесії | Невідомий формат, треба дослідити |

### 3.3a PoC: UI Automation вікна Claude Desktop (2026-12-16, Claude 19.28495.1.0 MSIX)
- Дерево вікна містить лише рамку: 3 кнопки Min/Max/Close і порожній `Document`. Вміст сторінки (чати, кнопки Stop) **не віддається** навіть після повторних запитів і очікування. Дочірнього `Chrome_RenderWidgetHostHWND` немає.
- Причина: Electron вмикає доступність вмісту лише коли в системі активний screen reader (`SPI_SETSCREENREADER`) або при запуску з `--force-renderer-accessibility`. Вмикати глобальний прапорець screen reader на чужому ПК неприйнятно, бо це змінює поведінку й продуктивність усіх застосунків. Перезапускати Claude з прапорцем теж.
- **Висновок:** для звичайних чатів і Design через UIA не виходить. Що лишається:
  1. **Тости Claude Desktop** («Task complete», «Questions», «Permission requests») через `UserNotificationListener`. Потрібні package identity (sparse MSIX) і одноразовий дозвіл користувача; у налаштуваннях Claude мають бути увімкнені сповіщення. Тост несе назву чату → рядок «Chat: <назва> — чекає N хв». Ризик: на Windows відомий баг, коли тост із Chat не приходить. **Наступний PoC.**
  2. **Евристика активності:** CPU/GPU процесів Claude Desktop → загальний стан «Desktop щось робить», без розбивки по чатах.
  3. Відкриття: якщо id чату невідомий, просто активуємо вікно Claude.

Важливі нюанси:
- Хуки ставляться універсально для будь-якого користувача: інсталятор **зливає** записи в `settings.json` (у користувача там можуть бути свої хуки), не перезаписує файл і чисто прибирає свої при видаленні. Якщо Claude Code ще не встановлений, застосунок реєструє хуки, коли `~/.claude` з'явиться.
- Для CLI «чекає на відповідь» означає: після `Stop` наступного `UserPromptSubmit` ще не було. Сесію знімаємо зі списку на `SessionEnd` або коли зникає PID її процесу (PID беремо з батьківського ланцюжка хука).
- `idle_prompt` спрацьовує через ~60 с після відповіді й дублює `Stop`, тому для таймера він не потрібен.

### 3.4 Відкрити наявне вікно чату по кліку

| Де сесія | Як сфокусувати без створення нового |
|---|---|
| CLI у Windows Terminal | По PID із хука йдемо вгору до `WindowsTerminal.exe`. Через UIA шукаємо вкладку за заголовком (Claude Code ставить у заголовок назву сесії), робимо `SelectionItem.Select()` + `SetForegroundWindow`. Фолбек: просто фокус вікна WT. `wt focus-tab` уміє фокусувати лише за індексом |
| CLI у VS Code, conhost, іншому терміналі | Фокус вікна-власника консолі. Конкретну вкладку VS Code ззовні не вибрати |
| Desktop: звичайний чат | `claude://claude.ai/chat/{conversation-id}` ([документовано](https://support.claude.com/en/articles/14729294-open-claude-desktop-with-a-link)). Відкриває в наявному вікні. Але id ще треба дізнатися (див. 3.3) |
| Desktop: Code-сесія | Документованого посилання на конкретну сесію немає. Є **недокументовані** `claude://code/continue?session=last` і `claude://code/needs-input` (так робить clawd-pet). Інакше просто активуємо вікно Claude |
| `claude-cli://open` | Завжди відкриває **нове** вікно терміналу, тому не підходить |

`SetForegroundWindow` з фонового процесу Windows блокує. Обхід звичайний: фокус робимо в момент кліку користувача по нашому вікну, тоді у нас є право на foreground.

### 3.5 Стани й анімації

| Стан | Умова | Анімація |
|---|---|---|
| `sleeping` | Жоден `claude.exe` не запущений | Лежить, дихає, піднімаються «z Z Z». 2–4 fps |
| `working` | Хоч одна сесія між `UserPromptSubmit` і `Stop`, або UIA показує генерацію | Послідовність з відео: розворот → ноутбук → друкує (loop) |
| `waiting` | Немає `working`, але є сесії, що чекають | Перші 5 хв стоїть і кліпає. Далі маше лапкою з бульбашкою «Чекаю на тебе · 3 чати», **потім ходить туди-сюди** в межах вільної зони. Кожні 5 хв зупиняється, маше, показує бульбашку і йде далі |
| `attention` | `permission_prompt` або `elicitation` | Як `waiting`, плюс бульбашка одразу й яскравіша |
| `idle` | Claude запущений, сесій, що чекають, немає | Стоїть, зрідка кліпає |

Пріоритет: `attention` > `working` > `waiting` > `idle` > `sleeping`. Переходи між станами йдуть через короткі кадри-переходи (дістати чи сховати ноутбук).

### 3.6 Модалка
Невелике popup-вікно над маскотом в стилі Fluent/Mica (Win11 `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`), закривається при втраті фокусу. У рядку: іконка джерела (CLI, Code, Chat, Design), назва (заголовок сесії або тека `cwd`) і «чекає 5 хв», «15 хв». Сортування за часом очікування. Знизу посилання «Налаштування» (сторона, автозапуск, звук, інтервал хвилювання).

### 3.7 Мова
`GetUserDefaultUILanguage()`: `PRIMARYLANGID == LANG_UKRAINIAN` → uk, будь-яка інша → en. Рядки вбудовуємо в exe (дві таблиці). Для тесту варто мати перемикач у налаштуваннях з варіантами «Авто, Укр, Eng».

### 3.8 Стек, продуктивність, GPU

| Варіант | RAM | Розмір | Оцінка |
|---|---|---|---|
| **Rust + `windows-rs` (Win32, Direct2D, DirectComposition, UIA)** | ~8–15 МБ | 2–4 МБ exe | ✅ Рекомендую. Нативно і безпечно, а ядро (стан, хуки, i18n) потім піде на macOS |
| C++/Win32 | ~5–10 МБ | 1–2 МБ | Так само легкий, але писати довше і менш безпечно |
| C# .NET NativeAOT (WinForms або WPF) | 30–60 МБ | 10–30 МБ | Розробка простіша, але важче |
| Tauri (WebView2) / Electron | 80–200 МБ | — | ❌ Суперечить вимозі «максимально легкий» |

**Про прискорення NVIDIA чи AMD.** Тут воно нічого не дасть. Спрайт ~48×32 px при 8–12 fps займає мікросекунди на CPU. Direct2D і DirectComposition і так рендерять на GPU через DWM на **будь-якій** відеокарті: Intel, AMD, NVIDIA. CUDA, NVENC і AMF потрібні для відео чи обчислень, а відео ми не програємо. Реальна економія з іншого:
- перемальовуємо лише при зміні кадру, без постійного render-loop;
- коли таскбар прихований, у fullscreen або при вимкненому дисплеї (`RegisterPowerSettingNotification`) анімацію ставимо на паузу;
- EcoQoS: `SetProcessInformation(ProcessPowerThrottling)` → Efficiency mode;
- події замість опитування: pipe, registry notify, WinEvent hooks.

Цільовий профіль: <0.3% CPU у стані «working», ~0% у сні, <20 МБ RAM.

### 3.9 Встановлення
- **Inno Setup** (простіше) або WiX/MSI. Встановлення per-user в `%LOCALAPPDATA%\Programs\…`, адмін не потрібен.
- Інсталятор кладе exe, пропонує автозапуск (`HKCU\…\Run`), реєструє хуки в `~/.claude/settings.json` з бекапом, а при видаленні прибирає їх.
- **Підпис коду** — див. розділ 3.10.

### 3.10 Підпис коду: де взяти і скільки коштує

| Варіант | Ціна | Для кого | Примітки |
|---|---|---|---|
| **SignPath Foundation** | **Безкоштовно** | Open-source проєкти (публічний репозиторій, OSI-ліцензія, збірка в CI) | Потрібна заявка й схвалення. Підписується від імені «SignPath Foundation» |
| **Certum Open Source Code Signing** | ~**€69/рік** (хмарний SimplySign) або ~€359 з карткою | Фізична особа, open-source | У сертифікаті ім'я з префіксом «Open Source Developer». Працює для фізосіб поза ЄС. Строк з 2026 року до ~459 днів |
| Azure Artifact Signing (ex Trusted Signing) | $9.99/міс | Фізособи **лише США/Канада**, організації США/Канада/ЄС/UK | Фізособі з України недоступно |
| OV від Sectigo, SSL.com та інших | ~$65–220/рік | Будь-хто | Ключ лише на токені або в хмарі |
| Microsoft Store (MSIX) | Акаунт фізособи безкоштовний (за моїми даними, перевірити) | Будь-хто | Store сам підписує пакет. Додатковий канал поряд з exe |
| **macOS: Apple Developer Program** | **$99/рік** | Обов'язково | Developer ID + нотаризація. Без цього Gatekeeper блокує запуск |

Важливо: з 2024 року навіть EV-сертифікат не дає миттєвої репутації в SmartScreen. Будь-який новий сертифікат перші тижні показує попередження, поки не накопичаться завантаження. Підпис усе одно потрібен: без нього попередження не зникне ніколи.

**Рекомендація:** відкритий репозиторій → заявка в SignPath (безкоштовно); запасний варіант Certum Open Source (€69). Для Mac платний Apple Developer, $99/рік, без альтернатив.
- Якщо знадобиться `UserNotificationListener`, потрібна package identity: sparse MSIX package поруч зі звичайним exe.

---

## 4. macOS 27: попередній аналіз

- Панелі задач там немає. Аналоги: **menu bar** (`NSStatusItem` з анімованою іконкою, як RunCat, і popover зі списком сесій), прозора **NSPanel над Dock** або зона **біля notch**. Для Clawd природно поєднати menu bar item для бульбашки й списку з опційною панеллю, де він «сидить» на Dock.
- У macOS 27 (Golden Gate) на форумах розробників повідомляють про регресії `NSStatusItem`: hover, drag, highlight, occlusion. Частину з них виправлено в beta 5, з'явився `expandedInterfaceDelegate`, але дещо досі відкрите ([thread](https://developer.apple.com/forums/thread/836113)). Перед стартом перевірити на актуальній збірці.
- Стан: ті самі хуки Claude Code (спільне ядро). Фокус сесії: AppleScript/Accessibility для Terminal, iTerm2, Ghostty, а для Desktop — `claude://` посилання.
- Стек: спершу планували Swift + AppKit + Core Animation. Після замірів (4.1) обрано **Rust + `objc2`**: ресурси ті самі, а логіку з Windows можна перевикористати.

### 4.1 Swift чи Rust: заміри (2026-12-17, MacBook Air M1, macOS 27.3)

Два однакові тестові застосунки: прозора `NSPanel` рівня status bar 26×19 pt (52×38 px), `CALayer`
з `nearest`, 8 кадрів по 125 мс; і хук-хелпер (читає stdin JSON, парсить, пробує Unix-сокет,
виходить). Swift 6.4 `-O`; Rust 1.99 `objc2` 0.6 / `objc2-app-kit` 0.3, release, LTO, `panic=abort`.
По 60 с на кожен режим, хелпер по 300 запусків.

| | Swift | Rust |
|---|---|---|
| Пам'ять (`footprint`, як у Activity Monitor), анімація | 8,75 МБ | 8,95 МБ |
| Те саме без анімації | 8,47 МБ | 8,67 МБ |
| CPU, анімація / без | 0,25 % / 0,02 % | 0,25 % / 0,02 % |
| Енергія (`top` POWER), анімація / без | 0,20 / 0 | 0,20 / 0 |
| Бінарник застосунку / хелпера | 56 / 55 КБ | 304 / 352 КБ |
| Запуск хелпера, медіана / p95 | 3,9 / 4,7 мс | 2,5 / 3,2 мс |

Висновок: за пам'яттю, CPU, енергією й GPU (однакові операції з шаром, компонує WindowServer)
різниці немає, бо майже все — системні фреймворки. Розмір на диску — сотні КБ, неважливо.
Rust виграє ~1,3 мс на кожному запуску хелпера й дає одну логіку на обидві платформи (~2 700 рядків
`anim`, `scenes`, `behavior`, `sessions`, `hooks_install`, `i18n` не залежать від Win32). Мінуси Rust:
багатослівні й `unsafe` виклики AppKit, менше прикладів. Мішаний варіант (Rust-ядро + Swift UI)
відкинуто: та сама вага, складніша збірка.

---

## 5. Архітектура (Windows)

```
clawd-hook.exe  ←── викликається хуками Claude Code (CLI / VS Code / Desktop Code)
     │  JSON {event, session_id, cwd, pid, notification_type, ts}
     ▼
\\.\pipe\clawd-<user>
     ▼
clawd.exe (один процес)
 ├─ SessionRegistry   — стан кожної сесії, час очікування, PID, джерело
 ├─ ProcessWatcher    — чи запущені CLI або Desktop
 ├─ DesktopProbe      — UIA вікна Claude Desktop (чат і Design, best-effort)
 ├─ MascotStateMachine— пріоритети станів, таймер хвилювання 5 хв
 ├─ TaskbarHost       — вбудовування в Shell_TrayWnd, розрахунок зони, події таскбара
 ├─ Renderer          — Direct2D/DComp, спрайт-атлас, nearest-neighbour, DPI
 ├─ Popup             — модалка зі списком, Mica
 ├─ Focuser           — WT/UIA, claude:// посилання, SetForegroundWindow
 └─ i18n, Settings (JSON у %APPDATA%), Tray-меню (вихід і налаштування)
```

## 6. План робіт

1. **PoC-1, таскбар (1–2 дні).** Вбудувати квадрат у `Shell_TrayWnd`, порахувати зони 1 і 2 через UIA, відпрацювати зміну `TaskbarAl`, рестарт Explorer, auto-hide і fullscreen. *Тут головний технічний ризик.*
2. **PoC-2, хуки (1 день).** `clawd-hook.exe` + pipe. Перевірити, що події приходять із CLI **і з вкладки Code у Desktop**.
3. **PoC-3, Desktop-чат (1–2 дні).** Подивитися дерево UIA вікна Claude (Accessibility Insights) і знайти стабільну ознаку генерації та id чату. За результатом вирішити, чи підтримувати чат і Design у v1.
4. **Спрайти (1–2 дні).** Намалювати набір (див. 3.5) в Aseprite і експортувати атлас.
5. **MVP (~1–2 тижні).** Стан-машина, рендер, модалка, фокус, i18n, налаштування, інсталятор.
6. Підпис коду, автооновлення (опційно).
7. **macOS.**

## 7. Відкриті питання до тебе
1. Мультимонітор: показувати маскота на кожному таскбарі чи лише на основному?
2. Звук при переході в «чекає» чи «attention»: потрібен?
3. Чи готовий прийняти, що звичайні чати й Design у v1 підтримуються best-effort, тобто тільки видимий чат?
4. Розповсюдження: тільки для себе чи публічно? Від цього залежать назва, арт і підпис.
5. Стек: Rust (рекомендую) чи C++ або C#?

---

### Джерела
- Існуючі проєкти: [ItzSkyeYT/clawd-pet](https://github.com/ItzSkyeYT/clawd-pet), [wdnslp/clawd-taskbar](https://github.com/wdnslp/clawd-taskbar), [Zlaxrr/clawd-pet](https://github.com/Zlaxrr/clawd-pet), [al3ksh/agent-pets](https://github.com/al3ksh/agent-pets), [FB845/clawd](https://github.com/FB845/clawd), [ZainulArkaanAlinsi/clawd](https://github.com/ZainulArkaanAlinsi/clawd), [jin3107/clawd-pet](https://github.com/jin3107/clawd-pet), [HakimiDev/Clawd-Pet](https://github.com/HakimiDev/Clawd-Pet), [Zlaxrr site](https://zlaxrr.github.io/clawd-pet/)
- macOS: [notch-agent](https://github.com/TeamNoSleepz/notch-agent), [claude-status](https://github.com/gmr/claude-status), [claude-notch](https://github.com/ConnorXTan/claude-notch), [NotchBar](https://github.com/rikenpatel02/notchbar), [claude-statistics](https://github.com/sj719045032/claude-statistics), [Claude Peek](https://www.alexkurkin.com/guides/claude-peek), [NSStatusItem у macOS 27](https://developer.apple.com/forums/thread/836113), [macOS 27 release notes](https://developer.apple.com/documentation/macos-release-notes/macos-27-release-notes)
- Арт: [Clawd 400](https://skillsmp.com/creators/khiqwq/clawd-400), [ClawdMoji](https://kompozy.io/ai-tools/clawdmoji), [abderrahimghazali/clawd-pet](https://awesome.ecosyste.ms/projects/github.com%2Fabderrahimghazali%2Fclawd-pet)
- Claude: [Hooks reference](https://code.claude.com/docs/en/hooks), [Hooks guide](https://code.claude.com/docs/en/hooks-guide), [Deep links (claude-cli://)](https://code.claude.com/docs/en/deep-links), [Open Claude Desktop with a link (claude://)](https://support.claude.com/en/articles/14729294-open-claude-desktop-with-a-link), [Баг з тостами чату на Windows](https://claudeissues.com/issue/76152-bug-claude-ai-desktop-for-windows-does-not-fire-notification-toasts)
- Windows: [TrafficMonitor: Taskbar Window](https://github.com/zhongyang219/TrafficMonitor/wiki/Taskbar-Window), [TaskbarAl](https://pureinfotech.com/align-taskbar-icons-left-windows-11), [SetParent](https://msdn.microsoft.com/fr-fr/library/ms633541), [Win11 SetParent/DWM Q&A](https://learn.microsoft.com/en-us/answers/a/12736602)
