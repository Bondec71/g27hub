# Releasing G27 Hub

Пошаговая инструкция для мейнтейнера: как подготовить, проверить и опубликовать релиз на
GitHub.

## 1. Версия и changelog

1. Обновите версию одновременно в:
   - `Cargo.toml` (`version = "X.Y.Z"`);
   - `src/driver.rs` (`APP_VERSION`);
   - `web/index.html` (футер `vX.Y.Z`) и fallback-строках `web/app.js`.
2. Перенесите содержимое `[Unreleased]` в `CHANGELOG.md` → `## [X.Y.Z] — YYYY-MM-DD`.
3. Убедитесь, что `Cargo.lock` обновлён (`cargo build --release` / `cargo test`).
4. Обновите при необходимости `assets/G27Hub-preview.png` — это ссылка из README.

## 2. Локальная проверка

Нужны Rust stable, PowerShell, Windows 10/11 x64.

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --release --locked
cargo build --release --locked
.\scripts\package-release.ps1
```

Ожидаемо: 6+ тестов пройдено; `dist\G27Hub-vX.Y.Z-win-x64.zip`,
`dist\G27Hub-vX.Y.Z-win-x64\` и `dist\SHA256SUMS.txt` созданы. Проверьте, что
`dist\G27Hub-vX.Y.Z-win-x64\G27Hub.exe` запускается со всей runtime-папкой и что
`Get-FileHash dist\G27Hub-vX.Y.Z-win-x64.zip -Algorithm SHA256` совпадает с
`SHA256SUMS.txt`.

> Примечание: `scripts/package-release.ps1` не собирает exe и не запускает тесты — он
> только упаковывает уже собранный `target\release\g27hub.exe` и `runtime/`. Запускайте его
> после `cargo build --release`.

## 3. Коммит и тег

```powershell
git status
git add .
git commit -m "chore(release): vX.Y.Z"
git tag -a vX.Y.Z -m "G27 Hub vX.Y.Z"
git push -u origin main
git push origin vX.Y.Z
```

Тег должен совпадать с версией в `Cargo.toml`: release-workflow проверяет это и упадёт
при расхождении.

## 4. GitHub Actions — что произойдёт

`.github/workflows/release.yml` запускается на `push` тега `v*`:

1. Валидирует тег против `Cargo.toml`.
2. `cargo test --release --locked`.
3. `cargo build --release --locked` на `windows-latest` (MSVC).
4. `scripts/package-release.ps1 -Version $env:RELEASE_VERSION` собирает ZIP и SHA256SUMS.
5. `softprops/action-gh-release@v2` создаёт GitHub Release с автоматическими release notes и
   прикладывает:
   - `dist/G27Hub-vX.Y.Z-win-x64.zip`
   - `dist/SHA256SUMS.txt`

Права: workflow объявляет `permissions: contents: write`; специальные секреты не нужны.
Если организация ограничивает `GITHUB_TOKEN`, разрешите workflow запись в
**Settings → Actions → General → Workflow permissions** (или используйте правила
организации).

CI (`.github/workflows/ci.yml`) на каждый push/PR проверяет fmt, clippy, тесты и сборку и
загружает exe-артефакт. Он не публикует релиз.

## 5. Первая публикация репозитория

Если репозиторий ещё не создан на GitHub:

1. Создайте пустой **public**-репозиторий (без README, .gitignore и license — они уже
   есть в локальном коммите).
2. Выполните:

   ```powershell
   git remote add origin https://github.com/Bondec71/g27hub.git
   git push -u origin main
   git push origin v1.0.1
   ```

3. В настройках репозитория:
   - **Description:** `Rust control center for Logitech G27: telemetry, FFB/hardware settings,
     test bench, profiles, diagnostics.`
   - **Topics:** `rust`, `logitech-g27`, `racing-wheel`, `force-feedback`, `directinput`,
     `windows`, `hid`, `gaming`.
   - **Releases → create a new release** не требуется: тег `v1.0.1` запустит workflow и
     создаст Release автоматически (подождите 1–3 минуты в Actions).
   - **Private vulnerability reporting** (Settings → Code security) — включите, чтобы
     работал канал из `SECURITY.md`.
4. Проверьте Actions: оба workflow зелёные; в Release присутствуют ZIP и SHA256SUMS.txt.
5. Рекомендуется защитить ветку `main` после первого зелёного CI: запрет force-push,
   обязательные проверки `CI / Windows x64`, обязательное ревью хотя бы для изменений в
   `.github/workflows/` и HID-протоколе.

## 6. Проверка релизного артефакта

```powershell
Invoke-WebRequest https://github.com/Bondec71/g27hub/releases/download/v1.0.1/SHA256SUMS.txt -OutFile SHA256SUMS.txt
Invoke-WebRequest https://github.com/Bondec71/g27hub/releases/download/v1.0.1/G27Hub-v1.0.1-win-x64.zip -OutFile G27Hub-v1.0.1-win-x64.zip
Get-FileHash .\G27Hub-v1.0.1-win-x64.zip -Algorithm SHA256
```

Сверьте хеш с `SHA256SUMS.txt` и распакуйте архив в чистую папку. Убедитесь, что в архиве:
`G27Hub.exe`, `g27ffb.dll`, `g27ffb32.dll`, `g27ctl.exe`, `g27test.exe`, `setup.ps1`,
`uninstall.ps1`, `watch.ps1`, `README_G27Hub.ru.md`, `README.ru.md`, `G27Hub.ico`,
`G27Hub.png`, `G27Hub-preview.png`, `LICENSE`, `CHANGELOG.md`, `THIRD_PARTY_NOTICES.md`.
Запустите exe и проверьте, что UI показывает версию `X.Y.Z`, а диагностика видит руль.

## 7. Чего пока нет в релизном процессе

- **Кодовая подпись** exe/ZIP: нужен сертификат (OV/EV), которого у проекта нет; Windows
  SmartScreen может предупреждать. Не добавляйте самоподписанные сертификаты в релиз без
  явного предупреждения пользователям.
- **Установщик/автообновление**: сейчас это переносимый ZIP. Если добавите MSI/Inno Setup,
  обновите `scripts/package-release.ps1`, `release.yml` и этот документ.
- **Проверка на нескольких версиях железа**: перед крупным релизом стоит проверить
  MINOR/MAJOR-версию на другой ревизии G27 и Windows 10, добавить результат в CHANGELOG.

## Откат релиза

- Сломанный GitHub Release: отредактируйте/удалите release и тег через `git push --delete
  origin vX.Y.Z` (если релиз ещё не скачан широко), исправьте, выпустите `vX.Y.(Z+1)`.
- Никогда не перезаписывайте уже опубликованный тег у пользователей: выпускайте новый
  патч-релиз с записью в CHANGELOG.
