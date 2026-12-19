package tech.p2pvpn.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import tech.p2pvpn.data.ThemeMode
import tech.p2pvpn.data.ThemeStyle

private val P2pShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(20.dp),
    largeIncreased = RoundedCornerShape(24.dp),
    extraLarge = RoundedCornerShape(28.dp),
    extraLargeIncreased = RoundedCornerShape(32.dp),
)

private val BusinessShapes = Shapes(
    extraSmall = RoundedCornerShape(2.dp),
    small = RoundedCornerShape(4.dp),
    medium = RoundedCornerShape(6.dp),
    large = RoundedCornerShape(8.dp),
    largeIncreased = RoundedCornerShape(10.dp),
    extraLarge = RoundedCornerShape(12.dp),
    extraLargeIncreased = RoundedCornerShape(16.dp),
)

private val P2pTypography = Typography()
internal val LocalBusinessMode = staticCompositionLocalOf { false }

@Composable
internal fun ThemeMode.isDark(): Boolean = when (this) {
    ThemeMode.System -> isSystemInDarkTheme()
    ThemeMode.Light -> false
    ThemeMode.Dark -> true
}

@Composable
internal fun ThemeStyle.colorScheme(dark: Boolean, dynamicColor: Boolean): ColorScheme {
    if (this == ThemeStyle.Default && dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        val context = LocalContext.current
        return remember(context, LocalConfiguration.current, dark) {
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        }
    }
    return remember(this, dark) { staticColorScheme(dark) }
}

@Composable
fun P2pVpnTheme(
    darkTheme: Boolean,
    themeStyle: ThemeStyle,
    dynamicColor: Boolean,
    content: @Composable () -> Unit,
) {
    val business = themeStyle == ThemeStyle.Business
    val semantic = if (darkTheme) DarkSemanticColors else LightSemanticColors

    CompositionLocalProvider(
        LocalSemanticColors provides semantic,
        LocalBusinessMode provides business,
    ) {
        MaterialExpressiveTheme(
            colorScheme = themeStyle.colorScheme(darkTheme, dynamicColor),
            motionScheme = if (business) MotionScheme.standard() else MotionScheme.expressive(),
            shapes = if (business) BusinessShapes else P2pShapes,
            typography = P2pTypography,
            content = content,
        )
    }
}
