package tech.p2pvpn.data

import org.json.JSONArray
import org.json.JSONObject

enum class ThemeMode(val prefValue: Int) {
    System(0),
    Light(1),
    Dark(2);

    companion object {
        fun fromPref(value: Int): ThemeMode = entries.firstOrNull { it.prefValue == value } ?: System
    }
}

enum class ThemeStyle(val prefValue: Int, val label: String) {
    Default(0, "Default"),
    Sakura(1, "Sakura"),
    Nightwave(2, "Nightwave"),
    Evergreen(3, "Evergreen"),
    Business(4, "Business");

    companion object {
        fun fromPref(value: Int): ThemeStyle = entries.firstOrNull { it.prefValue == value } ?: Default
    }
}

enum class VpnPhase(val wire: String) {
    Stopped("stopped"),
    Starting("starting"),
    Running("running"),
    Stopping("stopping"),
    Failed("failed");

    val isBusy: Boolean get() = this == Starting || this == Stopping
    val isActive: Boolean get() = this == Running || this == Starting
}

enum class TopologyRole(val wire: String, val label: String) {
    Mesh("mesh", "Full Mesh"),
    Hub("hub", "Hub"),
    Spoke("spoke", "Spoke");

    companion object {
        fun fromWire(value: String?): TopologyRole =
            entries.firstOrNull { it.wire.equals(value, ignoreCase = true) } ?: Mesh
    }
}

enum class FirewallAction(val wire: String, val label: String) {
    Allow("allow", "Allow"),
    Deny("deny", "Deny");

    companion object {
        fun fromWire(value: String?): FirewallAction =
            if (value.equals("allow", ignoreCase = true)) Allow else Deny
    }
}

enum class FirewallProto(val wire: String, val label: String) {
    Any("any", "Any"),
    Tcp("tcp", "TCP"),
    Udp("udp", "UDP"),
    Icmp("icmp", "ICMP");

    companion object {
        fun fromWire(value: String?): FirewallProto =
            entries.firstOrNull { it.wire.equals(value, ignoreCase = true) } ?: Any
    }
}

enum class PipeState(val wire: String) {
    Merged("merged"),
    Draining("draining");

    companion object {
        fun fromWire(value: String?): PipeState =
            if (value.equals("draining", ignoreCase = true)) Draining else Merged
    }
}

data class FirewallRule(
    val action: FirewallAction = FirewallAction.Allow,
    val proto: FirewallProto = FirewallProto.Tcp,
    val portStart: Int = 0,
    val portEnd: Int = 0,
    val peer: String? = null,
    val comment: String = "",
) {
    fun portDisplay(): String = when {
        proto == FirewallProto.Icmp -> "—"
        portStart == 0 -> "Any"
        portEnd == 0 || portEnd == portStart -> portStart.toString()
        else -> "$portStart–$portEnd"
    }

    fun toJson(): JSONObject = JSONObject().apply {
        put("action", action.wire)
        put("proto", proto.wire)
        put("port_start", portStart)
        put("port_end", portEnd)
        if (!peer.isNullOrBlank()) put("peer", peer.trim())
        if (comment.isNotBlank()) put("comment", comment.trim())
    }

    companion object {
        fun fromJson(obj: JSONObject): FirewallRule = FirewallRule(
            action = FirewallAction.fromWire(obj.optString("action")),
            proto = FirewallProto.fromWire(obj.optString("proto")),
            portStart = obj.optInt("port_start", 0),
            portEnd = obj.optInt("port_end", 0),
            peer = obj.optString("peer", "").takeIf { it.isNotBlank() && !obj.isNull("peer") },
            comment = obj.optString("comment", ""),
        )
    }
}

data class FirewallConfig(
    val enabled: Boolean = false,
    val defaultPolicy: FirewallAction = FirewallAction.Deny,
    val allowIcmp: Boolean = true,
    val rules: List<FirewallRule> = emptyList(),
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("enabled", enabled)
        put("default_policy", defaultPolicy.wire)
        put("allow_icmp", allowIcmp)
        put("rules", JSONArray().apply { rules.forEach { put(it.toJson()) } })
    }

    companion object {
        fun fromJson(obj: JSONObject?): FirewallConfig {
            if (obj == null) return FirewallConfig()
            val rulesArr = obj.optJSONArray("rules")
            val rules = buildList {
                if (rulesArr != null) {
                    for (i in 0 until rulesArr.length()) {
                        rulesArr.optJSONObject(i)?.let { add(FirewallRule.fromJson(it)) }
                    }
                }
            }
            return FirewallConfig(
                enabled = obj.optBoolean("enabled", false),
                defaultPolicy = FirewallAction.fromWire(obj.optString("default_policy", "deny")),
                allowIcmp = obj.optBoolean("allow_icmp", true),
                rules = rules,
            )
        }
    }
}

data class TopologyConfig(
    val role: TopologyRole = TopologyRole.Mesh,
    val lazyConnect: Boolean = false,
    val idleDisconnectSecs: Long = 120L,
    val forwardBetweenSpokes: Boolean = false,
    val hubs: List<String> = emptyList(),
    val drainIdleSecs: Long = 15L,
    val drainMaxSecs: Long = 300L,
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("role", role.wire)
        put("lazy_connect", lazyConnect)
        put("idle_disconnect_secs", idleDisconnectSecs)
        put("forward_between_spokes", forwardBetweenSpokes)
        put("hubs", JSONArray(hubs))
        put("drain_idle_secs", drainIdleSecs)
        put("drain_max_secs", drainMaxSecs)
    }

    companion object {
        fun fromJson(obj: JSONObject?): TopologyConfig {
            if (obj == null) return TopologyConfig()
            return TopologyConfig(
                role = TopologyRole.fromWire(obj.optString("role")),
                lazyConnect = obj.optBoolean("lazy_connect", false),
                idleDisconnectSecs = obj.optLong("idle_disconnect_secs", 120L),
                forwardBetweenSpokes = obj.optBoolean("forward_between_spokes", false),
                hubs = obj.optJSONArray("hubs").toStringList(),
                drainIdleSecs = obj.optLong("drain_idle_secs", 15L),
                drainMaxSecs = obj.optLong("drain_max_secs", 300L),
            )
        }
    }
}

data class ProfileRecord(
    val id: String,
    val name: String,
    val subnet: String,
    val hostname: String,
    val ip: String,
    val mtu: Int,
    val bootstrapCount: Int,
    val hub: Boolean,
    val configured: Boolean,
    val role: TopologyRole = if (hub) TopologyRole.Spoke else TopologyRole.Mesh,
    val firewallEnabled: Boolean = false,
    val requireApproval: Boolean = false,
) {
    val imported: Boolean get() = bootstrapCount >= 0
}

data class ProfileConfigSummary(
    val name: String,
    val hostname: String,
    val subnet: String,
    val ip: String,
    val mtu: Int,
    val lanDiscovery: Boolean,
    val endpointId: String,
    val staticPeerCount: Int,
    val topology: TopologyConfig,
    val requireApproval: Boolean,
    val approvedPeers: List<String>,
    val deniedPeers: List<String>,
    val firewall: FirewallConfig,
) {
    companion object {
        fun fromJson(obj: JSONObject): ProfileConfigSummary {
            val sec = obj.optJSONObject("security")
            return ProfileConfigSummary(
                name = obj.optString("name", ""),
                hostname = obj.optString("hostname", ""),
                subnet = obj.optString("subnet", ""),
                ip = obj.optString("ip", ""),
                mtu = obj.optInt("mtu", 1280),
                lanDiscovery = obj.optBoolean("lan_discovery", true),
                endpointId = obj.optString("endpoint_id", ""),
                staticPeerCount = obj.optInt("static_peer_count", 0),
                topology = TopologyConfig.fromJson(obj.optJSONObject("topology")),
                requireApproval = sec?.optBoolean("require_approval", false) ?: false,
                approvedPeers = sec?.optJSONArray("approved_peers").toStringList(),
                deniedPeers = sec?.optJSONArray("denied_peers").toStringList(),
                firewall = FirewallConfig.fromJson(sec?.optJSONObject("firewall")),
            )
        }
    }
}

data class RelayStatusInfo(
    val url: String,
    val connected: Boolean,
)

data class PeerCounters(
    val txBytes: Long = 0,
    val txPackets: Long = 0,
    val rxBytes: Long = 0,
    val rxPackets: Long = 0,
    val txDropped: Long = 0,
    val rxDropped: Long = 0,
    val spoofedDrops: Long = 0,
    val firewallDrops: Long = 0,
    val fragTx: Long = 0,
    val fragRx: Long = 0,
    val fragDropped: Long = 0,
) {
    companion object {
        fun fromJson(obj: JSONObject?): PeerCounters {
            if (obj == null) return PeerCounters()
            return PeerCounters(
                txBytes = obj.optLong("tx_bytes"),
                txPackets = obj.optLong("tx_packets"),
                rxBytes = obj.optLong("rx_bytes"),
                rxPackets = obj.optLong("rx_packets"),
                txDropped = obj.optLong("tx_dropped"),
                rxDropped = obj.optLong("rx_dropped"),
                spoofedDrops = obj.optLong("spoofed_drops"),
                firewallDrops = obj.optLong("firewall_drops"),
                fragTx = obj.optLong("frag_tx"),
                fragRx = obj.optLong("frag_rx"),
                fragDropped = obj.optLong("frag_dropped"),
            )
        }
    }
}

data class PeerStatus(
    val endpointId: String,
    val hostname: String,
    val ip: String?,
    val state: String,
    val path: String?,
    val rttMs: Double?,
    val connectedSecs: Long?,
    val lastSeenMs: Long,
    val counters: PeerCounters,
) {
    val isConnected: Boolean get() = state == "connected"
    val isDirect: Boolean
        get() = path != null && !path.contains("relay", ignoreCase = true)
    val isRelay: Boolean
        get() = path != null && path.contains("relay", ignoreCase = true)

    companion object {
        fun fromJson(obj: JSONObject): PeerStatus = PeerStatus(
            endpointId = obj.optString("endpoint_id"),
            hostname = obj.optString("hostname"),
            ip = obj.optString("ip").takeIf { it.isNotBlank() && !obj.isNull("ip") },
            state = obj.optString("state", "disconnected"),
            path = obj.optString("path").takeIf { it.isNotBlank() && !obj.isNull("path") },
            rttMs = if (obj.isNull("rtt_ms")) null else obj.optDouble("rtt_ms").takeIf { !it.isNaN() },
            connectedSecs = if (obj.isNull("connected_secs")) null else obj.optLong("connected_secs"),
            lastSeenMs = obj.optLong("last_seen_ms"),
            counters = PeerCounters.fromJson(obj.optJSONObject("counters")),
        )
    }
}

data class PendingPeerStatus(
    val endpointId: String,
    val hostname: String,
    val ip: String,
    val remoteAddr: String?,
    val requestedAtMs: Long,
    val lastSeenMs: Long,
) {
    companion object {
        fun fromJson(obj: JSONObject): PendingPeerStatus = PendingPeerStatus(
            endpointId = obj.optString("endpoint_id"),
            hostname = obj.optString("hostname"),
            ip = obj.optString("ip"),
            remoteAddr = obj.optString("remote_addr").takeIf { it.isNotBlank() && !obj.isNull("remote_addr") },
            requestedAtMs = obj.optLong("requested_at_ms"),
            lastSeenMs = obj.optLong("last_seen_ms"),
        )
    }
}

data class SecurityStatus(
    val requireApproval: Boolean = false,
    val pendingPeers: List<PendingPeerStatus> = emptyList(),
    val approvedPeers: List<String> = emptyList(),
    val deniedPeers: List<String> = emptyList(),
    val firewall: FirewallConfig = FirewallConfig(),
) {
    companion object {
        fun fromJson(obj: JSONObject?): SecurityStatus {
            if (obj == null) return SecurityStatus()
            val pending = buildList {
                val arr = obj.optJSONArray("pending_peers")
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { add(PendingPeerStatus.fromJson(it)) }
                    }
                }
            }
            return SecurityStatus(
                requireApproval = obj.optBoolean("require_approval", false),
                pendingPeers = pending,
                approvedPeers = obj.optJSONArray("approved_peers").toStringList(),
                deniedPeers = obj.optJSONArray("denied_peers").toStringList(),
                firewall = FirewallConfig.fromJson(obj.optJSONObject("firewall")),
            )
        }
    }
}

data class TopologyStatus(
    val role: TopologyRole = TopologyRole.Mesh,
    val lazyConnect: Boolean = false,
    val idleDisconnectSecs: Long = 120L,
    val forwardBetweenSpokes: Boolean = false,
    val hubs: List<String> = emptyList(),
    val remoteSubnets: List<String> = emptyList(),
) {
    companion object {
        fun fromJson(obj: JSONObject?): TopologyStatus {
            if (obj == null) return TopologyStatus()
            return TopologyStatus(
                role = TopologyRole.fromWire(obj.optString("role")),
                lazyConnect = obj.optBoolean("lazy_connect", false),
                idleDisconnectSecs = obj.optLong("idle_disconnect_secs", 120L),
                forwardBetweenSpokes = obj.optBoolean("forward_between_spokes", false),
                hubs = obj.optJSONArray("hubs").toStringList(),
                remoteSubnets = obj.optJSONArray("remote_subnets").toStringList(),
            )
        }
    }
}

data class PipeStatus(
    val endpointId: String,
    val networkName: String,
    val hostname: String,
    val hubIp: String,
    val remoteSubnet: String,
    val state: PipeState,
    val activeFlows: Int,
    val path: String?,
    val rttMs: Double?,
    val connectedSecs: Long,
    val drainElapsedSecs: Long?,
    val txPackets: Long,
    val rxPackets: Long,
    val txBytes: Long,
    val rxBytes: Long,
    val drainDropped: Long,
) {
    companion object {
        fun fromJson(obj: JSONObject): PipeStatus = PipeStatus(
            endpointId = obj.optString("endpoint_id"),
            networkName = obj.optString("network_name"),
            hostname = obj.optString("hostname"),
            hubIp = obj.optString("hub_ip"),
            remoteSubnet = obj.optString("remote_subnet"),
            state = PipeState.fromWire(obj.optString("state")),
            activeFlows = obj.optInt("active_flows"),
            path = obj.optString("path").takeIf { it.isNotBlank() && !obj.isNull("path") },
            rttMs = if (obj.isNull("rtt_ms")) null else obj.optDouble("rtt_ms").takeIf { !it.isNaN() },
            connectedSecs = obj.optLong("connected_secs"),
            drainElapsedSecs = if (obj.isNull("drain_elapsed_secs")) null else obj.optLong("drain_elapsed_secs"),
            txPackets = obj.optLong("tx_packets"),
            rxPackets = obj.optLong("rx_packets"),
            txBytes = obj.optLong("tx_bytes"),
            rxBytes = obj.optLong("rx_bytes"),
            drainDropped = obj.optLong("drain_dropped"),
        )
    }
}

data class PendingMergeStatus(
    val endpointId: String,
    val networkName: String,
    val hostname: String,
    val hubIp: String,
    val remoteSubnet: String,
    val remoteAddr: String?,
    val requestedAtMs: Long,
) {
    companion object {
        fun fromJson(obj: JSONObject): PendingMergeStatus = PendingMergeStatus(
            endpointId = obj.optString("endpoint_id"),
            networkName = obj.optString("network_name"),
            hostname = obj.optString("hostname"),
            hubIp = obj.optString("hub_ip"),
            remoteSubnet = obj.optString("remote_subnet"),
            remoteAddr = obj.optString("remote_addr").takeIf { it.isNotBlank() && !obj.isNull("remote_addr") },
            requestedAtMs = obj.optLong("requested_at_ms"),
        )
    }
}

data class FederationStatus(
    val pipes: List<PipeStatus> = emptyList(),
    val pendingMerges: List<PendingMergeStatus> = emptyList(),
) {
    companion object {
        fun fromJson(obj: JSONObject?): FederationStatus {
            if (obj == null) return FederationStatus()
            val pipes = buildList {
                val arr = obj.optJSONArray("pipes")
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { add(PipeStatus.fromJson(it)) }
                    }
                }
            }
            val pending = buildList {
                val arr = obj.optJSONArray("pending_merges")
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { add(PendingMergeStatus.fromJson(it)) }
                    }
                }
            }
            return FederationStatus(pipes = pipes, pendingMerges = pending)
        }
    }
}

data class DaemonStatus(
    val networkName: String,
    val endpointId: String,
    val hostname: String,
    val localIp: String,
    val subnet: String,
    val homeRelays: List<RelayStatusInfo>,
    val directAddrs: List<String>,
    val peers: List<PeerStatus>,
    val security: SecurityStatus,
    val topology: TopologyStatus,
    val federation: FederationStatus,
) {
    val connectedPeerCount: Int get() = peers.count { it.isConnected }
    val totalTxBytes: Long get() = peers.sumOf { it.counters.txBytes }
    val totalRxBytes: Long get() = peers.sumOf { it.counters.rxBytes }
    val connectedRelayCount: Int get() = homeRelays.count { it.connected }

    companion object {
        fun fromJson(obj: JSONObject): DaemonStatus {
            val relays = buildList {
                val arr = obj.optJSONArray("home_relays")
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let {
                            add(RelayStatusInfo(it.optString("url"), it.optBoolean("connected")))
                        }
                    }
                }
            }
            val peers = buildList {
                val arr = obj.optJSONArray("peers")
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { add(PeerStatus.fromJson(it)) }
                    }
                }
            }
            return DaemonStatus(
                networkName = obj.optString("network_name"),
                endpointId = obj.optString("endpoint_id"),
                hostname = obj.optString("hostname"),
                localIp = obj.optString("local_ip"),
                subnet = obj.optString("subnet"),
                homeRelays = relays,
                directAddrs = obj.optJSONArray("direct_addrs").toStringList(),
                peers = peers,
                security = SecurityStatus.fromJson(obj.optJSONObject("security")),
                topology = TopologyStatus.fromJson(obj.optJSONObject("topology")),
                federation = FederationStatus.fromJson(obj.optJSONObject("federation")),
            )
        }
    }
}

data class VpnSnapshot(
    val profileId: String? = null,
    val phase: VpnPhase = VpnPhase.Stopped,
    val error: String? = null,
    val status: DaemonStatus? = null,
    val connectedSinceMs: Long? = null,
    val txBytesPerSec: Long = 0L,
    val rxBytesPerSec: Long = 0L,
)

/** Transient in-memory invite preview; never persisted to SavedStateHandle or SharedPreferences. */
data class InvitePreview(
    val name: String,
    val subnet: String,
    val bootstrapCount: Int,
    val hub: Boolean,
    val token: String,
)

data class HubTokenPreview(
    val endpointId: String,
    val networkName: String,
    val hostname: String,
    val hubIp: String,
    val subnet: String,
    val token: String,
)

data class InstalledAppInfo(
    val packageName: String,
    val label: String,
    val isSystem: Boolean,
)

private fun JSONArray?.toStringList(): List<String> {
    if (this == null) return emptyList()
    return buildList(length()) {
        for (i in 0 until length()) {
            val s = optString(i, "")
            if (s.isNotEmpty()) add(s)
        }
    }
}
