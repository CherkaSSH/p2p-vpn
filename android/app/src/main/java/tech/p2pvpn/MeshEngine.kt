package tech.p2pvpn

import android.content.Context
import org.json.JSONException
import org.json.JSONObject
import tech.p2pvpn.data.FirewallConfig
import tech.p2pvpn.data.TopologyConfig
import java.io.File
import java.util.UUID

/** Android controls the VPN interface; Rust owns all credentials and wire formats. */
object MeshEngine {
    init {
        System.loadLibrary("p2p_vpn")
    }

    fun directory(context: Context, id: String): File {
        initialize(context.applicationContext)
        return File(context.noBackupFilesDir, UUID.fromString(id).toString())
    }

    fun inspect(token: String): JSONObject = parse(readInvite(token))

    fun save(
        dir: File,
        name: String,
        subnet: String,
        hostname: String,
        ip: String,
        mtu: Int,
        token: String?,
        lanDiscovery: Boolean? = null,
        topology: TopologyConfig? = null,
    ): JSONObject {
        val settings = JSONObject().apply {
            put("name", name)
            put("subnet", subnet)
            put("hostname", hostname)
            put("ip", if (ip.isEmpty()) JSONObject.NULL else ip)
            put("mtu", mtu)
            if (lanDiscovery != null) put("lan_discovery", lanDiscovery)
            if (topology != null) put("topology", topology.toJson())
        }
        return parse(writeProfile(dir.path, settings.toString(), token ?: ""))
    }

    fun config(dir: File): JSONObject = parse(readProfile(dir.path))

    fun start(dir: File, fd: Int) {
        startVpn(dir.path, fd)
    }

    fun status(): JSONObject? = readStatus()?.let(::parse)

    fun liveInvite(): String = invite()

    fun shareableInvite(dir: File): String = offlineInvite(dir.path)

    fun approvePeerForProfile(dir: File, endpointId: String) {
        approvePeer(dir.path, endpointId)
    }

    fun denyPeerForProfile(dir: File, endpointId: String) {
        denyPeer(dir.path, endpointId)
    }

    fun revokePeerForProfile(dir: File, endpointId: String) {
        revokePeer(dir.path, endpointId)
    }

    fun removePeerForProfile(dir: File, endpointId: String) {
        removePeer(dir.path, endpointId)
    }

    fun updateRequireApproval(dir: File, require: Boolean) {
        setRequireApproval(dir.path, require)
    }

    fun updateFirewall(dir: File, firewall: FirewallConfig): JSONObject =
        parse(setFirewall(dir.path, firewall.toJson().toString()))

    fun updateTopology(dir: File, topology: TopologyConfig, lanDiscovery: Boolean): JSONObject =
        parse(saveTopology(dir.path, topology.toJson().toString(), lanDiscovery))

    fun generateHubToken(): String = hubToken()

    fun inspectHubToken(token: String): JSONObject = parse(readHubToken(token))

    fun requestHubMerge(token: String) {
        mergeHub(token)
    }

    fun acceptHubMerge(endpointId: String) {
        acceptMerge(endpointId)
    }

    fun denyHubMerge(endpointId: String) {
        denyMerge(endpointId)
    }

    fun disconnectHubPipe(endpointId: String, force: Boolean) {
        unmergeHub(endpointId, force)
    }

    fun notifyNetworkChanged() {
        networkChanged()
    }

    fun stopTunnel() {
        stop()
    }

    private fun parse(json: String): JSONObject = try {
        JSONObject(json)
    } catch (e: JSONException) {
        throw IllegalArgumentException("Invalid response from the VPN engine.", e)
    }

    @JvmStatic private external fun initialize(application: Context)
    @JvmStatic private external fun readInvite(token: String): String
    @JvmStatic private external fun writeProfile(dir: String, settings: String, token: String): String
    @JvmStatic private external fun readProfile(dir: String): String
    @JvmStatic private external fun startVpn(dir: String, fd: Int)
    @JvmStatic private external fun readStatus(): String?
    @JvmStatic private external fun networkChanged()
    @JvmStatic private external fun invite(): String
    @JvmStatic private external fun offlineInvite(dir: String): String
    @JvmStatic private external fun stop()
    @JvmStatic private external fun approvePeer(dir: String, endpointId: String)
    @JvmStatic private external fun denyPeer(dir: String, endpointId: String)
    @JvmStatic private external fun revokePeer(dir: String, endpointId: String)
    @JvmStatic private external fun removePeer(dir: String, endpointId: String)
    @JvmStatic private external fun setRequireApproval(dir: String, require: Boolean)
    @JvmStatic private external fun setFirewall(dir: String, firewallJson: String): String
    @JvmStatic private external fun saveTopology(dir: String, topologyJson: String, lanDiscovery: Boolean): String
    @JvmStatic private external fun hubToken(): String
    @JvmStatic private external fun readHubToken(token: String): String
    @JvmStatic private external fun mergeHub(token: String)
    @JvmStatic private external fun acceptMerge(endpointId: String)
    @JvmStatic private external fun denyMerge(endpointId: String)
    @JvmStatic private external fun unmergeHub(endpointId: String, force: Boolean)
}
