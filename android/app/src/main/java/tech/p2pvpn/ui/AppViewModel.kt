package tech.p2pvpn.ui

import android.app.Application
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import tech.p2pvpn.MeshVpnService
import tech.p2pvpn.R
import tech.p2pvpn.data.FirewallConfig
import tech.p2pvpn.data.HubTokenPreview
import tech.p2pvpn.data.InstalledAppInfo
import tech.p2pvpn.data.InvitePreview
import tech.p2pvpn.data.NetworkCidr
import tech.p2pvpn.data.ProfileConfigSummary
import tech.p2pvpn.data.ProfileRecord
import tech.p2pvpn.data.ProfileRepository
import tech.p2pvpn.data.ThemeMode
import tech.p2pvpn.data.ThemeStyle
import tech.p2pvpn.data.TopologyConfig
import tech.p2pvpn.data.UpdateChecker
import tech.p2pvpn.data.UpdateInfo
import tech.p2pvpn.data.VpnPhase
import tech.p2pvpn.data.VpnSnapshot

enum class PrimaryTab(val label: String) {
    Status("Status"),
    Peers("Peers"),
    Network("Network"),
    Settings("Settings"),
}

enum class NetworkSubTab(val label: String) {
    Firewall("Firewall"),
    Access("Access"),
    Topology("Topology"),
}

enum class PeerFilter(val label: String) {
    All("All"),
    Online("Online"),
    Pending("Pending"),
    Blocked("Blocked"),
}

sealed interface SubRoute {
    data object Profiles : SubRoute
    data object JoinInvite : SubRoute
    data class ProfileForm(
        val editing: ProfileRecord? = null,
        val fromInvite: InvitePreview? = null,
    ) : SubRoute
    data class QrScan(val mode: QrScanMode) : SubRoute
    data object SplitTunneling : SubRoute
}

enum class QrScanMode {
    NetworkInvite,
    HubToken,
}

data class ShareTokenSheetState(
    val title: String,
    val subtitle: String,
    val token: String,
    val isSensitive: Boolean,
)

data class AppUiState(
    val activeTab: PrimaryTab = PrimaryTab.Status,
    val networkSubTab: NetworkSubTab = NetworkSubTab.Firewall,
    val backStack: List<SubRoute> = emptyList(),
    val profiles: List<ProfileRecord> = emptyList(),
    val selectedProfileId: String? = null,
    val selectedConfig: ProfileConfigSummary? = null,
    val vpn: VpnSnapshot = VpnSnapshot(),
    val attemptedProfileId: String? = null,
    val pendingSwitchProfileId: String? = null,
    val themeMode: ThemeMode = ThemeMode.System,
    val themeStyle: ThemeStyle = ThemeStyle.Default,
    val dynamicColor: Boolean = true,
    val defaultHostname: String = "android",
    val excludedApps: Set<String> = emptySet(),
    val installedApps: List<InstalledAppInfo> = emptyList(),
    val loadingApps: Boolean = false,
    val peerSearch: String = "",
    val peerFilter: PeerFilter = PeerFilter.All,
    val showProfileSwitcher: Boolean = false,
    val shareSheet: ShareTokenSheetState? = null,
    val incomingHubToken: String? = null,
    val pendingTopologyRestart: Boolean = false,
    val checkUpdates: Boolean = true,
    val updateInfo: UpdateInfo? = null,
    val updateChecking: Boolean = false,
    val updateError: String? = null,
    val updateDismissed: Boolean = false,
    val isBusy: Boolean = false,
) {
    val activeRoute: SubRoute? get() = backStack.lastOrNull()

    val selectedProfile: ProfileRecord?
        get() = profiles.firstOrNull { it.id == selectedProfileId }

    val activeOrSelectedProfile: ProfileRecord?
        get() = vpn.profileId?.let { id -> profiles.firstOrNull { it.id == id } } ?: selectedProfile

    val isSensitiveScreenActive: Boolean
        get() = activeRoute is SubRoute.JoinInvite ||
            (activeRoute is SubRoute.ProfileForm && (activeRoute as SubRoute.ProfileForm).fromInvite != null) ||
            shareSheet?.isSensitive == true

    val connectionError: String?
        get() = if (selectedProfileId != null && selectedProfileId == attemptedProfileId) vpn.error else null

    val pendingApprovalCount: Int
        get() = vpn.status?.security?.pendingPeers?.size ?: 0

    val pendingMergeCount: Int
        get() = vpn.status?.federation?.pendingMerges?.size ?: 0
}

sealed interface UiEvent {
    data class Snackbar(val message: String, val actionLabel: String? = null) : UiEvent
    data class RequestVpnConsent(val profileId: String) : UiEvent
    data class ShareText(val title: String, val text: String) : UiEvent
}

class AppViewModel(application: Application) : AndroidViewModel(application) {
    private val repo = ProfileRepository(application.applicationContext)
    private var startupUpdateChecked = false

    private val _uiState = MutableStateFlow(AppUiState())
    val uiState: StateFlow<AppUiState> = _uiState.asStateFlow()

    private val _events = MutableSharedFlow<UiEvent>(extraBufferCapacity = 8)
    val events: SharedFlow<UiEvent> = _events.asSharedFlow()

    init {
        refreshAll()
        viewModelScope.launch {
            MeshVpnService.state.collect { snap ->
                val prev = _uiState.value
                val pendingSwitch = prev.pendingSwitchProfileId
                _uiState.update { cur ->
                    cur.copy(
                        vpn = snap,
                        pendingTopologyRestart = if (snap.phase == VpnPhase.Stopped) false else cur.pendingTopologyRestart,
                    )
                }
                if (snap.phase == VpnPhase.Stopped && pendingSwitch != null) {
                    _uiState.update { it.copy(pendingSwitchProfileId = null) }
                    selectAndOptionallyConnect(pendingSwitch, autoConnect = true)
                }
                if (prev.vpn.phase != snap.phase && (snap.phase == VpnPhase.Stopped || snap.phase == VpnPhase.Running)) {
                    refreshSelectedConfig()
                }
            }
        }
    }

    fun refreshAll() {
        viewModelScope.launch {
            val loaded = withContext(Dispatchers.IO) {
                val (profiles, selectedId) = repo.loadProfiles()
                val activeId = MeshVpnService.snapshot().profileId ?: selectedId
                val cfg = activeId?.let { runCatching { repo.readProfileConfig(it) }.getOrNull() }
                LoadedState(
                    profiles = profiles,
                    selectedId = selectedId,
                    config = cfg,
                    theme = repo.getThemeMode(),
                    themeStyle = repo.getThemeStyle(),
                    dynamicColor = repo.isDynamicColor(),
                    checkUpdates = repo.isCheckUpdates(),
                    hostname = repo.getDefaultHostname(),
                    excludedApps = repo.getExcludedApps(),
                )
            }
            _uiState.update { cur ->
                cur.copy(
                    profiles = loaded.profiles,
                    selectedProfileId = loaded.selectedId,
                    selectedConfig = loaded.config,
                    attemptedProfileId = cur.attemptedProfileId ?: loaded.selectedId,
                    themeMode = loaded.theme,
                    themeStyle = loaded.themeStyle,
                    dynamicColor = loaded.dynamicColor,
                    checkUpdates = loaded.checkUpdates,
                    defaultHostname = loaded.hostname,
                    excludedApps = loaded.excludedApps,
                )
            }
            if (!startupUpdateChecked && loaded.checkUpdates) {
                startupUpdateChecked = true
                checkForUpdate()
            }
        }
    }

    fun setCheckUpdates(enabled: Boolean) {
        repo.setCheckUpdates(enabled)
        _uiState.update { it.copy(checkUpdates = enabled) }
    }

    fun dismissUpdateBanner() {
        _uiState.update { it.copy(updateDismissed = true) }
    }

    fun checkForUpdate() {
        if (_uiState.value.updateChecking) return
        _uiState.update { it.copy(updateChecking = true, updateError = null) }
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { UpdateChecker.checkForUpdate() } }
            res.onSuccess { info ->
                _uiState.update {
                    it.copy(
                        updateChecking = false,
                        updateError = null,
                        updateInfo = info,
                        updateDismissed = if (info.updateAvailable) false else it.updateDismissed,
                    )
                }
            }.onFailure { err ->
                _uiState.update {
                    it.copy(
                        updateChecking = false,
                        updateError = err.message ?: "Update check failed",
                    )
                }
            }
        }
    }

    fun refreshSelectedConfig() {
        val targetId = _uiState.value.activeOrSelectedProfile?.id ?: return
        viewModelScope.launch {
            val cfg = withContext(Dispatchers.IO) {
                runCatching { repo.readProfileConfig(targetId) }.getOrNull()
            }
            val (profiles, selectedId) = withContext(Dispatchers.IO) { repo.loadProfiles() }
            _uiState.update { it.copy(profiles = profiles, selectedProfileId = selectedId, selectedConfig = cfg) }
        }
    }

    // --- Navigation ---

    fun selectTab(tab: PrimaryTab) {
        _uiState.update { it.copy(activeTab = tab, backStack = emptyList()) }
    }

    fun selectNetworkSubTab(sub: NetworkSubTab) {
        _uiState.update { it.copy(networkSubTab = sub) }
    }

    fun navigateTo(route: SubRoute) {
        _uiState.update { it.copy(backStack = it.backStack + route, showProfileSwitcher = false) }
        if (route is SubRoute.SplitTunneling && _uiState.value.installedApps.isEmpty()) {
            loadInstalledApps()
        }
    }

    fun popBack(): Boolean {
        val stack = _uiState.value.backStack
        if (stack.isEmpty()) return false
        _uiState.update { it.copy(backStack = stack.dropLast(1)) }
        return true
    }

    fun showProfileSwitcher(show: Boolean) {
        _uiState.update { it.copy(showProfileSwitcher = show) }
    }

    fun dismissShareSheet() {
        _uiState.update { it.copy(shareSheet = null) }
    }

    fun setPeerSearch(query: String) {
        _uiState.update { it.copy(peerSearch = query) }
    }

    fun setPeerFilter(filter: PeerFilter) {
        _uiState.update { it.copy(peerFilter = filter) }
    }

    // --- Incoming deep links & share intents ---

    fun handleIncomingText(raw: String) {
        val inviteToken = NetworkCidr.extractInviteToken(raw)
        if (inviteToken != null) {
            inspectInviteAndReview(inviteToken)
            return
        }
        val hubToken = NetworkCidr.extractHubToken(raw)
        if (hubToken != null) {
            _uiState.update {
                it.copy(
                    activeTab = PrimaryTab.Network,
                    networkSubTab = NetworkSubTab.Topology,
                    backStack = emptyList(),
                    incomingHubToken = hubToken,
                )
            }
            emitMessage("Hub token ready to review")
            return
        }
        emitMessage("No p2p-vpn invite or hub token found in shared text")
    }

    fun consumeIncomingHubToken() {
        _uiState.update { it.copy(incomingHubToken = null) }
    }

    fun inspectInviteAndReview(rawToken: String, onError: ((String) -> Unit)? = null) {
        val extracted = NetworkCidr.extractInviteToken(rawToken) ?: rawToken.trim()
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching { repo.inspectInvite(extracted) }
            }
            result.onSuccess { preview ->
                _uiState.update { cur ->
                    val cleanedStack = cur.backStack.filterNot { it is SubRoute.QrScan || it is SubRoute.JoinInvite }
                    cur.copy(backStack = cleanedStack + SubRoute.ProfileForm(editing = null, fromInvite = preview))
                }
            }.onFailure { err ->
                val msg = err.message ?: "Paste a complete dpvn: or p2pvpn1: invite."
                if (onError != null) onError(msg) else emitMessage(msg)
            }
        }
    }

    fun onQrScanned(mode: QrScanMode, raw: String) {
        when (mode) {
            QrScanMode.NetworkInvite -> inspectInviteAndReview(raw)
            QrScanMode.HubToken -> {
                val extracted = NetworkCidr.extractHubToken(raw)
                popBack()
                if (extracted != null) {
                    _uiState.update {
                        it.copy(
                            activeTab = PrimaryTab.Network,
                            networkSubTab = NetworkSubTab.Topology,
                            incomingHubToken = extracted,
                        )
                    }
                    emitMessage("Hub token scanned")
                } else {
                    emitMessage("QR code did not contain a dpvnhub: token")
                }
            }
        }
    }

    // --- VPN Connect / Disconnect / Switch ---

    fun requestConnect(profileId: String? = null) {
        val targetId = profileId ?: _uiState.value.selectedProfileId ?: return
        val target = _uiState.value.profiles.firstOrNull { it.id == targetId } ?: return
        if (!target.configured) {
            emitMessage("Finish profile setup before connecting")
            navigateTo(if (target.imported) SubRoute.JoinInvite else SubRoute.ProfileForm(editing = target))
            return
        }
        if (MeshVpnService.snapshot().profileId != null) return
        _uiState.update { it.copy(attemptedProfileId = targetId) }
        _events.tryEmit(UiEvent.RequestVpnConsent(targetId))
    }

    fun startVpnApproved(profileId: String) {
        if (MeshVpnService.snapshot().profileId != null) return
        _uiState.update { it.copy(attemptedProfileId = profileId) }
        MeshVpnService.connect(getApplication(), profileId)
    }

    fun disconnect() {
        MeshVpnService.disconnect(getApplication())
    }

    fun reconnectActive() {
        val activeId = _uiState.value.vpn.profileId ?: return
        _uiState.update { it.copy(pendingSwitchProfileId = activeId) }
        MeshVpnService.disconnect(getApplication())
    }

    fun selectProfile(profileId: String, switchImmediatelyIfConnected: Boolean = false) {
        val snap = _uiState.value.vpn
        if (snap.profileId != null && snap.profileId != profileId) {
            if (switchImmediatelyIfConnected) {
                _uiState.update { it.copy(pendingSwitchProfileId = profileId, showProfileSwitcher = false) }
                MeshVpnService.disconnect(getApplication())
                emitMessage("Switching network…")
            } else {
                emitMessage(getApplication<Application>().getString(R.string.disconnect_to_switch))
            }
            return
        }
        selectAndOptionallyConnect(profileId, autoConnect = false)
    }

    private fun selectAndOptionallyConnect(profileId: String, autoConnect: Boolean) {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching {
                    repo.forceSelectProfile(profileId)
                    repo.readProfileConfig(profileId)
                }
            }
            res.onSuccess { cfg ->
                _uiState.update {
                    it.copy(
                        selectedProfileId = profileId,
                        selectedConfig = cfg,
                        showProfileSwitcher = false,
                    )
                }
                if (autoConnect) {
                    requestConnect(profileId)
                }
            }.onFailure { emitMessage(it.message ?: "Could not switch profile") }
        }
    }

    // --- Profile CRUD ---

    fun saveProfile(
        editing: ProfileRecord?,
        name: String,
        subnet: String,
        hostname: String,
        ip: String,
        mtu: Int,
        invite: InvitePreview?,
        lanDiscovery: Boolean? = null,
        onError: (String) -> Unit,
    ) {
        viewModelScope.launch {
            _uiState.update { it.copy(isBusy = true) }
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    repo.saveProfile(editing, name, subnet, hostname, ip, mtu, invite, lanDiscovery)
                }
            }
            _uiState.update { it.copy(isBusy = false) }
            result.onSuccess { saved ->
                refreshAll()
                _uiState.update { cur ->
                    val nextStack = cur.backStack.dropLast(1)
                    cur.copy(backStack = nextStack)
                }
                emitMessage(if (editing == null) "Saved \"${saved.name}\"" else "Updated \"${saved.name}\"")
            }.onFailure { err ->
                onError(err.message ?: "Could not save profile.")
            }
        }
    }

    fun deleteProfile(profile: ProfileRecord) {
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching { repo.deleteProfile(profile) }
            }
            result.onSuccess {
                refreshAll()
                emitMessage("Deleted \"${profile.name}\"")
            }.onFailure { err ->
                emitMessage(err.message ?: getApplication<Application>().getString(R.string.delete_error))
            }
        }
    }

    // --- Invites & Hub Tokens ---

    fun openShareInvite(profile: ProfileRecord) {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { repo.shareableInvite(profile.id) }
            }
            res.onSuccess { token ->
                val isLive = _uiState.value.vpn.profileId == profile.id && _uiState.value.vpn.phase == VpnPhase.Running
                _uiState.update {
                    it.copy(
                        shareSheet = ShareTokenSheetState(
                            title = "Invite to ${profile.name}",
                            subtitle = if (isLive) {
                                "Includes live relay and endpoint hints. Contains the network key — share privately."
                            } else {
                                "Offline invite built from saved config. Contains the network key — share privately."
                            },
                            token = token,
                            isSensitive = true,
                        )
                    )
                }
            }.onFailure { emitMessage(it.message ?: "Could not generate invite") }
        }
    }

    fun openShareHubToken() {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { repo.generateHubToken() }
            }
            res.onSuccess { token ->
                val name = _uiState.value.activeOrSelectedProfile?.name ?: "Hub"
                _uiState.update {
                    it.copy(
                        shareSheet = ShareTokenSheetState(
                            title = "Hub token · $name",
                            subtitle = "Give this dpvnhub: card to another hub operator to request a bidirectional merge.",
                            token = token,
                            isSensitive = false,
                        )
                    )
                }
            }.onFailure { emitMessage(it.message ?: "Connect in hub mode to generate a hub token") }
        }
    }

    fun shareTextSystem(title: String, text: String) {
        _events.tryEmit(UiEvent.ShareText(title, text))
    }

    // --- Peer Access & Security Control Plane ---

    fun approvePeer(endpointId: String, label: String) = mutateProfileAction("Approved $label") { id ->
        repo.approvePeer(id, endpointId)
    }

    fun denyPeer(endpointId: String, label: String) = mutateProfileAction("Blocked $label") { id ->
        repo.denyPeer(id, endpointId)
    }

    fun revokePeer(endpointId: String, label: String) = mutateProfileAction("Cleared access rule for $label") { id ->
        repo.revokePeer(id, endpointId)
    }

    fun removePeer(endpointId: String, label: String) = mutateProfileAction("Removed and blocked $label") { id ->
        repo.removePeer(id, endpointId)
    }

    fun setRequireApproval(require: Boolean) = mutateProfileAction(
        if (require) "Peer approval required" else "Peer approval disabled"
    ) { id ->
        repo.setRequireApproval(id, require)
    }

    fun updateFirewall(firewall: FirewallConfig, successToast: String = "Firewall updated") {
        val profileId = _uiState.value.activeOrSelectedProfile?.id ?: return
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { repo.setFirewall(profileId, firewall) }
            }
            res.onSuccess {
                refreshSelectedConfig()
                emitMessage(successToast)
            }.onFailure { err ->
                emitMessage(err.message ?: "Invalid firewall settings")
            }
        }
    }

    fun updateTopology(topology: TopologyConfig, lanDiscovery: Boolean) {
        val profileId = _uiState.value.activeOrSelectedProfile?.id ?: return
        val runningThis = _uiState.value.vpn.profileId == profileId && _uiState.value.vpn.phase == VpnPhase.Running
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { repo.saveTopology(profileId, topology, lanDiscovery) }
            }
            res.onSuccess { summary ->
                _uiState.update {
                    it.copy(
                        selectedConfig = summary,
                        pendingTopologyRestart = runningThis,
                    )
                }
                refreshSelectedConfig()
                emitMessage(
                    if (runningThis) "Saved topology. Reconnect to apply."
                    else "Topology settings saved"
                )
            }.onFailure { err ->
                emitMessage(err.message ?: "Could not save topology settings")
            }
        }
    }

    // --- Hub Federation ---

    fun inspectHubToken(raw: String, onSuccess: (HubTokenPreview) -> Unit, onError: (String) -> Unit) {
        val token = NetworkCidr.extractHubToken(raw) ?: raw.trim()
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { repo.inspectHubToken(token) } }
            res.onSuccess(onSuccess).onFailure { onError(it.message ?: "Invalid hub token") }
        }
    }

    fun mergeHub(token: String, label: String) {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { repo.mergeHub(token) } }
            res.onSuccess { emitMessage("Requested merge with $label") }
                .onFailure { emitMessage(it.message ?: "Hub merge failed") }
        }
    }

    fun acceptMerge(endpointId: String, label: String) {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { repo.acceptMerge(endpointId) } }
            res.onSuccess { emitMessage("Accepted merge with $label") }
                .onFailure { emitMessage(it.message ?: "Could not accept merge") }
        }
    }

    fun denyMerge(endpointId: String, label: String) {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { repo.denyMerge(endpointId) } }
            res.onSuccess { emitMessage("Denied merge from $label") }
                .onFailure { emitMessage(it.message ?: "Could not deny merge") }
        }
    }

    fun unmergeHub(endpointId: String, label: String, force: Boolean) {
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { repo.unmergeHub(endpointId, force) } }
            res.onSuccess {
                emitMessage(if (force) "Force-cut pipe to $label" else "Draining pipe to $label…")
            }.onFailure { emitMessage(it.message ?: "Could not unmerge hub") }
        }
    }

    // --- Settings & Split Tunneling ---

    fun setThemeMode(mode: ThemeMode) {
        repo.setThemeMode(mode)
        _uiState.update { it.copy(themeMode = mode) }
    }

    fun setThemeStyle(style: ThemeStyle) {
        repo.setThemeStyle(style)
        _uiState.update { it.copy(themeStyle = style) }
    }

    fun setDynamicColor(enabled: Boolean) {
        repo.setDynamicColor(enabled)
        _uiState.update { it.copy(dynamicColor = enabled) }
    }

    fun setDefaultHostname(hostname: String): Boolean {
        val clean = hostname.trim()
        if (!NetworkCidr.validHost(clean)) return false
        repo.setDefaultHostname(clean)
        _uiState.update { it.copy(defaultHostname = clean) }
        emitMessage("Default hostname saved")
        return true
    }

    fun loadInstalledApps() {
        viewModelScope.launch {
            _uiState.update { it.copy(loadingApps = true) }
            val apps = withContext(Dispatchers.IO) {
                val pm = getApplication<Application>().packageManager
                val selfPkg = getApplication<Application>().packageName
                val launcherIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
                val resolved = pm.queryIntentActivities(launcherIntent, PackageManager.MATCH_ALL)
                resolved
                    .mapNotNull { it.activityInfo?.applicationInfo }
                    .distinctBy { it.packageName }
                    .filter { it.packageName != selfPkg }
                    .map { info ->
                        InstalledAppInfo(
                            packageName = info.packageName,
                            label = pm.getApplicationLabel(info).toString(),
                            isSystem = (info.flags and ApplicationInfo.FLAG_SYSTEM) != 0,
                        )
                    }
                    .sortedWith(compareBy<InstalledAppInfo> { it.isSystem }.thenBy { it.label.lowercase() })
            }
            _uiState.update { it.copy(installedApps = apps, loadingApps = false) }
        }
    }

    fun toggleExcludedApp(packageName: String) {
        val next = _uiState.value.excludedApps.toMutableSet().apply {
            if (!add(packageName)) remove(packageName)
        }
        repo.setExcludedApps(next)
        _uiState.update { it.copy(excludedApps = next) }
    }

    fun clearExcludedApps() {
        repo.setExcludedApps(emptySet())
        _uiState.update { it.copy(excludedApps = emptySet()) }
        emitMessage("Cleared all app exclusions")
    }

    fun hasAskedNotifications(): Boolean = repo.hasAskedNotifications()
    fun markAskedNotifications() = repo.markAskedNotifications()

    fun emitMessage(message: String) {
        _events.tryEmit(UiEvent.Snackbar(message))
    }

    private fun mutateProfileAction(successToast: String, block: (String) -> Unit) {
        val profileId = _uiState.value.activeOrSelectedProfile?.id ?: return
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) { runCatching { block(profileId) } }
            res.onSuccess {
                refreshSelectedConfig()
                emitMessage(successToast)
            }.onFailure { err ->
                emitMessage(err.message ?: "Action failed")
            }
        }
    }

    private data class LoadedState(
        val profiles: List<ProfileRecord>,
        val selectedId: String?,
        val config: ProfileConfigSummary?,
        val theme: ThemeMode,
        val themeStyle: ThemeStyle,
        val dynamicColor: Boolean,
        val checkUpdates: Boolean,
        val hostname: String,
        val excludedApps: Set<String>,
    )
}
