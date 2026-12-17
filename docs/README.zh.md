# p2p-vpn

[English](../README.md) | [Русский](README.ru.md) | [Українська](README.uk.md) | [Deutsch](README.de.md) | [Español](README.es.md) | [Français](README.fr.md) | **简体中文**

基于 [iroh](https://iroh.computer/) QUIC 的点对点三层（L3）网状 VPN。无需部署中心 VPN 服务器，即可将笔记本、家庭服务器和朋友的设备接入同一个私有 IPv4 网络。

## 核心功能

- **QUIC 直连隧道**：支持 NAT 穿透、自动中继回退与局域网 mDNS 发现。
- **单二进制三种界面**：带系统托盘的桌面图形界面（`p2p-vpn ui`）、终端界面（`p2p-vpn tui`）以及适合脚本自动化的 CLI（所有命令均支持 `--json`）。
- **灵活拓扑**：支持全互联（mesh）与星型（hub-and-spoke）架构，并支持中心节点互联联邦（`p2p-vpn hub`）以打通多个独立网络。
- **内置访问控制**：节点审批、支持热重载的入站 L3/L4 端口防火墙（`p2p-vpn firewall`）以及隔离的多网络配置（`--profile`）。
- **系统服务集成**：支持 Linux `systemd`、macOS `launchd`、FreeBSD / OpenBSD / NetBSD `rc.d`、Windows，以及 NixOS、Home Manager 和 OCI 容器镜像。
- **7 种界面语言**：English、Русский、Українська、Deutsch、Español、Français、简体中文。

## 快速开始

### 桌面端

1. 从 [Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) 下载对应操作系统和架构的压缩包，解压后运行 `p2p-vpn ui`。
2. 在第一台设备上打开 **创建**（**创建网络**），启动 VPN 并复制邀请令牌。
3. 在第二台设备上打开 **加入**，粘贴邀请令牌并启动 VPN。
4. 在节点列表中查看各设备的虚拟 IP。

请私密分享邀请令牌，其中包含网络密钥。

### 命令行与无图形服务器

```sh
# 第一台设备：创建网络
p2p-vpn init --name lab
sudo p2p-vpn up          # OpenBSD 请使用：doas p2p-vpn up
p2p-vpn invite

# 第二台设备：使用令牌加入
p2p-vpn join "<invite-token>"
sudo p2p-vpn up
p2p-vpn status
```

在服务器上需要交互式界面时，可运行 `p2p-vpn tui`。

## 安装

### 预编译二进制

从 [GitHub Releases](https://github.com/CherkaSSH/p2p-vpn/releases/latest) 下载对应平台和 CPU 架构的归档包，并通过 `SHA256SUMS` 校验完整性：

| 平台 | 架构 | 说明 |
| --- | --- | --- |
| Linux | `x86_64`, `aarch64`, `armv7`, `i686` | 提供 `glibc`（2.28+）和 `musl` 版本 |
| macOS | `aarch64-darwin`, `x86_64-darwin` | 支持 Apple Silicon 和 Intel |
| Windows | `x86_64`, `aarch64`, `i686` | 运行 `p2p-vpn-setup.exe`，在 **p2p-vpn** 中创建或加入网络，然后从开始菜单打开 **p2p-vpn Connect**。如需便携版，请完整解压 ZIP。 |
| FreeBSD | `x86_64-freebsd`, `aarch64-freebsd` | 基于 FreeBSD 14 构建 |
| NetBSD | `x86_64-netbsd` | 基于 NetBSD 10 构建 |
| OpenBSD | `x86_64-openbsd` | OpenBSD 原生构建 |

### Nix 与 Home Manager

可直接从本仓库 flake 或发布页的 `p2p-vpn-nix.tar.gz` 安装：

```sh
nix profile install github:CherkaSSH/p2p-vpn
```

在 NixOS 中声明式部署时，添加 `inputs.vpn.url = "github:CherkaSSH/p2p-vpn";` 并导入 `inputs.vpn.nixosModules.default`：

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

通过 Home Manager 启用托盘自启动时，导入 `inputs.vpn.homeManagerModules.default`：

```nix
programs.p2p-vpn = {
  enable = true;
  trayAutostart = true;
  trayProfile = "lab";
};
```

首个节点请使用 `init = true;` 替代 `inviteFile`。请勿将邀请令牌和私钥配置文件放入 Nix store。

### Docker / OCI 镜像

加载发布页的镜像包（`p2p-vpn-x86_64-linux-image.tar.gz` 或 `p2p-vpn-aarch64-linux-image.tar.gz`）：

```sh
docker load -i p2p-vpn-x86_64-linux-image.tar.gz
docker run -d --name p2p-vpn \
  --cap-add=NET_ADMIN \
  --device /dev/net/tun \
  -v p2p-vpn-data:/var/lib/p2p-vpn \
  -e P2P_VPN_INIT=1 \
  p2p-vpn:latest
```

加入已有网络时，挂载邀请文件并以 `-e P2P_VPN_INVITE_FILE=/run/secrets/invite` 替代 `P2P_VPN_INIT=1`。

### 从源码编译

需要 Rust（2024 edition）：

```sh
cargo build --release --locked --bin p2p-vpn
```

## 常用命令

| 命令 | 说明 |
| --- | --- |
| `p2p-vpn ui [--minimized] [dpvn:...]` | 启动桌面 GUI 或直接打开邀请链接 |
| `p2p-vpn tui` | 启动终端界面进行配置和监控 |
| `p2p-vpn init` / `p2p-vpn join <token>` | 创建网络或加入已有网络 |
| `p2p-vpn up` | 运行 VPN 守护进程（需要 root 或 `CAP_NET_ADMIN`） |
| `p2p-vpn invite` | 打印当前网络的邀请令牌 |
| `p2p-vpn status` / `p2p-vpn wait` | 查看在线节点或在脚本中等待连接就绪 |
| `p2p-vpn peer ...` | 查看、添加、移除、批准或拒绝节点 |
| `p2p-vpn firewall ...` | 管理入站 L3/L4 端口规则（即时生效） |
| `p2p-vpn hub ...` | 管理中心节点联邦令牌与互联通道 |
| `p2p-vpn config ...` | 无需界面读写 `config.toml` 配置项 |
| `p2p-vpn profile ...` | 列出命名网络配置及其路径 |
| `p2p-vpn service ...` | 安装、控制或卸载系统后台服务 |

任意 CLI 命令加上 `--json` 即可输出机器可读 JSON，加上 `--profile <名称>` 可指定命名配置。

## 平台说明

- **Linux**：`p2p-vpn service install` 会创建带 `CAP_NET_ADMIN` 权限的 `systemd` 服务，控制套接字位于 `/run/p2p-vpn/control.sock`。
- **macOS**：使用内核分配的 `utun` 网卡、`launchd` 后台服务以及 `/var/run/p2p-vpn.sock`。
- **FreeBSD、OpenBSD、NetBSD**：使用 `tun<N>` 网卡、`rc.d`（`p2p_vpn`）后台服务、`/var/run/p2p-vpn.sock`，支持 `doas` / `sudo` 提权以及桌面环境下的 StatusNotifierItem 系统托盘。
- **Windows**：使用 Wintun（请确保 `wintun.dll` 与 `p2p-vpn.exe` 位于同一目录），控制通道为命名管道 `\\.\pipe\p2p-vpn`。

## 测试

```sh
cargo test --locked
```
