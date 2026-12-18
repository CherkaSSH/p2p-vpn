package tech.p2pvpn.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Block
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FloatingActionButtonMenu
import androidx.compose.material3.FloatingActionButtonMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumFlexibleTopAppBar
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ToggleFloatingActionButton
import androidx.compose.material3.ToggleFloatingActionButtonDefaults.animateIcon
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import tech.p2pvpn.data.PeerStatus
import tech.p2pvpn.data.PendingPeerStatus
import tech.p2pvpn.data.ProfileRecord
import tech.p2pvpn.data.VpnPhase
import tech.p2pvpn.ui.AppUiState
import tech.p2pvpn.ui.PeerFilter
import tech.p2pvpn.ui.PrimaryTab
import tech.p2pvpn.ui.QrScanMode
import tech.p2pvpn.ui.SubRoute
import tech.p2pvpn.ui.theme.CopyableAddressPill
import tech.p2pvpn.ui.theme.EmptyStatePanel
import tech.p2pvpn.ui.theme.ExpressiveSegmentedRow
import tech.p2pvpn.ui.theme.LocalSemanticColors
import tech.p2pvpn.ui.theme.SectionHeading
import tech.p2pvpn.ui.theme.SegmentedItemSurface
import tech.p2pvpn.ui.theme.StatusDot
import tech.p2pvpn.ui.theme.TonalBadge
import tech.p2pvpn.ui.theme.copyToClipboard
import tech.p2pvpn.ui.theme.formatBytes
import tech.p2pvpn.ui.theme.formatDuration
import tech.p2pvpn.ui.theme.formatRtt
import tech.p2pvpn.ui.theme.shortEndpointId

@Composable
fun PeersScreen(
    state: AppUiState,
    onSearchChange: (String) -> Unit,
    onFilterChange: (PeerFilter) -> Unit,
    onShareInvite: (ProfileRecord) -> Unit,
    onNavigate: (SubRoute) -> Unit,
    onSwitchTab: (PrimaryTab) -> Unit,
    onApprovePeer: (String, String) -> Unit,
    onDenyPeer: (String, String) -> Unit,
    onRevokePeer: (String, String) -> Unit,
    onRemovePeer: (String, String) -> Unit,
    onCopied: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val liveStatus = state.vpn.status?.takeIf { state.vpn.phase == VpnPhase.Running }
    val status = state.vpn.status
    val running = liveStatus != null
    val profile = state.activeOrSelectedProfile

    var inspectedPeer by remember { mutableStateOf<PeerStatus?>(null) }
    var fabExpanded by rememberSaveable { mutableStateOf(false) }

    BackHandler(fabExpanded) { fabExpanded = false }

    val peers = status?.peers.orEmpty()
    val pendingPeers = status?.security?.pendingPeers.orEmpty()
    val deniedPeers = status?.security?.deniedPeers ?: state.selectedConfig?.deniedPeers.orEmpty()
    val approvedPeers = status?.security?.approvedPeers ?: state.selectedConfig?.approvedPeers.orEmpty()

    val q = state.peerSearch.trim()
    val filteredPeers = remember(peers, state.peerFilter, q) {
        peers.filter { peer ->
            val filterMatch = when (state.peerFilter) {
                PeerFilter.All -> true
                PeerFilter.Online -> peer.isConnected
                PeerFilter.Pending, PeerFilter.Blocked -> false
            }
            val queryMatch = q.isEmpty() ||
                peer.hostname.contains(q, ignoreCase = true) ||
                (peer.ip?.contains(q, ignoreCase = true) == true) ||
                peer.endpointId.contains(q, ignoreCase = true)
            filterMatch && queryMatch
        }.sortedWith(compareByDescending<PeerStatus> { it.isConnected }.thenBy { it.hostname.lowercase() })
    }

    val filteredPending = remember(pendingPeers, q) {
        pendingPeers.filter { p ->
            q.isEmpty() || p.hostname.contains(q, ignoreCase = true) ||
                p.ip.contains(q, ignoreCase = true) || p.endpointId.contains(q, ignoreCase = true)
        }
    }

    val filteredDenied = remember(deniedPeers, q) {
        deniedPeers.filter { id -> q.isEmpty() || id.contains(q, ignoreCase = true) }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .nestedScroll(scrollBehavior.nestedScrollConnection),
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            val subtitleText = when {
                liveStatus != null -> "${liveStatus.connectedPeerCount} online of ${liveStatus.peers.size} known"
                profile != null -> "Connect to ${profile.name} to inspect live peers"
                else -> "No profile configured"
            }
            MediumFlexibleTopAppBar(
                title = { Text("Peers", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                subtitle = { Text(subtitleText, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                scrollBehavior = scrollBehavior,
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = MaterialTheme.colorScheme.surface,
                    scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                ),
            )

            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 96.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (running || deniedPeers.isNotEmpty()) {
                    item {
                        OutlinedTextField(
                            value = state.peerSearch,
                            onValueChange = onSearchChange,
                            modifier = Modifier.fillMaxWidth(),
                            placeholder = { Text("Search hostname, IP, or endpoint ID") },
                            leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
                            trailingIcon = {
                                if (state.peerSearch.isNotEmpty()) {
                                    IconButton(onClick = { onSearchChange("") }) {
                                        Icon(Icons.Rounded.Close, contentDescription = "Clear search")
                                    }
                                }
                            },
                            singleLine = true,
                            shape = RoundedCornerShape(100),
                        )
                    }

                    item {
                        ExpressiveSegmentedRow(
                            options = PeerFilter.entries,
                            selected = state.peerFilter,
                            label = { it.label },
                            onSelect = onFilterChange,
                            badgeCount = { filter ->
                                when (filter) {
                                    PeerFilter.Pending -> pendingPeers.size
                                    PeerFilter.Blocked -> deniedPeers.size
                                    else -> 0
                                }
                            },
                            modifier = Modifier.padding(top = 4.dp),
                        )
                    }
                }

                // Pending approvals shown in All or Pending filter
                if ((state.peerFilter == PeerFilter.All || state.peerFilter == PeerFilter.Pending) && filteredPending.isNotEmpty()) {
                    item { SectionHeading("Waiting for approval (${filteredPending.size})") }
                    itemsIndexed(filteredPending, key = { _, p -> "pending:${p.endpointId}" }) { idx, req ->
                        PendingPeerRow(
                            req = req,
                            index = idx,
                            count = filteredPending.size,
                            onApprove = onApprovePeer,
                            onDeny = onDenyPeer,
                        )
                    }
                }

                // Blocked peers shown in Blocked filter
                if (state.peerFilter == PeerFilter.Blocked) {
                    if (filteredDenied.isEmpty()) {
                        item {
                            EmptyStatePanel(
                                icon = Icons.Rounded.VerifiedUser,
                                title = "No blocked peers",
                                body = "Peers you deny or remove appear here so you can unblock them later.",
                                modifier = Modifier.padding(top = 12.dp),
                            )
                        }
                    } else {
                        item { SectionHeading("Blocked endpoints (${filteredDenied.size})") }
                        itemsIndexed(filteredDenied, key = { _, id -> "denied:$id" }) { idx, id ->
                            BlockedPeerRow(
                                endpointId = id,
                                index = idx,
                                count = filteredDenied.size,
                                onUnblock = { onRevokePeer(id, shortEndpointId(id)) },
                                onCopied = onCopied,
                            )
                        }
                    }
                } else if (state.peerFilter == PeerFilter.Pending && filteredPending.isEmpty()) {
                    item {
                        EmptyStatePanel(
                            icon = Icons.Rounded.Shield,
                            title = "No pending requests",
                            body = "When peer approval is turned on in Network → Access, new devices appear here before joining.",
                            modifier = Modifier.padding(top = 12.dp),
                        )
                    }
                } else if (!running) {
                    item {
                        EmptyStatePanel(
                            icon = Icons.Rounded.Devices,
                            title = if (profile == null) "No network yet" else "Tunnel offline",
                            body = if (profile == null) {
                                "Create a profile or import an invite to start discovering peers."
                            } else {
                                "Connect to ${profile.name} from Status to see live peers, paths, RTT, and traffic counters."
                            },
                            modifier = Modifier.padding(top = 12.dp),
                            action = {
                                Button(onClick = { onSwitchTab(PrimaryTab.Status) }) {
                                    Text("Go to Status")
                                }
                            },
                        )
                    }
                } else if (filteredPeers.isEmpty() && filteredPending.isEmpty()) {
                    item {
                        EmptyStatePanel(
                            icon = Icons.Rounded.Devices,
                            title = if (q.isNotEmpty()) "No matching peers" else "Waiting for peers",
                            body = if (q.isNotEmpty()) {
                                "Try clearing your search or switching the filter above."
                            } else {
                                "Share an invite link or QR code to add another phone, laptop, or server to this mesh."
                            },
                            modifier = Modifier.padding(top = 12.dp),
                            action = if (profile != null && q.isEmpty()) {
                                {
                                    Button(onClick = { onShareInvite(profile) }) {
                                        Icon(Icons.Rounded.QrCode2, contentDescription = null)
                                        Spacer(Modifier.width(8.dp))
                                        Text("Share invite")
                                    }
                                }
                            } else null,
                        )
                    }
                } else if (filteredPeers.isNotEmpty()) {
                    item { SectionHeading("Mesh devices (${filteredPeers.size})") }
                    itemsIndexed(filteredPeers, key = { _, p -> p.endpointId }) { idx, peer ->
                        PeerRowCard(
                            peer = peer,
                            index = idx,
                            count = filteredPeers.size,
                            onInspect = { inspectedPeer = peer },
                            onCopied = onCopied,
                        )
                    }
                }
            }
        }

        // Expressive FloatingActionButtonMenu for instant invite sharing / joining
        if (profile != null && profile.configured) {
            FloatingActionButtonMenu(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(bottom = 8.dp, end = 4.dp),
                expanded = fabExpanded,
                button = {
                    ToggleFloatingActionButton(
                        checked = fabExpanded,
                        onCheckedChange = { fabExpanded = !fabExpanded },
                    ) {
                        val icon by remember {
                            derivedStateOf {
                                if (checkedProgress > 0.5f) Icons.Rounded.Close else Icons.Rounded.Add
                            }
                        }
                        Icon(
                            painter = rememberVectorPainter(icon),
                            contentDescription = if (fabExpanded) "Close invite actions" else "Invite actions",
                            modifier = Modifier.animateIcon({ checkedProgress }),
                        )
                    }
                },
            ) {
                FloatingActionButtonMenuItem(
                    onClick = {
                        fabExpanded = false
                        onShareInvite(profile)
                    },
                    text = { Text("Share invite & QR") },
                    icon = { Icon(Icons.Rounded.QrCode2, contentDescription = null) },
                )
                FloatingActionButtonMenuItem(
                    onClick = {
                        fabExpanded = false
                        onNavigate(SubRoute.JoinInvite)
                    },
                    text = { Text("Join with invite") },
                    icon = { Icon(Icons.Rounded.Link, contentDescription = null) },
                )
                FloatingActionButtonMenuItem(
                    onClick = {
                        fabExpanded = false
                        onNavigate(SubRoute.QrScan(QrScanMode.NetworkInvite))
                    },
                    text = { Text("Scan invite QR") },
                    icon = { Icon(Icons.Rounded.QrCodeScanner, contentDescription = null) },
                )
            }
        }
    }

    // Peer Detail ModalBottomSheet
    inspectedPeer?.let { current ->
        // Keep data live as status updates arrive!
        val livePeer = peers.firstOrNull { it.endpointId == current.endpointId } ?: current
        PeerDetailBottomSheet(
            peer = livePeer,
            isApproved = approvedPeers.contains(livePeer.endpointId),
            isDenied = deniedPeers.contains(livePeer.endpointId),
            onDismiss = { inspectedPeer = null },
            onCopied = onCopied,
            onApprove = {
                val lbl = livePeer.hostname.ifBlank { shortEndpointId(livePeer.endpointId) }
                onApprovePeer(livePeer.endpointId, lbl)
            },
            onDeny = {
                val lbl = livePeer.hostname.ifBlank { shortEndpointId(livePeer.endpointId) }
                onDenyPeer(livePeer.endpointId, lbl)
                inspectedPeer = null
            },
            onRevoke = {
                val lbl = livePeer.hostname.ifBlank { shortEndpointId(livePeer.endpointId) }
                onRevokePeer(livePeer.endpointId, lbl)
            },
            onRemove = {
                val lbl = livePeer.hostname.ifBlank { shortEndpointId(livePeer.endpointId) }
                onRemovePeer(livePeer.endpointId, lbl)
                inspectedPeer = null
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PeerRowCard(
    peer: PeerStatus,
    index: Int,
    count: Int,
    onInspect: () -> Unit,
    onCopied: (String) -> Unit,
) {
    val context = LocalContext.current
    val haptics = LocalHapticFeedback.current
    val semantic = LocalSemanticColors.current
    val label = peer.hostname.ifBlank { "Unnamed device" }
    val rtt = formatRtt(peer.rttMs)

    SegmentedItemSurface(
        index = index,
        count = count,
        onClick = onInspect,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                StatusDot(
                    color = when {
                        !peer.isConnected -> MaterialTheme.colorScheme.outline
                        peer.isRelay -> semantic.relay
                        else -> semantic.direct
                    }
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = label,
                        style = MaterialTheme.typography.titleMediumEmphasized,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = peer.ip ?: shortEndpointId(peer.endpointId),
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontFamily = FontFamily.Monospace,
                            fontFeatureSettings = "tnum",
                        ),
                        color = MaterialTheme.colorScheme.primary,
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
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }

            FlowRow(
                modifier = Modifier.padding(end = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                when {
                    !peer.isConnected -> TonalBadge(
                        text = "Offline",
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    peer.isRelay -> TonalBadge(
                        text = if (rtt != null) "Relay · $rtt" else "Relay",
                        containerColor = semantic.relayContainer,
                        contentColor = semantic.onRelayContainer,
                    )
                    else -> TonalBadge(
                        text = if (rtt != null) "Direct · $rtt" else "Direct",
                        containerColor = semantic.directContainer,
                        contentColor = semantic.onDirectContainer,
                    )
                }
                if (peer.counters.txBytes > 0L || peer.counters.rxBytes > 0L) {
                    TonalBadge(
                        text = "TX ${formatBytes(peer.counters.txBytes)} · RX ${formatBytes(peer.counters.rxBytes)}",
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun PendingPeerRow(
    req: PendingPeerStatus,
    index: Int,
    count: Int,
    onApprove: (String, String) -> Unit,
    onDeny: (String, String) -> Unit,
) {
    val semantic = LocalSemanticColors.current
    val label = req.hostname.ifBlank { shortEndpointId(req.endpointId) }
    SegmentedItemSurface(
        index = index,
        count = count,
        containerColor = semantic.relayContainer.copy(alpha = 0.72f),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = label,
                    style = MaterialTheme.typography.titleMediumEmphasized,
                    color = semantic.onRelayContainer,
                )
                Text(
                    text = "${req.ip} · ${shortEndpointId(req.endpointId)}",
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = semantic.onRelayContainer.copy(alpha = 0.85f),
                )
                req.remoteAddr?.let {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                        color = semantic.onRelayContainer.copy(alpha = 0.75f),
                    )
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button(
                    onClick = { onApprove(req.endpointId, label) },
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Approve")
                }
                OutlinedButton(
                    onClick = { onDeny(req.endpointId, label) },
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.Block, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Deny")
                }
            }
        }
    }
}

@Composable
private fun BlockedPeerRow(
    endpointId: String,
    index: Int,
    count: Int,
    onUnblock: () -> Unit,
    onCopied: (String) -> Unit,
) {
    val context = LocalContext.current
    SegmentedItemSurface(index = index, count = count) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Block,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.error,
                modifier = Modifier.size(20.dp),
            )
            Text(
                text = shortEndpointId(endpointId),
                style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            IconButton(onClick = {
                copyToClipboard(context, "Endpoint ID", endpointId)
                onCopied("Copied endpoint ID")
            }) {
                Icon(Icons.Rounded.ContentCopy, contentDescription = "Copy endpoint ID")
            }
            TextButton(onClick = onUnblock) {
                Text("Unblock")
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PeerDetailBottomSheet(
    peer: PeerStatus,
    isApproved: Boolean,
    isDenied: Boolean,
    onDismiss: () -> Unit,
    onCopied: (String) -> Unit,
    onApprove: () -> Unit,
    onDeny: () -> Unit,
    onRevoke: () -> Unit,
    onRemove: () -> Unit,
) {
    val sheetState = rememberBottomSheetState(
        initialValue = SheetValue.Hidden,
        enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded),
    )
    val semantic = LocalSemanticColors.current
    val label = peer.hostname.ifBlank { "Unnamed device" }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                StatusDot(
                    color = when {
                        !peer.isConnected -> MaterialTheme.colorScheme.outline
                        peer.isRelay -> semantic.relay
                        else -> semantic.direct
                    },
                    size = 12.dp,
                )
                Text(
                    text = label,
                    style = MaterialTheme.typography.headlineSmallEmphasized,
                    modifier = Modifier.weight(1f),
                )
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                peer.ip?.let { ip ->
                    CopyableAddressPill(
                        value = ip,
                        copyLabel = "$label IP",
                        onCopied = onCopied,
                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
                CopyableAddressPill(
                    value = shortEndpointId(peer.endpointId),
                    copyValue = peer.endpointId,
                    copyLabel = "endpoint ID",
                    onCopied = onCopied,
                )
            }

            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    DetailFactRow("State", if (peer.isConnected) "Connected" else "Offline")
                    peer.path?.let { DetailFactRow("Path", it, monospace = true) }
                    formatRtt(peer.rttMs)?.let { DetailFactRow("Latency", it) }
                    peer.connectedSecs?.let { DetailFactRow("Session uptime", formatDuration(it)) }
                    HorizontalDivider(modifier = Modifier.padding(vertical = 4.dp))
                    DetailFactRow("Sent", "${formatBytes(peer.counters.txBytes)} (${peer.counters.txPackets} pkts)")
                    DetailFactRow("Received", "${formatBytes(peer.counters.rxBytes)} (${peer.counters.rxPackets} pkts)")
                    if (peer.counters.firewallDrops > 0L) {
                        DetailFactRow("Firewall drops", peer.counters.firewallDrops.toString())
                    }
                    if (peer.counters.spoofedDrops > 0L) {
                        DetailFactRow("Spoofed drops", peer.counters.spoofedDrops.toString())
                    }
                    if (peer.counters.txDropped + peer.counters.rxDropped > 0L) {
                        DetailFactRow("Dropped packets", (peer.counters.txDropped + peer.counters.rxDropped).toString())
                    }
                }
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (!isApproved) {
                    FilledTonalButton(onClick = onApprove) {
                        Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Approve")
                    }
                }
                if (isApproved || isDenied) {
                    OutlinedButton(onClick = onRevoke) {
                        Text("Clear trust rule")
                    }
                }
                if (!isDenied) {
                    OutlinedButton(onClick = onDeny) {
                        Icon(Icons.Rounded.Block, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Block")
                    }
                }
                TextButton(onClick = onRemove) {
                    Icon(
                        Icons.Rounded.DeleteOutline,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.error,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(4.dp))
                    Text("Remove peer", color = MaterialTheme.colorScheme.error)
                }
            }
        }
    }
}

@Composable
private fun DetailFactRow(
    label: String,
    value: String,
    monospace: Boolean = false,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.Top,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.width(16.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium.copy(
                fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
                fontFeatureSettings = "tnum",
                fontWeight = FontWeight.Medium,
            ),
            color = MaterialTheme.colorScheme.onSurface,
        )
    }
}
