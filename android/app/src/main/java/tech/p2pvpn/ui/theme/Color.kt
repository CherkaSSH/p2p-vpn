package tech.p2pvpn.ui.theme

import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color

/**
 * Brand-anchored Material 3 Expressive color schemes derived from p2p-vpn's
 * signature mint-emerald link mark (#40E2AC) and obsidian-slate surface (#101E2B).
 */
val DaylightColorScheme = lightColorScheme(
    primary = Color(0xFF006B58),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFF9AF5D8),
    onPrimaryContainer = Color(0xFF002019),
    secondary = Color(0xFF43635A),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFC5E8DC),
    onSecondaryContainer = Color(0xFF002019),
    tertiary = Color(0xFF285F78),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFC2E8FF),
    onTertiaryContainer = Color(0xFF001E2C),
    error = Color(0xFFB3261E),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFF9DEDC),
    onErrorContainer = Color(0xFF410E0B),
    background = Color(0xFFF4F8F6),
    onBackground = Color(0xFF141D1B),
    surface = Color(0xFFF4F8F6),
    onSurface = Color(0xFF141D1B),
    surfaceVariant = Color(0xFFD9E5E0),
    onSurfaceVariant = Color(0xFF3E4B47),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFEEF4F1),
    surfaceContainer = Color(0xFFE7EFEC),
    surfaceContainerHigh = Color(0xFFE0E9E5),
    surfaceContainerHighest = Color(0xFFD8E3DF),
    surfaceDim = Color(0xFFD4DDD9),
    surfaceBright = Color(0xFFF8FCF9),
    outline = Color(0xFF6D7B76),
    outlineVariant = Color(0xFFBCC9C4),
    inverseSurface = Color(0xFF27322F),
    inverseOnSurface = Color(0xFFE9F2EE),
    inversePrimary = Color(0xFF40E2AC),
    scrim = Color(0xFF000000),
)

val ObsidianColorScheme = darkColorScheme(
    primary = Color(0xFF40E2AC),
    onPrimary = Color(0xFF00382C),
    primaryContainer = Color(0xFF005141),
    onPrimaryContainer = Color(0xFF9AF5D8),
    secondary = Color(0xFFA9CBC0),
    onSecondary = Color(0xFF14352C),
    secondaryContainer = Color(0xFF2B4C43),
    onSecondaryContainer = Color(0xFFC5E8DC),
    tertiary = Color(0xFF93CCEA),
    onTertiary = Color(0xFF00344A),
    tertiaryContainer = Color(0xFF094B65),
    onTertiaryContainer = Color(0xFFC2E8FF),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
    background = Color(0xFF0C1317),
    onBackground = Color(0xFFDEE6E4),
    surface = Color(0xFF0C1317),
    onSurface = Color(0xFFDEE6E4),
    surfaceVariant = Color(0xFF3B4845),
    onSurfaceVariant = Color(0xFFBAC8C3),
    surfaceContainerLowest = Color(0xFF070D10),
    surfaceContainerLow = Color(0xFF121B20),
    surfaceContainer = Color(0xFF162026),
    surfaceContainerHigh = Color(0xFF1F2B32),
    surfaceContainerHighest = Color(0xFF29363F),
    surfaceDim = Color(0xFF0C1317),
    surfaceBright = Color(0xFF2F3C45),
    outline = Color(0xFF84938E),
    outlineVariant = Color(0xFF3B4845),
    inverseSurface = Color(0xFFDEE6E4),
    inverseOnSurface = Color(0xFF24302D),
    inversePrimary = Color(0xFF006B58),
    scrim = Color(0xFF000000),
)

@Immutable
data class SemanticColors(
    val direct: Color,
    val directContainer: Color,
    val onDirectContainer: Color,
    val relay: Color,
    val relayContainer: Color,
    val onRelayContainer: Color,
    val logoSurface: Color,
)

val LightSemanticColors = SemanticColors(
    direct = Color(0xFF006B58),
    directContainer = Color(0xFFC7F6E5),
    onDirectContainer = Color(0xFF002019),
    relay = Color(0xFF945700),
    relayContainer = Color(0xFFFFE4BE),
    onRelayContainer = Color(0xFF301900),
    logoSurface = Color(0xFF101E2B),
)

val DarkSemanticColors = SemanticColors(
    direct = Color(0xFF40E2AC),
    directContainer = Color(0xFF0B4637),
    onDirectContainer = Color(0xFFA7F7DB),
    relay = Color(0xFFFFBE5C),
    relayContainer = Color(0xFF4B2E00),
    onRelayContainer = Color(0xFFFFE4BE),
    logoSurface = Color(0xFF101E2B),
)

val LocalSemanticColors = staticCompositionLocalOf { LightSemanticColors }
