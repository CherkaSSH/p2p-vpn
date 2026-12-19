package tech.p2pvpn.ui.theme

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.PersistableBundle
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.CornerSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.ToggleButtonDefaults
import androidx.compose.material3.ToggleButtonShapes
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import tech.p2pvpn.R
import tech.p2pvpn.data.VpnPhase

/** Copies text to the Android clipboard, marking sensitive tokens as confidential on API 33+. */
fun copyToClipboard(
    context: Context,
    label: String,
    value: String,
    sensitive: Boolean = false,
) {
    val cm = context.getSystemService(ClipboardManager::class.java) ?: return
    val clip = ClipData.newPlainText(label, value).apply {
        if (sensitive && Build.VERSION.SDK_INT >= 33) {
            description.extras = PersistableBundle().apply {
                putBoolean("android.content.extra.IS_SENSITIVE", true)
            }
        }
    }
    cm.setPrimaryClip(clip)
}

@Composable
fun segmentedCardShape(index: Int, count: Int): Shape {
    val outer = MaterialTheme.shapes.large
    val inner = CornerSize(4.dp)
    return when {
        count <= 1 -> outer
        index == 0 -> outer.copy(bottomStart = inner, bottomEnd = inner)
        index == count - 1 -> outer.copy(topStart = inner, topEnd = inner)
        else -> RoundedCornerShape(inner)
    }
}

@Composable
internal fun pillShape(): Shape =
    if (LocalBusinessMode.current) MaterialTheme.shapes.small else CircleShape

@Composable
internal fun actionButtonShapes() = if (LocalBusinessMode.current) {
    val shape = MaterialTheme.shapes.medium
    ButtonDefaults.shapes(shape = shape, pressedShape = shape)
} else {
    ButtonDefaults.shapes()
}

@Composable
internal fun AppLoadingIndicator(
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.primary,
) {
    if (LocalBusinessMode.current) {
        CircularProgressIndicator(modifier = modifier, color = color)
    } else {
        LoadingIndicator(modifier = modifier, color = color)
    }
}

@Composable
fun SectionHeading(
    title: String,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(top = 20.dp, bottom = 8.dp, start = 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmallEmphasized,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (trailing != null) {
            Spacer(Modifier.width(8.dp))
            trailing()
        }
    }
}

@Composable
fun TonalBadge(
    text: String,
    containerColor: Color,
    contentColor: Color,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    monospace: Boolean = false,
) {
    Surface(
        modifier = modifier,
        shape = pillShape(),
        color = containerColor,
        contentColor = contentColor,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(14.dp),
                )
            }
            Text(
                text = text,
                style = MaterialTheme.typography.labelMedium.copy(
                    fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
                    fontFeatureSettings = "tnum",
                    fontWeight = FontWeight.SemiBold,
                ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun CopyableAddressPill(
    value: String,
    copyLabel: String,
    onCopied: (String) -> Unit,
    modifier: Modifier = Modifier,
    copyValue: String = value,
    containerColor: Color = MaterialTheme.colorScheme.surfaceContainerHighest,
    contentColor: Color = MaterialTheme.colorScheme.onSurface,
    sensitive: Boolean = false,
) {
    val context = LocalContext.current
    val haptics = LocalHapticFeedback.current
    val shape = pillShape()
    Surface(
        modifier = modifier
            .clip(shape)
            .defaultMinSize(minHeight = 40.dp)
            .clickable(role = Role.Button, onClickLabel = "Copy $copyLabel") {
                copyToClipboard(context, copyLabel, copyValue, sensitive = sensitive)
                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onCopied(if (copyValue == value) "Copied $value" else "Copied $copyLabel")
            },
        shape = shape,
        color = containerColor,
        contentColor = contentColor,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = value,
                style = MaterialTheme.typography.labelLarge.copy(
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.SemiBold,
                    fontFeatureSettings = "tnum",
                ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Icon(
                imageVector = Icons.Rounded.ContentCopy,
                contentDescription = "Copy $copyLabel",
                modifier = Modifier.size(16.dp),
            )
        }
    }
}

@Composable
fun ConnectionEmblem(
    phase: VpnPhase,
    modifier: Modifier = Modifier,
    size: Dp = 64.dp,
) {
    val containerColor by animateColorAsState(
        targetValue = when (phase) {
            VpnPhase.Running -> MaterialTheme.colorScheme.primary
            VpnPhase.Starting, VpnPhase.Stopping -> MaterialTheme.colorScheme.primaryContainer
            VpnPhase.Failed -> MaterialTheme.colorScheme.errorContainer
            VpnPhase.Stopped -> MaterialTheme.colorScheme.secondaryContainer
        },
        animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "emblemContainer",
    )

    val shape = when {
        LocalBusinessMode.current -> MaterialTheme.shapes.large
        phase == VpnPhase.Running -> MaterialShapes.Cookie9Sided.toShape()
        phase == VpnPhase.Failed -> MaterialShapes.SoftBurst.toShape()
        else -> MaterialShapes.Square.toShape()
    }

    Box(
        modifier = modifier
            .size(size)
            .clip(shape)
            .background(containerColor),
        contentAlignment = Alignment.Center,
    ) {
        if (phase.isBusy) {
            AppLoadingIndicator(
                modifier = Modifier.size(size * 0.65f),
                color = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        } else {
            val tint = when (phase) {
                VpnPhase.Running -> ColorFilter.tint(MaterialTheme.colorScheme.onPrimary)
                VpnPhase.Failed -> ColorFilter.tint(MaterialTheme.colorScheme.onErrorContainer)
                else -> ColorFilter.tint(MaterialTheme.colorScheme.onSecondaryContainer)
            }
            Image(
                painter = painterResource(R.drawable.links),
                contentDescription = null,
                colorFilter = tint,
                modifier = Modifier.size(size * 0.58f),
            )
        }
    }
}

/** M3 Expressive connected ToggleButton row for single-choice segmented controls. */
@Composable
fun <T> ExpressiveSegmentedRow(
    options: List<T>,
    selected: T,
    label: (T) -> String,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    badgeCount: ((T) -> Int)? = null,
) {
    val businessShapes = if (LocalBusinessMode.current) {
        val shape = MaterialTheme.shapes.small
        remember(shape) { ToggleButtonShapes(shape, shape, shape) }
    } else {
        null
    }
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
    ) {
        options.forEachIndexed { index, option ->
            val isSelected = option == selected
            val count = badgeCount?.invoke(option) ?: 0
            ToggleButton(
                checked = isSelected,
                onCheckedChange = { if (it) onSelect(option) },
                modifier = Modifier
                    .weight(1f)
                    .defaultMinSize(minHeight = 44.dp),
                shapes = when {
                    businessShapes != null -> businessShapes
                    options.size == 1 -> ToggleButtonDefaults.shapesFor(ToggleButtonDefaults.size)
                    index == 0 -> ButtonGroupDefaults.connectedLeadingButtonShapes()
                    index == options.lastIndex -> ButtonGroupDefaults.connectedTrailingButtonShapes()
                    else -> ButtonGroupDefaults.connectedMiddleButtonShapes()
                },
                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 10.dp),
            ) {
                val text = if (count > 0) "${label(option)} ($count)" else label(option)
                Text(
                    text = text,
                    style = MaterialTheme.typography.labelLarge.copy(fontFeatureSettings = "tnum"),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun SegmentedItemSurface(
    index: Int,
    count: Int,
    modifier: Modifier = Modifier,
    containerColor: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    onClick: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val shape = segmentedCardShape(index, count)
    if (onClick != null) {
        Surface(
            onClick = onClick,
            modifier = modifier.fillMaxWidth(),
            shape = shape,
            color = containerColor,
        ) {
            Column(content = content)
        }
    } else {
        Surface(
            modifier = modifier.fillMaxWidth(),
            shape = shape,
            color = containerColor,
        ) {
            Column(content = content)
        }
    }
}

@Composable
fun StatusDot(
    color: Color,
    modifier: Modifier = Modifier,
    size: Dp = 10.dp,
) {
    Box(
        modifier = modifier
            .size(size)
            .clip(CircleShape)
            .background(color),
    )
}

@Composable
fun EmptyStatePanel(
    icon: ImageVector,
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    action: (@Composable () -> Unit)? = null,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.extraLarge,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp, vertical = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Surface(
                shape = MaterialShapes.Cookie7Sided.toShape(),
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier.size(56.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.size(26.dp),
                    )
                }
            }
            Text(
                text = title,
                style = MaterialTheme.typography.titleMediumEmphasized,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                text = body,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (action != null) {
                Spacer(Modifier.size(4.dp))
                action()
            }
        }
    }
}
