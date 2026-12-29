# ROADMAP.md — DLM / ЯРД

## DLM и AKEngine — переносимые векторные вычисления, S03.2–S10 (29.12.2026)

**Portable SIMD в DLM** — один исходный код вычислительного ядра для CPU и Vulkan. `Simd<T,N>` задаёт число элементов и их порядок. Компилятор выбирает разбиение на регистры CPU или потоки GPU. Размер подгруппы, размер рабочей группы и ширина слова маски независимы.

**Уже есть** — [векторизация циклов и отчёт S03.1](https://github.com/AntonKryzhan/DLM/commit/5926e9e52a82e4d6f4fa445a492239b1f8bc9e3b), [операции SIMD](crates/dlm_core/src/native/simd.rs), [фильтр U32](lib/std/simd.dlm), [исполнитель Vulkan](crates/dlm_core/src/math_compute/vulkan.c). Первый сквозной тест — стабильный отбор видимых экземпляров. [Тест DLM](crates/dlm_core/tests/native_simd.rs) проверяет CPU и ВМ. Для GPU эталоном служит [текущий шейдер AKEngine](https://github.com/AntonKryzhan/AKENGINE/blob/4b831460be4d35e451ae749d54d52d26234f689c/assets/shaders/ak_visibility.comp) с общей памятью рабочей группы.

| Спринт | Что сделать | Что проверить перед приёмкой |
|---|---|---|
| **S03.2** | Вынести инварианты циклов (LICM), объединить независимые операции (SLP), убрать доказуемо лишние проверки и копии. Для `simd_compress` на AVX2 проверить перестановку U32×8 по маске и слияние двух половин U32×16. | `stable_visibility_compaction` и `--opt-report`, все 256 масок ×8, хвосты, пересечения буферов, пустые циклы, порядок ошибок и строгая арифметика. Измерить стоимость на редких и плотных масках относительно S03.1. |
| **S04** | Расширить резервирование буферов, арены кадра и повторное использование временной памяти под маски, счётчики и индексы. | На постоянном объёме после прогрева нет выделений в цикле. Проверить рост, переполнение размеров, сброс и срок жизни данных до завершения чтения. |
| **S05** | Расширить пул задач диапазонами, `parallel_map_into`, зависимостями и перехватом работы. Для параллельной фильтрации считать элементы по блокам, получить смещения исключающей префиксной суммой и записать каждый блок в свой диапазон. | В режимах `--workers 0`, `1` и `4` сверить с последовательным результатом все индексы и их порядок при разном разбиении и порядке завершения задач. |
| **S06** | Подготовить SoA и блочный AoSoA для разреженных ECS-компонентов, границ объектов и LOD. Разместить соседние элементы рядом, сгруппировать однотипную работу с обратной привязкой к исходным ID. | Учесть стоимость упаковки и обновления. Сверить размеры, смещения, выравнивание и ID после вставок и удаления. Сохранить форматы сцен и ABI. |
| **S07** | Использовать существующие маски, `select`, `shuffle`, свёртки и включающий `simd_prefix_sum`. Добавить исключающее сканирование счётчиков с переносом между блоками. Применить к AABB, анимации и отбору пар для физики. | Сравнить со скалярным кодом. Проверить неактивные элементы, границы блоков, переполнение, NaN и знаковый ноль. Сохранить порядок строгих операций с плавающей точкой. |
| **S08.1** | Из типизированного представления DLM выпускать CPU-код и SPIR-V для одного ядра с явными входами и выходами. Начать с U32, масок, сравнений и записи по вычисленным смещениям. | Проверить SPIR-V через `spirv-val` и на устройстве. Выдавать диагностику для неподдерживаемых эффектов и конфликтующих записей. Сравнить вывод с ВМ. |
| **S08.2** | Для compute проверить `supportedStages`, `supportedOperations` и фактическую ширину подгруппы. Использовать `ballot`, `shuffle`, свёртки и префиксные суммы. Различать локальную маску `mask_to_bits` и коллективный `ballot`. Согласовать результаты подгрупп через общую память. | Проверить частичные подгруппы и разные отношения N к ширине подгруппы. Считать смещения в порядке исходных блоков. При отсутствии гарантий порядка или нужных операций использовать исходный путь через общую память. |
| **S08.3** | Подключить ядро к `selectLod → emitDraw` в AKEngine. Переиспользовать буферы и граф проходов движка. Проверить барьеры между записью compute, чтением индексов и indirect draw. | Сверить с исходным шейдером LOD, порядок видимых ID и все 5 слов каждой 20-байтной команды. Исключить промежуточные копии на CPU. |
| **S09** | Связать асинхронную загрузку, буферы нескольких кадров и отложенное освобождение с завершением работы GPU. Калибровать существующий выбор CPU/GPU по размеру, расположению данных, очереди, копиям и синхронизации. | Сравнить автоматический и принудительные режимы на холодных и резидентных данных. Проверить смену сцены и отмену загрузок в полёте. Сохранить контроль погрешности. |
| **S10** | Проверить DLM в AKEngine на видах Alderwater, Field, Grove и Oak при одинаковых камере, качестве и LOD. Сначала лес, трава, кластеры и рельеф. По профилю расширить на VFX, группировку лучей, AKARI и массовое обновление ИИ. | Сравнить исходную сборку, CPU SIMD с пулом и Vulkan с подгруппами и без них. Записать P50/P95/P99 полного кадра и Scene Preparation, время GPU, ожидания, байты копий и пик VRAM. |

**Порядок проверки.** На CPU запустить `cargo test --locked -p dlm_core --test native_simd --test native_simd_groups`. На GPU проверить 0 (пропуск запуска), 1, 31/32/33, 63/64/65 и 2047/2048/2049 экземпляров. Последний случай требует разделения на две команды. Включить пустые, полные и разреженные маски, равную глубину и повторные кадры. Сначала сверить результаты, затем сравнить повторные прогоны после прогрева. Включать новый путь по умолчанию только при воспроизводимом выигрыше с учётом всех передач и без ухудшения P95/P99 за пределами разброса базовой серии.

**Аппаратные приоритеты.** Первые замеры на Core i5-10400 и RTX 4060, затем проверка Vulkan на AMD и Intel. ARM NEON/SVE и CUDA/PTX — отдельные расширения после проверки переносимого ядра. Специализацию [DPX](https://docs.nvidia.com/cuda/archive/12.8.2/cuda-c-programming-guide/index.html#dpx) рассматривать для подходящих целочисленных операций на устройствах с аппаратной поддержкой (Compute Capability 9.0+).

Основа подхода — [отображение SIMD на GPU у VectorWare](https://www.vectorware.com/blog/simd-on-gpu/), [методика замеров](https://www.vectorware.com/blog/beating-cuda-with-ordinary-rust/) и [правила подгрупп Vulkan](https://docs.vulkan.org/guide/latest/subgroups.html). Результаты отдельных вычислительных ядер не задают целевой прирост FPS.

## Актуальный рабочий курс — v0.131.0 (01.11.2026)

**Главная цель:** DLM — самостоятельный язык программирования общего назначения с
предсказуемым нативным исполнением, явными эффектами и ресурсами, проверяемыми
математическими контрактами и прозрачной доверенной базой. Математические
библиотеки расширяют возможности языка, но не заменяют его прикладную основу.
Формальные доказательства должны быть доступны там, где они нужны, а обычная
программа не должна требовать доказательства каждой операции.

Источник актуального состояния: `Cargo.toml` (0.131.0),
`docs/LAW_STATUS.md`, `docs/MATHEMATICS_PROGRESS.md` и документация
проверяемых возможностей. Исторические версии и прежние прогнозы ниже
сохранены как журнал, **не как инструкция о следующем релизе**.

### Отдельные очереди с явными зависимостями

1. **Язык и прикладная инфраструктура (основной путь к v1.0).** Сохраняется
   последовательность зависимостей A–H из закона 42: семантика и Typed Core,
   независимые доказательные объекты, владение, плотные данные и обобщения,
   файловая система/FFI, сеть и задачи, инструменты. Открытые обязательства
   A/B/C закрываются в требуемой для следующего этапа области. Работа над D–H
   не считается выполненной из-за появления математической библиотеки.
2. **Математические библиотеки (отдельный последовательный путь).** Внутри этого
   направления одновременно активен один раздел: «Числовая основа и точная
   арифметика», критерии N01–N16. На v0.98.0 закрыты N01–N06 (6/16),
   остальные 10 открыты. Следующий математический раздел не начинается до
   подтверждённого закрытия 16/16, но это **не блокирует** системные
   возможности, компилятор, память, стандартную библиотеку и тестирование.

### Общие зависимости двух направлений

| Задача | Зависимость | Учёт результата |
|---|---|---|
| N14: плотное хранение чисел | Владение D и плотные контейнеры E | Общая реализация; отдельные проверки скалярного layout и стоимости |
| N15: скалярные свидетельства | Независимый checker C и правила соответствующего числового семейства | Nat-replay сам по себе не закрывает свидетельства дробей или оценок |

Общая задача реализуется один раз; каждый зависимый критерий получает свои
свидетельства приёмки. Отдельные очереди сохраняют технические зависимости.
Ближайшая инженерная очередь: отдельная приёмка C-min, затем владение D и
плотные данные E. Ограниченная передача объявлений A/B закрыта в v0.100;
полные HIR/MIR остаются отдельными открытыми обязательствами. N07 остаётся следующим
математическим пунктом, но не обязательным следующим патчем языка.

**Инженерный шаг v0.99.0 (A/B):** `FileId` и таблица исходных файлов проходят
через AST, resolver, Typed Core и IR. Ошибки парсера и проверки выражений
получают физические позиции; ошибки библиотек сохраняют путь библиотеки.
Верификатор проверяет файловые ID, диапазоны и соответствие `origin` проверенному
Span. Объём и проверки: `docs/SOURCE_IDENTITY.md`. На этом шаге передача
объявлений по именам и полноценные HIR/MIR ещё оставались открытыми.

**Инженерный шаг v0.100.0 (B):** контракты функций и схемы записей передаются
по `DeclId`; номинальные `RecordId` и типы формирует frontend. Lowering не
восстанавливает сигнатуру при отсутствии проверенных фактов. Проверяются
контекст, снимки объявлений и происхождение IR; старые именные таблицы —
представление для инструментов, не источник фактов backend. Объём и проверки:
`docs/DECLARATION_IDENTITY.md`. Эта ограниченная граница закрыта; полный
Resolved HIR/MIR и перенос разрешения всех ссылок в frontend остаются Open.
Следующий инженерный шаг — явная приёмка всех шести условий C-min, затем D/E
по прежним условиям. Полный C не закрывается ограниченным replay.

Recursive Discovery Research Program R0–R6 учитывается как отложенная
исследовательская очередь. Её реализация сейчас не начинается и не меняет
инженерный приоритет или критерии N01–N16.

**Сводная версия v0.100.1:** полный исходный комплект включает изменения до
v0.100.0 и дополнительный Q(i) API из отдельного патча. Существующие
`ComplexQ`/`complexq_*` и профиль 1..16384 бит сохранены; счёт N01–N06
остаётся 6/16. Это объединение не закрывает новый этап A–H или C-min.
Объём: `docs/CUMULATIVE_BUILD.md`. Исследовательский документ
`docs/RECURSIVE_DISCOVERY_RESEARCH_PROGRAM.md` включён как отложенный план.

### C-min

Ближайший объём C ограничен независимой проверкой равенств математических Nat:
переменные, неотрицательные литералы, сложение и умножение, существующие правила
`nat-semiring-v1` из `docs/EQUATIONAL_REPLAY.md`. Приёмка требует всех условий:

1. Структурированный DAG проверяется без source checker, runtime и поиска доказательства.
2. Проверяются области переменных, все ссылки и точное соответствие корня заявленному равенству; подмена цели или шага отвергается после пересчёта fingerprint.
3. Аксиомы допускаются только из явно переданного внешнего контекста; самостоятельный файл не объявляет себе аксиомы, CLI использует пустой контекст.
4. Неверные версии, правила, циклы, повреждённый формат и лишние данные отвергаются; исчерпание бюджета отличается от ложности утверждения.
5. Экспорт/replay работает после удаления исходника; аудит различает `kernel-replay` и `legacy-trusted` и сохраняет зависимости доверия.
6. Граница гарантий явна: Nat-равенство не доказывает `Defined_128`, безопасность памяти или корректность C backend и не разрешает удаление машинных проверок.

**Статус v0.101.0: C-min принят (Validated).** Каждое из шести условий
сопоставлено с отдельным тестом в `c_min_acceptance.rs` и `cli_c_min.rs`
(таблица — `docs/EQUATIONAL_REPLAY.md`, раздел «C-min acceptance»). Полный C
остаётся Open; следующий инженерный этап — D.

Существующий фрагмент v0.88 — база этой приёмки. Свидетельства:
`equational_kernel.rs`, `certificate_audit.rs`, `cli_proof_replay.rs` и
проверки Typed Core/стирания. Статус нового переходного критерия — Designed;
его закрытие требует явного сопоставления всех шести условий с результатами
проверок. Правка плана сама по себе не закрывает C-min или полный C.
После приёмки C-min и необходимых границ A/B можно переходить к D.
Определения, общие леммы, подстановка, логика, кванторы и индукция сохраняются
как Open полного C; они не входят в этот переходный критерий. Нарушения
soundness или доверия в используемом фрагменте всегда блокируют переход.

### Инженерный срез v0.130.0 — функции, обобщения, прикладной ввод-вывод

Этапы A/B, E, F/G: `FnEffect` сохраняет явные границы эффектов и частичности
через значения функций, замыкания, generics и IR. Добавлены четыре ограничения
callable и пять встроенных проекций типов. Девять итеративных операций обхода
имеют предсказуемый порядок и ранний выход; `std.effects` предоставляет
обобщённые обёртки. `std.files` получает построчные callbacks и атомарные
преобразования; существующий HTTP-сервер принимает обработчик с файловым I/O.

Приёмка: дифференциальные тесты интерпретатора/C, отрицательные программы,
повреждение IR, 50 000 элементов, ошибки файлов и реальный loopback HTTP.
Подробный контракт: `docs/EFFECT_FUNCTIONS.md`. Предыдущие исправления
0.129.0 включены в накопительный патч.

Открыты пользовательские ассоциированные типы/HKT, произвольные владеющие
контейнеры, lifetime/mutable borrow, задачи/async/cancellation, TLS и полное
доказательство компилятора. Исследовательская программа Recursive Discovery
R0–R6 остаётся отдельной отложенной очередью. Этот срез не закрывает целиком D–G.

### Приоритет следующей инженерной работы

| Порядок | Инженерный результат | Объективный критерий приёмки |
|---|---|---|
| 1 | Согласованная семантика A/B и недостающие границы Typed Core | Исходные ID/Span, типы и эффекты проверяются до backend; регрессии интерпретатора и C фиксируются тестами |
| 2 | Приёмка ограниченного C-min | Шесть условий C-min подтверждены; общий этап C остаётся открытым |
| 3 | Владение и изменяемые ресурсы (D) | Контракты move/borrow/lifetime и очистки на всех путях управления; тесты на ошибках и ранних выходах |
| 4 | Плотные коллекции и обобщения (E) | Вектор/срез/буфер и пользовательские параметризованные типы без неявной поэлементной упаковки; воспроизводимые измерения |
| 5 | Системные API (F) | Файлы, каталоги, ошибки и минимальный FFI; законченный преобразователь файлов, работающий в native-режиме |
| 6 | Сеть и структурированная конкурентность (G), инструменты (H) | Долгоживущая служба с отменой и ограничением ресурсов; отдельная компиляция, пакеты, LSP/диагностика по критериям этапов |

Этот порядок выражает **зависимости**, а не запрещает совместимые исправления.
Самостоятельные библиотеки математики проходят свою приёмку параллельно, не
создавая новых привилегированных правил ядра компилятора. SIMD/GPU, высшая
гомологическая алгебра, HoTT, амплитуэдры и другие исследовательские области
не являются условием выпуска универсального DLM v1.0.

### Сквозные проверки универсальности

- **Обработчик файлов:** перечисление → чтение → разбор → преобразование →
  запись, типизированные ошибки и освобождение ресурсов.
- **Сетевой сервер:** несколько клиентов, отмена, ограничение памяти,
  длительная работа без утечек.
- **Вычислительная библиотека:** точные и машинные операции, массивы,
  общие алгоритмы, сравнение интерпретатора и native C, измерения стоимости.

Завершение проверяется отдельно по каждому свойству: `Designed`,
`Implemented`, `Validated`, `Proven`, `Open`. Число тестов и число выполненных
математических критериев не заменяют доказательство корректности компилятора.
После каждого патча указывать затронутый этап A–H либо математический ID,
проверки, открытые ограничения и влияние на создание обычных программ.

---

## 0. Исходная стратегия (исторический контекст)

Этот документ фиксирует первоначальную стратегию развития **DLM / ЯРД** после анализа текущего состояния проекта и материалов из `BOOKS.zip`.

Главная цель дорожной карты — не просто перечислить будущие версии, а удержать архитектурную дисциплину проекта:

- не превратить `checker.rs` в монолит;
- не смешать `Truth`, `Provable`, `Proof`, `RuntimeWitness`, `Axiom` и `Unsafe`;
- не потерять passport-семантику при росте языка;
- заранее заложить IR-слои, passes, proof kernel, тестирование инвариантов и audit-модель;
- развивать DLM как формальное ядро плюс цепочку проверяемых преобразований.

DLM должен оставаться языком, где программа не только выдаёт результат, но и объясняет:

- что это за результат;
- из какой теории он пришёл;
- чем он доказан;
- какие аксиомы использованы;
- какой trust-level назначен;
- какие bridge-переходы были сделаны;
- какие границы soundness не были пересечены.

---


## 0.1. Историческая актуализация после v0.31.2: сначала hardening, потом новая метаматематика

После проверки `v0.31.2` курс ROADMAP уточнён. Reflection / Self-Reference Guard стабилизирован, но hotfix-цепочка `v0.31.0 -> v0.31.1 -> v0.31.2` показала главный практический риск: если safety-sensitive правила остаются локальными списками внутри `checker.rs`, легко забыть одну опасную форму и получить неправильный класс ошибки или soundness-дыру.

Поэтому ближайшие версии переставлены в пользу архитектурного укрепления:

```text
v0.31.2 — stable Reflection / Self-Reference Guard
v0.32.0 — Semantic Core Hardening ✅
v0.33.0 — Span / Diagnostic Foundation ✅
v0.34.0 — ID / Resolver Skeleton ✅
v0.35.0 — Checker Orchestration / First Pass Split
v0.36.0 — Property-Based Invariant Tests
v0.37.0 — Meta-Level Stratification
```

Главный принцип:

```text
Сначала сделать DLM устойчивым для дальнейшей разработки агентами.
Потом продолжать наращивать метаматематику.
```

`v0.32.0` начал этот разворот: bridge preservation, trust policy и capability/passport rules вынесены из монолитного чекера в отдельные модули.

`v0.33.0` продолжает hardening-линию: добавлен `SourceSpan` и foundation для точных diagnostics без изменения синтаксиса языка и без пересборки AST-модели.

`v0.34.0` добавляет первый ID / resolver skeleton: typed IDs, `IdAllocator`, `Resolver`, `ResolvedModule` и `SymbolTable`. Это не меняет публичный язык, но готовит AST -> HIR -> ResolvedHIR pipeline.

---

## 1. Текущее состояние проекта (v0.100.0)

В `Cargo.toml` указан `0.100.0`. DLM — действующий Rust-прототип с
проверкой программ, интерпретатором и C backend (`dlm build`) для
поддерживаемого исполняемого подмножества языка. Есть функции, записи,
сопоставление с образцом, Text, Nat/Int с машинной u128/i128-семантикой,
базовые эффекты ввода-вывода, формальные утверждения и аудит.

После v0.87 исполняемый IR передаёт проверенные типы и контракты;
после v0.88 доступен ограниченный независимый replay Nat-равенств.
В математических библиотеках v0.89–v0.97 присутствуют ограниченные
F2/Fp-гомологии, конечная алгебра, рациональные матрицы, source/native
многословные целые и дроби до 16384 бит по документированным профилям.
Это вычислительные и runtime-checked результаты; они не означают полного
proof kernel или поддержки всех теорий алгебраической топологии.

Открыты: полный независимый proof replay и этап C; статическое владение и
изменяемые плотные буферы (D/E); файлы, FFI, сеть, асинхронность и системная
библиотека (F/G); пакеты и инструменты (H). Часть A/B ещё требует
полного Resolved HIR/MIR и переноса разрешения ссылок в frontend. Подробные реализованные
фрагменты и ограничения — в `docs/LAW_STATUS.md`.

Актуальные команды проверки (наличие конкретного backend/компилятора и
платформы проверять отдельно):

```bash
cargo test --workspace --locked --offline
cargo run -p dlm_cli -- --help
```

Исторический baseline `v0.31.2` и промежуточные патчи сохранены в последующих
разделах, но более не считаются текущей версией или активной очередью работ.

### Исторический срез v0.31–v0.34

Сохранён исходный текст о прежнем baseline; команды и статусы ниже относятся
к этому историческому срезу.

**DLM — Deductive Logic Machine** сейчас уже не просто черновой синтаксис языка. Это работающий Rust-прототип формального языка, где математические объекты, программы, доказательства, trust-уровни, provenance, validation state, theory context и derivation history представлены как части единой паспортной модели.

Главная идея проекта уже реализуется практически:

> Значение в DLM — это не только runtime object, но и объект с логическим паспортом.

Текущая стабильная линия уже умеет:

```text
dlm check <file.dlm>
dlm run <file.dlm>
dlm explain <file.dlm>
```

На данный момент подтверждённая стабильная база:

```text
v0.31.2 — Reflection / Self-Reference Guard stable baseline
```

Текущий активный слой:

```text
v0.34.0 — ID / Resolver Skeleton
```

Текущая baseline-проверка для `v0.31.2` и последующих hardening-патчей:

```powershell
cargo check
cargo test
cargo run -p dlm_cli -- check examples\valid\reflection_self_reference_guard.dlm
cargo run -p dlm_cli -- run examples\valid\reflection_self_reference_guard.dlm
cargo run -p dlm_cli -- explain examples\valid\reflection_summary_axiom.dlm
```

После успешной проверки `v0.33.0` архитектурный hardening продолжен этапом `v0.34.0 ID / Resolver Skeleton`.


---

## 2. Что уже построено

### 2.1. Базовый язык и CLI

Уже есть минимальный язык `.dlm`:

```dlm
theory Meta {
    let x = 7
    print_decimal(x)
}
```

Реализованы:

- parser;
- AST;
- checker;
- diagnostics;
- runtime;
- CLI;
- examples;
- tests;
- docs.

Команды:

```text
dlm check
dlm run
dlm explain
```

### 2.2. Passport-модель

Главное ядро проекта — **паспорт значения**.

Паспорт сейчас содержит:

```text
TypeKind
ConstructionMode
CostClass
TrustLevel
Provenance
ValidationState
TheoryContext
LocationContext
CapabilitySet
HistoryChain
```

То есть каждое значение знает:

- что оно такое;
- как оно построено;
- какова цена его проверки;
- можно ли ему доверять;
- из какой теории оно пришло;
- какие операции над ним разрешены;
- какая у него история происхождения.

Ключевой принцип:

```text
Операция разрешается не по одному типу, а по паспорту:
type + capabilities + trust + theory + history
```

### 2.3. Trust policy

Уже реализованы режимы доверия:

```text
research mode
trusted-only mode
allow-unsafe mode
```

Работают trust-уровни:

```text
Checked
Builtin
Axiom
Oracle
Unsafe
```

Главный закон:

```text
Axiom / Oracle / Unsafe не должны бесшумно становиться Checked.
```

В `--trusted-only` axiom/unsafe пути отрезаются.

### 2.4. HistoryChain

История значения уже стала полноценной ordered chain, а не set.

Это важно, потому что:

```text
A -> B -> C
```

и

```text
A -> C
```

логически разные derivation paths.

История сохраняет:

```text
created:literal_nat
runtime_input:read_nat
proof_kernel:term:true_intro
proof_kernel:check
bridge:quote
bridge:soundness
consistency:claim
consistency:axiom
truth:from_provable_axiom
```

---

## 3. Что добавлено в дорожную карту из BOOKS.zip

Материалы из `BOOKS.zip` дают не просто список книг, а конкретные архитектурные решения для DLM. Их нужно встроить в план разработки как обязательные инженерные и математические ориентиры.

### 3.1. Nanopass: дробить язык на маленькие passes

Источник: `nanopass.pdf`.

Главная польза для DLM:

> Не строить один огромный checker. Строить цепочку маленьких проверяемых проходов.

Целевая архитектура:

```text
source.dlm
  ↓
lexer
  ↓
parser
  ↓
RawAST
  ↓
AST validation pass
  ↓
HIR
  ↓
name / theory resolution pass
  ↓
ResolvedHIR
  ↓
type checking pass
  ↓
TypedIR
  ↓
proof-term checking pass
  ↓
ProofIR
  ↓
passport construction pass
  ↓
PassportIR
  ↓
bridge / policy validation pass
  ↓
CheckedModule
  ↓
soundness / audit summary
```

Практическое правило:

```text
Каждый pass должен иметь:
- входной IR;
- выходной IR;
- явно записанные инварианты;
- собственные ошибки;
- valid/invalid tests;
- regression tests.
```

Это должно стать главным архитектурным принципом после v0.31.

### 3.2. Essentials of Compilation: развивать язык слоями

Источник: `essentials-of-compilation.pdf`.

Главная польза для DLM:

> Не добавлять фичи хаотично. Каждая версия языка должна вводить один слой семантики и один набор инвариантов.

Для DLM это означает:

```text
DLM-0: Nat, Bool, theory, let
DLM-1: passport lattice
DLM-2: bridge taxonomy
DLM-3: proof terms
DLM-4: static proof kernel
DLM-5: modules/imports
DLM-6: HIR / TypedIR / PassportIR
DLM-7: verified transformations
```

Каждый новый слой должен иметь:

```text
grammar
AST / IR
checker rules
runtime/explain behavior
valid examples
invalid examples
property tests
invariant documentation
```

### 3.3. PLAI: не смешивать syntax, value и meaning

Источник: `plai-v325.pdf`.

Главная польза для DLM:

> Семантика языка важнее синтаксической формы.

Для DLM это значит, что нужно жёстко различать:

```text
Term<PA.Nat>       != PA.Nat
syntax_eq          != value_eq
value_eq           != proof_eq
ProofTerm<P>       != StaticProof<P>
Provable<P>        != TruthClaim<P>
RuntimeWitness<P>  != StaticProof<P>
```

Будущие опасные зоны:

```text
quote
macro
alias
desugaring
import
qualified names
syntax-level equality
runtime-level equality
proof-level equality
```

Каждая из этих зон должна иметь отдельный pass и отдельные ошибки.

### 3.4. Software Foundations / LF: proof objects и минимальное логическое ядро

Источник: `lf/`.

Главная польза для DLM:

> Доказательство должно быть объектом, а не комментарием к объекту.

В DLM это напрямую поддерживает:

```text
ProofTerm
StaticProof
kernel_check
ProofObjects
Curry–Howard style
Inductive propositions
Relations
Extraction-style thinking
```

Будущий proof kernel должен развиваться не как набор случайных функций, а как маленькая формальная система с явными конструкторами proof terms.

### 3.5. Software Foundations / PLF: formal semantics, type soundness, preservation/progress

Источник: `plf/`.

Главная польза для DLM:

> У языка должны быть свойства, которые можно формулировать как теоремы.

Для DLM нужно постепенно зафиксировать такие законы:

```text
Type preservation:
если term имеет тип T до шага вычисления,
то после допустимого шага он остаётся в T.

Passport preservation:
если value имеет passport P,
то допустимый pass не может удалить trust/provenance/history без явного правила.

Progress:
если checked module принят,
то он либо исполним, либо корректно остановлен на известной proof/trust/runtime границе.

Bridge preservation:
bridge сохраняет только те свойства, которые указаны в BridgeProfile.

Trust monotonicity:
Axiom / Oracle / Unsafe taint не исчезает неявно.
```

Это должно лечь в `docs/METATHEORY.md` и в будущие regression/property tests.

### 3.6. QuickChick: property-based тестирование инвариантов

Источник: `qc/`.

Главная польза для DLM:

> Примеры вручную не поймают все ошибки passport/bridge/trust lattice.

Для Rust-реализации DLM нужно использовать аналоги:

```text
proptest
quickcheck
insta snapshots
golden tests
```

Генераторы, которые нужно добавить:

```text
random Nat expressions
random Bool expressions
random Prop expressions
random theory names
random bridge kinds
random BridgeProfile combinations
random Passport values
random TrustLevel chains
random HistoryChain sequences
random invalid proof lifts
random quote/transport/soundness/reflection chains
```

Свойства, которые нужно тестировать:

```text
unsafe taint never disappears
axiom taint is monotonic
quote never preserves value
transport never preserves proof by default
soundness bridge always requires axiom taint
reflection never creates TruthClaim without explicit axiom path
runtime witness never becomes static proof directly
passport join is monotonic
history order is preserved
trusted-only rejects axiom/unsafe paths
```

### 3.7. Security Foundations: trust/passport как taint- и IFC-модель

Источник: `secf/`.

Главная польза для DLM:

> TrustLevel и passport можно рассматривать как security labels / taint labels.

Для DLM это означает:

```text
низкодоверенный источник не должен неявно стать высокодоверенным результатом;
unsafe/axiom/oracle taint не должен исчезать;
bridge должен явно описывать, что именно он сохраняет;
history chain должен фиксировать все trust-changing transitions.
```

Целевой закон:

```text
Если input passport имеет trust = Unsafe,
то output passport не может иметь trust = Checked,
если нет отдельного trusted proof-kernel path.
```

Это нужно оформить в будущем `policy.rs` и `passport_rules.rs`.

### 3.8. CPDT: reflection, dependent types и certified programming

Источник: `cpdt.pdf`.

Главная польза для DLM:

> Reflection — опасная зона. Она не должна бесплатно превращать синтаксис, доказуемость и истину друг в друга.

Для DLM важно:

```text
reflection не должен быть бесплатным;
soundness bridge должен быть явно axiom-tainted;
truth не должна появляться из provability без записанного допущения;
proof by reflection требует контролируемого kernel path;
каждый reflection path должен попадать в explain/audit.
```

Этот материал особенно важен для v0.31–v0.35 и будущего proof assistant слоя.

### 3.9. SLPJ: функциональное ядро и будущий evaluator/runtime

Источник: `slpj-book-1987-searchable.pdf`.

Главная польза для DLM:

> Если DLM будет расти в сторону функционального ядра, нужен отдельный Core language.

Это пригодится после стабилизации proof/passport слоя:

```text
lambda calculus
core language
graph reduction
lazy/strict evaluation boundary
functional IR
closure representation
```

Сейчас это не первый приоритет, но это важный ориентир для runtime/evaluator этапа.

### 3.10. SLF / VC / VFA: долгосрочная верификация runtime, памяти и алгоритмов

Источники: `slf/`, `vc/`, `vfa/`.

Главная польза для DLM:

```text
SLF — ownership/resource reasoning, memory/resource logic;
VC  — verified low-level/runtime/backend reasoning;
VFA — verified data structures and algorithms.
```

Это полезно позже для:

```text
remote memory regions
GPU memory
checkpoint/restore
distributed execution
verified stdlib data structures
verified backend/runtime contracts
```

Сейчас эти материалы нужно держать как поздний ориентир, а не тащить в MVP.

---

## 4. Уже закрытые математические блоки

### v0.22 — Universe Levels / Set vs Class

Реализовано:

```text
U0()
U1()
U2()
universe_succ(u)
set_of(u)
class_of(u)
set_lives_in(set)
class_level(class)
```

Главный закон:

```text
Set<U n> lives in U(n+1)
Class<U n> is not Set<U n>
set_of_all_sets() запрещён
```

Это первая защита от Russell-style universe ошибок.

### v0.23 — Definability Passport

Реализовано:

```text
Language
Encoding
MetaLevel
DefinableNat
```

Функции:

```text
language_L0()
encoding_godel()
meta_level(k)
definable_nat(language, encoding, bound, meta_level)
definability_bound(x)
definability_meta_level(x)
```

Заблокированы Berry-style конструкции:

```text
berry_number()
smallest_undefinable()
undefinable_nat()
bare definable_nat
```

Главный закон:

```text
Definability requires explicit language + encoding + bound + meta-level.
```

### v0.24 — BigNumber Hierarchy

Реализованы:

```text
Graham()
TREE(n)
BB(n)
fast_growing(level)
growth_parameter(x)
```

Главный закон:

```text
BigNat is finite but not decimal-printable by default.
```

Например:

```text
TREE(3) можно print_symbolic
TREE(3) нельзя print_decimal
BB(1000) finite but uncomputable
```

### v0.25 — Minimal Proof Kernel

Реализовано первое proof-kernel ядро:

```text
ProofTerm
StaticProof
check_proof(...)
```

Функции:

```text
proof_true()
true_intro()
proof_gt(a, b)
gt_intro(a, b)
check_proof(term)
kernel_check(term)
verify_proof(term)
```

Главная цепочка:

```text
kernel constructor
→ ProofTerm
→ check_proof
→ StaticProof
```

### v0.26 — Passport Soundness / Formal Metatheory

Добавлена команда:

```text
dlm explain <file.dlm>
```

Она показывает:

```text
values checked
static proofs
proof terms
kernel-checked proofs
runtime witnesses
axiom-tainted values
unsafe-tainted values
bridge events
soundness guarantee
invariant issues
```

Главный смысл:

```text
dlm check говорит: программа допустима.
dlm explain говорит: на каких trust/soundness основаниях она допустима.
```

### v0.27 — Formal Bridge Theory

Классифицированы bridge-типы:

```text
definitional
conservative
quote
transport
soundness
reflection
migration
materialize
unsafe
```

Для bridge теперь есть soundness profile:

```text
preserves_syntax
preserves_value
preserves_proof
preserves_truth
requires_axiom
is_conservative
is_reflective
is_reversible
taint
role
```

Главные законы:

```text
quote       preserves syntax only
transport   preserves value role only
soundness   requires axiom taint
reflection  requires explicit reflective controls
unsafe      has no safe preservation law
```

### v0.28 — Extended Infinity Mathematics

Расширена теория бесконечностей:

```text
Infinity<cardinal>
Infinity<ordinal>
Infinity<limit>
Infinity<potential>
Infinity<class>
Infinity<universe>
```

Функции:

```text
cardinal_add(a, b)
ordinal_add(a, b)
limit_omega()
potential_infinity()
potential_step(p)
class_infinity(class)
universe_infinity(universe)
```

Главный закон:

```text
режимы бесконечности не смешиваются.
```

### v0.29 — Provability / Truth Boundary

Реализовано разделение:

```text
Prop
Provable
TruthClaim
StaticProof
```

Главный закон:

```text
Provable_T(phi) ≠ Truth(phi)
```

Функции:

```text
prop_true()
prop_gt(a, b)
provable_of(static_proof)
truth_from_provable(...)
truth_from_provable_axiom(...)
```

Правила:

```text
truth_from_provable(...) запрещён без soundness/axiom lift.
truth_from_provable_axiom(...) разрешён, но становится trust=Axiom.
```

### v0.30 — Consistency / Incompleteness Boundary

Реализовано:

```text
ConsistencyClaim
IncompletenessBoundaryError
```

Функции:

```text
consistency_claim()
consistency_of_current()
consistent_current()
prove_consistency(claim)
prove_own_consistency(claim)
assume_consistency(claim)
consistency_axiom(claim)
consistency_from_axiom(claim)
```

Главный закон:

```text
Consistency<T> is a claim object, not a proof.
```

То есть:

```dlm
let c = consistency_claim()
let p = prove_consistency(c)
```

запрещено.

А вот:

```dlm
let p = assume_consistency(c)
```

разрешено, но только как:

```text
trust=Axiom
```

### v0.31 — Reflection / Self-Reference Guard

Выданный следующий слой.

Цель:

```text
запретить опасную reflection/self-reference без явного axiom-tainted пути.
```

Добавляется:

```text
ReflectionClaim
SelfReferenceClaim
ReflectionBoundaryError
```

Функции:

```text
reflection_claim(provable)
reflection_axiom(reflection_claim)
self_reference(prop)
godel_sentence()
self_reference_axiom(self_reference_claim)
```

Запрещаются опасные формы:

```text
reflect_provable(...)
prove_self_reference(...)
truth_of_self_reference(...)
liar_sentence()
truth_of_own_truth()
```

Главные законы:

```text
Reflection<T.phi> ≠ Truth(phi)
SelfReference<T.phi> ≠ Proof(phi)
SelfReference<T.phi> ≠ Truth(phi)
```

---

## 5. Где мы остановились

Проект остановился на переходе от общей паспортной математики к защите от метаматематических ловушек.

Уже закрыты:

```text
truth/provability boundary
consistency/proof boundary
bridge soundness classification
universe/class separation
definability guard
big number guard
minimal proof kernel
soundness explain layer
```

Следующий активный фокус:

```text
reflection/self-reference/metalevel safety
```

То есть сейчас мы строим не просто язык, а систему, которая не позволяет случайно смешать:

```text
объектный уровень;
мета-уровень;
доказуемость;
истину;
самоссылку;
аксиоматическое предположение;
проверенное доказательство.
```

---

## 6. Архитектурный план после анализа книг

### 6.1. Главный риск: монолитный checker

Текущий MVP нормально держится на `checker.rs`, но дальше это станет узким местом.

Запрещённое направление развития:

```text
parser.rs
checker.rs  ← всё: имена, типы, паспорта, proof, bridges, diagnostics
runtime.rs
```

Целевое направление:

```text
crates/dlm_core/src/
  lexer.rs
  parser.rs
  ast.rs
  span.rs
  ast_validate.rs
  ids.rs
  hir.rs
  lower.rs
  resolve.rs
  types.rs
  typeck.rs
  proof.rs
  proofck.rs
  passport.rs
  passport_rules.rs
  passport_infer.rs
  bridge.rs
  bridgeck.rs
  policy.rs
  soundness.rs
  audit.rs
  diagnostics.rs
  runtime.rs
```

### 6.2. IR-слои, которые нужно ввести

Нужно перейти от прямой работы по AST к последовательной модели:

```text
RawAST
  только синтаксис и исходные имена

ValidatedAST
  синтаксически корректная структура без грубых AST-ошибок

HIR
  high-level IR: теории, объявления, выражения, но ещё с unresolved names

ResolvedHIR
  все имена, theory references, imports и bridges переведены в IDs

TypedIR
  типы проверены и записаны явно

ProofIR
  proof terms отделены от runtime expressions

PassportIR
  каждому value/term назначен паспорт

CheckedModule
  финальный модуль после bridge/policy/soundness checks
```

### 6.3. ID-модель вместо строковых имён

Чтобы imports/modules не сломали систему, нужно подготовить:

```rust
pub struct FileId(pub u32);
pub struct ModuleId(pub u32);
pub struct TheoryId(pub u32);
pub struct ValueId(pub u32);
pub struct TypeId(pub u32);
pub struct BridgeId(pub u32);
pub struct ProofId(pub u32);
```

Строковые имена должны жить только на ранних этапах (`RawAST`, `HIR`). После resolution всё должно ссылаться на IDs.

### 6.4. Span вместо line

Сейчас `line: usize` достаточно для MVP, но мало для нормального языка.

Целевая модель:

```rust
pub struct Span {
    pub file_id: FileId,
    pub start: BytePos,
    pub end: BytePos,
}

pub struct BytePos(pub u32);
```

Это нужно для:

```text
точных diagnostics;
многофайловых imports;
IDE/LSP;
JSON diagnostics;
passport diff;
source mapping;
golden tests.
```

---

## 7. Ближайший план: v0.31 → v0.35

### v0.31 — Reflection / Self-Reference Guard

Статус:

```text
патч выдан;
нужна локальная проверка.
```

Definition of done:

```text
cargo check OK
cargo test OK
reflection_self_reference_guard.dlm OK
reflection_summary_axiom.dlm explain показывает axiom-taint
invalid examples корректно падают
README/docs/test matrix обновлены
```

После успеха:

```powershell
git add .
git commit -m "v0.31: add reflection and self-reference guard"
git tag v0.31.0
git push
git push origin v0.31.0
```

### v0.32 — Meta-Level Stratification

Цель:

```text
жёстко разделить object theory, meta theory, meta-meta theory.
```

Нужно добавить:

```text
MetaLevel<T, n>
ObjectLevel
MetaTheory
ReflectionLevel
```

Функции:

```text
object_level()
meta_level_of(theory)
lift_to_meta(value)
meta_quote(value)
```

Главный закон:

```text
объектный уровень не может говорить о собственной truth/provability без явного подъёма в meta-level.
```

Новые ошибки:

```text
MetaLevelError
LevelEscapeError
```

Дополнение из книг:

```text
- использовать LF/PLF как ориентир для object/meta-language separation;
- не смешивать object syntax и meta syntax;
- meta_quote должен создавать Term<T>, а не TruthClaim<T>;
- каждый lift_to_meta должен записываться в HistoryChain.
```

### v0.34.0 — ID / Resolver Skeleton

Статус:

```text
реализовано как hardening-патч перед HIR / ResolvedHIR.
```

Добавлено:

```text
ids.rs
resolve.rs
FileId / ModuleId / TheoryId / ValueId / TypeId / BridgeId / ProofId
IdAllocator
Resolver
ResolvedModule / ResolvedTheory / ResolvedValue / ResolvedBridge
SymbolTable
```

Главный закон:

```text
после успешного resolver pass каждая declared theory/value/bridge имеет typed ID,
а bridge endpoints указывают на существующие TheoryId.
```

Ограничение:

```text
checker.rs ещё не переведён на ResolvedModule; это будет следующий orchestration шаг.
```

### v0.33 — Statement / Theorem Layer

Цель:

```text
отделить proposition от theorem declaration.
```

Добавить:

```text
Statement
Theorem
Goal
Hypothesis
```

Функции:

```text
statement(prop)
theorem(name, prop)
goal(prop)
assume_hypothesis(prop)
```

Главный закон:

```text
Prop is not Theorem.
Theorem requires checked proof or explicit axiom status.
```

Дополнение из книг:

```text
- theorem должен иметь явный trusted base;
- theorem без StaticProof должен попадать в AxiomRegistry;
- Statement должен быть синтаксическим/логическим объектом, но не proof object;
- HypothesisSet должен быть частью ProofContext, а не глобального состояния.
```

### v0.34 — Proof Goal System MVP

Цель:

```text
начать строить маленькую proof assistant модель внутри DLM.
```

Добавить:

```text
GoalState
ProofContext
HypothesisSet
TacticStep
```

Функции:

```text
begin_proof(goal)
intro(ctx)
exact(ctx, proof)
close_proof(ctx)
```

Главный результат:

```text
proof scripts begin to produce StaticProof only through kernel-checked closure.
```

Дополнение из книг:

```text
- опираться на LF ProofObjects и PLF STLC/STLCProp;
- ProofContext должен быть иммутабельной/контролируемой структурой;
- close_proof не должен обходить kernel_check;
- каждый tactic step должен сохранять историю вывода.
```

### v0.35 — Axiom Registry / Trusted Base Accounting

Цель:

```text
каждая аксиома должна быть видима в отчёте.
```

Добавить:

```text
AxiomRegistry
TrustedBase
AssumptionSet
```

Команда `dlm explain` должна показывать:

```text
trusted base:
  builtin rules: N
  explicit axioms: N
  unsafe assumptions: N
  soundness assumptions: N
  consistency assumptions: N
  reflection assumptions: N
```

Главный закон:

```text
нет скрытых аксиом.
```

Дополнение из книг:

```text
- CPDT: reflection assumptions считать частью trusted base;
- Security Foundations: axiom taint должен вести себя как taint label;
- QuickChick/proptest: добавить генеративные проверки, что axiom taint не исчезает.
```

---

## 8. Архитектурный hardening: v0.36 → v0.42

Этот блок добавлен после анализа `BOOKS.zip`. Его лучше выполнить до большого расширения синтаксиса.

### v0.36 — BridgeProfile Unification

Цель:

```text
сделать единый BridgeProfile, которым пользуются checker, soundness, explain и audit.
```

Нужно добавить/вынести:

```text
bridge.rs
bridgeck.rs
BridgeProfile
BridgePreservation
BridgeTaint
BridgeRole
```

Главный закон:

```text
Ни checker, ни soundness.rs не должны иметь отдельную несогласованную логику bridge-preservation.
```

Definition of done:

```text
- все bridge-типы описаны через один BridgeProfile;
- checker использует BridgeProfile;
- explain использует BridgeProfile;
- tests проверяют quote/transport/soundness/reflection/unsafe;
- docs/BRIDGE_THEORY.md обновлён.
```

### v0.37 — Passport Lattice / Policy Rules Split

Цель:

```text
вынести правила trust/capability/passport из общего checker.
```

Нужно добавить:

```text
policy.rs
passport_rules.rs
TrustLattice
CapabilityRules
PassportJoin
PassportMeet
TaintPropagation
```

Главные законы:

```text
Axiom taint is monotonic.
Unsafe taint is never hidden.
Capabilities define allowed operations.
Passport join is monotonic.
```

Definition of done:

```text
- отдельные unit tests для trust lattice;
- отдельные unit tests для capability checks;
- no direct ad-hoc trust comparison inside checker.rs;
- trusted-only mode использует policy.rs.
```

### v0.38 — HIR / Resolution MVP

Цель:

```text
подготовить нормальную module/import/theory архитектуру.
```

Добавить:

```text
ids.rs
hir.rs
lower.rs
resolve.rs
NameResolver
TheoryResolver
BridgeResolver
SymbolTable
```

Главный закон:

```text
после resolution ключевые ссылки должны быть ID-based, а не String-based.
```

Definition of done:

```text
- RawAST → HIR работает;
- HIR → ResolvedHIR работает;
- TheoryId используется внутри checker;
- diagnostics сохраняют Span исходного имени;
- старые examples не ломаются.
```

### v0.39 — TypedIR / ProofIR / PassportIR MVP

Цель:

```text
разделить типизацию, proof-checking и passport inference на разные слои.
```

Добавить:

```text
TypedIR
ProofIR
PassportIR
typeck.rs
proofck.rs
passport_infer.rs
```

Главный закон:

```text
ProofTerm не должен быть обычным runtime expression.
StaticProof не должен появляться без proofck/kernel path.
Passport inference не должен менять типовую семантику.
```

Definition of done:

```text
- checker.rs становится orchestration layer, а не местом всей логики;
- типовые ошибки идут из typeck.rs;
- proof errors идут из proofck.rs;
- passport errors идут из passport_infer.rs/passport_rules.rs;
- explain работает поверх PassportIR/CheckedModule.
```

### v0.40 — Span / Diagnostic Engine MVP

Цель:

```text
перейти от line-only diagnostics к полноценным Span.
```

Добавить:

```text
span.rs
FileId
BytePos
Span
DiagnosticBuilder
RelatedDiagnostic
PassportDiff
```

Новые возможности:

```text
primary error
secondary labels
reason chain
passport diff
suggested fix
minimal example
JSON diagnostics groundwork
```

### v0.41 — Property-Based Test Layer

Цель:

```text
добавить генеративные проверки паспортов, мостов и trust policy.
```

Rust-инструменты:

```text
proptest
quickcheck
insta snapshots
```

Свойства:

```text
unsafe taint never disappears
axiom taint is monotonic
quote never preserves value
transport never preserves proof by default
soundness bridge always requires axiom taint
reflection never creates TruthClaim without explicit axiom path
runtime witness never becomes static proof directly
passport join is monotonic
history order is preserved
trusted-only rejects axiom/unsafe paths
```

### v0.42 — Metatheory Documentation Pass

Цель:

```text
зафиксировать формальные свойства DLM в документации.
```

Добавить:

```text
docs/METATHEORY.md
docs/PASSPORT_LATTICE.md
docs/BRIDGE_THEORY.md
docs/TYPE_SOUNDNESS_NOTES.md
docs/TRUST_IFC_MODEL.md
```

Минимальные свойства:

```text
Progress
Preservation
Passport preservation
Trust monotonicity
Bridge preservation
Axiom accounting
Runtime/proof separation
Reflection boundary
```

---

## 9. Средний план: v0.43 → v0.55

### v0.43 — Quantifier MVP

Добавить:

```text
Forall
Exists
BoundVar
Predicate
```

Функции:

```text
forall(x, prop)
exists(x, prop)
instantiate(forall_proof, value)
witness(exists_claim, value)
```

Главные риски:

```text
scope capture
free variable leakage
runtime-dependent quantifier misuse
```

Дополнение из книг:

```text
- использовать PLF/STLC подход к variables, substitution, contexts;
- добавить alpha-equivalence и capture-avoiding substitution;
- bound/free variables должны быть отдельным pass.
```

### v0.44 — Equality / Rewrite Kernel

Добавить:

```text
EqProof
RewriteRule
Congruence
Substitution
```

Функции:

```text
refl(x)
symm(eq)
trans(eq1, eq2)
rewrite(term, eq)
```

Главный закон:

```text
value equality, syntax equality, proof equality и rewrite equality остаются разными слоями.
```

Дополнение из книг:

```text
- rewrite должен быть proof-level operation;
- нельзя переписывать TruthClaim через syntax_eq;
- каждый rewrite должен иметь EqProof или explicit trusted rule.
```

### v0.45 — Nat Induction MVP

Добавить:

```text
InductionScheme<Nat>
BaseCase
StepCase
InductionProof
```

Функции:

```text
nat_induction(base, step)
prove_by_induction(goal, induction_scheme)
```

Ограничение MVP:

```text
только статические finite Nat propositions.
```

### v0.46 — Module / Import System

Добавить:

```text
import
export
public/private theorem
module passport
dependency graph
```

Команды:

```text
dlm check project
dlm explain project
```

Новые риски:

```text
циклические imports;
trusted dependency leakage;
public/private theorem leakage;
theory alias confusion;
shadowing;
version mismatch.
```

### v0.47 — Kernel Audit Report

Расширить `dlm explain` до полноценного аудита.

Команда:

```text
dlm audit <file.dlm>
```

Аудит должен показывать:

```text
proof kernel rules used
axioms used
bridges used
unsafe sources
runtime witnesses
universe lifts
reflection/self-reference guards
consistency assumptions
trusted base
policy mode
property/invariant warnings
```

### v0.48 — Standard Core Library

Создать `std/core`:

```text
Nat
Bool
Prop
Proof
Eq
Order
Set
Class
Universe
Infinity
Definability
BigNat
```

Правило:

```text
stdlib не должна быть скрытой trusted base.
Каждый builtin/theorem/axiom из std должен иметь явный passport.
```

### v0.49 — Better Parser / Syntax Stabilization

Цель:

```text
уменьшить экспериментальность синтаксиса.
```

Добавить:

```text
better error spans
comments
multi-line expressions
theorem syntax
proof blocks
import syntax
```

### v0.50 — Human-Friendly Diagnostics

Добавить:

```text
primary error
reason chain
passport diff
suggested fix
minimal example
```

Пример:

```text
error: cannot use Provable(phi) as Truth(phi)

because:
  value is Provable<Meta.phi>
  required TruthClaim<phi>
  no soundness bridge found
  no axiom lift requested

suggestion:
  use truth_from_provable_axiom(...) if you intentionally accept Axiom taint
```

### v0.51 — Documentation Rebuild

Собрать документацию в структуру:

```text
docs/
  00_OVERVIEW.md
  01_LANGUAGE_SYNTAX.md
  02_PASSPORT_MODEL.md
  03_TRUST_MODEL.md
  04_PROOF_KERNEL.md
  05_THEORY_BRIDGES.md
  06_UNIVERSES.md
  07_PROVABILITY_TRUTH.md
  08_CONSISTENCY.md
  09_REFLECTION.md
  10_RUNTIME_MODEL.md
  11_GPU_CLUSTER_MODEL.md
  12_METATHEORY.md
  13_TESTING_STRATEGY.md
  14_ROADMAP.md
```

### v0.52 — Public Alpha Cut

Цель:

```text
сделать первую понятную публичную alpha-версию.
```

Критерии:

```text
cargo check/test stable
README актуален
ROADMAP.md актуален
docs readable
examples grouped
invalid examples documented
GitHub tags exist
release notes exist
no hidden target/build artifacts in repository
```

### v0.53 — Small-Step Semantics Notes MVP

Цель:

```text
зафиксировать операционную семантику хотя бы для малого ядра языка.
```

Добавить:

```text
docs/SMALL_STEP_SEMANTICS.md
step relation for core expressions
value forms
stuck states
trusted boundary states
runtime witness states
```

### v0.54 — Type Soundness Notes MVP

Цель:

```text
описать progress/preservation для малого DLM-core.
```

Минимум:

```text
progress for checked core expressions
preservation for type/passport under safe evaluation
explicit stuck states for unsafe/runtime/proof boundary
```

### v0.55 — Proof Kernel Rules Table

Цель:

```text
сделать proof kernel полностью обозримым.
```

Добавить:

```text
docs/PROOF_KERNEL_RULES.md
KernelRule enum
rule IDs
rule explanations
rule usage in audit
```

---

## 10. Дальнейший план: v0.56 → v0.70

### v0.56 — Verified Transformation Checks

Цель:

```text
каждый IR-pass должен иметь проверяемые до/после-инварианты.
```

Добавить:

```text
Pass trait
PassInvariant
PassReport
Debug IR dump
--dump-ir
--verify-passes
```

### v0.57 — Golden Tests / Snapshot Tests

Цель:

```text
стабилизировать вывод explain/audit/diagnostics.
```

Добавить:

```text
insta snapshot tests
golden diagnostics
golden explain reports
golden audit reports
```

### v0.58 — Desugaring Pass

Цель:

```text
отделить удобный синтаксис от core language.
```

Добавить:

```text
SurfaceAST
CoreAST
DesugarPass
```

Главный закон:

```text
Desugaring не должен добавлять proof/truth/trust без явного правила.
```

### v0.59 — Core Language Freeze Candidate

Цель:

```text
выделить минимальное стабильное ядро DLM-core.
```

Критерии:

```text
Core syntax stable
Core IR stable
Proof kernel MVP stable
Passport semantics stable
Trust lattice stable
BridgeProfile stable
```

### v0.60 — Real Runtime Architecture

Сейчас distributed/GPU слой в основном passport-symbolic.

Нужно разделить:

```text
symbolic runtime
local runtime
remote runtime
GPU runtime
cluster runtime
```

Главный закон:

```text
физическое исполнение не должно менять математический passport без явного materialize/migration bridge.
```

### v0.65 — Real Worker Runtime

Добавить:

```text
worker node
job scheduling
remote execution
serialization
checkpoint files
restore files
```

### v0.70 — GPU Backend Prototype

Позже можно добавить реальный backend:

```text
CUDA optional backend
ROCm optional backend
CPU fallback backend
```

Но важно:

```text
математический паспорт должен остаться выше физического исполнения.
GPU execution не должен ломать trust/proof semantics.
```

---

## 11. Поздний план: v0.71 → v0.90

### v0.75 — Package / Project System

Добавить:

```text
yard.toml package metadata
dependency lockfile
theory imports
trusted dependency policy
```

### v0.80 — IDE / LSP MVP

Добавить:

```text
syntax highlighting
diagnostics
go to definition
passport hover
theory graph view
proof status view
trust/audit hover
bridge path view
```

### v0.85 — Verified Data Structures Layer

Источник-ориентир: `vfa/`.

Добавить:

```text
verified maps
verified sets
verified tries
verified ordering structures
proof-carrying stdlib algorithms
```

### v0.90 — Runtime Resource Logic

Источник-ориентир: `slf/`.

Добавить основу для рассуждений о ресурсах:

```text
ownership of runtime resources
remote region capabilities
GPU region capabilities
checkpoint ownership
restore validity
resource separation
```

---

## 12. Долгосрочная цель: v1.0

v1.0 должна означать не «всё готово», а:

```text
язык имеет стабильное ядро;
passport semantics documented;
proof kernel MVP reliable;
trust model reliable;
theory boundary reliable;
basic stdlib exists;
examples and docs complete enough for external users.
```

Исторические минимальные критерии формального ядра v1.0 (ID 1–15 сохранены для ссылок старых патчей):

1. стабильный синтаксис MVP;
2. стабильный passport model;
3. стабильный trust lattice;
4. стабильная bridge theory;
5. proof kernel MVP;
6. theorem/goal MVP;
7. universe/set/class layer;
8. provability/truth/consistency/reflection guards;
9. project-level checking;
10. public documentation;
11. ROADMAP.md актуален;
12. `dlm audit` показывает trusted base;
13. property-based tests покрывают trust/passport/bridge laws;
14. IR pipeline отделён от parser/checker монолита;
15. diagnostics имеют Span и reason chains.

**Дополнительные обязательные прикладные условия выпуска DLM v1.0**
(критерии 1–15 сами по себе недостаточны для языка общего назначения):

16. Пользовательские типы, обобщения, векторы и срезы применяются в обычных программах с проверяемым владением и измеримой стоимостью.
17. Файлы, каталоги, типизированные ошибки и внешние ресурсы работают в интерпретаторе и поддерживаемом native backend; FFI имеет описанный ABI и lifetime.
18. Один полноценный файловый преобразователь проходит интеграционные и отрицательные тесты без внеязыковых обходных путей.
19. Одна долгоживущая сетевая служба проходит тесты отмены, ошибок, ресурсов и конкурентной нагрузки.
20. Пользовательские проекты собираются воспроизводимо; доступны документация, пакеты/версии зависимостей и базовая диагностика для внешнего пользователя.
21. На поддерживаемых платформах результаты интерпретатора и native backend сравниваются, а производительность и память измерены на опубликованных сценариях с одинаковой числовой семантикой.

Стабилизация синтаксиса/библиотек и гарантий требуется только для явно
объявленного профиля v1.0; исследовательские возможности могут оставаться
экспериментальными. Собственная GUI-библиотека, GPU и вся высшая математика
не являются обязательными условиями этого выпуска.

---

## 13. Главные инварианты проекта

Эти правила нельзя ломать без осознанного решения.

### 13.1. Provability is not Truth

```text
Provable<T.phi> ≠ Truth(phi)
```

Любой переход от provability к truth требует:

```text
explicit soundness bridge
```

или

```text
axiom-tainted lift
```

### 13.2. Consistency is not Proof

```text
Consistency<T> ≠ Proof(Consistency<T>)
```

Любая consistency assumption должна быть видна как:

```text
trust=Axiom
```

### 13.3. Reflection is not implicit

```text
Reflection is explicit only.
```

Самоссылка и reflection не должны появляться как побочный эффект quote/provability/truth операций.

### 13.4. Axiom taint is monotonic

Если объект получил:

```text
trust=Axiom
```

он не должен самопроизвольно становиться:

```text
trust=Checked
```

### 13.5. Unsafe taint is never hidden

Любой Unsafe-путь должен быть виден в:

```text
check
explain
audit
history
```

### 13.6. Bridge does not magically preserve everything

Каждый bridge обязан явно сказать, что он сохраняет:

```text
syntax
value
proof
truth
```

Нельзя считать, что `transport` или `quote` переносят truth.

### 13.7. HistoryChain is semantic data

`HistoryChain` — это часть смысла значения.

Его нельзя оптимизировать как set, потому что порядок событий важен.

### 13.8. Capabilities define allowed operations

Операция разрешается не по имени типа, а по capability.

Примеры:

```text
Nat with CanPrintDecimal можно печатать десятично.
BigNat without CanPrintDecimal нельзя.
Remote<Nat> нельзя print_decimal без materialize.
GpuValue<Nat> нельзя print_decimal без copy_from_gpu.
```

### 13.9. RuntimeWitness is not StaticProof

```text
RuntimeWitness<P> ≠ StaticProof<P>
```

Runtime-наблюдение может быть полезным, но оно не становится статическим доказательством без явного проверяемого пути.

### 13.10. Syntax is not value

```text
Term<T> ≠ T
```

`quote` создаёт синтаксический объект, а не значение и не proof/truth.

### 13.11. ProofTerm is not checked proof

```text
ProofTerm<P> ≠ StaticProof<P>
```

Только `kernel_check` / `check_proof` может поднимать proof term до `StaticProof`.

### 13.12. Desugaring must not add trust

Desugaring может менять форму программы, но не должен добавлять:

```text
TruthClaim
StaticProof
Checked trust
Axiom trust
bridge preservation
```

без явного правила.

---

## 14. Стандартный формат каждого следующего патча

Каждый новый патч должен содержать:

1. изменение версии в `Cargo.toml`;
2. обновление `README.md` при изменении публичной модели;
3. обновление `ROADMAP.md`, если меняется направление;
4. обновление `IMPLEMENTATION_NOTES.md`;
5. обновление `docs/*.md`;
6. обновление `docs/STD_CORE.md`;
7. обновление `docs/TEST_MATRIX.md`;
8. valid examples;
9. invalid examples;
10. regression tests;
11. unit tests для новых правил;
12. property-based tests для trust/passport/bridge, если затронута эта зона;
13. `cargo check`;
14. `cargo test`;
15. ZIP только с изменёнными файлами.

Минимальная проверка после каждого патча:

```powershell
cargo check
cargo test
cargo run -p dlm_cli -- check examples\valid\<new_example>.dlm
cargo run -p dlm_cli -- run examples\valid\<new_example>.dlm
cargo run -p dlm_cli -- explain examples\valid\<new_summary>.dlm
cargo run -p dlm_cli -- check examples\invalid\<new_invalid>.dlm
```

Если добавлен audit:

```powershell
cargo run -p dlm_cli -- audit examples\valid\<new_audit_example>.dlm
```

Если добавлен IR/pass:

```powershell
cargo run -p dlm_cli -- check examples\valid\<new_example>.dlm --verify-passes
cargo run -p dlm_cli -- check examples\valid\<new_example>.dlm --dump-ir
```

---

## 15. Git workflow

После успешной проверки патча:

```powershell
git status
cargo check
cargo test
git add .
git commit -m "v0.31: add reflection and self-reference guard"
git tag v0.31.0
git push
git push origin v0.31.0
```

Для следующих версий:

```powershell
git commit -m "v0.32: add meta-level stratification"
git tag v0.32.0

git commit -m "v0.33: add statement and theorem layer"
git tag v0.33.0

git commit -m "v0.34: add proof goal MVP"
git tag v0.34.0
```

Для архитектурных hardening-патчей:

```powershell
git commit -m "v0.36: unify bridge profiles"
git tag v0.36.0

git commit -m "v0.37: split passport policy rules"
git tag v0.37.0

git commit -m "v0.38: add HIR and name resolution MVP"
git tag v0.38.0
```

---

## 16. Главные подводные камни и как их обойти

### 16.1. Подводный камень: один огромный checker

Симптомы:

```text
checker.rs растёт быстрее всего;
каждая новая фича требует править старые ветки;
bridge/trust/type/proof ошибки перемешаны;
explain начинает расходиться с checker;
тесты становятся хрупкими.
```

Решение:

```text
ввести passes;
ввести HIR/TypedIR/PassportIR;
checker.rs оставить orchestration layer;
каждый pass тестировать отдельно.
```

### 16.2. Подводный камень: строковые имена вместо ID

Симптомы:

```text
теории сравниваются как String;
imports ломают lookup;
qualified names становятся нестабильными;
shadowing ведёт к ошибкам;
модульность невозможно проверить строго.
```

Решение:

```text
FileId, ModuleId, TheoryId, ValueId, BridgeId, ProofId;
NameResolver;
SymbolTable;
ResolvedHIR.
```

### 16.3. Подводный камень: quote переносит больше, чем должен

Симптом:

```text
Term<T> начинает использоваться как T или Proof<T>.
```

Решение:

```text
quote preserves syntax only;
quote never preserves value/proof/truth by default;
BridgeProfile должен это enforce-ить.
```

### 16.4. Подводный камень: reflection становится дырой в soundness

Симптом:

```text
provability превращается в truth через reflection без явной аксиомы.
```

Решение:

```text
reflection path всегда explicit;
reflection assumptions видны в AxiomRegistry;
reflection events видны в explain/audit;
truth_from_reflection без axiom запрещён.
```

### 16.5. Подводный камень: runtime witness становится доказательством

Симптом:

```text
наблюдение во время выполнения начинает считаться StaticProof.
```

Решение:

```text
RuntimeWitness отдельный тип/роль;
RuntimeWitness → StaticProof запрещён без kernel/certified path;
explain показывает runtime witnesses отдельно.
```

### 16.6. Подводный камень: diagnostics невозможно улучшить из-за line-only

Симптомы:

```text
ошибки показывают только строку;
невозможно нормальное IDE;
невозможно точное указание imported source;
passport diff трудно связать с исходным кодом.
```

Решение:

```text
Span { file_id, start, end };
DiagnosticBuilder;
source labels;
related notes.
```

### 16.7. Подводный камень: ручные tests не ловят lattice ошибки

Симптомы:

```text
examples/valid проходят;
examples/invalid проходят;
но случайная цепочка bridge/trust ломает инвариант.
```

Решение:

```text
proptest/quickcheck;
random Passport;
random BridgeProfile;
random HistoryChain;
monotonicity properties;
taint preservation tests.
```

---

## 17. Карта материалов из BOOKS.zip по назначению

```text
nanopass.pdf
  Назначение:
    архитектура маленьких passes, IR pipeline, checker decomposition.
  Где применять:
    v0.36–v0.39, весь дальнейший compiler/checker architecture.

essentials-of-compilation.pdf
  Назначение:
    дисциплина staged compiler construction, IR, incremental language growth.
  Где применять:
    все версии, особенно v0.38–v0.56.

plai-v325.pdf
  Назначение:
    semantics через interpreters, scope, desugaring, syntax/value separation.
  Где применять:
    parser/HIR/desugaring/evaluator/diagnostics.

lf/
  Назначение:
    logic, proof objects, inductive propositions, Curry–Howard base.
  Где применять:
    proof kernel, StaticProof, ProofTerm, theorem layer.

plf/
  Назначение:
    operational semantics, Hoare logic, type systems, STLC, preservation/progress.
  Где применять:
    typeck, proofck, METATHEORY.md, soundness docs.

qc/
  Назначение:
    property-based testing methodology.
  Где применять:
    v0.41, tests for passport/trust/bridge laws.

secf/
  Назначение:
    noninterference, information-flow control, taint-like trust model.
  Где применять:
    policy.rs, TrustLattice, passport taint propagation.

cpdt.pdf
  Назначение:
    dependent types, proof automation, reflection, certified programming.
  Где применять:
    reflection guard, proof assistant layer, future dependent proof model.

slpj-book-1987-searchable.pdf
  Назначение:
    functional language implementation, core language, graph reduction.
  Где применять:
    future evaluator/runtime/core functional language.

slf/
  Назначение:
    separation logic, ownership/resource reasoning.
  Где применять:
    future remote/GPU/checkpoint resource semantics.

vc/
  Назначение:
    verified C / low-level verification.
  Где применять:
    future verified runtime/backend.

vfa/
  Назначение:
    verified functional algorithms and data structures.
  Где применять:
    future verified stdlib.
```

---

## 18. Концептуальная цель проекта

DLM движется к языку, где математический объект не просто записан, а полностью объясним:

```text
что это;
где это живёт;
из какой теории пришло;
чем доказано;
какой уровень доверия;
какая история вывода;
какие операции разрешены;
какие аксиомы использованы;
какие bridge-переходы были сделаны;
какие риски soundness есть.
```

Конечная цель:

```text
программирование + доказательства + trust accounting + symbolic mathematics + formal metatheory
```

в одной системе.

DLM должен стать языком, где программа может ответить:

```text
я не только посчитала результат,
я могу объяснить, почему этот результат допустим,
какие предположения использованы,
какие границы не были пересечены,
и где начинается аксиома, runtime witness или unsafe zone.
```

---

## 19. Краткая команда на ближайшие действия

Сейчас правильный порядок такой:

```text
1. Допрогнать и стабилизировать v0.31.
2. Закоммитить и затегать v0.31.0.
3. Добавить ROADMAP.md в корень репозитория.
4. Следующим патчем идти не только в v0.32, но и начать подготовку архитектурного hardening:
   - bridge.rs;
   - policy.rs;
   - passport_rules.rs;
   - ids.rs;
   - span.rs.
5. Не расширять язык слишком быстро, пока не начато разделение AST/HIR/TypedIR/PassportIR.
```

Главный приоритет:

```text
DLM должен расти не как набор функций, а как маленькое формальное ядро плюс цепочка проверяемых passes.
```

## v0.35.0 status note — Checker orchestration started

`v0.35.0` adds the first explicit pass pipeline around the checker:

```text
raw_ast_accepted -> name_resolution -> legacy_checker
```

This keeps the current language behavior stable while making the checker architecture ready for the planned HIR / ResolvedHIR / TypedIR / ProofIR / PassportIR split.

## v0.36.0 status note — Property-style invariant layer started

`v0.36.0` adds the first generated/enumerative invariant tests for the DLM semantic core.

The active protected surfaces are now:

```text
TrustLevel lattice
CheckPolicy thresholds
BridgeProfile / bridge_law consistency
quote / transport / soundness / reflection / unsafe bridge boundaries
passport trust preservation
HistoryChain order and multiplicity
```

This is intentionally dependency-free for now. The current finite lattices are exhaustively enumerated by deterministic tests. Later property-test work can add randomized AST/passport generators after the IR pipeline is more stable.

## v0.37.0 status note — Meta-Level Stratification foundation

`v0.37.0` adds the first explicit meta-level API before introducing theorem declarations or proof goals.

The implemented foundation is deliberately conservative:

```text
M0 = object level
M1 = meta level
M2 = meta-meta level
```

The new invariant is:

```text
syntax/provability/truth/self-reference of level N requires observer level > N
```

This prepares later reflection, theorem, HIR and ProofIR work without changing current `.dlm` syntax or weakening the legacy checker.

## v0.38.0 completed — Statement / Theorem foundation

`v0.38.0` adds the first internal theorem-declaration layer without introducing new surface syntax yet.

Implemented foundation:

```text
Statement<P>
Theorem<name:P>
Goal<P>
Hypothesis<P>
```

The main invariant is now represented in code and regression tests:

```text
Theorem requires StaticProof or explicit Axiom admission.
```

This prepares the next proof-assistant steps: `ProofContext`, `HypothesisSet`, `TacticStep` and `close_proof(...)`.


## v0.39.0 completed — Proof Context foundation

`v0.39.0` adds the first internal proof-context layer on top of the statement/theorem foundation.

Implemented foundation:

```text
ProofContext
HypothesisSet
TacticStep
ProofObligation
ProofClosure
```

The protected closure invariant is now explicit:

```text
Goal<P> + Statement<P> + StaticProof<P> => Theorem<name:P>
```

This prepares later `ProofIR`, tactic syntax and theorem-checker passes without changing current `.dlm` syntax.


## v0.40.0 completed — Tactic Script foundation

`v0.40.0` adds the first internal tactic-script model on top of the proof-context foundation.

Added:

```text
crates/dlm_core/src/tactic.rs
crates/dlm_core/tests/tactic_script.rs
docs/TACTIC_SCRIPT.md
```

Protected laws:

```text
Assume<P> keeps the goal open.
ExactStaticProof closes only through the existing ProofContext rule.
AdmitAxiom closes with explicit Axiom taint.
A closing tactic must be the final tactic in a script.
```

No public `.dlm` syntax was added. This prepares the future ProofIR/TacticIR layer without changing checker/runtime behavior.

## v0.41.0 completed — Proof Certificate foundation

`v0.41.0` adds the first internal proof-certificate model on top of tactic execution and proof closure.

New module:

```text
crates/dlm_core/src/certificate.rs
```

New focused tests:

```text
crates/dlm_core/tests/proof_certificate.rs
```

Important implementation laws:

```text
ProofCertificate is an audit artifact, not new proof evidence.
Only closed ProofClosure values can emit certificates.
Open tactic reports cannot be certified.
Axiom-admitted closures remain status=AxiomAdmitted and trust>=Axiom.
Certificate identity must match the theorem passport exactly.
Certificate fingerprint depends on trace order and certificate contents.
```

This is a foundation layer for later certificate serialization, proof audit reports and proof-kernel boundary hardening.


## v0.42.0 completed — Proof Certificate Audit / Export foundation

`v0.42.0` adds deterministic proof-certificate export and audit reporting.

This prepares the future CLI/API surface for emitting proof artifacts without yet adding new language syntax.


## v0.43.0 completed — Equality Proof / Rewrite foundation

`v0.43.0` adds the first core layer for equality proofs and rewrite certificates.

Completed:

- `EqProof` passport kind;
- `RewriteRule` passport kind;
- `RewriteCertificate` passport kind;
- forward/reverse rewrite application;
- ordered rewrite traces;
- axiom-taint preservation through rewrite certificates;
- regression tests for boolean equality separation, runtime/static separation, trace order, and trust preservation.

This prepares future theorem/tactic automation while keeping current `.dlm` programs stable.


## v0.44.0 completed — Rewrite Normalization / Audit foundation

`v0.44.0` adds bounded rewrite normalization and audit/export reporting over the equality rewrite layer.

Completed:

- ordered forward rewrite normalization;
- step-bound guard against cyclic rewrite systems;
- `RewriteNormalizationReport`;
- audit validation for trace/certificate endpoint consistency;
- stable text export for normalization reports;
- taint-preserving normalization certificates.

This prepares future simplification passes and theorem/tactic automation while keeping existing `.dlm` programs stable.


### v0.45.0 — Completed: Nat Induction MVP

Implemented the internal Nat induction proof foundation:

```text
InductionScheme<Nat,P>
BaseCase<P(0)>
StepCase<forall n:Nat. P(n) -> P(succ(n))>
InductionProof<forall n:Nat. P(n)>
```

The layer is intentionally core-only: no new `.dlm` syntax and no runtime/checker behavior changes.


## v0.47.0 — Module Interface / Import Audit Foundation

Added stable module interface artifacts on top of the v0.46 module/import system.

Changed/added files:

- `crates/dlm_core/src/module_interface.rs`
- `crates/dlm_core/tests/module_interfaces.rs`
- `docs/MODULE_INTERFACE_AUDIT.md`

New diagnostic kind:

- `ModuleInterfaceError[E0918]`

Protected laws:

- module interfaces are audit contracts, not theorem/proof/truth evidence;
- private interface entries cannot satisfy imports;
- import audits require explicit import edges in the resolved import graph;
- interface fingerprints are deterministic and change when exported evidence or visibility changes;
- exported trust taint is preserved in the interface summary.

No `.dlm` syntax, checker behavior or runtime behavior changed.


## v0.48.0 — Metatheory Dependency / Axiom Registry Foundation

Status: planned/patch delivered.

This is part of stage 1: Metamathematical Foundation. It introduces explicit axiom registries and ordered dependency audits before moving to ordinary language mathematics.

New follow-up targets for stage 1:

- theorem dependency graph;
- global metatheory closure report;
- conservative extension audit;
- bridge assumption inventory;
- proof-kernel dependency contract.

## v0.49.0 — Metatheory Closure Report Foundation

This patch continues track **1) Metamathematical foundation** by adding a global closure report layer over verified dependency audits.

New core concepts:

- `MetatheoryClosureReport`;
- `MetatheoryClosureStatus::{Closed, Open, Rejected}`;
- `ClosureObligation`;
- `ClosureObligationKind`;
- `metatheory_closure_report(...)`;
- `require_closed_metatheory_closure(...)`;
- `metatheory_closure_report_passport(...)`;
- `export_metatheory_closure_report(...)`.

Main law:

```text
verified dependency audit + closed obligations => closed metatheory closure report
```

Open obligations keep closure open. Rejected dependency audits reject closure. Axiom/oracle/unsafe taint remains visible.

## v0.50.0 — Conservative Extension Audit Foundation

Track: **1) Metamathematical foundation**.

This step adds conservative-extension audit reports. The goal is to make language/metatheory extension safety explicit before moving to ordinary mathematics.

A future proof kernel can feed this layer with complete theorem dependency graphs. For now the patch defines the audit surface and verifies strict theorem identity preservation:

```text
Theorem<name:P> in base == Theorem<name:P> in extension
```

Next metatheory steps before track 2:

- theorem dependency graph;
- bridge assumption inventory;
- global metatheory finalization report;
- proof/truth/reflection boundary consolidation.

## v0.51.0 — Theorem Dependency Graph / Global Metatheory Inventory

Status: implemented as part of the metamathematical foundation track.

Purpose:

```text
collect theorem/dependency/closure/conservative-extension evidence into one global graph
```

Added:

```text
TheoremDependencyNode
TheoremDependencyEdge
GlobalMetatheoryInventoryReport
MetatheoryInventoryStatus
GlobalMetatheoryInventory passport
TheoremDependencyError[E0922]
```

This layer prepares the project for closing the remaining metatheory foundation before starting the ordinary mathematics track.

## v0.52.0 — Soundness Boundary Ledger / Bridge Assumption Inventory

Continues stage 1, metamathematical foundation. Adds explicit accounting for soundness, reflection, consistency, truth-lift, oracle, and unsafe assumptions before moving toward ordinary mathematics or production runtime work.

---

## 20. Strategic Track — High-Performance Native Compilation

This track is a strategic future direction, not the current implementation focus. It must not interrupt the fixed development order:

```text
1) Metamathematical foundation
2) Ordinary language mathematics
3) Proof/audit architecture
4) Full proof kernel
5) Standard library
6) Runtime/production execution
7) High-performance native compilation
```

The goal is not to claim that DLM is magically faster than every language in every workload. The realistic target is:

```text
DLM-Fast compiles a restricted, proof-erased subset to native code at C/C++/Rust level,
and can outperform ordinary implementations in domains where proof/passport facts enable stronger optimization.
```

Required future layers:

```text
CoreIR / FastIR
OptimizationContractIR
ProofErasure
PassportErasure
Effect/capability inference
Ownership/region memory model
NoAlloc / NoAlias / BoundsProof
LLVM backend
MLIR dialects
Cranelift/JIT backend
SIMD/vectorization contracts
PGO/LTO build modes
ASM emission and inspection
Benchmark suite against C++/Rust/C/Zig/Fortran
Differential testing against reference runtime
```

Main performance law:

```text
proof/passport/audit evidence is used before code generation;
hot runtime code receives erased, minimal machine-level representations only after verified erasure.
```

Examples of proof-guided optimization facts:

```text
index is in bounds;
integer overflow is impossible;
array is sorted;
arguments do not alias;
loop bound is static;
function is pure;
function allocates no memory;
matrix shape is fixed;
value is aligned for SIMD;
graph is acyclic;
query predicate is monotonic.
```

These facts can justify:

```text
bounds-check removal;
overflow-check removal;
loop unrolling;
SIMD vectorization;
branchless lowering;
allocation removal;
layout specialization;
parallel reductions;
query-plan specialization;
cache-friendly data layout.
```

Safety constraints:

```text
Fast mode must not hide axiom/oracle/unsafe taint.
Fast mode must not turn RuntimeWitness into StaticProof.
Fast mode must not erase proof/passport evidence without an erasure certificate.
Fast mode must not compile reflection-heavy proof construction into hot loops.
Fast mode must remain explainable through build/audit artifacts.
```

See `docs/HIGH_PERFORMANCE_COMPILATION.md`.



### v0.53 — Trusted Base Closure / Final Metatheory Foundation Gate

Цель:

```text
собрать axiom registry, dependency audits, closure reports, theorem inventory и soundness boundary ledger в один финальный trusted-base closure artifact.
```

Главный закон:

```text
AxiomRegistry + DependencyAudit + MetatheoryClosure + GlobalInventory + SoundnessBoundaryLedger
=> TrustedBaseClosure<closed|open|rejected>
```

Этот слой завершает текущую цепочку метаматематического accounting: теперь можно проверить, закрыт ли фундамент не локально, а как единая модель оснований.


### v0.54 — Metatheory Foundation Exit / Completion Checklist

Status target: final gate for item 1 — Metamathematical foundation.

Adds `MetatheoryFoundationExitReport`, a required-criteria checklist that decides whether DLM can move from metamathematical foundation work to ordinary language mathematics. The gate is ready only when meta-level, truth/provability, consistency, reflection, theorem/statement, proof-context, equality/rewrite, induction, module, axiom/dependency, closure, theorem-inventory, soundness-ledger, trusted-base, and regression criteria are explicitly satisfied.


---

## 21. Stage Readiness Control Model

Starting from the post-`v0.54` transition, DLM uses three readiness dimensions for every major stage:

```text
Local readiness
  implementation works locally: cargo check/test, feature tests, docs, diagnostics, examples, clean git state.

Architectural readiness
  the stage fits DLM's long-term architecture: passport model, proof/truth/runtime boundaries, trust monotonicity, module/audit integration.

Fundamental readiness
  the stage is robust as part of the final mathematical foundation: formal semantics, proof-kernel interpretation, substitution/quantifier pressure, stdlib/runtime/compiler pressure, external review.
```

This distinction prevents false closure. A stage can be ready enough to move forward without being complete in the absolute sense.

Current control map:

| Stage | Local readiness | Architectural readiness | Fundamental readiness | Meaning |
|---|---:|---:|---:|---|
| 1. Metamathematical foundation | 90–95% after full `v0.54` hotfix validation | 80–85% | 55–65% | MVP gate can close; not final forever |
| 2. Ordinary mathematics of the language | 5–10% | 30–40% | 20–30% | next active construction stage |
| 3. Proof/audit architecture | 60–70% | 70–80% | 45–55% | strong artifacts exist; needs deeper syntax/CLI/project integration |
| 4. Full proof kernel | 15–25% | 40–50% | 20–30% | minimal proof concepts exist; kernel still future work |
| 5. Standard library | 10–15% | 25–35% | 15–25% | mostly future work |
| 6. Runtime / production execution | 15–25% | 30–40% | 20–30% | symbolic/runtime MVP only |
| 7. High-performance native compilation | 0–5% | 25–35% | 10–20% | strategic track documented; backend not started |

For every future stage, patch notes should include a readiness delta:

```text
Readiness delta:
  Local readiness:         old -> new
  Architectural readiness: old -> new
  Fundamental readiness:   old -> new
```

Transition rule:

```text
Move forward when local and architectural readiness are high enough for the next layer to stress-test the previous layer.
Do not claim 100% fundamental readiness until the layer has survived formal semantics, proof-kernel, stdlib, runtime, compiler and external-review pressure.
```

Detailed model: `docs/STAGE_READINESS_MODEL.md`.


### v0.56 — Substitution / Alpha-Equivalence Foundation

Status: planned/active after `v0.55`.

Goal:

```text
make bound/free variables, alpha-equivalence and capture-avoiding substitution explicit before expanding quantifier and function semantics
```

Adds:

```text
VariableScopeReport
AlphaEquivalenceReport
SubstitutionReport
SubstitutionError
```

Core laws:

```text
alpha-equivalence may rename binders only
substitution must not cross a shadowing binder
substitution must reject capture risk
substitution is not theorem/proof/truth
```

Readiness delta:

```text
Stage 2 — Ordinary mathematics of the language
Local readiness:         12–18% -> 18–24%
Architectural readiness: 35–45% -> 40–50%
Fundamental readiness:   22–32% -> 25–35%
```

<!-- RUNTIME_HARDWARE_LAYERING_PRINCIPLE_BLOCK -->
## Runtime / Hardware Layering Principle

DLM separates rich mathematical meaning from dense hardware execution.

```text
1. Source / mathematical layer
   full meaning, proof, passport, theory, trust, history, audit.

2. IR / compiler layer
   checking, optimization, bridge policy, proof/passport erasure, audit.

3. Runtime control layer
   compact descriptors, capabilities, location, scheduling.

4. Hardware execution layer
   raw memory, dense buffers, kernels, minimal metadata.
```

The core rule:

```text
Смысл должен быть голографическим.
Исполнение должно быть плотным.
```

A passport is not GPU payload. A passport is compiler/runtime guidance for safe scheduling, materialization, batching and proof erasure.

<!-- DLM_ARCHITECTURAL_LAWS_BLOCK -->
## DLM Architectural Laws / Конституция архитектуры ЯРД

DLM fixes a global architectural law set in `docs/DLM_ARCHITECTURAL_LAWS.md`.

```text
1. Разделяй смысловые слои.
2. Управляй операциями через паспорт.
3. Проверяй proof наверху, стирай proof внизу.
4. Держи паспорта на регионах, а не на каждом байте.
5. Делай pure core детерминированным.
6. Все эффекты вводи через явную границу.
7. Capabilities используй как маршрутизатор вычислений.
8. Bridge должен иметь контракт сохранения.
9. Trust только ухудшается или явно доказывается.
10. History полная в audit, компактная в runtime.
11. Checker разбит на passes.
12. После resolution только ID, не String.
13. Каждый смысловой объект имеет Span.
14. Runtime данные плотные.
15. GPU только batch-first.
16. Location — часть паспорта.
17. Materialization — явный bridge.
18. Cost-class — часть модели.
19. Оптимизация должна быть verified.
20. Кэшировать нужно checked смысл.
21. Trusted base всегда видна.
22. Любой результат объясним назад.
23. Архитектура должна быть AI-agent-friendly.
24. Proof kernel должен быть минимальным.
25. Если максимум невозможен — честное понижение статуса.
```

Any future patch must preserve these laws or explicitly record an open obligation.

<!-- V0_57_FUNCTION_LAMBDA_APPLICATION_BLOCK -->
## v0.57.0 — Function Type / Lambda / Application Foundation

Stage 2 continues with ordinary function objects:

```text
FunctionType<Domain -> Codomain>
LambdaTerm<parameter:Domain. body>
ApplicationTerm<function(argument) => result:status>
```

Architectural constraints:

```text
FunctionType != Theorem
LambdaTerm != StaticProof
ApplicationTerm != TruthClaim
ApplicationTerm != ProofCertificate
```

This layer depends on v0.56 substitution / alpha-equivalence because lambda terms require binder discipline.

Readiness delta:

```text
Stage 2 — Ordinary mathematics of the language
Local readiness:         18–24% -> 24–32%
Architectural readiness: 40–50% -> 44–56%
Fundamental readiness:   25–35% -> 28–40%
```


<!-- V0_58_FUNCTION_CONTRACTS_BLOCK -->
## v0.58.0 — Function Contract / Purity / Totality Boundary

Adds `docs/FUNCTION_CONTRACTS.md` and the first contract layer above ordinary functions. Function contracts record purity, explicit effect boundaries, totality status, static evidence, open obligations and honest downgrade status.

Main law:

```text
FunctionContract is not theorem/proof/truth.
It is an audit/control object for future optimization, scheduling and assurance modes.
```


## v0.59.0 — Product / Sum / Record Type Foundation

Added `docs/STRUCTURAL_TYPES.md` and the core structural type layer: ProductType/ProductTerm, SumType/SumInjection and RecordType/RecordTerm/RecordProjection. This layer preserves trust taint, rejects proof/truth/runtime objects as ordinary structural values, and prepares future layout/ABI-aware records.


## v0.60.0 — Structural Elimination / Pattern Boundary

Adds explicit product elimination, sum case elimination and record pattern reports. Structural elimination is value-level and does not become proof, theorem or truth. Taint is preserved; proof/truth/theorem/runtime smuggling is rejected. See `docs/STRUCTURAL_ELIMINATION.md`.


## v0.61.0 — Option / Result / Partiality Type Foundation

Adds explicit `Option<T>`, `Result<T,E>` and `PartialityReport` objects for ordinary mathematical partiality. Partial functions now have a typed target representation instead of hidden null/exception semantics. Readiness delta: Local 42–50% -> 48–56%, Architectural 60–72% -> 64–76%, Fundamental 42–54% -> 46–58%.

### v0.62 — List / Sequence Type Foundation

Stage 2 gains finite collection objects: ListType/ListValue, SequenceType/SequenceValue and SequenceIndex reports. This is a core-only semantic layer; parser/runtime/backend integration remains future work.

### v0.63 — Fold / Map / Traversal Boundary

Adds audited finite traversal objects over explicit finite collections: `MapTraversal`, `FoldTraversal`, and `TraversalReport`. This closes the first safe bridge from finite collections to reusable computation patterns without hidden recursion, exceptions, or unbounded normalization.

### v0.64 — Recursion / Well-Founded Fuel Boundary

Stage 2 gains explicit bounded recursion with well-founded evidence requirements and fuel-only open status.


### v0.66 — Standard Algebraic Prelude Foundation

Introduce canonical checked contracts for the first algebraic prelude: Nat, Bool, Option, Result, List and Sequence operations. This connects ordinary math to the already-bounded computation model without magic primitives.


## v0.67.0 — Prelude Evaluation / Small-Step Algebraic Semantics

Adds a narrow, auditable evaluation boundary for verified standard prelude contracts. This moves Stage 2 from “declared algebraic operations” toward executable algebraic semantics while preserving explicit fuel, taint, and proof/runtime separation.

## v0.71 — Value Representation / Dense Runtime Descriptor

Adds the dense runtime descriptor layer after backend layout validation. This closes the first concrete bridge from checked algebraic semantics and backend layout contracts to compact runtime payload descriptions:

```text
BackendLayoutReport -> DenseRuntimeDescriptor -> DenseRuntimeReport
```

This is still an audit/runtime-descriptor layer, not a full runtime executor. It prepares Stage 2 closure by enforcing the law: semantic meaning stays above; execution payloads stay dense below.

## v0.72 — Example Corpus Integrity / GPU Checkpoint Restore Completion

Hardening release before further Stage 2 work. Every example is now checked in its intended mode by `example_corpus.rs`; the documented v0.21 GPU checkpoint/restore rules are enforced by checker and runtime. Negative examples may no longer pass because a feature is unimplemented. See `docs/EXAMPLE_CORPUS_INTEGRITY.md`.

## v0.73 — Ordinary Mathematics Surface Wiring

Stage 2 layers v0.55–v0.67 are wired into parser, checker and runtime. `fn` declarations, Bool literals, Option/Result, List/Sequence, products and bounded map/fold are usable from `.dlm`, and each goes through the corresponding core report. Next in Stage 2: recursion schemes with well-founded measures in syntax, records/sums in syntax, lambdas.

## v0.74 — Well-Founded Recursion, Records and Sums

Recursion schemes, records and sums are reachable from `.dlm`. Recursion is decided syntactically (`nat_decreasing`, `structural_subterm`) and published as core `RecursionScheme` reports; fuel is an explicit operational bound. Next in Stage 2: lambdas / first-class function values, lexicographic and mutual measures, pattern syntax. After Stage 2: proof kernel work (Stage 4).

## v0.75 — Lambdas, Function Values, Higher-Order Functions, Lexicographic Measures

Function types and lambdas are part of the ordinary surface, with a pure/total invariant for function values, lexical closures and lexicographic recursion measures. Stage 2 remaining: mutual recursion, pattern syntax, string literals. Next major track: Stage 4 proof kernel — expose statements, theorems and proofs in `.dlm` syntax on top of the ordinary surface.

## v0.76 — Statements, Theorems and Proofs

Stage 4 starts in syntax: `theorem` (computation / bounded exhaustion), `axiom` (Axiom-tainted), `conjecture` (open goal with test evidence), certificates via `dlm certify`. Next: symbolic proofs of unbounded statements on the existing core layers — Nat induction with base and step discharged by the kernel, and equational rewriting with lemma use.

## v0.77 — Symbolic Proofs of Unbounded Statements

`by normalize` / `by induction n` / `using` lemmas over a symbolic Nat kernel, routed through the core induction objects, with soundness fuzzing. Next: kernel-independent proof terms (re-checkable traces), inequality reasoning, induction over lists, and module-level lemma import.

## v0.78 — Inequalities, List Induction, Runtime Cross-Check

Inequality goals and hypotheses, `List<Nat>` variables with structural induction through core list induction objects, and a runtime cross-check of every symbolic theorem. Next: kernel-independent proof terms (re-checkable traces), strong induction, `List<T>` for other element types, module-level lemma import.

## v0.79 — Step Induction, Generalized Hypotheses, Bool Cases

`by induction n step s`, `generalizing`, Bool case split and Bool hypotheses, core step-induction objects, kernel cycle/depth guards (fixes a stack overflow on cyclic lemma rewriting). Next: kernel-independent proof terms (re-checkable traces), `List<T>` for other element types, module-level lemma import.

## v0.80 — Modules, Theory Extension, Standard Library

`import` with file resolution, `theory ... extends ...`, `private`, `check_program` / `run_program`, `--lib` / `DLM_PATH`, `lib/std` (`std.nat`, `std.list`), nested lemma patterns. Next: kernel-independent proof terms, mutual recursion and pattern syntax, more library modules (options, records, sorting), selective imports.

## v0.81 — `dlm audit`, Projects, Mutual Recursion

v1.0 criteria 9 (project-level checking) and 12 (`dlm audit` shows the trusted base) are implemented on top of passport histories. Stage 2 gains mutual recursion. Next: kernel-independent proof terms, pattern syntax, string literals, more library modules.

## v0.82 — Multi-line Declarations, `let`, `match`

Stage 2 gains pattern syntax and local bindings. Multi-line declarations make ordinary programs writable. The kernel gains bounded Nat case splitting. Next toward compilation: string literals and Text operations, `Int`, `fn main` with I/O, then a typed IR and a C backend checked against the interpreter.

## v0.83 — Text, Line I/O, Arguments, `fn main`

Text literals and operations, line-oriented stdin/stdout, program arguments and an entry point with exit status: complete command-line programs can be written and run. Next: `Int`, then the compiler track (typed IR from checked programs, proof erasure, C backend, differential testing against `dlm run`).

## v0.84 — Compiler: IR and C Backend

`dlm build`: checked program → name-resolved IR (statements, measures and fuel erased; closures converted) → C → native executable, verified differentially against `dlm run`. v1.0 criterion 14 (IR pipeline separated from parser/checker) is met for execution. Next: `Int`, memory management (reference counting or arena per call), compiling the remaining structural features, optimisation passes on the IR, and a self-hosted standard library build.

## v0.85 — Int: Exact Signed Integers

`Int` with `-`, unary `-`, Euclidean `div`/`mod`, `abs` and text conversions in the checker, the interpreter, the symbolic kernel (ring normalization, constant-difference comparisons, `strict_opaque` guard) and the C backend. Stage 2 now lacks only rationals and fixed-width integers. Next: memory management in compiled programs (reference counting or arenas), `std.int` and `std.text` libraries, IR optimisation passes, Int lemmas with sign hypotheses.

## v0.86 — Compiled Runtime: Machine Values, Reclamation, Range Checks, Windows

Native scalar functions, tagged small Nat/Int, call regions that free temporaries, self tail calls as loops, `fold` accumulator reclamation, the machine-range overflow report (`--check-overflow`, `--require-no-overflow`) and native Windows x64 via MinGW-w64.

## v0.86.1 — Survivor Groups

Survivors of a collection form a group that is kept whole without tracing while all its roots are reachable, so graphs returned through deep recursion are no longer traced at every level (closure chain of 40 000 levels: 90.7 s → 0.45 s). Next: interprocedural ranges for the overflow report, IR optimisation passes, `std.int` and `std.text`.

## v0.87 — Semantics and Typed Core (stages A and B)

Normative semantics of the executable surface with interpreter/compiler parity including runtime errors; expression ids and exact spans; Typed Core facts from the checker; typed and verified IR; contracts with independent properties; constant-stack self tail calls everywhere; defined stack exhaustion. The order of further work follows the laws (section 42): stage C (proof terms and an independent checker), stage D (ownership and resources), stage E (dense data and generics). Open items of stages A and B are listed in `docs/LAW_STATUS.md`.

## v0.87.1 — Typed IR Verification Hardening (stage B)

All compiled builtin type rules, sum elimination, effect inclusion, pure function values, active slots and
initializer/global invariants are checked before code generation, with mutation tests for every builtin.
Stage B remains open for resolved record schemas/identities, control-flow facts for match projections and file
identities in spans. The next proof milestone remains stage C: structured proof objects checked independently
of search, with explicit axioms and mutation rejection. This hardening patch does not claim that milestone.

## v0.88 — Record Schemas (B) and Equational Replay Foundation (C)

Checked record schemas, nominal IDs throughout nested executable types and schema-checked constructors/
projections close the record obligation listed for B in v0.87.1. B still needs file IDs/source diagnostics,
control-flow facts for match projections and further resolution/pass boundaries.

C now has an initial executable fragment: structured Nat equational DAGs, a bounded independent replay kernel,
explicit external axiom contexts, semantic certificate checking, artifact export/check commands and mutation
tests. Other source proofs remain visibly legacy-trusted. Next in C: checked definition-unfolding witnesses,
lemma instantiation/substitution, logical rules and Nat/list induction, then broader source elaboration. The
stage is not complete. Ownership/resources (D) and dense generics (E) retain their dependency on this foundation.

## v0.93 — Exact numeric foundation; deferred application requests

Configurable-precision runtime integers/rationals and rational matrices extend
0.92 without changing source Nat/Int. Ordinary `std.matrix_q` remains explicitly
bounded; arbitrary-precision source/native layouts and independent Q witnesses
are still open. See `docs/EXACT_RATIONAL_MATRICES.md` and the progress journal.

The requested positive-geometric computations (associahedra, cosmological
polytopes, amplituhedra and related objects) and formal symbolic huge-number
work including BIG FOOT are recorded for later in
`docs/FUTURE_MATH_APPLICATIONS.md`. Their definitions/prerequisites/acceptance
criteria are separate; neither track is implemented by the current patch.
Stages B/C and ownership/generic resource obligations retain their status.

## v0.94 — Ordinary source exact arithmetic and native C

`std.exact` exposes canonical radix-word integers/rationals to DLM source and
the existing C backend, with configurable 1..1024-bit precision and explicit
reservation budgets. No Nat/Int replacement or new compiler numeric builtin.
`docs/SOURCE_EXACT_ARITHMETIC.md` defines the resource/trust boundary. Next
numeric obligations: BigRational source matrices, efficient limb layouts,
source precision extension and independently checked arithmetic/Q witnesses.
Full proof-kernel and ownership milestones remain open; positive geometries
and BIG FOOT stay deferred as requested.

## v0.95 — Source BigRational matrices and exact Q result checking

`std.matrix_bigq` extends source exact arithmetic to <=4-axis matrices and
budgeted rank/kernel/determinant/inverse/general systems. A separate host
Q rank/kernel witness checker uses exact identities without elimination;
standalone export/check and external input binding are implemented. Inverse
and affine-solution residuals have API checks. See the new scoped specifications.
Next obligations: broader source axes/precision and efficient layouts, source
witness synthesis, determinant/RREF/general exact proof terms, Q homology and
symbolic algebra. Proof-kernel/ownership/generic and deferred application
milestones retain their open status.

## Current mathematical order — complete one section before the next

Anton's instruction of 2026-10-29 replaces the previous practice of advancing
from one bounded mathematical patch to another section. One mathematical
section is active at a time; this restriction applies to mathematical library
sections, not to compiler, memory, FFI, network or tooling work in stages A–H. The active section is **numeric foundations and
exact arithmetic**. Its full acceptance inventory and current evidence are in
`docs/MATHEMATICS_PROGRESS.md`, criteria N01–N16. At the 0.95.0 baseline, 3 criteria were closed and 13 remained open;
at 0.97.0 there were 5/16 closed and 11/16 open; after 0.98.0 the current
result is 6/16 closed and 10/16 open. Adding or updating this plan does not
change runtime or proof assurance.

Complete every acceptance criterion before starting the next mathematical
section. Preserve unmet requirements; completing a small profile or patch does
not close its parent section. Required compiler/kernel/resource work is tracked
as a dependency of the active section and respects architectural stages A–H.
Record the guarantee level, bounds and validation evidence before declaring
closure. Criterion counts do not estimate relative effort or formal soundness.

The following sections wait in this order: linear algebra, finite algebra,
general algebra, computational topology, homological algebra, category theory,
symbolic algebra, logic/formal proofs, sets/universes, then the remaining
advanced theories. Before each section starts, fix its complete acceptance
contract; later scope changes remain explicit. Existing implementations in
waiting sections remain part of the project. Positive geometry and symbolic
huge-number work including BIG FOOT retain their deferred status.

After every patch, report the active section, criteria changed, validation,
closed/remaining counts and outstanding closure conditions. A section reaches
100% of its acceptance criteria only when all have passed. Earlier rough
per-section percentages are not used as measured readiness.

## v0.96 — Numeric criterion N05: scalar arithmetic operations

Exact integer/rational powers, lcm and floor square roots with remainders are
available in host APIs and ordinary DLM/C. See EXACT_SCALAR_OPERATIONS.md and
the active progress inventory: N01/N02/N03/N05 are closed; 12/16 remain open.
The source 16384-bit extension (N04) still requires division/text/root loop,
input, storage and reservation work. Current source bounds remain 1024 bits.
No later mathematical section starts; all numeric and architectural obligations
retain their existing scope and required evidence.

## v0.97 — Numeric criterion N04: shared precision ceiling

Source/native `std.exact` supports 1..16384-bit magnitudes with compatible
small-profile limits and explicit wider reservations. Word division, bounded
gcd/text blocks, grouped output and word-fold roots cover the wide profile.
The interpreter internally shares immutable function declarations as a scalar
workload dependency. SOURCE_EXACT_PRECISION.md states limits and evidence.

N01–N05 are closed; 11/16 numeric criteria remain open. N14 dense storage/
performance, N15 scalar witnesses and N16 full acceptance retain their scope.
Remaining numeric families and architectural/proof dependencies still block
the next mathematical section.

## v0.98 — Numeric criterion N06: exact rational complex numbers

Host `ComplexQ` and ordinary `std.complex_q` implement Q(i), without new numeric
tags or compiler/kernel rules. EXACT_COMPLEX_Q.md specifies constructors,
canonical rational components, equality, arithmetic, conjugation, squared
modulus, domains, intermediate precision and sequential budget consumption.
N06 closes: 6/16 numeric criteria closed, 10/16 open (a checklist count, not an
effort estimate). Acceptance is tracked in MATHEMATICS_PROGRESS.md. Intervals
(N07), computable real/complex families, common numeric formats/resources, dense data, scalar
witnesses and full platform acceptance remain within the active numeric
section. The next mathematical section continues to wait for its full closure.

## v0.101 — C-min accepted; numeric criterion N07: rational intervals

Engineering: the six C-min conditions are validated by dedicated tests; the
kernel proof codec accepts only canonical text and `proof-check` reports
Invalid / unreadable / UnknownWithinBudget with exit codes 1 / 2 / 3. Next
engineering stage: D (ownership, moves/borrows, resource cleanup on all paths).

Mathematics: closed rational intervals in host APIs and ordinary DLM/C with
inclusion, tightest endpoint arithmetic, hull/intersection, undecided
comparison on overlap, explicit zero-divisor refusal and guaranteed square
roots (EXACT_INTERVALS.md). N01–N07 are closed; 9/16 remain. Next in this
section: computable reals (N08) built on these intervals.

## v0.102 — D-min: owned byte buffers; numeric criterion N08: computable reals

Engineering: stage D starts with the bounded criterion D-min (OWNERSHIP.md).
`ByteBuf` has one owner; borrows and moves are checked on every control path,
releases are planned by the checker, carried by Typed Core, inserted by
lowering and verified in IR; the native runtime mutates in place and cleans up
live buffers on runtime errors. Next engineering steps: external handles with
explicit close/flush errors and borrows of parts (rest of D), then dense
containers and generics (E), which also allow buffers inside data structures.

Mathematics: computable reals as expression DAGs with guaranteed rational
enclosures at requested precision, a fixed refinement schedule and honest
undecided comparisons (COMPUTABLE_REALS.md). N01–N08 are closed; 8/16 remain.
Next in this section: complex numbers with computable real components (N09).

## v0.103 — borrowed buffer parameters; N09

D: `&ByteBuf` call borrows, exclusive mutation in one call, copy/slice/append/eq/UTF-8 operations. Numeric:
computable complex numbers (N09), 9/16. Next: N10; D handles/parts, then E.

## v0.104 — TextBuf; N10

D: owned text builder. Numeric: exp/log/sin/cos/pi with guaranteed enclosures (N10), 10/16. Next: N11.

## v0.105 — N11, N12

Numeric: explicit conversions with rounding modes, decided rounding of computable reals, portable format `dlm1`; 12/16. Next: N13.

## v0.106 — N13, N15

Numeric: error categories, budget threshold/chain contracts, scalar witnesses; 14/16. Next: N14, then N16.

## v0.107 — N14

Dense `BigNat` type (stage E dense data for numbers), native kernel for `std.exact`, `std.dense`, cost profile; 15/16. Next: N16.

## v0.108 — N16

Numeric section accepted, 16/16. Next: language stage D (external handles) and E.

## v0.109 — D: external handles

Linear `File` with explicit close errors, exit cleanup. Next in D: borrows of parts; then E.

## v0.110 — E-min: generics

Generic functions/records, monomorphization, `std.collections`. Next: type-argument inference, constraints.

## v0.111 — E: inference and bounds

Local type-argument inference, `Eq`/`Ord` bounds, `equal`/`less`. Next: user-defined type classes.

## v0.112 — E: type classes

Classes, concrete and generic instances, class bounds, `std.classes`. Next: superclasses/defaults, dense containers in data.

## v0.113 — E: superclasses, defaults

Superclass requirements, default methods, resource names in ownership diagnostics.

## v0.114 — machine floats, numerical methods

`Float`/`FloatVec` (binary64), `std.numerics`: roots, quadrature, RK4, minimization, interpolation, statistics, RNG, linear systems.

## v0.115 — graphs, geometry, probability

`NatVec`, native graph algorithms, `std.graphs`, `std.geometry`, `std.probability`.

## v0.116 — numerical linear algebra

LU, inverse, Cholesky, QR, least squares, Jacobi eigen/SVD, CSR + CG; `std.linalg`.

## v0.117 — analysis and optimization

FFT, convolution, simplex LP; AD, quadrature, adaptive ODE, splines, polynomial roots; Nelder–Mead, BFGS, LM.

## v0.118 — number theory, F_p[x], permutation groups

Primality, factorization, CRT, Tonelli–Shanks; F_p polynomials and Rabin test; Schreier–Sims; `std.number_theory`.

## v0.119 — SAT, homology over Z, persistence

CDCL solver, Smith normal form homology, Rips barcodes; `std.logic`, `std.topology`.

## v0.120 — Gröbner bases, FinSet constructions

Multivariate F_p polynomials, reduced Gröbner bases, ideal membership, elimination; FinSet limits/colimits.

## v0.121 — SAT certificates, #SAT, ILP

RUP certificates with an independent checker, exact model counting, branch-and-bound integer programming.

## v0.122 — ordered maps

Native `NatMap` / `TextMap` values with interpreter/C parity; `std.maps`.

## v0.123 — sparse solvers, robust geometry, signals, statistics

PCG/BiCGSTAB/GMRES, exact orient/incircle, Delaunay, k-d trees, 2-D FFT, STFT, DWT, IIR, SHA-256; PCA, Bayesian updates, MCMC, AR models.

## v0.124 — big primes, BPSW, BVH

BigNat powmod/modinv/BPSW/next prime/random/hex, RSA on BigNat, Lucas–Lehmer; 256-bit mulmod and BPSW for `nt_*`; BVH ray casting, winding numbers, AABB pairs.

## v0.125 — loops, enums, file system

Tail `loop` functions, `enum` declarations with exhaustiveness, interactive interpreter; file positioning, buffering, directories, atomic replacement; `std.files`.

## v0.126 — recursive data, processes, TCP

Recursive records and enums (generic), structural record measures; child processes; TCP client/server; `std.process`, `std.net`.

## v0.127 — own GUI, stage G1

Plan G1–G4 in docs/GUI.md. G1: raster images, PNG, `std.ui` (widgets, layout, rendering, hit testing, model/view/update, HTML over HTTP).

## v0.128 — vector UI (G2), native windows (G3 core)

Vector scene rasterizer and SVG, Cyrillic, vector widgets with states, incremental redraw, bounded UI invariant checking, X11/Win32 windows.

## v0.129 — text of every script, scrolling widgets

TrueType fonts with fallback, bidi/Arabic forms, Unicode escapes; Scroll/ListView/Table with wheel and keyboard; XIM and Win32 Unicode input. Next: GPU path, full shaping (HarfBuzz-level), animations, Wayland/Cocoa.

## v0.131 — GPU presentation (G4 core)

OpenGL drawing of vector scenes in native windows (Linux GLX, Windows WGL), MSAA, software fallback. Next: GPU compute kernels for data-parallel code, shader-based paths, glyph caches.
