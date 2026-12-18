package tech.p2pvpn.ui.theme

import java.util.Locale
import kotlin.math.roundToInt

fun formatBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(Locale.US, "%.1f MB", mb)
    val gb = mb / 1024.0
    return String.format(Locale.US, "%.2f GB", gb)
}

fun formatRate(bytesPerSec: Long): String {
    if (bytesPerSec <= 0L) return "0 B/s"
    if (bytesPerSec < 1024L) return "$bytesPerSec B/s"
    val kb = bytesPerSec / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB/s", kb)
    val mb = kb / 1024.0
    return String.format(Locale.US, "%.2f MB/s", mb)
}

fun formatDuration(totalSecs: Long): String {
    val s = totalSecs.coerceAtLeast(0L)
    val hours = s / 3600L
    val mins = (s % 3600L) / 60L
    val secs = s % 60L
    return when {
        hours > 0L -> "${hours}h ${mins}m"
        mins > 0L -> "${mins}m ${secs}s"
        else -> "${secs}s"
    }
}

fun formatRtt(rttMs: Double?): String? =
    rttMs?.let { "${it.roundToInt().coerceAtLeast(1)} ms" }

fun shortEndpointId(id: String): String =
    if (id.length <= 16) id else "${id.take(8)}…${id.takeLast(6)}"
