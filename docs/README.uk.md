# p2p-vpn

[English](../README.md) | [Русский](README.ru.md) | **Українська** | [Deutsch](README.de.md) | [Español](README.es.md) | [Français](README.fr.md) | [简体中文](README.zh.md)

Децентралізована L3 mesh VPN на базі [iroh](https://iroh.computer/) QUIC. Об'єднує ноутбуки, домашні сервери та пристрої друзів в одну приватну IPv4-мережу без центрального VPN-сервера.

## Можливості

- **Прямі QUIC-тунелі** з обходом NAT, автоматичним резервним релеєм і локальним виявленням вузлів через mDNS.
- **Три інтерфейси в одному бінарнику**: десктопний застосунок (`p2p-vpn ui`) з іконкою в треї, термінальний інтерфейс (`p2p-vpn tui`) та CLI для скриптів (`--json` підтримується для всіх команд).
- **Гнучка топологія**: повний mesh або hub-and-spoke, а також федерація між хабами (`p2p-vpn hub`) для з'єднання окремих мереж.
- **Вбудований контроль доступу**: схвалення пірів, вхідний L3/L4-фаєрвол із перезавантаженням правил на льоту (`p2p-vpn firewall`) та ізольовані профілі мереж (`--profile`).
- **Інтеграція з системними сервісами**: `systemd` у Linux, `launchd` у macOS, `rc.d` у FreeBSD, OpenBSD і NetBSD, а також Windows, модулі NixOS і Home Manager та OCI-образи.
- **7 мов інтерфейсу**: English, Русский, Українська, Deutsch, Español, Français та 简体中文.

## Швидкий старт

### Десктопний застосунок

1. Завантажте архів для вашої ОС та архітектури зі сторінки [Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest), розпакуйте його та запустіть `p2p-vpn ui`.
2. На першому пристрої відкрийте **Створити** (**Створити мережу**), запустіть VPN і скопіюйте токен запрошення.
3. На другому пристрої відкрийте **Приєднатися**, вставте запрошення та запустіть VPN.
4. Перевірте список пірів, щоб побачити віртуальний IP кожного пристрою.

Передавайте токени запрошення приватно: вони містять секрет мережі.

### CLI та сервери без графіки

```sh
# Перший пристрій: створення мережі
p2p-vpn init --name lab
sudo p2p-vpn up          # в OpenBSD: doas p2p-vpn up
p2p-vpn invite

# Другий пристрій: підключення за токеном
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

Для інтерактивного керування та моніторингу в терміналі запустіть `p2p-vpn tui`.

## Встановлення

### Готові збірки

Завантажте архів під вашу ОС та архітектуру з [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) і перевірте його за файлом `SHA256SUMS`:

| Платформа | Архітектури | Примітки |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | Збірки з `glibc` (2.28+) або `musl` |
| macOS | `aarch64-darwin`, `x86_64-darwin` | Apple Silicon та Intel |
| Windows | `x86_64`, `aarch64`, `i686` | Запустіть `p2p-vpn-setup.exe`, відкрийте **p2p-vpn** і створіть мережу або приєднайтеся до неї. Для підключення виберіть **p2p-vpn Connect** у меню «Пуск». ZIP доступний для запуску без встановлення. |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | Зібрано для FreeBSD 14 |
| NetBSD | `x86_64-netbsd` | Зібрано для NetBSD 10 |
| OpenBSD | `x86_64-openbsd` | Нативна збірка OpenBSD |

### Nix і Home Manager

Встановіть напряму з flake або з релізного архіву `p2p-vpn-nix.tar.gz`:

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

Для декларативної конфігурації NixOS додайте `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` та імпортуйте `inputs.vpn.nixosModules.default`:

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

Для автозапуску клієнта в треї через Home Manager імпортуйте `inputs.vpn.homeManagerModules.default`:

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

На першому вузлі використайте `init = true;` замість `inviteFile`. Зберігайте запрошення та приватні конфіги поза `/nix/store`.

### Docker / OCI-образ

Завантажте образ із релізу (`p2p-vpn-x86_64-linux-image.tar.gz` або `p2p-vpn-aarch64-linux-image.tar.gz`):

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

Щоб приєднатися до наявної мережі, змонтуйте файл запрошення і передайте `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` замість `P2P_VPN_INIT=1`.

### Збірка з вихідного коду

Потрібен Rust (edition 2024):

```sh
cargo build --release --locked --bin p2p-vpn
```

## Основні команди

| Команда | Призначення |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | Запуск GUI або відкриття посилання-запрошення |
| `p2p-vpn tui` | Запуск термінального інтерфейсу |
| `p2p-vpn init` / `p2p-vpn join <token>` | Створення мережі або приєднання до неї |
| `p2p-vpn up` | Запуск демона VPN (потрібен root або `CAP_NET_ADMIN`) |
| `p2p-vpn invite` | Виведення токена запрошення для цієї мережі |
| `p2p-vpn status` / `p2p-vpn wait` | Перевірка пірів або очікування з'єднання у скриптах |
| `p2p-vpn peer ...` | Перегляд, додавання, видалення, схвалення або блокування пірів |
| `p2p-vpn firewall ...` | Керування правилами вхідного L3/L4-фаєрвола на льоту |
| `p2p-vpn hub ...` | Федерація хабів: токени, запити на об'єднання та канали |
| `p2p-vpn config ...` | Читання та зміна параметрів `config.toml` без UI |
| `p2p-vpn profile ...` | Список іменованих профілів та шляхів до їхніх файлів |
| `p2p-vpn service ...` | Встановлення, керування або видалення фонового сервісу ОС |

Прапорець `--json` вмикає машиночитний вивід для будь-якої команди CLI, а `--profile <назва>` обирає окремий профіль мережі.

## Особливості платформ

- **Linux**: `p2p-vpn service install` створює юніт `systemd` із `CAP_NET_ADMIN` та сокетом керування `/run/p2p-vpn/control.sock`.
- **macOS**: використовує інтерфейси `utun`, сервіс `launchd` і сокет `/var/run/p2p-vpn.sock`.
- **FreeBSD, OpenBSD, NetBSD**: використовує інтерфейси `tun<N>`, сервіси `rc.d` (`p2p_vpn`), сокет `/var/run/p2p-vpn.sock`, підвищення прав через `doas` або `sudo`, а на десктопі підтримує трей StatusNotifierItem.
- **Windows**: використовує Wintun (тримайте `wintun.dll` поруч із `p2p-vpn.exe`) та іменований канал `\\.\pipe\p2p-vpn`.

## Тестування

```sh
cargo test --locked
```
