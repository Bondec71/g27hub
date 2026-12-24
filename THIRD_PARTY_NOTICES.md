# Third-party notices / Сторонние компоненты

G27 Hub использует и распространяет компоненты открытого проекта
[gcampa/g27-ffb-driverless](https://github.com/gcampa/g27-ffb-driverless)
(версия v0.1.0, сентябрь 2026).

## g27-ffb-driverless

- **Автор:** gcampa и участники проекта
- **Лицензия:** MIT — полный текст находится в [`driver/LICENSE`](driver/LICENSE)
- **Исходники в репозитории:** [`driver/src/`](driver/src), [`driver/tests/`](driver/tests), [`driver/build.ps1`](driver/build.ps1)
- **Поставляемые бинарные файлы:** `runtime/g27ctl.exe`, `runtime/g27ffb.dll`, `runtime/g27ffb32.dll`, `runtime/g27test.exe`
- **Скрипты комплекта G27FFB:** `runtime/setup.ps1`, `runtime/uninstall.ps1`, `runtime/watch.ps1`, `driver/setup.ps1`, `driver/uninstall.ps1`, `driver/watch.ps1`

`runtime/g27ffb32.dll` — 32-битная сборка того же исходного кода драйвера
(`driver/src/g27ffb/`), подготовленная для WOW64-процессов. Остальные бинарные
файлы собраны из исходников `driver/` с помощью `driver/build.ps1` (Zig 0.16.0).

## Зависимости Rust (Cargo)

- [`windows-sys`](https://crates.io/crates/windows-sys) — MIT OR Apache-2.0
- [`serde`](https://crates.io/crates/serde) и [`serde_json`](https://crates.io/crates/serde_json) — MIT OR Apache-2.0

Точные версии и контрольные суммы зафиксированы в `Cargo.lock` и `Cargo.lock`-дереве
зависимостей. Для сборки используется стандартная библиотека Rust.

## Товарные знаки

Logitech и G27 являются товарными знаками Logitech Europe S.A. или её аффилированных
компаний. G27 Hub — независимый любительский проект, не связанный с Logitech и не
одобренный ею.
