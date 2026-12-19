package tech.p2pvpn.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuOpen
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Hub
import androidx.compose.material.icons.outlined.Security
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.WideNavigationRail
import androidx.compose.material3.WideNavigationRailItem
import androidx.compose.material3.WideNavigationRailValue
import androidx.compose.material3.rememberWideNavigationRailState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import tech.p2pvpn.data.VpnPhase
import tech.p2pvpn.ui.screens.JoinInviteScreen
import tech.p2pvpn.ui.screens.NetworkScreen
import tech.p2pvpn.ui.screens.PeersScreen
import tech.p2pvpn.ui.screens.ProfileFormScreen
import tech.p2pvpn.ui.screens.ProfileSwitcherBottomSheet
import tech.p2pvpn.ui.screens.ProfilesManagerScreen
import tech.p2pvpn.ui.screens.SettingsScreen
import tech.p2pvpn.ui.screens.ShareTokenBottomSheet
import tech.p2pvpn.ui.screens.SplitTunnelingScreen
import tech.p2pvpn.ui.screens.StatusScreen

@Composable
fun P2pVpnApp(
    viewModel: AppViewModel,
    onSetSecureWindow: (Boolean) -> Unit,
    onRequestVpnConsent: (String) -> Unit,
    onShareText: (String, String) -> Unit,
) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    val snackbarHostState = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()

    LaunchedEffect(state.isSensitiveScreenActive) {
        onSetSecureWindow(state.isSensitiveScreenActive)
    }

    LaunchedEffect(Unit) {
        viewModel.events.collect { event ->
            when (event) {
                is UiEvent.Snackbar -> {
                    snackbarHostState.currentSnackbarData?.dismiss()
                    snackbarHostState.showSnackbar(event.message)
                }
                is UiEvent.RequestVpnConsent -> onRequestVpnConsent(event.profileId)
                is UiEvent.ShareText -> onShareText(event.title, event.text)
            }
        }
    }

    // Predictive Back across sub-routes and primary tabs
    BackHandler(enabled = state.backStack.isNotEmpty() || state.activeTab != PrimaryTab.Status) {
        if (!viewModel.popBack()) {
            viewModel.selectTab(PrimaryTab.Status)
        }
    }

    BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
        val useRail = maxWidth >= 600.dp
        val isExpandedWidth = maxWidth >= 840.dp
        val activeRoute = state.activeRoute

        if (activeRoute != null) {
            Box(modifier = Modifier.fillMaxSize()) {
                when (activeRoute) {
                    SubRoute.Profiles -> ProfilesManagerScreen(
                        state = state,
                        onBack = { viewModel.popBack() },
                        onSelect = { profile, switchIfConnected ->
                            viewModel.selectProfile(profile.id, switchIfConnected)
                        },
                        onEdit = { profile -> viewModel.navigateTo(SubRoute.ProfileForm(editing = profile)) },
                        onDelete = viewModel::deleteProfile,
                        onShareInvite = viewModel::openShareInvite,
                        onNavigate = viewModel::navigateTo,
                    )

                    SubRoute.JoinInvite -> JoinInviteScreen(
                        onBack = { viewModel.popBack() },
                        onInspect = { raw, onErr -> viewModel.inspectInviteAndReview(raw, onErr) },
                        onScanQr = { viewModel.navigateTo(SubRoute.QrScan(QrScanMode.NetworkInvite)) },
                    )

                    is SubRoute.ProfileForm -> ProfileFormScreen(
                        editing = activeRoute.editing,
                        fromInvite = activeRoute.fromInvite,
                        existingProfiles = state.profiles,
                        defaultHostname = state.defaultHostname,
                        initialLanDiscovery = state.selectedConfig?.lanDiscovery ?: true,
                        isBusy = state.isBusy,
                        onBack = { viewModel.popBack() },
                        onSave = { editing, name, subnet, host, ip, mtu, invite, lan, onErr ->
                            viewModel.saveProfile(editing, name, subnet, host, ip, mtu, invite, lan, onErr)
                        },
                    )

                    is SubRoute.QrScan -> QrScannerScreen(
                        title = if (activeRoute.mode == QrScanMode.NetworkInvite) "Scan invite QR" else "Scan hub token QR",
                        subtitle = if (activeRoute.mode == QrScanMode.NetworkInvite) {
                            "Point your camera at a p2p-vpn invite QR code."
                        } else {
                            "Point your camera at a dpvnhub: QR code."
                        },
                        onResult = { decoded -> viewModel.onQrScanned(activeRoute.mode, decoded) },
                        onBack = { viewModel.popBack() },
                    )

                    SubRoute.SplitTunneling -> SplitTunnelingScreen(
                        apps = state.installedApps,
                        excluded = state.excludedApps,
                        loading = state.loadingApps,
                        isVpnRunning = state.vpn.phase == VpnPhase.Running,
                        onToggleApp = viewModel::toggleExcludedApp,
                        onClearAll = viewModel::clearExcludedApps,
                        onBack = { viewModel.popBack() },
                    )
                }
                SnackbarHost(
                    hostState = snackbarHostState,
                    modifier = Modifier.padding(16.dp),
                )
            }
        } else {
            val railState = rememberWideNavigationRailState(
                initialValue = if (isExpandedWidth) WideNavigationRailValue.Expanded else WideNavigationRailValue.Collapsed,
            )

            Row(modifier = Modifier.fillMaxSize()) {
                if (useRail) {
                    WideNavigationRail(
                        state = railState,
                        header = {
                            IconButton(
                                onClick = {
                                    scope.launch {
                                        if (railState.targetValue == WideNavigationRailValue.Expanded) {
                                            railState.collapse()
                                        } else {
                                            railState.expand()
                                        }
                                    }
                                },
                                modifier = Modifier.padding(start = 12.dp),
                            ) {
                                Icon(
                                    imageVector = if (railState.targetValue == WideNavigationRailValue.Expanded) {
                                        Icons.AutoMirrored.Rounded.MenuOpen
                                    } else {
                                        Icons.Rounded.Menu
                                    },
                                    contentDescription = "Toggle navigation rail",
                                )
                            }
                        },
                    ) {
                        PrimaryTab.entries.forEach { tab ->
                            val selected = state.activeTab == tab
                            val badge = tabBadgeCount(tab, state)
                            WideNavigationRailItem(
                                railExpanded = railState.targetValue == WideNavigationRailValue.Expanded,
                                selected = selected,
                                onClick = { viewModel.selectTab(tab) },
                                icon = { TabIconWithBadge(tab, selected, badge) },
                                label = { Text(tab.label) },
                            )
                        }
                    }
                }

                Scaffold(
                    modifier = Modifier.weight(1f),
                    contentWindowInsets = WindowInsets(0, 0, 0, 0),
                    snackbarHost = { SnackbarHost(snackbarHostState) },
                    bottomBar = {
                        if (!useRail) {
                            NavigationBar {
                                PrimaryTab.entries.forEach { tab ->
                                    val selected = state.activeTab == tab
                                    val badge = tabBadgeCount(tab, state)
                                    NavigationBarItem(
                                        selected = selected,
                                        onClick = { viewModel.selectTab(tab) },
                                        icon = { TabIconWithBadge(tab, selected, badge) },
                                        label = { Text(tab.label) },
                                    )
                                }
                            }
                        }
                    },
                ) { innerPadding ->
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(innerPadding),
                    ) {
                        when (state.activeTab) {
                            PrimaryTab.Status -> StatusScreen(
                                state = state,
                                isExpandedWidth = isExpandedWidth,
                                onConnect = { viewModel.requestConnect() },
                                onDisconnect = viewModel::disconnect,
                                onReconnect = viewModel::reconnectActive,
                                onDismissUpdate = viewModel::dismissUpdateBanner,
                                onOpenProfileSwitcher = { viewModel.showProfileSwitcher(true) },
                                onNavigate = viewModel::navigateTo,
                                onSwitchTab = viewModel::selectTab,
                                onOpenNetworkSubTab = viewModel::selectNetworkSubTab,
                                onShareInvite = viewModel::openShareInvite,
                                onApprovePeer = viewModel::approvePeer,
                                onDenyPeer = viewModel::denyPeer,
                                onAcceptMerge = viewModel::acceptMerge,
                                onDenyMerge = viewModel::denyMerge,
                                onCopied = viewModel::emitMessage,
                            )

                            PrimaryTab.Peers -> PeersScreen(
                                state = state,
                                onSearchChange = viewModel::setPeerSearch,
                                onFilterChange = viewModel::setPeerFilter,
                                onShareInvite = viewModel::openShareInvite,
                                onNavigate = viewModel::navigateTo,
                                onSwitchTab = viewModel::selectTab,
                                onApprovePeer = viewModel::approvePeer,
                                onDenyPeer = viewModel::denyPeer,
                                onRevokePeer = viewModel::revokePeer,
                                onRemovePeer = viewModel::removePeer,
                                onCopied = viewModel::emitMessage,
                            )

                            PrimaryTab.Network -> NetworkScreen(
                                state = state,
                                onSelectSubTab = viewModel::selectNetworkSubTab,
                                onUpdateFirewall = viewModel::updateFirewall,
                                onSetRequireApproval = viewModel::setRequireApproval,
                                onApprovePeer = viewModel::approvePeer,
                                onDenyPeer = viewModel::denyPeer,
                                onRevokePeer = viewModel::revokePeer,
                                onSaveTopology = viewModel::updateTopology,
                                onReconnect = viewModel::reconnectActive,
                                onShareHubToken = viewModel::openShareHubToken,
                                onInspectHubToken = viewModel::inspectHubToken,
                                onMergeHub = viewModel::mergeHub,
                                onAcceptMerge = viewModel::acceptMerge,
                                onDenyMerge = viewModel::denyMerge,
                                onUnmergeHub = viewModel::unmergeHub,
                                onConsumeIncomingHubToken = viewModel::consumeIncomingHubToken,
                                onNavigate = viewModel::navigateTo,
                                onSwitchTab = viewModel::selectTab,
                            )

                            PrimaryTab.Settings -> SettingsScreen(
                                state = state,
                                onSetThemeMode = viewModel::setThemeMode,
                                onSetThemeStyle = viewModel::setThemeStyle,
                                onSetDynamicColor = viewModel::setDynamicColor,
                                onSetCheckUpdates = viewModel::setCheckUpdates,
                                onCheckForUpdate = viewModel::checkForUpdate,
                                onSetDefaultHostname = viewModel::setDefaultHostname,
                                onNavigate = viewModel::navigateTo,
                                onMessage = viewModel::emitMessage,
                            )
                        }
                    }
                }
            }
        }
    }

    if (state.showProfileSwitcher) {
        ProfileSwitcherBottomSheet(
            state = state,
            onDismiss = { viewModel.showProfileSwitcher(false) },
            onSelect = { profile, switchIfConnected ->
                viewModel.selectProfile(profile.id, switchIfConnected)
            },
            onShareInvite = viewModel::openShareInvite,
            onNavigate = viewModel::navigateTo,
        )
    }

    state.shareSheet?.let { sheet ->
        ShareTokenBottomSheet(
            sheet = sheet,
            onDismiss = viewModel::dismissShareSheet,
            onSystemShare = viewModel::shareTextSystem,
            onCopied = viewModel::emitMessage,
        )
    }
}

private fun tabBadgeCount(tab: PrimaryTab, state: AppUiState): Int = when (tab) {
    PrimaryTab.Peers -> state.pendingApprovalCount.takeIf { it > 0 }
        ?: (state.vpn.status?.connectedPeerCount ?: 0)
    PrimaryTab.Network -> state.pendingApprovalCount + state.pendingMergeCount
    else -> 0
}

@Composable
private fun TabIconWithBadge(
    tab: PrimaryTab,
    selected: Boolean,
    badgeCount: Int,
) {
    val icon = when (tab) {
        PrimaryTab.Status -> if (selected) Icons.Rounded.Security else Icons.Outlined.Security
        PrimaryTab.Peers -> if (selected) Icons.Rounded.Devices else Icons.Outlined.Devices
        PrimaryTab.Network -> if (selected) Icons.Rounded.Hub else Icons.Outlined.Hub
        PrimaryTab.Settings -> if (selected) Icons.Rounded.Settings else Icons.Outlined.Settings
    }
    if (badgeCount > 0) {
        BadgedBox(
            badge = {
                Badge {
                    Text(if (badgeCount > 99) "99+" else badgeCount.toString())
                }
            },
        ) {
            Icon(imageVector = icon, contentDescription = tab.label)
        }
    } else {
        Icon(imageVector = icon, contentDescription = tab.label)
    }
}
