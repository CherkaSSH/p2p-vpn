package tech.p2pvpn.ui.screens

import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Block
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumFlexibleTopAppBar
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import android.content.ClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import tech.p2pvpn.data.FirewallAction
import tech.p2pvpn.data.FirewallConfig
import tech.p2pvpn.data.FirewallProto
import tech.p2pvpn.data.FirewallRule
import tech.p2pvpn.data.HubTokenPreview
import tech.p2pvpn.data.NetworkCidr
import tech.p2pvpn.data.PipeState
import tech.p2pvpn.data.PipeStatus
import tech.p2pvpn.data.TopologyConfig
import tech.p2pvpn.data.TopologyRole
import tech.p2pvpn.data.VpnPhase
import tech.p2pvpn.ui.AppUiState
import tech.p2pvpn.ui.NetworkSubTab
import tech.p2pvpn.ui.PrimaryTab
import tech.p2pvpn.ui.QrScanMode
import tech.p2pvpn.ui.SubRoute
import tech.p2pvpn.ui.theme.EmptyStatePanel
import tech.p2pvpn.ui.theme.ExpressiveSegmentedRow
import tech.p2pvpn.ui.theme.LocalSemanticColors
import tech.p2pvpn.ui.theme.SectionHeading
import tech.p2pvpn.ui.theme.SegmentedItemSurface
import tech.p2pvpn.ui.theme.TonalBadge
import tech.p2pvpn.ui.theme.formatBytes
import tech.p2pvpn.ui.theme.formatDuration
import tech.p2pvpn.ui.theme.formatRtt
import tech.p2pvpn.ui.theme.shortEndpointId

@Composable
fun NetworkScreen(
    state: AppUiState,
    onSelectSubTab: (NetworkSubTab) -> Unit,
    onUpdateFirewall: (FirewallConfig, String) -> Unit,
    onSetRequireApproval: (Boolean) -> Unit,
    onApprovePeer: (String, String) -> Unit,
    onDenyPeer: (String, String) -> Unit,
    onRevokePeer: (String, String) -> Unit,
    onSaveTopology: (TopologyConfig, Boolean) -> Unit,
    onReconnect: () -> Unit,
    onShareHubToken: () -> Unit,
    onInspectHubToken: (String, (HubTokenPreview) -> Unit, (String) -> Unit) -> Unit,
    onMergeHub: (String, String) -> Unit,
    onAcceptMerge: (String, String) -> Unit,
    onDenyMerge: (String, String) -> Unit,
    onUnmergeHub: (String, String, Boolean) -> Unit,
    onConsumeIncomingHubToken: () -> Unit,
    onNavigate: (SubRoute) -> Unit,
    onSwitchTab: (PrimaryTab) -> Unit,
    modifier: Modifier = Modifier,
) {
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val profile = state.activeOrSelectedProfile
    val cfg = state.selectedConfig

    Column(
        modifier = modifier
            .fillMaxSize()
            .nestedScroll(scrollBehavior.nestedScrollConnection),
    ) {
        MediumFlexibleTopAppBar(
            title = { Text("Network") },
            subtitle = {
                Text(
                    text = profile?.let { "${it.name} · ${it.subnet}" } ?: "Select or create a profile first",
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            scrollBehavior = scrollBehavior,
            colors = TopAppBarDefaults.topAppBarColors(
                containerColor = MaterialTheme.colorScheme.surface,
                scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer,
            ),
        )

        if (profile == null || cfg == null) {
            EmptyStatePanel(
                icon = Icons.Rounded.Security,
                title = "No configured profile",
                body = "Create a network or import an invite to configure firewall rules, peer approvals, and topology.",
                modifier = Modifier.padding(16.dp),
                action = {
                    Button(onClick = { onSwitchTab(PrimaryTab.Status) }) {
                        Text("Go to Status")
                    }
                },
            )
            return
        }

        ExpressiveSegmentedRow(
            options = NetworkSubTab.entries,
            selected = state.networkSubTab,
            label = { it.label },
            onSelect = onSelectSubTab,
            badgeCount = { tab ->
                when (tab) {
                    NetworkSubTab.Access -> state.pendingApprovalCount
                    NetworkSubTab.Topology -> state.pendingMergeCount
                    NetworkSubTab.Firewall -> 0
                }
            },
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        )

        when (state.networkSubTab) {
            NetworkSubTab.Firewall -> FirewallSubScreen(
                state = state,
                firewall = state.vpn.status?.security?.firewall ?: cfg.firewall,
                onUpdate = onUpdateFirewall,
            )
            NetworkSubTab.Access -> AccessSubScreen(
                state = state,
                requireApproval = state.vpn.status?.security?.requireApproval ?: cfg.requireApproval,
                approvedPeers = state.vpn.status?.security?.approvedPeers ?: cfg.approvedPeers,
                deniedPeers = state.vpn.status?.security?.deniedPeers ?: cfg.deniedPeers,
                onSetRequireApproval = onSetRequireApproval,
                onApprovePeer = onApprovePeer,
                onDenyPeer = onDenyPeer,
                onRevokePeer = onRevokePeer,
            )
            NetworkSubTab.Topology -> TopologyAndFederationSubScreen(
                state = state,
                topology = cfg.topology,
                lanDiscovery = cfg.lanDiscovery,
                onSaveTopology = onSaveTopology,
                onReconnect = onReconnect,
                onShareHubToken = onShareHubToken,
                onInspectHubToken = onInspectHubToken,
                onMergeHub = onMergeHub,
                onAcceptMerge = onAcceptMerge,
                onDenyMerge = onDenyMerge,
                onUnmergeHub = onUnmergeHub,
                onConsumeIncomingHubToken = onConsumeIncomingHubToken,
                onScanHubQr = { onNavigate(SubRoute.QrScan(QrScanMode.HubToken)) },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FirewallSubScreen(
    state: AppUiState,
    firewall: FirewallConfig,
    onUpdate: (FirewallConfig, String) -> Unit,
) {
    val semantic = LocalSemanticColors.current
    var editingIndex by remember { mutableStateOf<Int?>(null) }
    var showRuleSheet by remember { mutableStateOf(false) }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 36.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        item {
            SectionHeading("Inbound L3/L4 firewall")
            SegmentedItemSurface(index = 0, count = 3) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Enable inbound firewall", style = MaterialTheme.typography.titleMedium)
                        Text(
                            text = if (state.vpn.phase == VpnPhase.Running) {
                                "Reloads live on the tunnel; outbound replies are allowed automatically."
                            } else {
                                "Filters incoming peer packets by protocol, port, and peer."
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = firewall.enabled,
                        onCheckedChange = { enabled ->
                            onUpdate(
                                firewall.copy(enabled = enabled),
                                if (enabled) "Firewall enabled" else "Firewall disabled",
                            )
                        },
                    )
                }
            }
        }

        item {
            SegmentedItemSurface(index = 1, count = 3) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text("Default policy (unmatched inbound)", style = MaterialTheme.typography.titleSmall)
                    ExpressiveSegmentedRow(
                        options = FirewallAction.entries,
                        selected = firewall.defaultPolicy,
                        label = { if (it == FirewallAction.Deny) "Deny (strict)" else "Allow" },
                        onSelect = { policy ->
                            onUpdate(firewall.copy(defaultPolicy = policy), "Default policy: ${policy.label}")
                        },
                    )
                }
            }
        }

        item {
            SegmentedItemSurface(index = 2, count = 3) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Allow ICMP (ping)", style = MaterialTheme.typography.titleMedium)
                        Text(
                            text = "Permit diagnostic pings without a dedicated rule.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = firewall.allowIcmp,
                        onCheckedChange = { allow ->
                            onUpdate(firewall.copy(allowIcmp = allow), if (allow) "ICMP allowed" else "ICMP blocked")
                        },
                    )
                }
            }
        }

        // Quick rule presets
        item {
            SectionHeading("Quick presets")
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                val presets = listOf(
                    "SSH :22" to FirewallRule(FirewallAction.Allow, FirewallProto.Tcp, 22, 22, null, "SSH"),
                    "HTTP :80" to FirewallRule(FirewallAction.Allow, FirewallProto.Tcp, 80, 80, null, "HTTP"),
                    "HTTPS :443" to FirewallRule(FirewallAction.Allow, FirewallProto.Tcp, 443, 443, null, "HTTPS"),
                    "Minecraft :25565" to FirewallRule(FirewallAction.Allow, FirewallProto.Tcp, 25565, 25565, null, "Minecraft"),
                )
                presets.forEach { (chipLabel, rule) ->
                    AssistChip(
                        onClick = {
                            onUpdate(firewall.copy(rules = firewall.rules + rule), "Added $chipLabel rule")
                        },
                        label = { Text(chipLabel) },
                        leadingIcon = { Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp)) },
                    )
                }
            }
        }

        item {
            SectionHeading(
                title = "Ordered rules (${firewall.rules.size})",
                trailing = {
                    FilledTonalButton(
                        onClick = {
                            editingIndex = null
                            showRuleSheet = true
                        },
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                    ) {
                        Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Add rule")
                    }
                },
            )
        }

        if (firewall.rules.isEmpty()) {
            item {
                EmptyStatePanel(
                    icon = Icons.Rounded.Security,
                    title = "No custom rules",
                    body = "First matching rule wins. Add a rule or tap a preset above.",
                )
            }
        } else {
            itemsIndexed(firewall.rules) { idx, rule ->
                SegmentedItemSurface(index = idx, count = firewall.rules.size) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 16.dp, end = 6.dp, top = 12.dp, bottom = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                TonalBadge(
                                    text = rule.action.label.uppercase(),
                                    containerColor = if (rule.action == FirewallAction.Allow) {
                                        semantic.directContainer
                                    } else {
                                        MaterialTheme.colorScheme.errorContainer
                                    },
                                    contentColor = if (rule.action == FirewallAction.Allow) {
                                        semantic.onDirectContainer
                                    } else {
                                        MaterialTheme.colorScheme.onErrorContainer
                                    },
                                )
                                TonalBadge(
                                    text = "${rule.proto.label} ${rule.portDisplay()}",
                                    monospace = true,
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    contentColor = MaterialTheme.colorScheme.onSurface,
                                )
                            }
                            val sub = buildString {
                                if (rule.comment.isNotBlank()) append(rule.comment)
                                if (!rule.peer.isNullOrBlank()) {
                                    if (isNotEmpty()) append(" · ")
                                    append("from ${rule.peer}")
                                }
                                if (isEmpty()) append("Any peer")
                            }
                            Text(
                                text = sub,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }

                        Row {
                            if (idx > 0) {
                                IconButton(
                                    onClick = {
                                        val next = firewall.rules.toMutableList()
                                        val moved = next.removeAt(idx)
                                        next.add(idx - 1, moved)
                                        onUpdate(firewall.copy(rules = next), "Moved rule up")
                                    },
                                ) {
                                    Icon(Icons.Rounded.ArrowUpward, contentDescription = "Move up", modifier = Modifier.size(18.dp))
                                }
                            }
                            if (idx < firewall.rules.lastIndex) {
                                IconButton(
                                    onClick = {
                                        val next = firewall.rules.toMutableList()
                                        val moved = next.removeAt(idx)
                                        next.add(idx + 1, moved)
                                        onUpdate(firewall.copy(rules = next), "Moved rule down")
                                    },
                                ) {
                                    Icon(Icons.Rounded.ArrowDownward, contentDescription = "Move down", modifier = Modifier.size(18.dp))
                                }
                            }
                            IconButton(
                                onClick = {
                                    editingIndex = idx
                                    showRuleSheet = true
                                },
                            ) {
                                Icon(Icons.Rounded.Edit, contentDescription = "Edit rule", modifier = Modifier.size(18.dp))
                            }
                            IconButton(
                                onClick = {
                                    val next = firewall.rules.toMutableList().apply { removeAt(idx) }
                                    onUpdate(firewall.copy(rules = next), "Removed firewall rule")
                                },
                            ) {
                                Icon(
                                    Icons.Rounded.DeleteOutline,
                                    contentDescription = "Delete rule",
                                    tint = MaterialTheme.colorScheme.error,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    if (showRuleSheet) {
        FirewallRuleEditorSheet(
            initial = editingIndex?.let { firewall.rules.getOrNull(it) },
            onDismiss = { showRuleSheet = false },
            onSave = { rule ->
                val next = firewall.rules.toMutableList()
                val idx = editingIndex
                if (idx != null && idx in next.indices) {
                    next[idx] = rule
                } else {
                    next.add(rule)
                }
                showRuleSheet = false
                onUpdate(firewall.copy(rules = next), if (idx != null) "Updated rule" else "Added rule")
            },
        )
    }
}

@Composable
private fun FirewallRuleEditorSheet(
    initial: FirewallRule?,
    onDismiss: () -> Unit,
    onSave: (FirewallRule) -> Unit,
) {
    val sheetState = rememberBottomSheetState(
        initialValue = SheetValue.Hidden,
        enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded),
    )
    var action by remember { mutableStateOf(initial?.action ?: FirewallAction.Allow) }
    var proto by remember { mutableStateOf(initial?.proto ?: FirewallProto.Tcp) }
    var portsText by remember {
        mutableStateOf(
            when {
                initial == null -> ""
                initial.portStart == 0 -> ""
                initial.portEnd == 0 || initial.portEnd == initial.portStart -> initial.portStart.toString()
                else -> "${initial.portStart}-${initial.portEnd}"
            }
        )
    }
    var peerText by remember { mutableStateOf(initial?.peer.orEmpty()) }
    var commentText by remember { mutableStateOf(initial?.comment.orEmpty()) }
    var portError by remember { mutableStateOf<String?>(null) }

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                text = if (initial == null) "New firewall rule" else "Edit firewall rule",
                style = MaterialTheme.typography.headlineSmallEmphasized,
            )
            ExpressiveSegmentedRow(
                options = FirewallAction.entries,
                selected = action,
                label = { it.label },
                onSelect = { action = it },
            )
            ExpressiveSegmentedRow(
                options = FirewallProto.entries,
                selected = proto,
                label = { it.label },
                onSelect = {
                    proto = it
                    if (it == FirewallProto.Icmp) {
                        portsText = ""
                        portError = null
                    }
                },
            )
            if (proto != FirewallProto.Icmp) {
                OutlinedTextField(
                    value = portsText,
                    onValueChange = {
                        portsText = it
                        portError = null
                    },
                    label = { Text("Destination port or range") },
                    placeholder = { Text("Any (*), 22, or 8000-8100") },
                    isError = portError != null,
                    supportingText = portError?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            OutlinedTextField(
                value = peerText,
                onValueChange = { peerText = it },
                label = { Text("Peer filter (optional)") },
                placeholder = { Text("IPv4 address or endpoint ID prefix") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = commentText,
                onValueChange = { commentText = it.take(64) },
                label = { Text("Label (optional)") },
                placeholder = { Text("SSH, Home Assistant, Minecraft") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                onClick = {
                    val (start, end) = if (proto == FirewallProto.Icmp) {
                        0 to 0
                    } else {
                        try {
                            NetworkCidr.parsePorts(portsText)
                        } catch (e: Exception) {
                            portError = e.message ?: "Use *, a port (22), or a range (8000-8100)."
                            return@Button
                        }
                    }
                    onSave(
                        FirewallRule(
                            action = action,
                            proto = proto,
                            portStart = start,
                            portEnd = end,
                            peer = peerText.trim().ifBlank { null },
                            comment = commentText.trim(),
                        )
                    )
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (initial == null) "Add rule" else "Save rule")
            }
        }
    }
}

@Composable
private fun AccessSubScreen(
    state: AppUiState,
    requireApproval: Boolean,
    approvedPeers: List<String>,
    deniedPeers: List<String>,
    onSetRequireApproval: (Boolean) -> Unit,
    onApprovePeer: (String, String) -> Unit,
    onDenyPeer: (String, String) -> Unit,
    onRevokePeer: (String, String) -> Unit,
) {
    val pending = state.vpn.status?.security?.pendingPeers.orEmpty()
    val semantic = LocalSemanticColors.current
    var manualEndpoint by remember { mutableStateOf("") }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 36.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        item {
            SectionHeading("Connection gate")
            SegmentedItemSurface(index = 0, count = 1) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Require peer approval", style = MaterialTheme.typography.titleMedium)
                        Text(
                            text = "Unknown devices with the network invite wait for your approval. Enabling this auto-approves currently connected peers.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = requireApproval,
                        onCheckedChange = onSetRequireApproval,
                    )
                }
            }
        }

        if (pending.isNotEmpty()) {
            item { SectionHeading("Pending requests (${pending.size})") }
            itemsIndexed(pending, key = { _, p -> "acc-pend:${p.endpointId}" }) { idx, req ->
                val lbl = req.hostname.ifBlank { shortEndpointId(req.endpointId) }
                SegmentedItemSurface(
                    index = idx,
                    count = pending.size,
                    containerColor = semantic.relayContainer.copy(alpha = 0.72f),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(lbl, style = MaterialTheme.typography.titleSmallEmphasized, color = semantic.onRelayContainer)
                            Text(
                                "${req.ip} · ${shortEndpointId(req.endpointId)}",
                                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                color = semantic.onRelayContainer.copy(alpha = 0.8f),
                            )
                        }
                        IconButton(onClick = { onDenyPeer(req.endpointId, lbl) }) {
                            Icon(Icons.Rounded.Close, contentDescription = "Deny", tint = MaterialTheme.colorScheme.error)
                        }
                        FilledTonalButton(onClick = { onApprovePeer(req.endpointId, lbl) }) {
                            Text("Approve")
                        }
                    }
                }
            }
        }

        item {
            SectionHeading("Add endpoint rule")
            SegmentedItemSurface(index = 0, count = 1) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedTextField(
                        value = manualEndpoint,
                        onValueChange = { manualEndpoint = it },
                        label = { Text("Endpoint ID") },
                        placeholder = { Text("Paste 64-character hex endpoint ID") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilledTonalButton(
                            onClick = {
                                val id = manualEndpoint.trim()
                                if (id.isNotEmpty()) {
                                    onApprovePeer(id, shortEndpointId(id))
                                    manualEndpoint = ""
                                }
                            },
                            enabled = manualEndpoint.isNotBlank(),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Approve")
                        }
                        OutlinedButton(
                            onClick = {
                                val id = manualEndpoint.trim()
                                if (id.isNotEmpty()) {
                                    onDenyPeer(id, shortEndpointId(id))
                                    manualEndpoint = ""
                                }
                            },
                            enabled = manualEndpoint.isNotBlank(),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.Block, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Block")
                        }
                    }
                }
            }
        }

        item { SectionHeading("Approved peers (${approvedPeers.size})") }
        if (approvedPeers.isEmpty()) {
            item {
                SegmentedItemSurface(index = 0, count = 1) {
                    Text(
                        text = "No explicitly approved endpoints yet.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            }
        } else {
            itemsIndexed(approvedPeers, key = { _, id -> "app:$id" }) { idx, id ->
                SegmentedItemSurface(index = idx, count = approvedPeers.size) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            Icons.Rounded.VerifiedUser,
                            contentDescription = null,
                            tint = semantic.direct,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(10.dp))
                        Text(
                            text = shortEndpointId(id),
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = { onRevokePeer(id, shortEndpointId(id)) }) {
                            Text("Revoke")
                        }
                    }
                }
            }
        }

        item { SectionHeading("Blocked peers (${deniedPeers.size})") }
        if (deniedPeers.isEmpty()) {
            item {
                SegmentedItemSurface(index = 0, count = 1) {
                    Text(
                        text = "No blocked endpoints.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            }
        } else {
            itemsIndexed(deniedPeers, key = { _, id -> "den:$id" }) { idx, id ->
                SegmentedItemSurface(index = idx, count = deniedPeers.size) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            Icons.Rounded.Block,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.error,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(10.dp))
                        Text(
                            text = shortEndpointId(id),
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = { onRevokePeer(id, shortEndpointId(id)) }) {
                            Text("Unblock")
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TopologyAndFederationSubScreen(
    state: AppUiState,
    topology: TopologyConfig,
    lanDiscovery: Boolean,
    onSaveTopology: (TopologyConfig, Boolean) -> Unit,
    onReconnect: () -> Unit,
    onShareHubToken: () -> Unit,
    onInspectHubToken: (String, (HubTokenPreview) -> Unit, (String) -> Unit) -> Unit,
    onMergeHub: (String, String) -> Unit,
    onAcceptMerge: (String, String) -> Unit,
    onDenyMerge: (String, String) -> Unit,
    onUnmergeHub: (String, String, Boolean) -> Unit,
    onConsumeIncomingHubToken: () -> Unit,
    onScanHubQr: () -> Unit,
) {
    val running = state.vpn.phase == VpnPhase.Running
    val liveRole = state.vpn.status?.topology?.role ?: topology.role
    val federation = state.vpn.status?.federation
    val semantic = LocalSemanticColors.current

    var role by remember(topology) { mutableStateOf(topology.role) }
    var lazyConnect by remember(topology) { mutableStateOf(topology.lazyConnect) }
    var idleText by remember(topology) { mutableStateOf(topology.idleDisconnectSecs.toString()) }
    var forwardSpokes by remember(topology) { mutableStateOf(topology.forwardBetweenSpokes) }
    var lanDisc by remember(lanDiscovery) { mutableStateOf(lanDiscovery) }
    var showMergeSheet by remember { mutableStateOf(false) }

    LaunchedEffect(state.incomingHubToken) {
        if (state.incomingHubToken != null) {
            showMergeSheet = true
        }
    }

    val dirty = role != topology.role ||
        lazyConnect != topology.lazyConnect ||
        idleText != topology.idleDisconnectSecs.toString() ||
        forwardSpokes != topology.forwardBetweenSpokes ||
        lanDisc != lanDiscovery

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 36.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (state.pendingTopologyRestart) {
            item {
                Surface(
                    shape = MaterialTheme.shapes.large,
                    color = semantic.relayContainer,
                    contentColor = semantic.onRelayContainer,
                    modifier = Modifier.padding(bottom = 8.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "Reconnect to apply saved topology settings.",
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = onReconnect) {
                            Text("Reconnect", color = semantic.onRelayContainer, fontWeight = FontWeight.Bold)
                        }
                    }
                }
            }
        }

        item {
            SectionHeading("Node role")
            SegmentedItemSurface(index = 0, count = 3) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    ExpressiveSegmentedRow(
                        options = TopologyRole.entries,
                        selected = role,
                        label = { it.label },
                        onSelect = { role = it },
                    )
                    Text(
                        text = when (role) {
                            TopologyRole.Mesh -> "Every device connects directly to every other peer with automatic relay fallback."
                            TopologyRole.Hub -> "Acts as a central hub for spokes and can federate subnets with other hubs."
                            TopologyRole.Spoke -> "Connects only to configured hub endpoints without learning other spokes' real IPs."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }

        item {
            SegmentedItemSurface(index = 1, count = 3) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("Lazy connect", style = MaterialTheme.typography.titleMedium)
                            Text(
                                text = "Dial peers on demand and close idle tunnels to save battery.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Switch(checked = lazyConnect, onCheckedChange = { lazyConnect = it })
                    }
                    if (lazyConnect) {
                        OutlinedTextField(
                            value = idleText,
                            onValueChange = { idleText = it.filter(Char::isDigit).take(6) },
                            label = { Text("Idle disconnect (seconds, 0 = never)") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    if (role == TopologyRole.Hub) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text("Forward traffic between spokes", style = MaterialTheme.typography.titleMedium)
                                Text(
                                    text = "Route spoke-to-spoke packets through this hub without revealing real IPs.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            Switch(checked = forwardSpokes, onCheckedChange = { forwardSpokes = it })
                        }
                    }
                }
            }
        }

        item {
            SegmentedItemSurface(index = 2, count = 3) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("LAN & Minecraft discovery", style = MaterialTheme.typography.titleMedium)
                        Text(
                            text = "Route 224.0.2.60/32 multicast LAN game announcements across the mesh.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(checked = lanDisc, onCheckedChange = { lanDisc = it })
                }
            }
        }

        if (dirty) {
            item {
                Button(
                    onClick = {
                        val idleSecs = idleText.toLongOrNull() ?: topology.idleDisconnectSecs
                        onSaveTopology(
                            topology.copy(
                                role = role,
                                lazyConnect = lazyConnect,
                                idleDisconnectSecs = idleSecs,
                                forwardBetweenSpokes = forwardSpokes,
                            ),
                            lanDisc,
                        )
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 8.dp),
                ) {
                    Text("Save topology settings")
                }
            }
        }

        if (role == TopologyRole.Spoke && topology.hubs.isNotEmpty()) {
            item { SectionHeading("Configured hubs (${topology.hubs.size})") }
            itemsIndexed(topology.hubs) { idx, hubId ->
                SegmentedItemSurface(index = idx, count = topology.hubs.size) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(Icons.Rounded.Hub, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                        Text(
                            text = shortEndpointId(hubId),
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        )
                    }
                }
            }
        }

        // Hub Federation controls
        if (role == TopologyRole.Hub || liveRole == TopologyRole.Hub) {
            item {
                SectionHeading("Hub federation")
                SegmentedItemSurface(index = 0, count = 1) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text(
                            text = if (running && liveRole == TopologyRole.Hub) {
                                "Link separate non-overlapping subnets with another hub operator."
                            } else {
                                "Connect while in Hub mode to share hub tokens and manage federated pipes."
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            FilledTonalButton(
                                onClick = onShareHubToken,
                                enabled = running && liveRole == TopologyRole.Hub,
                                modifier = Modifier.weight(1f),
                            ) {
                                Icon(Icons.Rounded.QrCode2, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Hub token", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            Button(
                                onClick = { showMergeSheet = true },
                                enabled = running && liveRole == TopologyRole.Hub,
                                modifier = Modifier.weight(1f),
                            ) {
                                Icon(Icons.Rounded.Hub, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Merge hub", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
            }

            val pendingMerges = federation?.pendingMerges.orEmpty()
            if (pendingMerges.isNotEmpty()) {
                item { SectionHeading("Incoming merge requests (${pendingMerges.size})") }
                itemsIndexed(pendingMerges, key = { _, m -> "merge:${m.endpointId}" }) { idx, req ->
                    val lbl = req.networkName.ifBlank { shortEndpointId(req.endpointId) }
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
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    "$lbl · ${req.remoteSubnet}",
                                    style = MaterialTheme.typography.titleSmallEmphasized,
                                    color = MaterialTheme.colorScheme.onTertiaryContainer,
                                )
                                Text(
                                    "${req.hostname} · ${shortEndpointId(req.endpointId)}",
                                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                    color = MaterialTheme.colorScheme.onTertiaryContainer.copy(alpha = 0.8f),
                                )
                            }
                            IconButton(onClick = { onDenyMerge(req.endpointId, lbl) }) {
                                Icon(Icons.Rounded.Close, contentDescription = "Deny", tint = MaterialTheme.colorScheme.error)
                            }
                            Button(onClick = { onAcceptMerge(req.endpointId, lbl) }) {
                                Text("Accept")
                            }
                        }
                    }
                }
            }

            val pipes = federation?.pipes.orEmpty()
            if (pipes.isNotEmpty()) {
                item { SectionHeading("Federated pipes (${pipes.size})") }
                itemsIndexed(pipes, key = { _, p -> "pipe:${p.endpointId}" }) { idx, pipe ->
                    FederationPipeRow(
                        pipe = pipe,
                        index = idx,
                        count = pipes.size,
                        onUnmerge = onUnmergeHub,
                    )
                }
            }
        }
    }

    if (showMergeSheet) {
        MergeHubBottomSheet(
            prefillToken = state.incomingHubToken.orEmpty(),
            onDismiss = {
                showMergeSheet = false
                onConsumeIncomingHubToken()
            },
            onScanQr = {
                showMergeSheet = false
                onScanHubQr()
            },
            onInspect = onInspectHubToken,
            onConfirmMerge = { token, label ->
                showMergeSheet = false
                onConsumeIncomingHubToken()
                onMergeHub(token, label)
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FederationPipeRow(
    pipe: PipeStatus,
    index: Int,
    count: Int,
    onUnmerge: (String, String, Boolean) -> Unit,
) {
    val semantic = LocalSemanticColors.current
    val label = pipe.networkName.ifBlank { shortEndpointId(pipe.endpointId) }
    val draining = pipe.state == PipeState.Draining
    val rtt = formatRtt(pipe.rttMs)

    SegmentedItemSurface(index = index, count = count) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(label, style = MaterialTheme.typography.titleMediumEmphasized)
                    Text(
                        "${pipe.remoteSubnet} · ${pipe.hostname} (${pipe.hubIp})",
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                TonalBadge(
                    text = if (draining) "Draining" else "Merged",
                    containerColor = if (draining) semantic.relayContainer else semantic.directContainer,
                    contentColor = if (draining) semantic.onRelayContainer else semantic.onDirectContainer,
                )
            }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                TonalBadge(
                    text = "${pipe.activeFlows} flows",
                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (rtt != null) {
                    TonalBadge(
                        text = rtt,
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                TonalBadge(
                    text = "TX ${formatBytes(pipe.txBytes)} · RX ${formatBytes(pipe.rxBytes)}",
                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                TonalBadge(
                    text = formatDuration(pipe.connectedSecs),
                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (!draining) {
                    OutlinedButton(
                        onClick = { onUnmerge(pipe.endpointId, label, false) },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text("Graceful unmerge")
                    }
                }
                TextButton(
                    onClick = { onUnmerge(pipe.endpointId, label, true) },
                    modifier = Modifier.weight(1f),
                ) {
                    Text("Force cut", color = MaterialTheme.colorScheme.error)
                }
            }
        }
    }
}

@Composable
private fun MergeHubBottomSheet(
    prefillToken: String,
    onDismiss: () -> Unit,
    onScanQr: () -> Unit,
    onInspect: (String, (HubTokenPreview) -> Unit, (String) -> Unit) -> Unit,
    onConfirmMerge: (String, String) -> Unit,
) {
    val sheetState = rememberBottomSheetState(
        initialValue = SheetValue.Hidden,
        enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded),
    )
    val context = LocalContext.current
    var rawToken by remember { mutableStateOf(prefillToken) }
    var preview by remember { mutableStateOf<HubTokenPreview?>(null) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(prefillToken) {
        if (prefillToken.isNotBlank()) {
            onInspect(
                prefillToken,
                { preview = it; error = null },
                { error = it; preview = null },
            )
        }
    }

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("Merge with another hub", style = MaterialTheme.typography.headlineSmallEmphasized)
            Text(
                text = "Paste or scan a dpvnhub: token from the remote hub operator. Both hubs must consent.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedTextField(
                value = rawToken,
                onValueChange = {
                    rawToken = it
                    preview = null
                    error = null
                },
                label = { Text("Hub token") },
                placeholder = { Text("dpvnhub:…") },
                isError = error != null,
                supportingText = error?.let { msg -> { Text(msg) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(
                    onClick = {
                        val cm = context.getSystemService(ClipboardManager::class.java)
                        val pasted = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
                        if (pasted.isNotBlank()) {
                            rawToken = pasted
                            onInspect(
                                pasted,
                                { preview = it; error = null },
                                { error = it; preview = null },
                            )
                        }
                    },
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.ContentPaste, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Paste")
                }
                OutlinedButton(onClick = onScanQr, modifier = Modifier.weight(1f)) {
                    Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Scan QR")
                }
            }
            if (preview != null) {
                val p = preview!!
                Surface(
                    shape = MaterialTheme.shapes.large,
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(p.networkName.ifBlank { p.hostname }, style = MaterialTheme.typography.titleMediumEmphasized)
                        Text(
                            "${p.subnet} · Hub ${p.hubIp}",
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        )
                        Text(
                            shortEndpointId(p.endpointId),
                            style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                        )
                    }
                }
                Button(
                    onClick = { onConfirmMerge(p.token, p.networkName.ifBlank { p.hostname }) },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text("Request hub merge")
                }
            } else {
                Button(
                    onClick = {
                        onInspect(
                            rawToken,
                            { preview = it; error = null },
                            { error = it; preview = null },
                        )
                    },
                    enabled = rawToken.isNotBlank(),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text("Verify hub token")
                }
            }
        }
    }
}
