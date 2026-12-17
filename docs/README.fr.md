# p2p-vpn

[English](../README.md) | [Русский](README.ru.md) | [Українська](README.uk.md) | [Deutsch](README.de.md) | [Español](README.es.md) | **Français** | [简体中文](README.zh.md)

VPN maillé pair-à-pair de couche 3 basé sur [iroh](https://iroh.computer/) QUIC. Relie ordinateurs portables, serveurs personnels et machines d'amis au sein d'un réseau IPv4 privé sans serveur VPN central.

## Ce qu'il fait

- **Tunnels QUIC directs** avec traversée NAT, bascule automatique sur relais et découverte locale mDNS.
- **Trois interfaces dans un seul binaire** : application de bureau (`p2p-vpn ui`) avec icône dans la zone de notification, interface terminal (`p2p-vpn tui`) et CLI scriptable (`--json` disponible sur chaque commande).
- **Topologie flexible** : maillage complet ou hub-and-spoke, plus fédération entre hubs (`p2p-vpn hub`) pour relier des réseaux séparés.
- **Contrôle d'accès intégré** : approbation des pairs, pare-feu entrant L3/L4 rechargé à chaud (`p2p-vpn firewall`) et profils réseau isolés (`--profile`).
- **Intégration aux services système** : `systemd` sous Linux, `launchd` sous macOS, `rc.d` sous FreeBSD, OpenBSD et NetBSD, ainsi que Windows, NixOS, Home Manager et images OCI.
- **7 langues d'interface** : English, Русский, Українська, Deutsch, Español, Français et 简体中文.

## Démarrage rapide

### Application de bureau

1. Téléchargez l'archive correspondant à votre OS et processeur depuis [Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest), extrayez-la et lancez `p2p-vpn ui`.
2. Sur le premier appareil, ouvrez **Créer** (**Créer le réseau**), démarrez le VPN et copiez le jeton d'invitation.
3. Sur le second appareil, ouvrez **Rejoindre**, collez l'invitation et démarrez le VPN.
4. Consultez la liste des pairs pour voir l'adresse IP virtuelle de chaque appareil.

Partagez les jetons d'invitation en privé. Ils contiennent le secret du réseau.

### CLI et serveurs sans interface graphique

```sh
# Premier appareil : créer le réseau
p2p-vpn init --name lab
sudo p2p-vpn up          # sous OpenBSD : doas p2p-vpn up
p2p-vpn invite

# Second appareil : rejoindre avec le jeton
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

Pour une interface interactive en terminal sur serveur, exécutez `p2p-vpn tui`.

## Installation

### Binaires précompilés

Récupérez l'archive correspondant à votre système sur [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) et vérifiez-la avec `SHA256SUMS` :

| Plateforme | Architectures | Remarques |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | Archives `glibc` (2.28+) ou `musl` |
| macOS | `aarch64-darwin`, `x86_64-darwin` | Apple Silicon et Intel |
| Windows | `x86_64`, `aarch64`, `i686` | Lancez `p2p-vpn-setup.exe`. Créez ou rejoignez un réseau dans **p2p-vpn**, puis ouvrez **p2p-vpn Connect** depuis le menu Démarrer. Pour la version portable, extrayez le ZIP complet. |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | Compilé pour FreeBSD 14 |
| NetBSD | `x86_64-netbsd` | Compilé pour NetBSD 10 |
| OpenBSD | `x86_64-openbsd` | Build natif OpenBSD |

### Nix et Home Manager

Installez directement depuis ce flake ou depuis l'archive `p2p-vpn-nix.tar.gz` d'une release :

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

Pour une configuration déclarative NixOS, ajoutez `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` et importez `inputs.vpn.nixosModules.default` :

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

Pour le client en zone de notification via Home Manager, importez `inputs.vpn.homeManagerModules.default` :

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

Utilisez `init = true;` au lieu de `inviteFile` sur le premier nœud. Gardez les invitations et fichiers de configuration privés hors du Nix store.

### Docker / image OCI

Chargez l'image de la release (`p2p-vpn-x86_64-linux-image.tar.gz` ou `p2p-vpn-aarch64-linux-image.tar.gz`) :

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

Pour rejoindre un réseau existant, montez le fichier d'invitation et passez `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` à la place de `P2P_VPN_INIT=1`.

### Compiler depuis les sources

Nécessite Rust (édition 2024) :

```sh
cargo build --release --locked --bin p2p-vpn
```

## Commandes courantes

| Commande | Rôle |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | Lancer l'interface graphique ou ouvrir une URI d'invitation |
| `p2p-vpn tui` | Lancer l'interface terminal de configuration et supervision |
| `p2p-vpn init` / `p2p-vpn join <token>` | Créer un réseau ou le rejoindre |
| `p2p-vpn up` | Démarrer le démon VPN (requiert root ou `CAP_NET_ADMIN`) |
| `p2p-vpn invite` | Afficher un jeton d'invitation pour ce réseau |
| `p2p-vpn status` / `p2p-vpn wait` | Voir les pairs actifs ou attendre la connexion dans un script |
| `p2p-vpn peer ...` | Lister, ajouter, supprimer, approuver ou refuser des pairs |
| `p2p-vpn firewall ...` | Gérer les règles de ports entrants L3/L4 à chaud |
| `p2p-vpn hub ...` | Gérer les jetons et liens de fédération entre hubs |
| `p2p-vpn config ...` | Lire ou modifier les clés de `config.toml` sans UI |
| `p2p-vpn profile ...` | Lister les profils réseau nommés et leurs chemins |
| `p2p-vpn service ...` | Installer, contrôler ou supprimer le service système en arrière-plan |

Ajoutez `--json` à n'importe quelle commande CLI pour une sortie structurée, et `--profile <nom>` pour cibler un profil réseau précis.

## Notes par plateforme

- **Linux** : `p2p-vpn service install` crée une unité `systemd` avec `CAP_NET_ADMIN` et place la socket de contrôle dans `/run/p2p-vpn/control.sock`.
- **macOS** : utilise des interfaces `utun`, `launchd` pour les services d'arrière-plan et `/var/run/p2p-vpn.sock`.
- **FreeBSD, OpenBSD, NetBSD** : utilise des interfaces `tun<N>`, des services `rc.d` (`p2p_vpn`), `/var/run/p2p-vpn.sock`, l'élévation via `doas` ou `sudo`, ainsi que la zone de notification StatusNotifierItem sur bureau.
- **Windows** : utilise Wintun (laissez `wintun.dll` à côté de `p2p-vpn.exe`) et un tube nommé `\\.\pipe\p2p-vpn`.

## Tests

```sh
cargo test --locked
```
