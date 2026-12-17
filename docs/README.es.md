# p2p-vpn

[English](../README.md) | [Русский](README.ru.md) | [Українська](README.uk.md) | [Deutsch](README.de.md) | **Español** | [Français](README.fr.md) | [简体中文](README.zh.md)

VPN en malla de capa 3 entre pares construida sobre [iroh](https://iroh.computer/) QUIC. Conecta portátiles, servidores domésticos y equipos de amigos en una misma red IPv4 privada sin gestionar un servidor VPN central.

## Qué hace

- **Túneles QUIC directos** con NAT traversal, respaldo automático por relay y descubrimiento local por mDNS.
- **Tres interfaces en un solo binario**: aplicación de escritorio (`p2p-vpn ui`) con bandeja del sistema, interfaz de terminal (`p2p-vpn tui`) y CLI automatizable (`--json` funciona en todos los comandos).
- **Topología flexible**: malla completa o hub-and-spoke, además de federación entre hubs (`p2p-vpn hub`) para enlazar redes distintas.
- **Control de acceso integrado**: aprobación de pares, cortafuegos entrante L3/L4 con recarga en vivo (`p2p-vpn firewall`) y perfiles de red aislados (`--profile`).
- **Integración con servicios del sistema**: `systemd` en Linux, `launchd` en macOS, `rc.d` en FreeBSD, OpenBSD y NetBSD, además de Windows, NixOS, Home Manager e imágenes OCI.
- **7 idiomas de interfaz**: English, Русский, Українська, Deutsch, Español, Français y 简体中文.

## Inicio rápido

### Aplicación de escritorio

1. Descarga el archivo para tu sistema operativo y arquitectura desde [Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest), extráelo y ejecuta `p2p-vpn ui`.
2. En el primer dispositivo abre **Crear** (**Crear red**), inicia la VPN y copia el token de invitación.
3. En el segundo dispositivo abre **Unirse**, pega la invitación e inicia la VPN.
4. Revisa la vista de pares para ver la IP virtual de cada dispositivo.

Comparte las invitaciones de forma privada. Contienen el secreto de la red.

### CLI y servidores sin entorno gráfico

```sh
# Primer dispositivo: crear la red
p2p-vpn init --name lab
sudo p2p-vpn up          # en OpenBSD: doas p2p-vpn up
p2p-vpn invite

# Segundo dispositivo: unirse con el token
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

Para una interfaz interactiva en terminal en servidores, ejecuta `p2p-vpn tui`.

## Instalación

### Binarios precompilados

Descarga el archivo correspondiente a tu sistema operativo y arquitectura en [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) y verifícalo con `SHA256SUMS`:

| Plataforma | Arquitecturas | Notas |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | Archivos con `glibc` (2.28+) o `musl` |
| macOS | `aarch64-darwin`, `x86_64-darwin` | Apple Silicon e Intel |
| Windows | `x86_64`, `aarch64`, `i686` | Ejecuta `p2p-vpn-setup.exe`. Crea una red o únete a una en **p2p-vpn** y abre **p2p-vpn Connect** desde Inicio. Para la versión portátil, extrae el ZIP completo. |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | Compilado para FreeBSD 14 |
| NetBSD | `x86_64-netbsd` | Compilado para NetBSD 10 |
| OpenBSD | `x86_64-openbsd` | Compilación nativa de OpenBSD |

### Nix y Home Manager

Instala directamente desde este flake o desde el archivo `p2p-vpn-nix.tar.gz` del lanzamiento:

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

Para configuración declarativa en NixOS, añade `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` e importa `inputs.vpn.nixosModules.default`:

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

Para el cliente en bandeja con Home Manager, importa `inputs.vpn.homeManagerModules.default`:

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

Usa `init = true;` en lugar de `inviteFile` en el primer nodo. Mantén las invitaciones y configuraciones privadas fuera del Nix store.

### Docker / imagen OCI

Carga la imagen del lanzamiento (`p2p-vpn-x86_64-linux-image.tar.gz` o `p2p-vpn-aarch64-linux-image.tar.gz`):

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

Para unirte a una red existente, monta el archivo de invitación y pasa `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` en lugar de `P2P_VPN_INIT=1`.

### Compilar desde el código fuente

Requiere Rust (edición 2024):

```sh
cargo build --release --locked --bin p2p-vpn
```

## Comandos habituales

| Comando | Uso |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | Abre la GUI de escritorio o una URI de invitación |
| `p2p-vpn tui` | Abre la interfaz de terminal para configuración y monitoreo |
| `p2p-vpn init` / `p2p-vpn join <token>` | Crea una red o se une a una existente |
| `p2p-vpn up` | Ejecuta el demonio VPN (requiere root o `CAP_NET_ADMIN`) |
| `p2p-vpn invite` | Muestra un token de invitación de esta red |
| `p2p-vpn status` / `p2p-vpn wait` | Consulta pares activos o espera conectividad en scripts |
| `p2p-vpn peer ...` | Lista, añade, elimina, aprueba o bloquea pares |
| `p2p-vpn firewall ...` | Gestiona reglas de puertos entrantes L3/L4 en caliente |
| `p2p-vpn hub ...` | Gestiona tokens y enlaces de federación entre hubs |
| `p2p-vpn config ...` | Lee o modifica claves de `config.toml` sin UI |
| `p2p-vpn profile ...` | Lista perfiles de red con nombre y sus rutas |
| `p2p-vpn service ...` | Instala, controla o elimina el servicio en segundo plano del SO |

Añade `--json` a cualquier comando CLI para salida estructurada y `--profile <nombre>` para operar sobre un perfil concreto.

## Notas por plataforma

- **Linux**: `p2p-vpn service install` crea una unidad `systemd` con `CAP_NET_ADMIN` y el socket de control en `/run/p2p-vpn/control.sock`.
- **macOS**: usa interfaces `utun`, servicios `launchd` y `/var/run/p2p-vpn.sock`.
- **FreeBSD, OpenBSD, NetBSD**: usa interfaces `tun<N>`, servicios `rc.d` (`p2p_vpn`), `/var/run/p2p-vpn.sock`, elevación con `doas` o `sudo` y bandeja StatusNotifierItem en sesiones de escritorio.
- **Windows**: usa Wintun (mantén `wintun.dll` junto a `p2p-vpn.exe`) y una named pipe en `\\.\pipe\p2p-vpn`.

## Pruebas

```sh
cargo test --locked
```
