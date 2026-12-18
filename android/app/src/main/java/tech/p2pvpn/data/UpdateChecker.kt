package tech.p2pvpn.data

import org.json.JSONObject
import tech.p2pvpn.BuildConfig
import java.net.HttpURLConnection
import java.net.URL

data class UpdateInfo(
    val currentVersion: String,
    val latestVersion: String,
    val updateAvailable: Boolean,
    val releaseUrl: String,
)

data class SemVer(
    val major: Long,
    val minor: Long,
    val patch: Long,
    val pre: String?,
) : Comparable<SemVer> {
    override fun compareTo(other: SemVer): Int {
        val core = compareValuesBy(this, other, SemVer::major, SemVer::minor, SemVer::patch)
        if (core != 0) return core
        return when {
            pre == null && other.pre == null -> 0
            pre == null -> 1
            other.pre == null -> -1
            else -> pre.compareTo(other.pre)
        }
    }
}

object UpdateChecker {
    const val LATEST_RELEASE_API_URL = "https://api.github.com/repos/CherkaSSH/p2p-vpn/releases/latest"
    const val RELEASES_PAGE_URL = "https://github.com/CherkaSSH/p2p-vpn/releases"
    private const val TIMEOUT_MS = 6_000

    fun parseVersion(raw: String): SemVer? {
        val trimmed = raw.trim().removePrefix("v").removePrefix("V")
        val noBuild = trimmed.substringBefore('+')
        val dashIdx = noBuild.indexOf('-')
        val core = if (dashIdx >= 0) noBuild.substring(0, dashIdx) else noBuild
        val pre = if (dashIdx >= 0) noBuild.substring(dashIdx + 1).ifEmpty { null } else null
        val parts = core.split('.')
        if (parts.size != 3) return null
        val major = parts[0].toLongOrNull() ?: return null
        val minor = parts[1].toLongOrNull() ?: return null
        val patch = parts[2].toLongOrNull() ?: return null
        return SemVer(major, minor, patch, pre)
    }

    fun isNewer(latest: String, current: String): Boolean {
        val l = parseVersion(latest) ?: return false
        val c = parseVersion(current) ?: return false
        return l > c
    }

    fun checkForUpdate(
        url: String = LATEST_RELEASE_API_URL,
        currentVersion: String = BuildConfig.VERSION_NAME,
    ): UpdateInfo {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = TIMEOUT_MS
            readTimeout = TIMEOUT_MS
            setRequestProperty("Accept", "application/vnd.github+json")
            setRequestProperty("User-Agent", "p2p-vpn-android/$currentVersion")
        }
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                error("GitHub releases returned HTTP $code")
            }
            val body = conn.inputStream.bufferedReader().use { it.readText() }
            val json = JSONObject(body)
            if (json.optBoolean("draft", false) || json.optBoolean("prerelease", false)) {
                return UpdateInfo(
                    currentVersion = currentVersion,
                    latestVersion = currentVersion,
                    updateAvailable = false,
                    releaseUrl = RELEASES_PAGE_URL,
                )
            }
            val latest = json.optString("tag_name", "").trim().removePrefix("v").removePrefix("V")
            val releaseUrl = json.optString("html_url", "").trim().ifEmpty { RELEASES_PAGE_URL }
            return UpdateInfo(
                currentVersion = currentVersion,
                latestVersion = latest.ifEmpty { currentVersion },
                updateAvailable = isNewer(latest, currentVersion),
                releaseUrl = releaseUrl,
            )
        } finally {
            conn.disconnect()
        }
    }
}
