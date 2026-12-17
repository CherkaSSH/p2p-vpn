# p2p-vpn

[English](../README.md) | [Русский](README.ru.md) | [Українська](README.uk.md) | **Deutsch** | [Español](README.es.md) | [Français](README.fr.md) | [简体中文](README.zh.md)

Peer-to-Peer-Layer-3-Mesh-VPN auf Basis von [iroh](https://iroh.computer/) QUIC. Verbindet Laptops, Heimserver und Geräte von Freunden zu einem gemeinsamen privaten IPv4-Netzwerk ohne zentralen VPN-Server.

## Funktionen

- **Direkte QUIC-Tunnel** mit NAT-Traversal, automatischem Relay-Fallback und lokaler mDNS-Erkennung.
- **Drei Oberflächen in einer Binary**: Desktop-GUI (`p2p-vpn ui`) mit System-Tray, Terminal-UI (`p2p-vpn tui`) und skriptfähige CLI (`--json` wird bei jedem Befehl unterstützt).
- **Flexible Topologie**: vollständiges Mesh oder Hub-and-Spoke sowie Hub-zu-Hub-Föderation (`p2p-vpn hub`) zum Verbinden getrennter Netze.
- **Eingebaute Zugriffskontrolle**: Peer-Freigaben, eingehende L3/L4-Port-Firewall mit Live-Reload (`p2p-vpn firewall`) und getrennte Netzwerkprofile (`--profile`).
- **Systemdienst-Integration**: `systemd` unter Linux, `launchd` unter macOS, `rc.d` unter FreeBSD, OpenBSD und NetBSD sowie Windows, NixOS, Home Manager und OCI-Container-Images.
- **7 UI-Sprachen**: English, Русский, Українська, Deutsch, Español, Français und 简体中文.

## Schnellstart

### Desktop-App

1. Lade das passende Archiv für dein Betriebssystem und deine CPU von [Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) herunter, entpacke es und starte `p2p-vpn ui`.
2. Öffne auf dem ersten Gerät **Erstellen** (**Netzwerk erstellen**), starte das VPN und kopiere den Einladungs-Token.
3. Öffne auf dem zweiten Gerät **Beitreten**, füge die Einladung ein und starte das VPN.
4. In der Peers-Ansicht siehst du die virtuelle IP jedes Geräts.

Teile Einladungs-Tokens nur privat. Sie enthalten das Netzwerk-Geheimnis.

### CLI und Server ohne GUI

```sh
# Erstes Gerät: Netzwerk erstellen
p2p-vpn init --name lab
sudo p2p-vpn up          # unter OpenBSD: doas p2p-vpn up
p2p-vpn invite

# Zweites Gerät: mit dem Token beitreten
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

Für eine interaktive Terminal-Oberfläche auf Servern starte `p2p-vpn tui`.

## Installation

### Vorgefertigte Binaries

Lade das passende Archiv aus den [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) herunter und prüfe die Prüfsumme mit `SHA256SUMS`:

| Plattform | Architekturen | Hinweise |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | `glibc` (2.28+) oder `musl` |
| macOS | `aarch64-darwin`, `x86_64-darwin` | Apple Silicon und Intel |
| Windows | `x86_64`, `aarch64`, `i686` | `p2p-vpn-setup.exe` ausführen. In **p2p-vpn** ein Netzwerk erstellen oder einem beitreten, dann im Startmenü **p2p-vpn Connect** öffnen. Für die portable Version das ZIP vollständig entpacken. |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | Gebaut für FreeBSD 14 |
| NetBSD | `x86_64-netbsd` | Gebaut für NetBSD 10 |
| OpenBSD | `x86_64-openbsd` | Nativer OpenBSD-Build |

### Nix und Home Manager

Direkt über dieses Flake oder das Release-Archiv `p2p-vpn-nix.tar.gz` installieren:

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

Für deklarative NixOS-Systeme `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` eintragen und `inputs.vpn.nixosModules.default` importieren:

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

Für den Tray-Client über Home Manager `inputs.vpn.homeManagerModules.default` importieren:

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

Auf dem ersten Knoten `init = true;` statt `inviteFile` verwenden. Einladungen und private Konfigurationsdateien außerhalb des Nix-Stores aufbewahren.

### Docker / OCI-Image

Lade das Release-Image (`p2p-vpn-x86_64-linux-image.tar.gz` oder `p2p-vpn-aarch64-linux-image.tar.gz`):

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

Um einem bestehenden Netz beizutreten, mounte die Einladungsdatei und setze `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` statt `P2P_VPN_INIT=1`.

### Aus dem Quellcode bauen

Erfordert Rust (Edition 2024):

```sh
cargo build --release --locked --bin p2p-vpn
```

## Häufige Befehle

| Befehl | Zweck |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | Desktop-GUI starten oder Einladungs-URI öffnen |
| `p2p-vpn tui` | Terminal-UI für Konfiguration und Monitoring starten |
| `p2p-vpn init` / `p2p-vpn join <token>` | Netzwerk erstellen oder beitreten |
| `p2p-vpn up` | VPN-Daemon starten (erfordert Root oder `CAP_NET_ADMIN`) |
| `p2p-vpn invite` | Einladungs-Token für dieses Netzwerk ausgeben |
| `p2p-vpn status` / `p2p-vpn wait` | Aktive Peers anzeigen oder in Skripten auf Verbindung warten |
| `p2p-vpn peer ...` | Peers auflisten, hinzufügen, entfernen, freigeben oder sperren |
| `p2p-vpn firewall ...` | Eingehende L3/L4-Port-Regeln live verwalten |
| `p2p-vpn hub ...` | Hub-zu-Hub-Föderationstoken und Verbindungen verwalten |
| `p2p-vpn config ...` | `config.toml`-Einstellungen ohne UI lesen oder ändern |
| `p2p-vpn profile ...` | Benannte Netzwerkprofile und ihre Pfade anzeigen |
| `p2p-vpn service ...` | Hintergrunddienst des Betriebssystems installieren, steuern oder entfernen |

Mit `--json` liefert jeder CLI-Befehl maschinenlesbare Ausgabe; mit `--profile <name>` wählst du ein benanntes Profil.

## Plattform-Hinweise

- **Linux**: `p2p-vpn service install` richtet eine `systemd`-Unit mit `CAP_NET_ADMIN` und dem Control-Socket `/run/p2p-vpn/control.sock` ein.
- **macOS**: nutzt `utun`-Schnittstellen, `launchd` für Hintergrunddienste und `/var/run/p2p-vpn.sock`.
- **FreeBSD, OpenBSD, NetBSD**: nutzt `tun<N>`-Schnittstellen, `rc.d`-Dienste (`p2p_vpn`), `/var/run/p2p-vpn.sock`, Rechteerweiterung über `doas` oder `sudo` sowie StatusNotifierItem-Tray-Unterstützung auf Desktops.
- **Windows**: nutzt Wintun (`wintun.dll` neben `p2p-vpn.exe` belassen) und die Named Pipe `\\.\pipe\p2p-vpn`.

## Tests

```sh
cargo test --locked
```
