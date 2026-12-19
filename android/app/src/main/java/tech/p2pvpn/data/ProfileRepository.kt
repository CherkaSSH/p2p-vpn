package tech.p2pvpn.data

import android.content.Context
import android.content.SharedPreferences
import tech.p2pvpn.MeshEngine
import tech.p2pvpn.MeshVpnService
import tech.p2pvpn.R
import java.io.File
import java.io.IOException
import java.nio.file.FileVisitResult
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.SimpleFileVisitor
import java.nio.file.attribute.BasicFileAttributes
import java.util.UUID

/**
 * Backward-compatible profile & settings store using the existing "p2pvpn" SharedPreferences
 * and noBackupFilesDir/<uuid>/config.toml engine directories.
 */
class ProfileRepository(private val appContext: Context) {
    private val prefs: SharedPreferences =
        appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun loadProfiles(): Pair<List<ProfileRecord>, String?> {
        val ids = prefs.getStringSet(KEY_PROFILES, emptySet()).orEmpty()
        val list = ids.map { id ->
            val dir = File(appContext.noBackupFilesDir, id)
            val configured = File(dir, "config.toml").isFile
            val hubFlag = prefs.getBoolean("$id.hub", false)
            var role = if (hubFlag) TopologyRole.Spoke else TopologyRole.Mesh
            var fwEnabled = false
            var reqApproval = false
            if (configured) {
                runCatching {
                    val summary = ProfileConfigSummary.fromJson(MeshEngine.config(MeshEngine.directory(appContext, id)))
                    role = summary.topology.role
                    fwEnabled = summary.firewall.enabled
                    reqApproval = summary.requireApproval
                }
            }
            ProfileRecord(
                id = id,
                name = prefs.getString("$id.name", "").orEmpty(),
                subnet = prefs.getString("$id.subnet", "").orEmpty(),
                hostname = prefs.getString("$id.host", "").orEmpty(),
                ip = prefs.getString("$id.ip", "").orEmpty(),
                mtu = prefs.getInt("$id.mtu", 1280),
                bootstrapCount = prefs.getInt("$id.peers", -1),
                hub = hubFlag,
                configured = configured,
                role = role,
                firewallEnabled = fwEnabled,
                requireApproval = reqApproval,
            )
        }.sortedBy { it.name.lowercase() }

        var selectedId = prefs.getString(KEY_SELECTED, null)
        if (selectedId != null && list.none { it.id == selectedId }) {
            selectedId = list.firstOrNull()?.id
            prefs.edit().putString(KEY_SELECTED, selectedId).apply()
        }
        return list to selectedId
    }

    fun readProfileConfig(id: String): ProfileConfigSummary? {
        val dir = MeshEngine.directory(appContext, id)
        if (!File(dir, "config.toml").isFile) return null
        return ProfileConfigSummary.fromJson(MeshEngine.config(dir))
    }

    fun inspectInvite(token: String): InvitePreview {
        val clean = token.trim()
        if (clean.isEmpty() || clean.length > NetworkCidr.MAX_INVITE_LENGTH) {
            throw IllegalArgumentException("Paste a complete dpvn: or p2pvpn1: invite.")
        }
        val info = MeshEngine.inspect(clean)
        return InvitePreview(
            name = info.optString("name", "").trim(),
            subnet = info.optString("subnet", ""),
            bootstrapCount = info.optInt("peers", 0),
            hub = info.optBoolean("hub", false),
            token = clean,
        )
    }

    fun inspectHubToken(token: String): HubTokenPreview {
        val clean = token.trim()
        if (clean.isEmpty() || clean.length > NetworkCidr.MAX_HUB_TOKEN_LENGTH) {
            throw IllegalArgumentException("Paste a complete dpvnhub: hub token.")
        }
        val info = MeshEngine.inspectHubToken(clean)
        return HubTokenPreview(
            endpointId = info.optString("endpoint_id", ""),
            networkName = info.optString("network_name", ""),
            hostname = info.optString("hostname", ""),
            hubIp = info.optString("hub_ip", ""),
            subnet = info.optString("subnet", ""),
            token = clean,
        )
    }

    fun selectProfile(id: String) {
        if (MeshVpnService.snapshot().profileId != null) {
            throw IllegalArgumentException(appContext.getString(R.string.disconnect_to_switch))
        }
        prefs.edit().putString(KEY_SELECTED, id).apply()
    }

    fun forceSelectProfile(id: String) {
        prefs.edit().putString(KEY_SELECTED, id).apply()
    }

    fun saveProfile(
        editing: ProfileRecord?,
        name: String,
        subnet: String,
        hostname: String,
        ip: String,
        mtu: Int,
        invite: InvitePreview?,
        lanDiscovery: Boolean? = null,
        topology: TopologyConfig? = null,
    ): ProfileRecord {
        if (editing != null) {
            if (editing.id == MeshVpnService.snapshot().profileId) {
                throw IllegalArgumentException(appContext.getString(R.string.disconnect_first))
            }
            if (editing.imported && !editing.configured && invite == null) {
                throw IllegalArgumentException(appContext.getString(R.string.reimport_body))
            }
        }
        val id = editing?.id ?: UUID.randomUUID().toString()
        val config = MeshEngine.save(
            dir = MeshEngine.directory(appContext, id),
            name = name,
            subnet = subnet,
            hostname = hostname,
            ip = ip,
            mtu = mtu,
            token = invite?.token,
            lanDiscovery = lanDiscovery,
            topology = topology,
        )
        val summary = ProfileConfigSummary.fromJson(config)
        val peers = invite?.bootstrapCount ?: editing?.bootstrapCount ?: -1
        val hub = invite?.hub ?: editing?.hub ?: false
        val saved = ProfileRecord(
            id = id,
            name = summary.name,
            subnet = summary.subnet,
            hostname = summary.hostname,
            ip = summary.ip,
            mtu = summary.mtu,
            bootstrapCount = peers,
            hub = hub,
            configured = true,
            role = summary.topology.role,
            firewallEnabled = summary.firewall.enabled,
            requireApproval = summary.requireApproval,
        )

        val currentIds = prefs.getStringSet(KEY_PROFILES, emptySet()).orEmpty().toMutableSet()
        currentIds.add(id)
        val currentSelected = prefs.getString(KEY_SELECTED, null)
        val nextSelected = when {
            editing != null && currentSelected == editing.id -> id
            editing == null && MeshVpnService.snapshot().profileId == null -> id
            currentSelected == null -> id
            else -> currentSelected
        }
        prefs.edit()
            .putStringSet(KEY_PROFILES, currentIds)
            .putString(KEY_SELECTED, nextSelected)
            .putString("$id.name", saved.name)
            .putString("$id.subnet", saved.subnet)
            .putString("$id.host", saved.hostname)
            .putString("$id.ip", saved.ip)
            .putInt("$id.mtu", saved.mtu)
            .putInt("$id.peers", peers)
            .putBoolean("$id.hub", hub)
            .apply()
        return saved
    }

    fun deleteProfile(profile: ProfileRecord) {
        if (profile.id == MeshVpnService.snapshot().profileId) {
            throw IllegalArgumentException(appContext.getString(R.string.disconnect_first))
        }
        val dir = MeshEngine.directory(appContext, profile.id)
        if (dir.exists()) {
            Files.walkFileTree(dir.toPath(), object : SimpleFileVisitor<Path>() {
                override fun visitFile(file: Path, attrs: BasicFileAttributes): FileVisitResult {
                    Files.delete(file)
                    return FileVisitResult.CONTINUE
                }

                override fun postVisitDirectory(d: Path, exc: IOException?): FileVisitResult {
                    if (exc != null) throw exc
                    Files.delete(d)
                    return FileVisitResult.CONTINUE
                }
            })
        }
        val currentIds = prefs.getStringSet(KEY_PROFILES, emptySet()).orEmpty().toMutableSet()
        currentIds.remove(profile.id)
        val currentSelected = prefs.getString(KEY_SELECTED, null)
        val nextSelected = if (currentSelected == profile.id) currentIds.firstOrNull() else currentSelected
        prefs.edit()
            .putStringSet(KEY_PROFILES, currentIds)
            .putString(KEY_SELECTED, nextSelected)
            .remove("${profile.id}.name")
            .remove("${profile.id}.subnet")
            .remove("${profile.id}.host")
            .remove("${profile.id}.ip")
            .remove("${profile.id}.mtu")
            .remove("${profile.id}.peers")
            .remove("${profile.id}.hub")
            .apply()
    }

    fun shareableInvite(profileId: String): String =
        MeshEngine.shareableInvite(MeshEngine.directory(appContext, profileId))

    fun approvePeer(profileId: String, endpointId: String) {
        MeshEngine.approvePeerForProfile(MeshEngine.directory(appContext, profileId), endpointId)
    }

    fun denyPeer(profileId: String, endpointId: String) {
        MeshEngine.denyPeerForProfile(MeshEngine.directory(appContext, profileId), endpointId)
    }

    fun revokePeer(profileId: String, endpointId: String) {
        MeshEngine.revokePeerForProfile(MeshEngine.directory(appContext, profileId), endpointId)
    }

    fun removePeer(profileId: String, endpointId: String) {
        MeshEngine.removePeerForProfile(MeshEngine.directory(appContext, profileId), endpointId)
    }

    fun setRequireApproval(profileId: String, require: Boolean) {
        MeshEngine.updateRequireApproval(MeshEngine.directory(appContext, profileId), require)
    }

    fun setFirewall(profileId: String, firewall: FirewallConfig): FirewallConfig =
        FirewallConfig.fromJson(
            MeshEngine.updateFirewall(MeshEngine.directory(appContext, profileId), firewall)
        )

    fun saveTopology(profileId: String, topology: TopologyConfig, lanDiscovery: Boolean): ProfileConfigSummary =
        ProfileConfigSummary.fromJson(
            MeshEngine.updateTopology(MeshEngine.directory(appContext, profileId), topology, lanDiscovery)
        )

    fun generateHubToken(): String = MeshEngine.generateHubToken()

    fun mergeHub(token: String) = MeshEngine.requestHubMerge(token)

    fun acceptMerge(endpointId: String) = MeshEngine.acceptHubMerge(endpointId)

    fun denyMerge(endpointId: String) = MeshEngine.denyHubMerge(endpointId)

    fun unmergeHub(endpointId: String, force: Boolean) = MeshEngine.disconnectHubPipe(endpointId, force)

    // --- App Preferences ---

    fun getThemeMode(): ThemeMode = ThemeMode.fromPref(prefs.getInt(KEY_THEME, 0))

    fun setThemeMode(mode: ThemeMode) {
        prefs.edit().putInt(KEY_THEME, mode.prefValue).apply()
    }

    fun getThemeStyle(): ThemeStyle = ThemeStyle.fromPref(prefs.getInt(KEY_THEME_STYLE, 0))

    fun setThemeStyle(style: ThemeStyle) {
        prefs.edit().putInt(KEY_THEME_STYLE, style.prefValue).apply()
    }

    fun isDynamicColor(): Boolean = prefs.getBoolean(KEY_DYNAMIC_COLOR, true)

    fun setDynamicColor(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_DYNAMIC_COLOR, enabled).apply()
    }

    fun isCheckUpdates(): Boolean = prefs.getBoolean(KEY_CHECK_UPDATES, true)

    fun setCheckUpdates(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_CHECK_UPDATES, enabled).apply()
    }

    fun getDefaultHostname(): String = prefs.getString(KEY_HOSTNAME, "android").orEmpty().ifBlank { "android" }

    fun setDefaultHostname(hostname: String) {
        prefs.edit().putString(KEY_HOSTNAME, hostname).apply()
    }

    fun getExcludedApps(): Set<String> = prefs.getStringSet(KEY_EXCLUDED_APPS, emptySet()).orEmpty().toSet()

    fun setExcludedApps(packages: Set<String>) {
        prefs.edit().putStringSet(KEY_EXCLUDED_APPS, packages.toSet()).apply()
    }

    fun hasAskedNotifications(): Boolean = prefs.getBoolean(KEY_ASKED_NOTIFICATIONS, false)

    fun markAskedNotifications() {
        prefs.edit().putBoolean(KEY_ASKED_NOTIFICATIONS, true).apply()
    }

    companion object {
        const val PREFS_NAME = "p2pvpn"
        const val KEY_PROFILES = "profiles"
        const val KEY_SELECTED = "selected"
        const val KEY_THEME = "theme"
        const val KEY_THEME_STYLE = "themeStyle"
        const val KEY_DYNAMIC_COLOR = "dynamicColor"
        const val KEY_CHECK_UPDATES = "checkUpdates"
        const val KEY_HOSTNAME = "hostname"
        const val KEY_EXCLUDED_APPS = "excludedApps"
        const val KEY_ASKED_NOTIFICATIONS = "askedNotifications"
    }
}
