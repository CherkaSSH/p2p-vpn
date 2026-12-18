package tech.p2pvpn.data

/** Mirrors the desktop IPv4, host, port, and token validation rules without performing DNS lookups. */
class NetworkCidr private constructor(
    private val base: Int,
    private val mask: Int,
    private val prefix: Int,
) {
    fun assignable(address: String): Boolean {
        val ip = parseIp(address)
        return (ip and mask) == base && ip != base && ip != (base or mask.inv())
    }

    override fun toString(): String =
        "${(base ushr 24) and 255}.${(base ushr 16) and 255}.${(base ushr 8) and 255}.${base and 255}/$prefix"

    companion object {
        const val DEFAULT_SUBNET = "10.100.0.0/16"
        const val MAX_INVITE_LENGTH = 256 * 1024
        const val MAX_HUB_TOKEN_LENGTH = 64 * 1024

        private val HOST_REGEX = Regex("[A-Za-z0-9._-]{1,64}")
        private val ADDRESS_REGEX = Regex("(?:[0-9]{1,3}\\.){3}[0-9]{1,3}")
        private val INVITE_EXTRACT_REGEX = Regex("(?i)(?:dpvn|p2pvpn1):[A-Za-z0-9_\\-/+=]+")
        private val HUB_EXTRACT_REGEX = Regex("(?i)dpvnhub:[A-Za-z0-9_\\-/+=]+")

        fun validName(name: String): Boolean {
            if (name.isEmpty() || name.length > 64) return false
            if (name.startsWith("dpvn:", ignoreCase = true) ||
                name.startsWith("p2pvpn1:", ignoreCase = true) ||
                name.startsWith("dpvnhub:", ignoreCase = true)
            ) return false
            var visible = false
            var i = 0
            while (i < name.length) {
                val c = name.codePointAt(i)
                if (Character.isISOControl(c) || Character.getType(c) == Character.FORMAT.toInt()) {
                    return false
                }
                if (!Character.isSpaceChar(c)) visible = true
                i += Character.charCount(c)
            }
            return visible
        }

        fun validHost(value: String): Boolean = HOST_REGEX.matches(value)

        fun parse(cidr: String): NetworkCidr {
            val slash = cidr.indexOf('/')
            if (slash < 0) throw IllegalArgumentException("Missing prefix")
            val address = parseIp(cidr.substring(0, slash))
            val prefix = cidr.substring(slash + 1).toInt()
            if (prefix !in 8..30) throw IllegalArgumentException("Invalid prefix")
            val mask = -1 shl (32 - prefix)
            val base = address and mask
            val network = NetworkCidr(base, mask, prefix)
            if (network.toString() != cidr) throw IllegalArgumentException("Host bits set")
            return network
        }

        fun parsePorts(spec: String): Pair<Int, Int> {
            val s = spec.trim()
            if (s.isEmpty() || s == "*" || s.equals("any", ignoreCase = true)) {
                return 0 to 0
            }
            val dash = s.indexOf('-')
            return if (dash >= 0) {
                val start = s.substring(0, dash).trim().toInt()
                val end = s.substring(dash + 1).trim().toInt()
                if (start !in 1..65535 || end !in start..65535) {
                    throw IllegalArgumentException("Use a valid port range like 8000-8100.")
                }
                start to end
            } else {
                val port = s.toInt()
                if (port !in 1..65535) {
                    throw IllegalArgumentException("Port must be between 1 and 65535.")
                }
                port to port
            }
        }

        /** Extracts a dpvn: or p2pvpn1: invite token from raw pasted or shared text. */
        fun extractInviteToken(raw: String): String? =
            INVITE_EXTRACT_REGEX.find(raw.trim())?.value

        /** Extracts a dpvnhub: federation token from raw pasted or shared text. */
        fun extractHubToken(raw: String): String? =
            HUB_EXTRACT_REGEX.find(raw.trim())?.value

        private fun parseIp(address: String): Int {
            if (!ADDRESS_REGEX.matches(address)) throw IllegalArgumentException("Invalid IP")
            var value = 0
            for (part in address.split('.')) {
                val octet = part.toInt()
                if (octet > 255 || (part.length > 1 && part[0] == '0')) {
                    throw IllegalArgumentException("Invalid octet")
                }
                value = (value shl 8) or octet
            }
            return value
        }
    }
}
