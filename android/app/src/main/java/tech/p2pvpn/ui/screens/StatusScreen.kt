package tech.p2pvpn.ui.screens

import android.content.Intent
import android.net.Uri
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.PowerSettingsNew
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Router
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.SwapHoriz
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import tech.p2pvpn.R
import tech.p2pvpn.data.PeerStatus
import tech.p2pvpn.data.ProfileRecord
import tech.p2pvpn.data.ThemeStyle
import tech.p2pvpn.data.TopologyRole
import tech.p2pvpn.data.VpnPhase
import tech.p2pvpn.ui.AppUiState
import tech.p2pvpn.ui.NetworkSubTab
import tech.p2pvpn.ui.PrimaryTab
import tech.p2pvpn.ui.QrScanMode
import tech.p2pvpn.ui.SubRoute
import tech.p2pvpn.ui.theme.ConnectionEmblem
import tech.p2pvpn.ui.theme.CopyableAddressPill
import tech.p2pvpn.ui.theme.LocalSemanticColors
import tech.p2pvpn.ui.theme.SectionHeading
import tech.p2pvpn.ui.theme.SegmentedItemSurface
import tech.p2pvpn.ui.theme.StatusDot
import tech.p2pvpn.ui.theme.TonalBadge
import tech.p2pvpn.ui.theme.actionButtonShapes
import tech.p2pvpn.ui.theme.copyToClipboard
import tech.p2pvpn.ui.theme.formatBytes
import tech.p2pvpn.ui.theme.formatDuration
import tech.p2pvpn.ui.theme.formatRate
import tech.p2pvpn.ui.theme.formatRtt
import tech.p2pvpn.ui.theme.shortEndpointId

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StatusScreen(
    state: AppUiState,
    isExpandedWidth: Boolean,
    onConnect: () -> Unit,
    onDisconnect: () -> Unit,
    onReconnect: () -> Unit,
    onDismissUpdate: () -> Unit,
    onOpenProfileSwitcher: () -> Unit,
    onNavigate: (SubRoute) -> Unit,
    onSwitchTab: (PrimaryTab) -> Unit,
    onOpenNetworkSubTab: (NetworkSubTab) -> Unit,
    onShareInvite: (ProfileRecord) -> Unit,
    onApprovePeer: (String, String) -> Unit,
    onDenyPeer: (String, String) -> Unit,
    onAcceptMerge: (String, String) -> Unit,
    onDenyMerge: (String, String) -> Unit,
    onCopied: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val profile = state.activeOrSelectedProfile
    val semantic = LocalSemanticColors.current

    Column(modifier = modifier.fillMaxSize()) {
        TopAppBar(
            title = {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(36.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(semantic.logoSurface),
                        contentAlignment = Alignment.Center,
                    ) {
                        Image(
                            painter = painterResource(R.drawable.links),
                            contentDescription = null,
                            modifier = Modifier.size(24.dp),
                        )
                    }
                    Text(
                        text = "p2p-vpn",
                        style = MaterialTheme.typography.titleLargeEmphasized,
                        maxLines = 1,
                    )
                }
            },
            actions = {
                if (profile != null && profile.configured) {
                    IconButton(onClick = { onShareInvite(profile) }) {
                        Icon(
                            imageVector = Icons.Rounded.QrCode2,
                            contentDescription = "Share invite or QR code",
                        )
                    }
                }
                if (state.profiles.isNotEmpty()) {
                    IconButton(onClick = onOpenProfileSwitcher) {
                        Icon(
                            imageVector = Icons.Rounded.SwapHoriz,
                            contentDescription = "Switch profile",
                        )
                    }
                }
            },
            colors = TopAppBarDefaults.topAppBarColors(
                containerColor = MaterialTheme.colorScheme.surface,
            ),
        )

        if (isExpandedWidth) {
            Row(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 24.dp),
                horizontalArrangement = Arrangement.spacedBy(24.dp),
            ) {
                LazyColumn(
                    modifier = Modifier.weight(1.1f),
                    contentPadding = PaddingValues(top = 8.dp, bottom = 32.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    item {
                        ConnectionHeroCard(
                            state = state,
                            profile = profile,
                            onConnect = onConnect,
                            onDisconnect = onDisconnect,
                            onOpenProfileSwitcher = onOpenProfileSwitcher,
                            onShareInvite = onShareInvite,
                            onNavigate = onNavigate,
                            onCopied = onCopied,
                        )
                    }
                    if (state.updateInfo?.updateAvailable == true && !state.updateDismissed) {
                        item {
                            UpdateAvailableBanner(
                                latestVersion = state.updateInfo.latestVersion,
                                releaseUrl = state.updateInfo.releaseUrl,
                                onDismiss = onDismissUpdate,
                            )
                        }
                    }
                    if (state.pendingTopologyRestart) {
                        item { TopologyRestartBanner(onReconnect = onReconnect) }
                    }
                    if (state.pendingApprovalCount > 0 || state.pendingMergeCount > 0) {
                        item {
                            PendingRequestsSection(
                                state = state,
                                onApprovePeer = onApprovePeer,
                                onDenyPeer = onDenyPeer,
                                onAcceptMerge = onAcceptMerge,
                                onDenyMerge = onDenyMerge,
                            )
                        }
                    }
                }
                LazyColumn(
                    modifier = Modifier.weight(0.9f),
                    contentPadding = PaddingValues(top = 8.dp, bottom = 32.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    item {
                        SecondaryStatusColumn(
                            state = state,
                            profile = profile,
                            onOpenProfileSwitcher = onOpenProfileSwitcher,
                            onNavigate = onNavigate,
                            onSwitchTab = onSwitchTab,
                            onOpenNetworkSubTab = onOpenNetworkSubTab,
                            onCopied = onCopied,
                        )
                    }
                }
            }
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 32.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                item {
                    ConnectionHeroCard(
                        state = state,
                        profile = profile,
                        onConnect = onConnect,
                        onDisconnect = onDisconnect,
                        onOpenProfileSwitcher = onOpenProfileSwitcher,
                        onShareInvite = onShareInvite,
                        onNavigate = onNavigate,
                        onCopied = onCopied,
                    )
                }
                if (state.updateInfo?.updateAvailable == true && !state.updateDismissed) {
                    item {
                        UpdateAvailableBanner(
                            latestVersion = state.updateInfo.latestVersion,
                            releaseUrl = state.updateInfo.releaseUrl,
                            onDismiss = onDismissUpdate,
                        )
                    }
                }
                if (state.pendingTopologyRestart) {
                    item { TopologyRestartBanner(onReconnect = onReconnect) }
                }
                if (state.pendingApprovalCount > 0 || state.pendingMergeCount > 0) {
                    item {
                        PendingRequestsSection(
                            state = state,
                            onApprovePeer = onApprovePeer,
                            onDenyPeer = onDenyPeer,
                            onAcceptMerge = onAcceptMerge,
                            onDenyMerge = onDenyMerge,
                        )
                    }
                }
                item {
                    SecondaryStatusColumn(
                        state = state,
                        profile = profile,
                        onOpenProfileSwitcher = onOpenProfileSwitcher,
                        onNavigate = onNavigate,
                        onSwitchTab = onSwitchTab,
                        onOpenNetworkSubTab = onOpenNetworkSubTab,
                        onCopied = onCopied,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ConnectionHeroCard(
    state: AppUiState,
    profile: ProfileRecord?,
    onConnect: () -> Unit,
    onDisconnect: () -> Unit,
    onOpenProfileSwitcher: () -> Unit,
    onShareInvite: (ProfileRecord) -> Unit,
    onNavigate: (SubRoute) -> Unit,
    onCopied: (String) -> Unit,
) {
    val phase = state.vpn.phase
    val status = state.vpn.status
    val running = phase == VpnPhase.Running
    val errorMsg = state.connectionError

    var nowMs by remember(state.vpn.connectedSinceMs) { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(running, state.vpn.connectedSinceMs) {
        while (running && state.vpn.connectedSinceMs != null) {
            nowMs = System.currentTimeMillis()
            delay(1000L)
        }
    }

    val heroContainer by animateColorAsState(
        targetValue = when {
            running -> MaterialTheme.colorScheme.primaryContainer
            phase == VpnPhase.Failed && errorMsg != null -> MaterialTheme.colorScheme.errorContainer
            else -> MaterialTheme.colorScheme.surfaceContainerLow
        },
        animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "heroBg",
    )
    val heroContent by animateColorAsState(
        targetValue = when {
            running -> MaterialTheme.colorScheme.onPrimaryContainer
            phase == VpnPhase.Failed && errorMsg != null -> MaterialTheme.colorScheme.onErrorContainer
            else -> MaterialTheme.colorScheme.onSurface
        },
        animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "heroFg",
    )

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.extraLarge,
        color = heroContainer,
        contentColor = heroContent,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(22.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                ThemedEmblem(phase, state.themeStyle)
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    val phaseTitle = when (phase) {
                        VpnPhase.Running -> status?.networkName?.ifBlank { profile?.name } ?: "Connected"
                        VpnPhase.Starting -> "Connecting…"
                        VpnPhase.Stopping -> "Disconnecting…"
                        VpnPhase.Failed -> if (errorMsg != null) "Connection error" else "Not connected"
                        VpnPhase.Stopped -> profile?.name ?: "No network selected"
                    }
                    Text(
                        text = phaseTitle,
                        style = MaterialTheme.typography.headlineSmallEmphasized,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    )
                    val subtitle = when {
                        running && status != null -> {
                            val peers = status.connectedPeerCount
                            val peerText = if (peers == 1) "1 peer online" else "$peers peers online"
                            val uptime = state.vpn.connectedSinceMs?.let {
                                " · ${formatDuration((nowMs - it) / 1000L)}"
                            }.orEmpty()
                            "$peerText$uptime"
                        }
                        errorMsg != null -> errorMsg
                        profile == null -> "Create a mesh or join with an invite to get started."
                        !profile.configured -> "Missing network key — finish setup before connecting."
                        else -> "Ready · Routes ${profile.subnet}"
                    }
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                        color = heroContent.copy(alpha = 0.82f),
                    )
                }
            }

            // Copyable local Virtual IP + Endpoint ID + Live Relay badge when connected
            if (running && status != null) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    CopyableAddressPill(
                        value = status.localIp,
                        copyLabel = "your VPN IP",
                        onCopied = onCopied,
                        containerColor = MaterialTheme.colorScheme.surface.copy(alpha = 0.85f),
                        contentColor = MaterialTheme.colorScheme.onSurface,
                    )
                    CopyableAddressPill(
                        value = shortEndpointId(status.endpointId),
                        copyValue = status.endpointId,
                        copyLabel = "endpoint ID",
                        onCopied = onCopied,
                        containerColor = MaterialTheme.colorScheme.surface.copy(alpha = 0.65f),
                        contentColor = MaterialTheme.colorScheme.onSurface,
                    )
                }

                // Live Telemetry Strip (tabular numerals, no nested cards!)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(MaterialTheme.shapes.medium)
                        .background(MaterialTheme.colorScheme.surface.copy(alpha = 0.55f))
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    MetricItem(
                        label = "Upload",
                        primary = formatRate(state.vpn.txBytesPerSec),
                        secondary = formatBytes(status.totalTxBytes),
                        icon = Icons.Rounded.ArrowUpward,
                        modifier = Modifier.weight(1f),
                    )
                    MetricItem(
                        label = "Download",
                        primary = formatRate(state.vpn.rxBytesPerSec),
                        secondary = formatBytes(status.totalRxBytes),
                        icon = Icons.Rounded.ArrowDownward,
                        modifier = Modifier.weight(1f),
                    )
                    MetricItem(
                        label = "Relays",
                        primary = "${status.connectedRelayCount}/${status.homeRelays.size}",
                        secondary = status.topology.role.label,
                        icon = Icons.Rounded.Router,
                        modifier = Modifier.weight(0.9f),
                    )
                }
            }

            // Primary Action Area
            when {
                running && profile != null -> {
                    var menuOpen by remember { mutableStateOf(false) }
                    val rotation by animateFloatAsState(
                        targetValue = if (menuOpen) 180f else 0f,
                        animationSpec = MaterialTheme.motionScheme.fastSpatialSpec(),
                        label = "splitChevron",
                    )
                    Box(
                        modifier = Modifier.fillMaxWidth(),
                        contentAlignment = Alignment.Center,
                    ) {
                        SplitButtonLayout(
                            leadingButton = {
                                SplitButtonDefaults.LeadingButton(
                                    onClick = onDisconnect,
                                    modifier = Modifier.heightIn(min = 52.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.PowerSettingsNew,
                                        contentDescription = null,
                                        modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize),
                                    )
                                    Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                                    Text(
                                        text = "Disconnect",
                                        style = MaterialTheme.typography.titleSmallEmphasized,
                                    )
                                }
                            },
                            trailingButton = {
                                SplitButtonDefaults.TrailingButton(
                                    checked = menuOpen,
                                    onCheckedChange = { menuOpen = it },
                                    modifier = Modifier.heightIn(min = 52.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.KeyboardArrowDown,
                                        contentDescription = "More connection actions",
                                        modifier = Modifier
                                            .size(SplitButtonDefaults.TrailingIconSize)
                                            .graphicsLayer { rotationZ = rotation },
                                    )
                                }
                            },
                        )
                        DropdownMenu(
                            expanded = menuOpen,
                            onDismissRequest = { menuOpen = false },
                        ) {
                            DropdownMenuItem(
                                text = { Text("Share invite & QR") },
                                leadingIcon = { Icon(Icons.Rounded.QrCode2, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onShareInvite(profile)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Switch profile") },
                                leadingIcon = { Icon(Icons.Rounded.SwapHoriz, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onOpenProfileSwitcher()
                                },
                            )
                        }
                    }
                }

                phase == VpnPhase.Starting -> {
                    FilledTonalButton(
                        onClick = onDisconnect,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                        shapes = actionButtonShapes(),
                    ) {
                        Icon(Icons.Rounded.Close, contentDescription = null)
                        Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                        Text("Cancel connection")
                    }
                }

                phase == VpnPhase.Stopping -> {
                    FilledTonalButton(
                        onClick = {},
                        enabled = false,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                    ) {
                        Text("Disconnecting…")
                    }
                }

                profile == null -> {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Button(
                            onClick = { onNavigate(SubRoute.JoinInvite) },
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 52.dp),
                            shapes = actionButtonShapes(),
                        ) {
                            Icon(Icons.Rounded.Link, contentDescription = null)
                            Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                            Text("Join with invite")
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            FilledTonalButton(
                                onClick = { onNavigate(SubRoute.QrScan(QrScanMode.NetworkInvite)) },
                                modifier = Modifier
                                    .weight(1f)
                                    .heightIn(min = 48.dp),
                                shapes = actionButtonShapes(),
                            ) {
                                Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Scan QR", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            OutlinedButton(
                                onClick = { onNavigate(SubRoute.ProfileForm()) },
                                modifier = Modifier
                                    .weight(1f)
                                    .heightIn(min = 48.dp),
                                shapes = actionButtonShapes(),
                            ) {
                                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Create", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }

                !profile.configured -> {
                    Button(
                        onClick = {
                            onNavigate(
                                if (profile.imported) SubRoute.JoinInvite
                                else SubRoute.ProfileForm(editing = profile)
                            )
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                        shapes = actionButtonShapes(),
                    ) {
                        Text(if (profile.imported) "Import invite again" else "Finish profile setup")
                    }
                }

                else -> {
                    Button(
                        onClick = onConnect,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 54.dp),
                        shapes = actionButtonShapes(),
                    ) {
                        Icon(Icons.Rounded.PowerSettingsNew, contentDescription = null)
                        Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                        Text(
                            text = "Connect",
                            style = MaterialTheme.typography.titleSmallEmphasized,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ThemedEmblem(phase: VpnPhase, theme: ThemeStyle) {
    if (theme != ThemeStyle.Sakura && theme != ThemeStyle.Nightwave) {
        ConnectionEmblem(phase = phase, size = 60.dp)
        return
    }
    val running = phase == VpnPhase.Running
    val progress by animateFloatAsState(
        targetValue = if (running) 1f else 0f,
        animationSpec = tween(durationMillis = if (running) 750 else 0),
        label = "connectionEffect",
    )
    val petals = theme == ThemeStyle.Sakura
    val colors = MaterialTheme.colorScheme
    ConnectionEmblem(
        phase = phase,
        size = 60.dp,
        modifier = Modifier.drawWithContent {
            drawContent()
            val t = progress
            if (!running || t <= 0f || t >= 1f) return@drawWithContent
            val radius = 6.dp.toPx() * kotlin.math.sin(Math.PI * t).toFloat()
            for (i in 0..5) {
                val angle = (i + 0.5) * Math.PI / 3
                val drift = if (petals) 16.dp.toPx() * (t - 0.5f) else -6.dp.toPx() * t
                val pos = center + Offset(
                    kotlin.math.cos(angle).toFloat() * 35.dp.toPx(),
                    kotlin.math.sin(angle).toFloat() * 35.dp.toPx() + drift,
                )
                val color = if (i % 2 == 0) colors.primary else colors.secondary
                if (petals) {
                    rotate(i * 35f + t * 160f, pivot = pos) {
                        drawOval(color, pos - Offset(radius, radius / 2), Size(radius * 2, radius))
                    }
                } else {
                    val dx = Offset(radius, 0f)
                    val dy = Offset(0f, radius)
                    drawLine(color, pos - dx, pos + dx, radius / 3)
                    drawLine(color, pos - dy, pos + dy, radius / 3)
                }
            }
        },
    )
}

@Composable
private fun MetricItem(
    label: String,
    primary: String,
    secondary: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(13.dp),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        Text(
            text = primary,
            style = MaterialTheme.typography.titleSmall.copy(
                fontWeight = FontWeight.SemiBold,
                fontFeatureSettings = "tnum",
            ),
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = secondary,
            style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun UpdateAvailableBanner(
    latestVersion: String,
    releaseUrl: String,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    SegmentedItemSurface(index = 0, count = 1) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "Update available: v$latestVersion",
                    style = MaterialTheme.typography.titleSmallEmphasized,
                )
                Text(
                    text = "A newer release of p2p-vpn is available on GitHub.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            TextButton(onClick = onDismiss) {
                Text("Dismiss")
            }
            FilledTonalButton(
                onClick = {
                    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(releaseUrl)))
                },
            ) {
                Text("Open")
            }
        }
    }
}

@Composable
private fun TopologyRestartBanner(onReconnect: () -> Unit) {
    val semantic = LocalSemanticColors.current
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        color = semantic.relayContainer,
        contentColor = semantic.onRelayContainer,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(Icons.Rounded.WarningAmber, contentDescription = null)
            Text(
                text = "Topology changes saved. Reconnect to apply them to the live tunnel.",
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = onReconnect) {
                Text("Reconnect", color = semantic.onRelayContainer, fontWeight = FontWeight.Bold)
            }
        }
    }
}

@Composable
private fun PendingRequestsSection(
    state: AppUiState,
    onApprovePeer: (String, String) -> Unit,
    onDenyPeer: (String, String) -> Unit,
    onAcceptMerge: (String, String) -> Unit,
    onDenyMerge: (String, String) -> Unit,
) {
    val semantic = LocalSemanticColors.current
    val pendingPeers = state.vpn.status?.security?.pendingPeers.orEmpty()
    val pendingMerges = state.vpn.status?.federation?.pendingMerges.orEmpty()

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (pendingPeers.isNotEmpty()) {
            SectionHeading("Pending peer approvals (${pendingPeers.size})")
            pendingPeers.forEachIndexed { idx, req ->
                val label = req.hostname.ifBlank { shortEndpointId(req.endpointId) }
                SegmentedItemSurface(
                    index = idx,
                    count = pendingPeers.size,
                    containerColor = semantic.relayContainer.copy(alpha = 0.7f),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = label,
                                style = MaterialTheme.typography.titleSmallEmphasized,
                                color = semantic.onRelayContainer,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = "${req.ip} · ${shortEndpointId(req.endpointId)}",
                                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                color = semantic.onRelayContainer.copy(alpha = 0.8f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        IconButton(onClick = { onDenyPeer(req.endpointId, label) }) {
                            Icon(Icons.Rounded.Close, contentDescription = "Deny $label", tint = MaterialTheme.colorScheme.error)
                        }
                        FilledTonalButton(
                            onClick = { onApprovePeer(req.endpointId, label) },
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                        ) {
                            Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(4.dp))
                            Text("Approve")
                        }
                    }
                }
            }
        }

        if (pendingMerges.isNotEmpty()) {
            SectionHeading("Pending hub merges (${pendingMerges.size})")
            pendingMerges.forEachIndexed { idx, req ->
                val label = req.networkName.ifBlank { shortEndpointId(req.endpointId) }
                SegmentedItemSurface(
                    index = idx,
                    count = pendingMerges.size,
                    containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "$label · ${req.remoteSubnet}",
                                style = MaterialTheme.typography.titleSmallEmphasized,
                                color = MaterialTheme.colorScheme.onTertiaryContainer,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = "${req.hostname} · ${shortEndpointId(req.endpointId)}",
                                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                color = MaterialTheme.colorScheme.onTertiaryContainer.copy(alpha = 0.8f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        IconButton(onClick = { onDenyMerge(req.endpointId, label) }) {
                            Icon(Icons.Rounded.Close, contentDescription = "Deny merge from $label", tint = MaterialTheme.colorScheme.error)
                        }
                        Button(
                            onClick = { onAcceptMerge(req.endpointId, label) },
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                        ) {
                            Text("Accept")
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SecondaryStatusColumn(
    state: AppUiState,
    profile: ProfileRecord?,
    onOpenProfileSwitcher: () -> Unit,
    onNavigate: (SubRoute) -> Unit,
    onSwitchTab: (PrimaryTab) -> Unit,
    onOpenNetworkSubTab: (NetworkSubTab) -> Unit,
    onCopied: (String) -> Unit,
) {
    val cfg = state.selectedConfig
    val status = state.vpn.status
    val semantic = LocalSemanticColors.current

    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (profile == null) {
            SectionHeading("Built for private peer-to-peer meshes")
            val hints = listOf(
                Triple(
                    Icons.Rounded.Lan,
                    "Split-tunnel routing",
                    "Only your private mesh subnet and Minecraft LAN discovery (224.0.2.60/32) enter the tunnel.",
                ),
                Triple(
                    Icons.Rounded.Router,
                    "Direct QUIC with relay fallback",
                    "Devices punch through NAT automatically and fall back to encrypted relays when needed.",
                ),
                Triple(
                    Icons.Rounded.Security,
                    "Private keys stay on device",
                    "No central account or cloud backup. Share a dpvn: invite or scan a QR code to join.",
                ),
            )
            hints.forEachIndexed { idx, (icon, heading, desc) ->
                SegmentedItemSurface(index = idx, count = hints.size) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 14.dp),
                        horizontalArrangement = Arrangement.spacedBy(14.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Icon(
                            imageVector = icon,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier
                                .padding(top = 2.dp)
                                .size(22.dp),
                        )
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(text = heading, style = MaterialTheme.typography.titleSmallEmphasized)
                            Text(
                                text = desc,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
        if (profile != null) {
            SectionHeading(
                title = "Active profile",
                trailing = {
                    TextButton(onClick = onOpenProfileSwitcher) {
                        Text("Switch")
                    }
                },
            )
            SegmentedItemSurface(
                index = 0,
                count = 2,
                onClick = onOpenProfileSwitcher,
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = profile.name,
                                style = MaterialTheme.typography.titleMediumEmphasized,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = "${profile.hostname} · ${profile.subnet}",
                                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Icon(
                            imageVector = Icons.Rounded.SwapHoriz,
                            contentDescription = "Switch profile",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        val role = status?.topology?.role ?: cfg?.topology?.role ?: profile.role
                        TonalBadge(
                            text = role.label,
                            icon = if (role == TopologyRole.Hub) Icons.Rounded.Hub else Icons.Rounded.Lan,
                            containerColor = MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                        val fwOn = status?.security?.firewall?.enabled ?: cfg?.firewall?.enabled ?: profile.firewallEnabled
                        if (fwOn) {
                            TonalBadge(
                                text = "Firewall on",
                                icon = Icons.Rounded.Security,
                                containerColor = semantic.directContainer,
                                contentColor = semantic.onDirectContainer,
                            )
                        }
                        val reqApp = status?.security?.requireApproval ?: cfg?.requireApproval ?: profile.requireApproval
                        if (reqApp) {
                            TonalBadge(
                                text = "Approval required",
                                containerColor = semantic.relayContainer,
                                contentColor = semantic.onRelayContainer,
                            )
                        }
                        if (state.excludedApps.isNotEmpty()) {
                            TonalBadge(
                                text = "${state.excludedApps.size} apps bypassed",
                                containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }

            // Quick shortcuts row segmented directly under Active profile
            SegmentedItemSurface(
                index = 1,
                count = 2,
                onClick = { onNavigate(SubRoute.Profiles) },
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = 52.dp)
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Tune,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(20.dp),
                        )
                        Text(
                            text = "Manage profiles (${state.profiles.size})",
                            style = MaterialTheme.typography.bodyLarge,
                        )
                    }
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.ArrowForward,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
        }

        // Quick Connected Peers Preview (with 1-tap IP copy!)
        val connectedPeers = status?.peers?.filter { it.isConnected }.orEmpty()
        if (connectedPeers.isNotEmpty()) {
            SectionHeading(
                title = "Reachable devices (${connectedPeers.size})",
                trailing = {
                    TextButton(onClick = { onSwitchTab(PrimaryTab.Peers) }) {
                        Text("All peers")
                    }
                },
            )
            val preview = connectedPeers.take(4)
            preview.forEachIndexed { idx, peer ->
                QuickPeerRow(
                    peer = peer,
                    index = idx,
                    count = preview.size,
                    onCopied = onCopied,
                    onOpenPeers = { onSwitchTab(PrimaryTab.Peers) },
                )
            }
        }

        // Remote federated subnets notice when active
        val remoteSubnets = status?.topology?.remoteSubnets.orEmpty()
        if (remoteSubnets.isNotEmpty()) {
            SectionHeading(
                title = "Federated routes",
                trailing = {
                    TextButton(onClick = {
                        onOpenNetworkSubTab(NetworkSubTab.Topology)
                        onSwitchTab(PrimaryTab.Network)
                    }) {
                        Text("Federation")
                    }
                },
            )
            SegmentedItemSurface(index = 0, count = 1) {
                FlowRow(
                    modifier = Modifier.padding(14.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    remoteSubnets.forEach { cidr ->
                        TonalBadge(
                            text = cidr,
                            monospace = true,
                            containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                            contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun QuickPeerRow(
    peer: PeerStatus,
    index: Int,
    count: Int,
    onCopied: (String) -> Unit,
    onOpenPeers: () -> Unit,
) {
    val context = LocalContext.current
    val haptics = LocalHapticFeedback.current
    val semantic = LocalSemanticColors.current
    val label = peer.hostname.ifBlank { shortEndpointId(peer.endpointId) }
    val rtt = formatRtt(peer.rttMs)

    SegmentedItemSurface(
        index = index,
        count = count,
        onClick = onOpenPeers,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            StatusDot(color = if (peer.isRelay) semantic.relay else semantic.direct)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = label,
                    style = MaterialTheme.typography.titleSmallEmphasized,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                val meta = buildString {
                    peer.ip?.let { append(it) }
                    if (peer.isRelay) append(" · Relay") else if (peer.isDirect) append(" · Direct")
                    if (rtt != null) append(" · $rtt")
                }
                Text(
                    text = meta,
                    style = MaterialTheme.typography.bodySmall.copy(
                        fontFamily = FontFamily.Monospace,
                        fontFeatureSettings = "tnum",
                    ),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!peer.ip.isNullOrBlank()) {
                IconButton(
                    onClick = {
                        copyToClipboard(context, "$label IP", peer.ip)
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onCopied("Copied ${peer.ip}")
                    },
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ContentCopy,
                        contentDescription = "Copy ${peer.ip}",
                        tint = MaterialTheme.colorScheme.primary,
                    )
                }
            }
        }
    }
}
