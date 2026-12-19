# Design System — p2p-vpn Android

## Mode & Platform

- **Platform:** Android (`tech.p2pvpn`, Kotlin + Jetpack Compose + Material 3 Expressive `1.5.0`)
- **Surface Mode:** Operate — fast operational scanning, restrained functional color, clear live telemetry, and native Android affordances.

## Color System (`ui/theme/Color.kt`)

**Settings → Appearance** separates brightness (System, Light, Dark) from theme. Default uses Material You Dynamic Color on Android 12+ and the static brand palette below on earlier versions or when Dynamic Color is off. Switching themes preserves the Dynamic Color preference.

Sakura pairs rose with plum, Nightwave pairs indigo with cyan, Evergreen pairs forest green with mint, and Business pairs slate with blue. Each has light and dark surfaces. Direct, relay, and error colors keep their meanings across themes.

| Role | Daylight (Light) | Obsidian (Dark) | Usage |
| --- | --- | --- | --- |
| `primary` | `#006B58` | `#40E2AC` | Primary actions, active toggles, live connected accents |
| `onPrimary` | `#FFFFFF` | `#00382C` | Foreground on primary buttons and connected emblem |
| `primaryContainer` | `#9AF5D8` | `#005141` | Active VPN hero surface, active badges |
| `onPrimaryContainer` | `#002019` | `#9AF5D8` | High-contrast content on active VPN hero |
| `surface` | `#F4F8F6` | `#0C1317` | App canvas |
| `surfaceContainerLow` | `#EEF4F1` | `#121B20` | Segmented list groups, offline hero |
| `surfaceContainer` | `#E7EFEC` | `#162026` | Scrolled app bar, navigation bar |
| `surfaceContainerHigh` | `#E0E9E5` | `#1F2B32` | Neutral badges, input chips |
| `error` / `errorContainer` | `#B3261E` / `#F9DEDC` | `#FFB4AB` / `#93000A` | Connection errors, Deny firewall badges, destructive actions |
| Semantic `direct` / container | `#006B58` / `#C7F6E5` | `#40E2AC` / `#0B4637` | Direct P2P QUIC links, Allow rules, merged pipes |
| Semantic `relay` / container | `#945700` / `#FFE4BE` | `#FFBE5C` / `#4B2E00` | Relayed paths, pending approvals, draining pipes, restart banners |

## Typography (`ui/theme/Theme.kt`)

- Uses Material 3 Expressive `Typography()` with emphasized variants (`headlineSmallEmphasized`, `titleLargeEmphasized`, `titleMediumEmphasized`, `titleSmallEmphasized`) in `sp` units.
- Tabular numerals (`fontFeatureSettings = "tnum"`) on RTT, throughput rates, byte counters, durations, and badges.
- `FontFamily.Monospace` strictly for IPv4 addresses, CIDR subnets, ports, paths, and endpoint IDs.

## Shape & Motion (`ui/theme/Theme.kt`, `ui/theme/Components.kt`)

- `MaterialExpressiveTheme` uses expressive motion by default. Business uses standard motion and a tighter 2–16dp corner scale.
- Sakura and Nightwave briefly show petals or stars around the connection emblem when the VPN connects. Respect Android's Remove animations setting.
- Default shape scale: `extraSmall = 8dp`, `small = 12dp`, `medium = 16dp`, `large = 20dp`, `largeIncreased = 24dp`, `extraLarge = 28dp`, `extraLargeIncreased = 32dp`.
- Segmented grouped lists (`segmentedCardShape`): `20dp` outer corners, `4dp` inner corners, `4dp` item spacing; never nested cards.
- Status emblem (`ConnectionEmblem`): `MaterialShapes.Square` when idle, `LoadingIndicator` when connecting/disconnecting, `MaterialShapes.Cookie9Sided` with `onPrimary` tint when active, `MaterialShapes.SoftBurst` on error.

## Navigation & Adaptive Layout (`ui/P2pVpnApp.kt`)

- **Compact (`< 600dp`):** Bottom `NavigationBar` with 4 primary destinations (`Status`, `Peers`, `Network`, `Settings`), live `Badge` counts, and `MediumFlexibleTopAppBar` / `TopAppBar`.
- **Medium / Expanded (`>= 600dp`):** Collapsible `WideNavigationRail`; two-pane `StatusScreen` at `>= 840dp`.
- **Primary controls:** `SplitButtonLayout` for active VPN disconnect + quick menu, connected `ToggleButton` groups (`ButtonGroupDefaults.connected*ButtonShapes`) for segmented filters/sub-tabs/policies, `FloatingActionButtonMenu` for invite actions, `ModalBottomSheet` for profile switching, peer inspection, rule editing, hub merge, and QR token sharing.
- **Privacy:** `FLAG_SECURE` automatically enabled whenever invite intake, invite review, or sensitive invite QR sheets are open; clipboard copies of secrets set `IS_SENSITIVE` on API 33+.
