# Product

<!-- impeccable:product-schema 1 -->

## Platform

android

## Stack

Kotlin, Jetpack Compose, and Material 3 Expressive (`androidx.compose.material3:material3:1.5.0`) built with Gradle, wrapping the Rust `p2p-vpn` core (`libp2p_vpn.so`) via JNI.

## Users

People connecting personal devices, home-lab servers (SSH, self-hosted web UIs), and friends' machines (including Minecraft LAN sessions) into private Layer 3 IPv4 mesh networks from Android phones, tablets, and foldables.

## Product Purpose

Make `p2p-vpn` a daily-driver native Android VPN client with full control-plane parity with the desktop app: fast connect/disconnect and profile switching, one-tap IP and endpoint copying, rich live peer and path telemetry, effortless invite intake (links, share sheets, clipboard, QR), and on-device management of peer approvals, inbound firewall rules, topology, and hub federation.

## Positioning

Peer-to-peer Layer 3 mesh VPN built on iroh QUIC with zero central VPN server, NAT hole-punching, automatic relay fallback, and local mDNS discovery. Profiles, keys, and routing stay private and local to the device; the Android tunnel routes only the mesh subnet and Minecraft LAN discovery (`224.0.2.60/32`) rather than general internet traffic.

## Operating Context

- Users frequently jump into the app (or Android Quick Settings) to connect, switch networks, copy a virtual IPv4 address to open SSH/browser/game clients, check whether a peer is direct or relayed and what its latency/throughput is, or approve a newly joining device.
- Invites (`dpvn:` / `p2pvpn1:`) arrive over messaging apps, system share sheets, deep links, or another screen via QR code.
- Networks can run full-mesh or hub-and-spoke topologies with optional lazy-connect, peer approval gating, live-reloading L3/L4 inbound firewall rules, and hub-to-hub federation.
- Must work cleanly across compact phones, foldables, and tablets, in both light and dark themes, and at elevated system font scales.

## Capabilities and Constraints

- **Package & compatibility:** Keep `applicationId` / namespace `tech.p2pvpn`, `minSdk 26`, `targetSdk 35+`, ABIs `arm64-v8a` and `x86_64`, and seamless migration of existing `SharedPreferences` (`p2pvpn`) and `noBackupFilesDir/<uuid>/config.toml` profiles.
- **Privacy:** Never persist raw invite tokens to preferences, saved instance state, or disk; disable autofill/content-capture/screenshots (`FLAG_SECURE`) on invite entry and secret-bearing invite display.
- **Routing:** Split-tunnel routing for the mesh subnet and Minecraft LAN multicast (`224.0.2.60/32`), plus per-app exclusions and Always-On VPN support.
- **Full desktop control-plane parity:** Status & telemetry (TX/RX, direct vs relay, RTT, uptime, home relays, endpoint ID), peer list with search/filter/detail & approve/deny/revoke/require-approval, inbound L3/L4 firewall rule editor with live reload, topology settings (role, hub/spoke, lazy connect, idle disconnect, spoke forwarding), hub federation (hub token, merge, accept/deny, unmerge), offline & live invite sharing + QR display/scan, and Quick Settings `TileService`.
- **Build & CI:** Local (`android/build-apk.sh`) and GitHub Actions (`.github/scripts/android-build.sh`) must build and sign `p2p-vpn-android.apk` reliably with 16 KB page-size alignment and verified package/ABI badging.

## Brand Commitments

- Name: `p2p-vpn`
- Emblem: `assets/p2p-vpn.svg` / `android/app/src/main/res/drawable/links.xml` (mint `#40E2AC` and `#ECFFF9` interlocking link mark on deep slate `#101E2B`).
- Design system: Material 3 Expressive (`m3e/` local documentation reference), supporting Android Dynamic Color alongside first-class `p2p-vpn` light and dark schemes.

## Evidence on Hand

- Existing Rust core and Android JNI bridge: `src/android.rs`, `src/android/bridge.rs`, `src/mesh.rs`, `src/config.rs`, `src/firewall.rs`, `src/federation.rs`, `src/invite.rs`.
- Desktop UI reference for feature parity and semantics: `src/ui/`.
- Existing Android app and migration source: `android/app/src/main/java/tech/p2pvpn/`.
- Material 3 Expressive docs and sample: `m3e/`.
- Brand mark: `assets/p2p-vpn.svg`, `android/app/src/main/res/drawable/links.xml`.

## Product Principles

1. **Instant operational clarity:** Connection state, virtual IP, peer reachability, and active profile are readable and actionable within a single glance.
2. **Zero-friction daily actions:** Connecting, switching profiles, copying an IP, approving a peer, or importing an invite takes one or two taps with no dead-end multi-screen detours.
3. **Native Android citizen:** Honor Material 3 Expressive components, adaptive navigation (NavigationBar / WideNavigationRail), predictive Back, edge-to-edge insets, Quick Settings, and system intents.
4. **Private by construction:** Network secrets stay in the Rust engine's no-backup storage; invite screens protect tokens from screenshots, autofill, and accidental persistence.

## Accessibility & Inclusion

- 48×48 dp minimum touch targets with clear separation.
- Material type scale using `sp` units tested at 1.3× system font scale without clipping.
- Accessible contrast across light, dark, and dynamic color schemes; semantic labels and live-region updates for VPN state transitions; respect system Reduce Motion settings.
