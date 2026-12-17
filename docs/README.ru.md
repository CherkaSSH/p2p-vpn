# p2p-vpn

[English](../README.md) | **Русский** | [Українська](README.uk.md) | [Deutsch](README.de.md) | [Español](README.es.md) | [Français](README.fr.md) | [简体中文](README.zh.md)

Децентрализованный L3 mesh VPN на базе [iroh](https://iroh.computer/) QUIC. Объединяет ноутбуки, домашние серверы и устройства друзей в одну приватную IPv4-сеть без выделенного центрального VPN-сервера.

## Возможности

- **Прямые QUIC-туннели** с обходом NAT, автоматическим резервным релеем и обнаружением узлов в локальной сети через mDNS.
- **Три интерфейса в одном бинарнике**: настольное приложение (`p2p-vpn ui`) с иконкой в трее, терминальный интерфейс (`p2p-vpn tui`) и CLI для скриптов (`--json` поддерживается глобально).
- **Гибкая топология**: полная mesh-сеть или схема hub-and-spoke, а также федерация между хабами (`p2p-vpn hub`) для объединения отдельных сетей.
- **Встроенный контроль доступа**: одобрение пиров, входящий L3/L4-файрвол с применением правил без перезапуска (`p2p-vpn firewall`) и изолированные профили сетей (`--profile`).
- **Интеграция с системными службами**: `systemd` в Linux, `launchd` в macOS, `rc.d` в FreeBSD, OpenBSD и NetBSD, а также Windows, модули NixOS и Home Manager и OCI-образы.
- **7 языков интерфейса**: English, Русский, Українська, Deutsch, Español, Français и 简体中文.

## Быстрый старт

### Настольное приложение

1. В Windows запустите [p2p-vpn-setup.exe](https://github.com/CherkaSSH/p2p-vpn/releases/latest/download/p2p-vpn-setup.exe), затем откройте **p2p-vpn** на рабочем столе. В других ОС распакуйте [архив для вашей системы](https://github.com/CherkaSSH/p2p-vpn/releases/latest) и запустите `p2p-vpn ui`.
2. На первом устройстве откройте **Создать** (**Создать сеть**), запустите VPN и скопируйте токен приглашения.
3. На втором устройстве откройте **Подключиться**, вставьте приглашение и запустите VPN.
4. Откройте список пиров, чтобы увидеть виртуальный IP каждого устройства.

**Как запустить VPN в Windows:** после создания сети или ввода приглашения откройте **p2p-vpn Connect** в меню «Пуск» и подтвердите запрос прав администратора. Оставьте окно консоли открытым. Чтобы отключиться, нажмите в нём **Ctrl+C**.

Передавайте токены приглашения только по защищенному каналу: они содержат секрет сети.

### CLI и серверы без графики

```sh
# Первое устройство: создание сети
p2p-vpn init --name lab
sudo p2p-vpn up          # в OpenBSD: doas p2p-vpn up
p2p-vpn invite

# Второе устройство: подключение по токену
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

Для интерактивной настройки и мониторинга в терминале используйте `p2p-vpn tui`.

## Установка

### Готовые сборки

Скачайте архив для вашей системы со страницы [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) и проверьте контрольную сумму по файлу `SHA256SUMS`:

| Платформа | Архитектуры | Примечания |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | Сборки с `glibc` (2.28+) или `musl` |
| macOS | `aarch64-darwin`, `x86_64-darwin` | Apple Silicon и Intel |
| Windows | `x86_64`, `aarch64`, `i686` | `p2p-vpn-setup.exe` сам выберет архитектуру и установит Wintun. Для запуска без установки распакуйте весь ZIP для вашей архитектуры. |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | Собрано под FreeBSD 14 |
| NetBSD | `x86_64-netbsd` | Собрано под NetBSD 10 |
| OpenBSD | `x86_64-openbsd` | Нативная сборка OpenBSD |

### Nix и Home Manager

Установите пакет напрямую из flake или из архива `p2p-vpn-nix.tar.gz` в релизе:

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

Для декларативной настройки NixOS добавьте `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` и импортируйте `inputs.vpn.nixosModules.default`:

```nix
services.p2p-vpn = {
  enable = true;
  profiles.lab = {
    inviteFile = "/run/secrets/lab-invite";
    socketUser = "alice";
    settings.network.hostname = "laptop";
  };
};
```

Для автозапуска клиента в трее через Home Manager импортируйте `inputs.vpn.homeManagerModules.default`:

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

На первом узле укажите `init = true;` вместо `inviteFile`. Храните приглашения и приватные конфиги вне `/nix/store`.

### Docker / OCI-образ

Загрузите образ из релиза (`p2p-vpn-x86_64-linux-image.tar.gz` или `p2p-vpn-aarch64-linux-image.tar.gz`):

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

Чтобы подключиться к существующей сети, примонтируйте файл приглашения и передайте `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` вместо `P2P_VPN_INIT=1`.

### Сборка из исходников

Требуется Rust (edition 2024):

```sh
cargo build --release --locked --bin p2p-vpn
```

## Основные команды

| Команда | Назначение |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | Запуск GUI или открытие ссылки-приглашения |
| `p2p-vpn tui` | Запуск терминального интерфейса |
| `p2p-vpn init` / `p2p-vpn join <token>` | Создание сети или подключение к ней |
| `p2p-vpn up` | Запуск демона VPN (требуется root или `CAP_NET_ADMIN`) |
| `p2p-vpn invite` | Вывод токена приглашения для текущей сети |
| `p2p-vpn status` / `p2p-vpn wait` | Просмотр статуса пиров или ожидание подключения в скриптах |
| `p2p-vpn peer ...` | Список, добавление, удаление, одобрение и блокировка пиров |
| `p2p-vpn firewall ...` | Управление правилами входящего L3/L4-файрвола на лету |
| `p2p-vpn hub ...` | Федерация хабов: токены, запросы объединения и каналы |
| `p2p-vpn config ...` | Чтение и изменение параметров `config.toml` без UI |
| `p2p-vpn profile ...` | Список именованных профилей и путей к их файлам |
| `p2p-vpn service ...` | Установка, управление и удаление фоновой службы ОС |

Флаг `--json` включает машиночитаемый вывод для любой команды CLI, а `--profile <имя>` выбирает отдельный профиль сети.

## Особенности платформ

- **Linux**: `p2p-vpn service install` создает юнит `systemd` с правом `CAP_NET_ADMIN` и управляющим сокетом `/run/p2p-vpn/control.sock`.
- **macOS**: использует интерфейсы `utun`, службу `launchd` и сокет `/var/run/p2p-vpn.sock`.
- **FreeBSD, OpenBSD, NetBSD**: использует интерфейсы `tun<N>`, службы `rc.d` (`p2p_vpn`), сокет `/var/run/p2p-vpn.sock`, повышение прав через `doas` или `sudo`, а на рабочем столе поддерживает трей StatusNotifierItem.
- **Windows**: использует Wintun (держите `wintun.dll` рядом с `p2p-vpn.exe`) и именованный канал `\\.\pipe\p2p-vpn`.

## Тесты

```sh
cargo test --locked
```
