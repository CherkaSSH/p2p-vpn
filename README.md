# p2p-vpn

**English** | [Русский](docs/README.ru.md) | [Українська](docs/README.uk.md) | [Deutsch](docs/README.de.md) | [Español](docs/README.es.md) | [Français](docs/README.fr.md) | [简体中文](docs/README.zh.md)

Peer-to-peer Layer 3 mesh VPN built on [iroh](https://iroh.computer/) QUIC. Connect laptops, home servers, and friends' machines into one private IPv4 network without running a central VPN server.

## What it does

- **Direct QUIC tunnels** with NAT hole-punching, automatic relay fallback, and local mDNS discovery.
- **Three interfaces** in one binary: desktop GUI (`p2p-vpn ui`) with system tray, terminal UI (`p2p-vpn tui`), and a scriptable CLI (`--json` works on every command).
- **Flexible topology**: full mesh or hub-and-spoke, plus hub-to-hub federation (`p2p-vpn hub`) for linking separate networks.
- **Built-in access control**: peer approval lists, live-reloading inbound L3/L4 port firewall (`p2p-vpn firewall`), and isolated multi-network profiles (`--profile`).
- **OS service integration**: `systemd` on Linux, `launchd` on macOS, `rc.d` on FreeBSD, OpenBSD, and NetBSD, plus Windows, NixOS, Home Manager, and OCI container images.
- **7 UI languages**: English, Русский, Українська, Deutsch, Español, Français, and 简体中文.

## Quick start

### Desktop app

1. On Windows, run [p2p-vpn-setup.exe](https://github.com/CherkaSSH/p2p-vpn/releases/latest/download/p2p-vpn-setup.exe) and open **p2p-vpn** on your desktop. On other systems, extract the matching [release archive](https://github.com/CherkaSSH/p2p-vpn/releases/latest) and run `p2p-vpn ui`.
2. On the first device, open **Create Network**, start the VPN, and copy an invite token.
3. On the second device, open **Join via Invite**, paste the invite, and start the VPN.
4. Check the Peers view for each device's virtual IP.

Keep invite tokens private. They contain the network secret.

Choose a theme in **Settings → Appearance** on desktop or Android. **Business** uses slate and blue with no decorative motion. **Evergreen** uses forest green and mint. **Sakura** and **Nightwave** briefly show petals or stars when the VPN connects. Desktop and terminal share the same saved theme. The terminal uses colors only.

### CLI / headless server

```sh
# First device: create the network
p2p-vpn init --name lab
sudo p2p-vpn up          # on OpenBSD: doas p2p-vpn up
p2p-vpn invite

# Second device: join with the token
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

For an interactive terminal interface on servers, run `p2p-vpn tui`.

## Installation

### Prebuilt binaries

Grab the archive matching your OS and architecture from [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) and verify it against `SHA256SUMS`:

| Platform | Architectures | Notes |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | `glibc` (2.28+) or `musl` archives |
| macOS | `aarch64-darwin`, `x86_64-darwin` | Apple Silicon and Intel |
| Windows | `x86_64`, `aarch64`, `i686` | `p2p-vpn-setup.exe` selects the architecture and installs Wintun. For a portable copy, extract the entire matching ZIP. |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | Built against FreeBSD 14 |
| NetBSD | `x86_64-netbsd` | Built against NetBSD 10 |
| OpenBSD | `x86_64-openbsd` | Native OpenBSD build |
| Android | `arm64-v8a`, `x86_64` | Signed APK (`p2p-vpn-android.apk`, package `tech.p2pvpn`) |

### Windows

After creating or joining a network, open **p2p-vpn Connect** from Start and approve the administrator prompt. Leave the console open while connected. Press **Ctrl+C** in that window to disconnect.

Before updating or uninstalling, disconnect and quit p2p-vpn from the system tray. Run the new installer to update or remove p2p-vpn in Windows Settings → Apps. Both keep your profiles.

### Android

Download `p2p-vpn-android.apk` from the latest GitHub release, or build locally for ARM64
phones and x86-64 emulators on Linux or macOS.
Set `ANDROID_HOME` to an SDK with platform 37.0, build tools 36.0.0 and NDK 28.2.13676358.
Use JDK 17 and a current Rust toolchain.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
./android/build-apk.sh
adb install -r android/app/build/outputs/apk/p2p-vpn-debug.apk
```

For release signing, set `ANDROID_KEYSTORE_PATH`, `ANDROID_KEYSTORE_PASSWORD`,
`ANDROID_KEY_ALIAS`, and (optionally) `ANDROID_KEY_PASSWORD` before running
`./android/build-apk.sh`.

Choose **Join with invite**, paste a trusted desktop invite, save the profile and tap
**Connect**. Approve Android's VPN prompt. The VPN routes the mesh subnet and Minecraft
LAN discovery, not general internet traffic. Android allows one active VPN per user.
Profiles from earlier `io.p2pvpn.preview` builds live in a separate app package and need
the original invite imported into `tech.p2pvpn`.

### Nix and Home Manager

Install directly from this flake or from the prebuilt `p2p-vpn-nix.tar.gz` release asset:

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

For declarative NixOS hosts, add `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` and import `inputs.vpn.nixosModules.default`:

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

For the desktop tray client via Home Manager, import `inputs.vpn.homeManagerModules.default`:

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

Use `init = true;` instead of `inviteFile` on the first node. Keep invites and private config files outside the Nix store.

### Docker / OCI image

Load the release image (`p2p-vpn-x86_64-linux-image.tar.gz` or `p2p-vpn-aarch64-linux-image.tar.gz`):

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

To join an existing network, mount the invite file and pass `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` instead of `P2P_VPN_INIT=1`.

### Build from source

Requires Rust (edition 2024):

```sh
cargo build --release --locked --bin p2p-vpn
```

## Common commands

| Command | Purpose |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | Launch desktop GUI or open an invite URI |
| `p2p-vpn tui` | Launch terminal UI for monitoring and config |
| `p2p-vpn init` / `p2p-vpn join <token>` | Create or join a network |
| `p2p-vpn up` | Run the VPN daemon (requires root or `CAP_NET_ADMIN`) |
| `p2p-vpn invite` | Print an invite token for this network |
| `p2p-vpn status` / `p2p-vpn wait` | Inspect live peers or wait for connectivity in scripts |
| `p2p-vpn peer ...` | List, add, remove, approve, or deny peers |
| `p2p-vpn firewall ...` | Manage inbound L3/L4 port rules (live reload) |
| `p2p-vpn hub ...` | Manage hub-to-hub federation tokens and pipes |
| `p2p-vpn config ...` | Read or update `config.toml` keys without a UI |
| `p2p-vpn profile ...` | List named network profiles and their paths |
| `p2p-vpn service ...` | Install, control, or remove the background OS service |

Pass `--json` to any CLI command for machine-readable output, and `--profile <name>` to operate on a named network profile.

## Platform notes

- **Linux**: `p2p-vpn service install` creates a `systemd` unit with `CAP_NET_ADMIN` and places the control socket at `/run/p2p-vpn/control.sock`.
- **macOS**: uses kernel-assigned `utun` interfaces, `launchd` for background services, and `/var/run/p2p-vpn.sock`.
- **FreeBSD, OpenBSD, NetBSD**: uses kernel `tun<N>` interfaces, `rc.d` (`p2p_vpn`) background services, `/var/run/p2p-vpn.sock`, `doas` or `sudo` elevation, and StatusNotifierItem system tray support on desktop sessions.
- **Windows**: uses Wintun (keep `wintun.dll` beside `p2p-vpn.exe`) and a named pipe at `\\.\pipe\p2p-vpn`.

## Testing

```sh
cargo test --locked
```

### Verify the data plane

On x86-64 Linux, install the verifier's Rust toolchain and run:

```sh
rustup toolchain install 1.100.1 --profile minimal
bash .github/scripts/verify-transport.sh
```

The script verifies the SHA-256 of [Verus 0.2026.12.13.c2ee748](https://github.com/verus-lang/verus/releases/tag/release/0.2026.12.13.c2ee748) before running it. On other platforms set `VERUS` to that release's executable. Normal Cargo builds compile the same `src/transport` functions with the specifications and proofs erased. CI requires the entire transport crate to pass `--no-cheating` before publishing a release.

The contracts cover IPv4 and VNET validation, checksums and segmentation, datagram fragmentation and reassembly, partial sends, lane framing and reordering, TUN batching, routing, firewall rules and federation drain decisions. For example, the fragment round trip covers any order with duplicates through the first complete set, within the timeout and without competing reuse of the message ID.

These are safety and functional guarantees under the contracts in the code. The verifier does not check the concrete adapters for `bytes`, maps, clocks, atomics, queues, Tokio, iroh or the OS. It relies on the authenticated peer and route configuration supplied by the control plane. It does not prove cryptography, eventual delivery, progress under cancellation, or freedom from resource exhaustion.
