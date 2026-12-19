package tech.p2pvpn.ui.screens

import android.app.StatusBarManager
import android.content.ComponentName
import android.content.Intent
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Apps
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.DashboardCustomize
import androidx.compose.material.icons.rounded.FolderCopy
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.VpnKey
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumFlexibleTopAppBar
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import tech.p2pvpn.BuildConfig
import tech.p2pvpn.MeshTileService
import tech.p2pvpn.R
import tech.p2pvpn.data.ThemeMode
import tech.p2pvpn.data.ThemeStyle
import tech.p2pvpn.ui.AppUiState
import tech.p2pvpn.ui.SubRoute
import tech.p2pvpn.ui.theme.ExpressiveSegmentedRow
import tech.p2pvpn.ui.theme.SectionHeading
import tech.p2pvpn.ui.theme.SegmentedItemSurface
import tech.p2pvpn.ui.theme.colorScheme
import tech.p2pvpn.ui.theme.isDark

@Composable
fun SettingsScreen(
    state: AppUiState,
    onSetThemeMode: (ThemeMode) -> Unit,
    onSetThemeStyle: (ThemeStyle) -> Unit,
    onSetDynamicColor: (Boolean) -> Unit,
    onSetCheckUpdates: (Boolean) -> Unit,
    onCheckForUpdate: () -> Unit,
    onSetDefaultHostname: (String) -> Boolean,
    onNavigate: (SubRoute) -> Unit,
    onMessage: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    var showHostDialog by remember { mutableStateOf(false) }

    Column(
        modifier = modifier
            .fillMaxSize()
            .nestedScroll(scrollBehavior.nestedScrollConnection),
    ) {
        MediumFlexibleTopAppBar(
            title = { Text("Settings") },
            subtitle = { Text("p2p-vpn ${BuildConfig.VERSION_NAME}") },
            scrollBehavior = scrollBehavior,
            colors = TopAppBarDefaults.topAppBarColors(
                containerColor = MaterialTheme.colorScheme.surface,
                scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer,
            ),
        )

        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 36.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            item {
                SectionHeading("VPN & System")
                SettingsNavRow(
                    index = 0,
                    count = 4,
                    icon = Icons.Rounded.FolderCopy,
                    title = "Saved profiles",
                    subtitle = when (state.profiles.size) {
                        0 -> "No profiles saved yet"
                        1 -> "1 saved network"
                        else -> "${state.profiles.size} saved networks"
                    },
                    onClick = { onNavigate(SubRoute.Profiles) },
                )
            }

            item {
                SettingsNavRow(
                    index = 1,
                    count = 4,
                    icon = Icons.Rounded.Apps,
                    title = "Split tunneling",
                    subtitle = when (state.excludedApps.size) {
                        0 -> "All apps can reach the mesh subnet"
                        1 -> "1 app bypasses the VPN tunnel"
                        else -> "${state.excludedApps.size} apps bypass the VPN tunnel"
                    },
                    onClick = { onNavigate(SubRoute.SplitTunneling) },
                )
            }

            item {
                SettingsNavRow(
                    index = 2,
                    count = 4,
                    icon = Icons.Rounded.VpnKey,
                    title = "Always-On VPN",
                    subtitle = "Open Android VPN settings to enable Always-On for p2p-vpn",
                    onClick = {
                        runCatching {
                            context.startActivity(Intent(Settings.ACTION_VPN_SETTINGS))
                        }.onFailure {
                            onMessage("Could not open Android VPN settings")
                        }
                    },
                )
            }

            item {
                SettingsNavRow(
                    index = 3,
                    count = 4,
                    icon = Icons.Rounded.DashboardCustomize,
                    title = "Quick Settings tile",
                    subtitle = if (Build.VERSION.SDK_INT >= 33) {
                        "Pin p2p-vpn to Android Quick Settings for 1-tap connect"
                    } else {
                        "Edit Android Quick Settings panel to add the p2p-vpn tile"
                    },
                    onClick = {
                        if (Build.VERSION.SDK_INT >= 33) {
                            val sbm = context.getSystemService(StatusBarManager::class.java)
                            sbm?.requestAddTileService(
                                ComponentName(context, MeshTileService::class.java),
                                context.getString(R.string.app_name),
                                Icon.createWithResource(context, R.drawable.ic_status),
                                ContextCompat.getMainExecutor(context),
                            ) { result ->
                                when (result) {
                                    StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED ->
                                        onMessage("Quick Settings tile added")
                                    StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED ->
                                        onMessage("Quick Settings tile is already added")
                                    else ->
                                        onMessage("Quick Settings tile not added")
                                }
                            }
                        } else {
                            onMessage("Pull down Quick Settings, tap Edit, and drag p2p-vpn into your tiles")
                        }
                    },
                )
            }

            val hasDynamic = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
            val appearanceCount = if (hasDynamic) 3 else 2
            item {
                SectionHeading("Appearance")
                SegmentedItemSurface(index = 0, count = appearanceCount) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Palette,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                            )
                            Text("Brightness", style = MaterialTheme.typography.titleMedium)
                        }
                        ExpressiveSegmentedRow(
                            options = ThemeMode.entries,
                            selected = state.themeMode,
                            label = {
                                when (it) {
                                    ThemeMode.System -> "System"
                                    ThemeMode.Light -> "Light"
                                    ThemeMode.Dark -> "Dark"
                                }
                            },
                            onSelect = onSetThemeMode,
                        )
                    }
                }
            }

            item {
                SegmentedItemSurface(index = 1, count = appearanceCount) {
                    ThemePicker(
                        selected = state.themeStyle,
                        dark = state.themeMode.isDark(),
                        dynamic = hasDynamic && state.dynamicColor,
                        onSelect = onSetThemeStyle,
                    )
                }
            }

            if (hasDynamic) {
                item {
                    val useDefault = state.themeStyle == ThemeStyle.Default
                    val dynamic = useDefault && state.dynamicColor
                    SegmentedItemSurface(index = 2, count = appearanceCount) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .toggleable(
                                    value = dynamic,
                                    enabled = useDefault,
                                    role = Role.Switch,
                                    onValueChange = onSetDynamicColor,
                                )
                                .padding(horizontal = 16.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text("Dynamic color", style = MaterialTheme.typography.titleMedium)
                                Text(
                                    text = if (useDefault) {
                                        "Use your phone's colors instead of the p2p-vpn palette."
                                    } else {
                                        "Choose Default to use your phone's colors."
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            Switch(checked = dynamic, enabled = useDefault, onCheckedChange = null)
                        }
                    }
                }
            }

            item {
                SectionHeading("Device defaults")
                SettingsNavRow(
                    index = 0,
                    count = 1,
                    icon = Icons.Rounded.Computer,
                    title = "Default hostname",
                    subtitle = state.defaultHostname,
                    onClick = { showHostDialog = true },
                )
            }

            item {
                SectionHeading("Updates")
                SegmentedItemSurface(index = 0, count = 2) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 14.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("Check for updates on startup", style = MaterialTheme.typography.titleMedium)
                            Text(
                                text = "Query GitHub Releases when opening the app",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Switch(
                            checked = state.checkUpdates,
                            onCheckedChange = onSetCheckUpdates,
                        )
                    }
                }
            }

            item {
                SegmentedItemSurface(index = 1, count = 2) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 14.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.SystemUpdate,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                        )
                        Column(modifier = Modifier.weight(1f)) {
                            Text("Version ${BuildConfig.VERSION_NAME}", style = MaterialTheme.typography.titleMedium)
                            val subtitle = when {
                                state.updateChecking -> "Checking GitHub Releases..."
                                state.updateInfo?.updateAvailable == true ->
                                    "Update available: v${state.updateInfo.latestVersion}"
                                state.updateInfo != null -> "Up to date"
                                state.updateError != null -> state.updateError
                                else -> "Tap Check to look for new releases"
                            }
                            Text(
                                text = subtitle,
                                style = MaterialTheme.typography.bodySmall,
                                color = if (state.updateError != null) {
                                    MaterialTheme.colorScheme.error
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                            )
                        }
                        val info = state.updateInfo
                        if (info?.updateAvailable == true) {
                            OutlinedButton(
                                onClick = {
                                    context.startActivity(
                                        Intent(Intent.ACTION_VIEW, Uri.parse(info.releaseUrl)),
                                    )
                                },
                            ) {
                                Text("Open")
                            }
                        } else {
                            OutlinedButton(
                                onClick = onCheckForUpdate,
                                enabled = !state.updateChecking,
                            ) {
                                Text(if (state.updateChecking) "..." else "Check")
                            }
                        }
                    }
                }
            }

            item {
                SectionHeading("Privacy & local storage")
                SegmentedItemSurface(index = 0, count = 1) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Lock,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.padding(top = 2.dp),
                        )
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text("Private on-device keys", style = MaterialTheme.typography.titleSmallEmphasized)
                            Text(
                                text = "Profiles and network keys are stored in Android's private no-backup directory. Cloud backup is disabled, invite links are never persisted to disk, and invite screens block screenshots and autofill.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Text(
                                text = "Split-tunnel routing sends only your mesh subnet and optional Minecraft LAN discovery (224.0.2.60/32) through the VPN.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
    }

    if (showHostDialog) {
        var draft by remember(state.defaultHostname) { mutableStateOf(state.defaultHostname) }
        var error by remember { mutableStateOf<String?>(null) }
        AlertDialog(
            onDismissRequest = { showHostDialog = false },
            title = { Text("Default hostname") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = "New profiles start with this hostname. Existing profiles keep their saved hostname.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = draft,
                        onValueChange = {
                            draft = it
                            error = null
                        },
                        label = { Text("Hostname") },
                        isError = error != null,
                        supportingText = error?.let { msg -> { Text(msg) } },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            },
            confirmButton = {
                Button(onClick = {
                    if (onSetDefaultHostname(draft)) {
                        showHostDialog = false
                    } else {
                        error = "Use 1 to 64 letters, digits, dots, underscores, or hyphens."
                    }
                }) {
                    Text("Save")
                }
            },
            dismissButton = {
                TextButton(onClick = { showHostDialog = false }) {
                    Text("Cancel")
                }
            },
        )
    }
}

@Composable
private fun ThemePicker(
    selected: ThemeStyle,
    dark: Boolean,
    dynamic: Boolean,
    onSelect: (ThemeStyle) -> Unit,
) {
    Text(
        text = "Theme",
        style = MaterialTheme.typography.titleMedium,
        modifier = Modifier.padding(start = 16.dp, top = 14.dp, bottom = 4.dp),
    )
    Column(Modifier.selectableGroup().padding(bottom = 6.dp)) {
        ThemeStyle.entries.forEach { style ->
            val colors = style.colorScheme(dark, dynamic)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = 56.dp)
                    .selectable(
                        selected = style == selected,
                        role = Role.RadioButton,
                        onClick = { onSelect(style) },
                    )
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(Modifier.size(36.dp, 28.dp).clip(MaterialTheme.shapes.small)) {
                    Spacer(Modifier.weight(2f).fillMaxHeight().background(colors.primary))
                    Spacer(Modifier.weight(1f).fillMaxHeight().background(colors.primaryContainer))
                    Spacer(Modifier.weight(1f).fillMaxHeight().background(colors.secondary))
                }
                Column(Modifier.weight(1f)) {
                    Text(style.label, style = MaterialTheme.typography.bodyLarge)
                    Text(
                        text = when (style) {
                            ThemeStyle.Default -> if (dynamic) "Your phone's colors" else "p2p-vpn mint and slate"
                            ThemeStyle.Sakura -> "Rose and plum with falling petals"
                            ThemeStyle.Nightwave -> "Indigo and cyan with twinkling stars"
                            ThemeStyle.Evergreen -> "Forest green and mint"
                            ThemeStyle.Business -> "Slate and blue with standard motion"
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                RadioButton(selected = style == selected, onClick = null)
            }
        }
    }
}

@Composable
private fun SettingsNavRow(
    index: Int,
    count: Int,
    icon: ImageVector,
    title: String,
    subtitle: String,
    onClick: () -> Unit,
) {
    SegmentedItemSurface(
        index = index,
        count = count,
        onClick = onClick,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .defaultMinSize(minHeight = 64.dp)
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(22.dp),
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Spacer(Modifier.width(4.dp))
            Icon(
                imageVector = Icons.AutoMirrored.Rounded.ArrowForward,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}
