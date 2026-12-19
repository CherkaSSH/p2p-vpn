package tech.p2pvpn.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import tech.p2pvpn.data.ThemeStyle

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

// Material uses the same accent tones in different roles across light and dark schemes.
private class Accent(
    val t10: Color, val t20: Color, val t30: Color,
    val t40: Color, val t80: Color, val t90: Color,
)

private class Surfaces(
    val canvas: Color,
    val lowest: Color,
    val highest: Color,
    val ink: Color,
    val muted: Color,
    val outline: Color,
    val divider: Color,
)

private class Palette(
    val primary: Accent,
    val secondary: Accent,
    val tertiary: Accent,
    val light: Surfaces,
    val dark: Surfaces,
)

private val SakuraPalette = Palette(
    primary = Accent(
        Color(0xFF3C001D), Color(0xFF600732), Color(0xFF812349),
        Color(0xFFA03760), Color(0xFFFFAFCA), Color(0xFFFFD9E5),
    ),
    secondary = Accent(
        Color(0xFF2D1132), Color(0xFF462047), Color(0xFF60375E),
        Color(0xFF794F77), Color(0xFFE7B6DC), Color(0xFFFFD6F4),
    ),
    tertiary = Accent(
        Color(0xFF361100), Color(0xFF53240B), Color(0xFF70391F),
        Color(0xFF8A5031), Color(0xFFFFB78F), Color(0xFFFFDBC6),
    ),
    light = Surfaces(
        canvas = Color(0xFFFFF9F3), lowest = Color(0xFFFFFDFA), highest = Color(0xFFF0DDD9),
        ink = Color(0xFF301C26), muted = Color(0xFF604852),
        outline = Color(0xFF856A74), divider = Color(0xFFDEC0CB),
    ),
    dark = Surfaces(
        canvas = Color(0xFF1E131B), lowest = Color(0xFF170E15), highest = Color(0xFF432D39),
        ink = Color(0xFFFFE6E9), muted = Color(0xFFE2BFCB),
        outline = Color(0xFFAA8795), divider = Color(0xFF624A56),
    ),
)

private val NightwavePalette = Palette(
    primary = Accent(
        Color(0xFF210956), Color(0xFF361E71), Color(0xFF4F3591),
        Color(0xFF6549AE), Color(0xFFCAB6FF), Color(0xFFE7DEFF),
    ),
    secondary = Accent(
        Color(0xFF001F27), Color(0xFF003541), Color(0xFF004D5E),
        Color(0xFF00677B), Color(0xFF80E4F9), Color(0xFFB7F1FF),
    ),
    tertiary = Accent(
        Color(0xFF081A4A), Color(0xFF1D3061), Color(0xFF35477D),
        Color(0xFF4D5F97), Color(0xFFB5C6FF), Color(0xFFDBE2FF),
    ),
    light = Surfaces(
        canvas = Color(0xFFF7F7FF), lowest = Color(0xFFFDFDFF), highest = Color(0xFFDEE0F6),
        ink = Color(0xFF171934), muted = Color(0xFF474962),
        outline = Color(0xFF71738D), divider = Color(0xFFC3C5E0),
    ),
    dark = Surfaces(
        canvas = Color(0xFF0D1025), lowest = Color(0xFF080B1D), highest = Color(0xFF282E51),
        ink = Color(0xFFE7E9FF), muted = Color(0xFFBFC5E8),
        outline = Color(0xFF8F94B8), divider = Color(0xFF42486D),
    ),
)

private val EvergreenPalette = Palette(
    primary = Accent(
        Color(0xFF00210F), Color(0xFF00391E), Color(0xFF10512E),
        Color(0xFF206B3E), Color(0xFF8BE5AA), Color(0xFFAEF5C4),
    ),
    secondary = Accent(
        Color(0xFF00211C), Color(0xFF003932), Color(0xFF005048),
        Color(0xFF126A5F), Color(0xFF8FDCD0), Color(0xFFADF8E7),
    ),
    tertiary = Accent(
        Color(0xFF1B2004), Color(0xFF303710), Color(0xFF464F23),
        Color(0xFF5C6738), Color(0xFFC3D293), Color(0xFFDFEEAD),
    ),
    light = Surfaces(
        canvas = Color(0xFFF7FAF1), lowest = Color(0xFFFCFFF9), highest = Color(0xFFDCE8D8),
        ink = Color(0xFF12251A), muted = Color(0xFF405449),
        outline = Color(0xFF697B6E), divider = Color(0xFFB9C9BE),
    ),
    dark = Surfaces(
        canvas = Color(0xFF0C1A13), lowest = Color(0xFF07120C), highest = Color(0xFF283E31),
        ink = Color(0xFFE0F0DF), muted = Color(0xFFB8CCBD),
        outline = Color(0xFF859C8D), divider = Color(0xFF3C5245),
    ),
)

private val BusinessPalette = Palette(
    primary = Accent(
        Color(0xFF001C38), Color(0xFF073153), Color(0xFF20496F),
        Color(0xFF285E91), Color(0xFFA4CDF6), Color(0xFFD9E9F9),
    ),
    secondary = Accent(
        Color(0xFF111D2B), Color(0xFF253141), Color(0xFF394759),
        Color(0xFF515F72), Color(0xFFBBC7DA), Color(0xFFDCE4EF),
    ),
    tertiary = Accent(
        Color(0xFF041F2C), Color(0xFF183544), Color(0xFF2F4D5D),
        Color(0xFF456577), Color(0xFFAECDDE), Color(0xFFD3EAF6),
    ),
    light = Surfaces(
        canvas = Color(0xFFF9FAFC), lowest = Color(0xFFFFFFFF), highest = Color(0xFFDFE5ED),
        ink = Color(0xFF18212E), muted = Color(0xFF465263),
        outline = Color(0xFF6D7786), divider = Color(0xFFC1C9D4),
    ),
    dark = Surfaces(
        canvas = Color(0xFF11161D), lowest = Color(0xFF0B1016), highest = Color(0xFF303945),
        ink = Color(0xFFE3E9F0), muted = Color(0xFFBCC7D5),
        outline = Color(0xFF8A97A7), divider = Color(0xFF424B58),
    ),
)

internal fun ThemeStyle.staticColorScheme(dark: Boolean): ColorScheme {
    val base = if (dark) ObsidianColorScheme else DaylightColorScheme
    val palette = when (this) {
        ThemeStyle.Default -> return base
        ThemeStyle.Sakura -> SakuraPalette
        ThemeStyle.Nightwave -> NightwavePalette
        ThemeStyle.Evergreen -> EvergreenPalette
        ThemeStyle.Business -> BusinessPalette
    }
    val p = palette.primary
    val s = palette.secondary
    val t = palette.tertiary
    val surfaces = if (dark) palette.dark else palette.light
    val inverse = if (dark) palette.light else palette.dark
    return base.copy(
        primary = if (dark) p.t80 else p.t40,
        onPrimary = if (dark) p.t20 else Color.White,
        primaryContainer = if (dark) p.t30 else p.t90,
        onPrimaryContainer = if (dark) p.t90 else p.t10,
        inversePrimary = if (dark) p.t40 else p.t80,
        secondary = if (dark) s.t80 else s.t40,
        onSecondary = if (dark) s.t20 else Color.White,
        secondaryContainer = if (dark) s.t30 else s.t90,
        onSecondaryContainer = if (dark) s.t90 else s.t10,
        tertiary = if (dark) t.t80 else t.t40,
        onTertiary = if (dark) t.t20 else Color.White,
        tertiaryContainer = if (dark) t.t30 else t.t90,
        onTertiaryContainer = if (dark) t.t90 else t.t10,
        primaryFixed = p.t90, primaryFixedDim = p.t80,
        onPrimaryFixed = p.t10, onPrimaryFixedVariant = p.t30,
        secondaryFixed = s.t90, secondaryFixedDim = s.t80,
        onSecondaryFixed = s.t10, onSecondaryFixedVariant = s.t30,
        tertiaryFixed = t.t90, tertiaryFixedDim = t.t80,
        onTertiaryFixed = t.t10, onTertiaryFixedVariant = t.t30,
        background = surfaces.canvas,
        onBackground = surfaces.ink,
        surface = surfaces.canvas,
        onSurface = surfaces.ink,
        surfaceTint = if (dark) p.t80 else p.t40,
        surfaceVariant = surfaces.highest,
        onSurfaceVariant = surfaces.muted,
        surfaceContainerLowest = surfaces.lowest,
        surfaceContainerLow = lerp(surfaces.canvas, surfaces.highest, 0.25f),
        surfaceContainer = lerp(surfaces.canvas, surfaces.highest, 0.5f),
        surfaceContainerHigh = lerp(surfaces.canvas, surfaces.highest, 0.75f),
        surfaceContainerHighest = surfaces.highest,
        surfaceDim = if (dark) surfaces.canvas else surfaces.highest,
        surfaceBright = if (dark) surfaces.highest else surfaces.lowest,
        inverseSurface = inverse.highest,
        inverseOnSurface = inverse.ink,
        outline = surfaces.outline,
        outlineVariant = surfaces.divider,
    )
}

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
