# MC status bot

Telegram-бот для мониторинга Minecraft-сервера: статус онлайна по команде и
автоматическая история в Excel каждые 15 минут.

**v2.0.0 — полный рерайт на Rust.** Python, `pandas`, `openpyxl` и `mcstatus`
больше не нужны: один статически собираемый бинарник, собственный клиент
Java status-протокола и аккуратная запись `.xlsx`.

```
😛 Currently 3/50 player(s) online
😢 Latency: 12.4 ms
😍 Version: Paper 1.21.4
❤️ Description: Welcome to SUS land
😘 Online players: Notch, Herobrine, Steve
```

## Возможности

* `/stats` — онлайн, максимум, задержка, версия, MOTD и список игроков
* история онлайна в `players_online.xlsx`, строка каждые 15 минут
* `/save` — вручную сохранить текущий снимок (только админы)
* `/activity_get` — получить файл истории прямо в Telegram (только админы)
* `/admin_check` — проверить, являетесь ли вы админом
* конфиг через переменные окружения или `.env` (без правки кода)
* SRV-записи (`_minecraft._tcp`), как у `JavaServer.lookup`
* корректное завершение по `Ctrl+C` / `SIGTERM`, атомарная запись Excel
* `mcstatusbot --check` — разовый опрос сервера без запуска бота

---

## RU

### Быстрый старт

Нужен Rust 1.88+ (<https://rustup.rs>).

```bash
git clone https://github.com/K1rly5677567567/mcstatusbot.git
cd mcstatusbot
cargo build --release

cp .env.example .env
$EDITOR .env          # токен, адрес сервера, ADMIN_IDS

./target/release/mcstatusbot
```

Либо установить в `~/.cargo/bin`:

```bash
cargo install --path .
mcstatusbot
```

Проверить сервер без Telegram:

```bash
SERVER_ADDRESS=play.example.com:25565 ./target/release/mcstatusbot --check
```

### Настройка

Все параметры читаются из окружения; если рядом с бинарником или в текущей
директории есть `.env`, он подхватывается автоматически.

| Переменная | Обязательна | По умолчанию | Описание |
| --- | --- | --- | --- |
| `TELOXIDE_TOKEN` | да | — | токен бота от [@BotFather](https://t.me/BotFather). Также принимается `TOKEN` для совместимости |
| `SERVER_ADDRESS` | да | — | `host`, `host:port`, `[IPv6]:port`; без порта ищется SRV, иначе 25565 |
| `ADMIN_IDS` | нет | пусто | ID админов через запятую. Без них `/save` и `/activity_get` недоступны никому |
| `EXCEL_FILE` | нет | `players_online.xlsx` | путь к файлу истории |
| `CHECK_INTERVAL_MINUTES` | нет | `15` | интервал снимков в минутах |
| `STATUS_TIMEOUT_SECONDS` | нет | `5` | таймаут запроса к серверу |

Узнать свой Telegram ID можно у [@userinfobot](https://t.me/userinfobot).
Время в таблице пишется в локальной таймзоне процесса — в Docker задайте `TZ`.

### Команды

| Команда | Доступ | Что делает |
| --- | --- | --- |
| `/start` | всем | приветствие и список команд |
| `/stats` | всем | текущий статус сервера |
| `/info` | всем | информация о боте |
| `/admin_check` | всем | проверка прав |
| `/save` | админам | сохранить снимок в Excel |
| `/activity_get` | админам | отправить файл истории |

### Excel

Файл создаётся автоматически; схема совпадает с Python-версией, поэтому старые
таблицы можно использовать дальше:

| Date | Time | Day of week | Total online | Player 1 | … | Player 50 |
| --- | --- | --- | --- | --- | --- | --- |
| 2026-12-10 | 12:00:00 | Wed | 3 | Notch | Herobrine | Steve |

Игроки сверх 50 не записываются (как и раньше). Запись идёт во временный файл с
последующим переименованием, так что при падении процесса таблица не бьётся.

### Docker

```bash
docker build -t mcstatusbot .
docker run -d --name mcstatusbot \
  --env-file .env \
  -e EXCEL_FILE=/data/players_online.xlsx \
  -e TZ=Europe/Moscow \
  -v "$PWD/data:/data" \
  mcstatusbot
```

### systemd (пользовательский сервис)

```bash
cargo build --release
install -Dm755 target/release/mcstatusbot ~/.local/bin/mcstatusbot
mkdir -p ~/.config/mcstatusbot ~/.local/share/mcstatusbot
cp .env.example ~/.config/mcstatusbot/env   # и заполнить
cp contrib/mcstatusbot.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now mcstatusbot
journalctl --user -u mcstatusbot -f
```

### Разработка

```bash
cargo test        # 21 тест: протокол, VarInt, SRV, парсеры, Excel, конфиг
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

Тесты протокола поднимают локальный mock-сервер, так что сеть не нужна.
CI гоняет fmt/clippy/test/build на каждый push и PR; тег `v*` собирает
статический `x86_64-unknown-linux-musl` бинарник и публикует GitHub Release.

### Миграция с Python-версии

* `requirements.txt` и `server_status_bot.py` удалены — история осталась в git.
* Переменные окружения те же, но токен теперь `TELOXIDE_TOKEN`
  (старый `TOKEN` тоже работает). `ADMIN_IDS` задаётся строкой через запятую.
* Существующий `players_online.xlsx` продолжает читаться и дописываться.
* Не нужны Python, `pandas`, `openpyxl` и `mcstatus`.

Протестировано на CachyOS / Arch Linux (Rust 1.100), Java Edition 1.7+.

---

## EN

Telegram bot that reports Minecraft server status and keeps an Excel history of
online players. Full rewrite of the original Python script in Rust.

### Quick start

Requires Rust 1.88+ (<https://rustup.rs>).

```bash
git clone https://github.com/K1rly5677567567/mcstatusbot.git
cd mcstatusbot
cargo build --release

cp .env.example .env
$EDITOR .env          # token, server address, ADMIN_IDS

./target/release/mcstatusbot
```

Or install it with `cargo install --path .`.

Query a server once, without Telegram:

```bash
SERVER_ADDRESS=play.example.com:25565 ./target/release/mcstatusbot --check
```

### Configuration

Everything is configured through environment variables (a `.env` file is picked
up automatically):

| Variable | Required | Default | Description |
| --- | --- | --- | --- |
| `TELOXIDE_TOKEN` | yes | — | token from [@BotFather](https://t.me/BotFather); `TOKEN` is accepted as an alias |
| `SERVER_ADDRESS` | yes | — | `host`, `host:port`, `[IPv6]:port`; SRV is tried when no port is given, then 25565 |
| `ADMIN_IDS` | no | empty | comma-separated Telegram ids; admin commands are closed to everyone when empty |
| `EXCEL_FILE` | no | `players_online.xlsx` | history file path |
| `CHECK_INTERVAL_MINUTES` | no | `15` | snapshot interval |
| `STATUS_TIMEOUT_SECONDS` | no | `5` | server query timeout |

### Commands

| Command | Access | Description |
| --- | --- | --- |
| `/start` | everyone | greeting and command list |
| `/stats` | everyone | current server status |
| `/info` | everyone | bot information |
| `/admin_check` | everyone | check admin rights |
| `/save` | admins | save a snapshot to the spreadsheet |
| `/activity_get` | admins | send the history file |

### Excel schema

`Date`, `Time`, `Day of week`, `Total online`, `Player 1` … `Player 50`.
The schema matches the Python version, so existing spreadsheets keep working.
Writes are atomic (temp file + rename).

### Docker and systemd

```bash
docker build -t mcstatusbot .
docker run -d --name mcstatusbot --env-file .env \
  -e EXCEL_FILE=/data/players_online.xlsx -e TZ=Europe/Moscow \
  -v "$PWD/data:/data" mcstatusbot
```

A user-level systemd unit is provided in `contrib/mcstatusbot.service`
(see the RU section above for the full walkthrough).

### Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

The protocol tests spin up a local mock Minecraft server, no network needed.

### Migrating from the Python version

* `requirements.txt` and `server_status_bot.py` are gone (still in git history).
* Same environment variables; the token variable is now `TELOXIDE_TOKEN`
  (`TOKEN` still works). `ADMIN_IDS` is a comma-separated string.
* Existing `players_online.xlsx` files are read and appended to as before.

Tested on CachyOS / Arch Linux (Rust 1.100), Minecraft Java Edition 1.7+.

## License

MIT — see [LICENCE](LICENCE).
