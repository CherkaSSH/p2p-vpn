package tech.p2pvpn.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.FolderCopy
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import android.content.ClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import tech.p2pvpn.data.InstalledAppInfo
import tech.p2pvpn.data.InvitePreview
import tech.p2pvpn.data.NetworkCidr
import tech.p2pvpn.data.ProfileRecord
import tech.p2pvpn.ui.AppUiState
import tech.p2pvpn.ui.QrCodeCard
import tech.p2pvpn.ui.QrScanMode
import tech.p2pvpn.ui.ShareTokenSheetState
import tech.p2pvpn.ui.SubRoute
import tech.p2pvpn.ui.theme.AppLoadingIndicator
import tech.p2pvpn.ui.theme.EmptyStatePanel
import tech.p2pvpn.ui.theme.LocalSemanticColors
import tech.p2pvpn.ui.theme.SectionHeading
import tech.p2pvpn.ui.theme.SegmentedItemSurface
import tech.p2pvpn.ui.theme.TonalBadge
import tech.p2pvpn.ui.theme.actionButtonShapes
import tech.p2pvpn.ui.theme.copyToClipboard
import tech.p2pvpn.ui.theme.pillShape

@Composable
fun ProfileSwitcherBottomSheet(
    state: AppUiState,
    onDismiss: () -> Unit,
    onSelect: (ProfileRecord, Boolean) -> Unit,
    onShareInvite: (ProfileRecord) -> Unit,
    onNavigate: (SubRoute) -> Unit,
) {
    val sheetState = rememberBottomSheetState(
        initialValue = SheetValue.Hidden,
        enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded),
    )
    val connectedId = state.vpn.profileId

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text("Switch network", style = MaterialTheme.typography.headlineSmallEmphasized)
                TextButton(onClick = { onNavigate(SubRoute.Profiles) }) {
                    Text("Manage all")
                }
            }

            if (state.profiles.isEmpty()) {
                Text(
                    text = "No saved profiles yet. Create a new mesh or join one with an invite.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                LazyColumn(
                    modifier = Modifier.heightIn(max = 320.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    itemsIndexed(state.profiles, key = { _, p -> p.id }) { idx, profile ->
                        val isSelected = profile.id == state.selectedProfileId
                        val isRunning = profile.id == connectedId
                        val container = when {
                            isRunning -> MaterialTheme.colorScheme.primaryContainer
                            isSelected -> MaterialTheme.colorScheme.secondaryContainer
                            else -> MaterialTheme.colorScheme.surfaceContainerLow
                        }
                        SegmentedItemSurface(
                            index = idx,
                            count = state.profiles.size,
                            containerColor = container,
                            onClick = {
                                if (!isRunning) {
                                    onSelect(profile, connectedId != null)
                                } else {
                                    onDismiss()
                                }
                            },
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        Text(
                                            text = profile.name,
                                            style = MaterialTheme.typography.titleMediumEmphasized,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (isRunning) {
                                            TonalBadge(
                                                text = "Active",
                                                containerColor = MaterialTheme.colorScheme.primary,
                                                contentColor = MaterialTheme.colorScheme.onPrimary,
                                            )
                                        }
                                    }
                                    Text(
                                        text = "${profile.hostname} · ${profile.subnet} · ${profile.role.label}",
                                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                if (profile.configured) {
                                    IconButton(onClick = {
                                        onDismiss()
                                        onShareInvite(profile)
                                    }) {
                                        Icon(Icons.Rounded.QrCode2, contentDescription = "Share invite")
                                    }
                                }
                                if (isSelected && !isRunning) {
                                    Icon(
                                        Icons.Rounded.CheckCircle,
                                        contentDescription = "Selected",
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.padding(end = 8.dp),
                                    )
                                }
                            }
                        }
                    }
                }
            }

            if (connectedId != null && state.profiles.size > 1) {
                Text(
                    text = "Tapping another profile disconnects the active tunnel and connects to the new one.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 4.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Button(
                    onClick = { onNavigate(SubRoute.JoinInvite) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp),
                    shapes = actionButtonShapes(),
                ) {
                    Icon(Icons.Rounded.Link, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Join with invite")
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FilledTonalButton(
                        onClick = { onNavigate(SubRoute.QrScan(QrScanMode.NetworkInvite)) },
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp),
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                    ) {
                        Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Scan QR", maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    OutlinedButton(
                        onClick = { onNavigate(SubRoute.ProfileForm()) },
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp),
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                    ) {
                        Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Create", maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ProfilesManagerScreen(
    state: AppUiState,
    onBack: () -> Unit,
    onSelect: (ProfileRecord, Boolean) -> Unit,
    onEdit: (ProfileRecord) -> Unit,
    onDelete: (ProfileRecord) -> Unit,
    onShareInvite: (ProfileRecord) -> Unit,
    onNavigate: (SubRoute) -> Unit,
) {
    var pendingDelete by remember { mutableStateOf<ProfileRecord?>(null) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Profiles") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
            )
        },
    ) { innerPadding ->
        LazyColumn(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 36.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Button(
                        onClick = { onNavigate(SubRoute.JoinInvite) },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                        shapes = actionButtonShapes(),
                    ) {
                        Icon(Icons.Rounded.Link, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text("Join with invite")
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        FilledTonalButton(
                            onClick = { onNavigate(SubRoute.QrScan(QrScanMode.NetworkInvite)) },
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                        ) {
                            Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Scan QR", maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                        OutlinedButton(
                            onClick = { onNavigate(SubRoute.ProfileForm()) },
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                        ) {
                            Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Create", maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }

            if (state.profiles.isEmpty()) {
                item {
                    EmptyStatePanel(
                        icon = Icons.Rounded.FolderCopy,
                        title = "No saved profiles",
                        body = "Create a new private mesh or join an existing one with an invite link or QR code.",
                        modifier = Modifier.padding(top = 12.dp),
                    )
                }
            } else {
                item { SectionHeading("Saved networks (${state.profiles.size})") }
                itemsIndexed(state.profiles, key = { _, p -> p.id }) { idx, profile ->
                    val isSelected = profile.id == state.selectedProfileId
                    val isActive = profile.id == state.vpn.profileId
                    SegmentedItemSurface(
                        index = idx,
                        count = state.profiles.size,
                        containerColor = if (isSelected) {
                            MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.55f)
                        } else {
                            MaterialTheme.colorScheme.surfaceContainerLow
                        },
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text(profile.name, style = MaterialTheme.typography.titleMediumEmphasized)
                                    Text(
                                        "${profile.hostname} · ${profile.subnet}" +
                                            if (profile.ip.isNotBlank()) " · ${profile.ip}" else "",
                                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                if (isActive) {
                                    TonalBadge(
                                        text = "Connected",
                                        containerColor = MaterialTheme.colorScheme.primary,
                                        contentColor = MaterialTheme.colorScheme.onPrimary,
                                    )
                                } else if (isSelected) {
                                    TonalBadge(
                                        text = "Selected",
                                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                                    )
                                }
                            }

                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                TonalBadge(
                                    text = profile.role.label,
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                TonalBadge(
                                    text = "MTU ${profile.mtu}",
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                TonalBadge(
                                    text = if (!profile.imported) "Created here" else if (profile.hub) "Hub invite" else "Imported",
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }

                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (!isSelected && profile.configured) {
                                    FilledTonalButton(
                                        onClick = { onSelect(profile, state.vpn.profileId != null) },
                                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                                    ) {
                                        Text(if (state.vpn.profileId != null) "Switch" else "Select")
                                    }
                                }
                                if (profile.configured) {
                                    OutlinedButton(
                                        onClick = { onShareInvite(profile) },
                                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                                    ) {
                                        Icon(Icons.Rounded.QrCode2, contentDescription = null, modifier = Modifier.size(16.dp))
                                        Spacer(Modifier.width(4.dp))
                                        Text("Invite")
                                    }
                                }
                                Spacer(Modifier.weight(1f))
                                if (!isActive) {
                                    IconButton(onClick = { onEdit(profile) }) {
                                        Icon(Icons.Rounded.Edit, contentDescription = "Edit ${profile.name}")
                                    }
                                    IconButton(onClick = { pendingDelete = profile }) {
                                        Icon(
                                            Icons.Rounded.DeleteOutline,
                                            contentDescription = "Delete ${profile.name}",
                                            tint = MaterialTheme.colorScheme.error,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pendingDelete?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingDelete = null },
            title = { Text("Delete \"${target.name}\"?") },
            text = { Text("This removes the profile and its private network keys from this device. This cannot be undone.") },
            confirmButton = {
                Button(
                    onClick = {
                        pendingDelete = null
                        onDelete(target)
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                ) {
                    Text("Delete")
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDelete = null }) {
                    Text("Cancel")
                }
            },
        )
    }
}

@Composable
fun JoinInviteScreen(
    onBack: () -> Unit,
    onInspect: (String, (String) -> Unit) -> Unit,
    onScanQr: () -> Unit,
) {
    val context = LocalContext.current
    var rawToken by remember { mutableStateOf("") }
    var revealToken by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Join with invite") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
            )
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text(
                text = "Paste an invite from someone you trust or scan a QR code. Extra message text around a dpvn: link is stripped automatically.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            OutlinedTextField(
                value = rawToken,
                onValueChange = {
                    if (it.length <= NetworkCidr.MAX_INVITE_LENGTH + 1) {
                        rawToken = it
                        error = null
                    }
                },
                label = { Text("Invite token") },
                placeholder = { Text("dpvn:… or p2pvpn1:…") },
                visualTransformation = if (revealToken) VisualTransformation.None else PasswordVisualTransformation(),
                trailingIcon = {
                    IconButton(onClick = { revealToken = !revealToken }) {
                        Icon(
                            imageVector = if (revealToken) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                            contentDescription = if (revealToken) "Hide token" else "Show token",
                        )
                    }
                },
                isError = error != null,
                supportingText = error?.let { msg -> { Text(msg) } },
                keyboardOptions = KeyboardOptions(
                    autoCorrectEnabled = false,
                    keyboardType = KeyboardType.Password,
                    imeAction = ImeAction.Done,
                ),
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                FilledTonalButton(
                    onClick = {
                        val cm = context.getSystemService(ClipboardManager::class.java)
                        val text = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
                        if (text.isBlank()) {
                            error = "Clipboard is empty."
                        } else {
                            rawToken = text
                            error = null
                            onInspect(text) { err -> error = err }
                        }
                    },
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.ContentPaste, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Paste & review", maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                OutlinedButton(
                    onClick = onScanQr,
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Scan QR", maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }

            Button(
                onClick = {
                    if (rawToken.length > NetworkCidr.MAX_INVITE_LENGTH) {
                        error = "Invite token is too long."
                        return@Button
                    }
                    onInspect(rawToken) { err -> error = err }
                },
                enabled = rawToken.isNotBlank(),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 52.dp),
                shapes = actionButtonShapes(),
            ) {
                Text("Review profile")
            }

            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(
                        Icons.Rounded.WarningAmber,
                        contentDescription = null,
                        tint = LocalSemanticColors.current.relay,
                    )
                    Text(
                        text = "This screen blocks screenshots and autofill. Invite tokens contain the private network key and are discarded as soon as the profile is saved.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
fun ProfileFormScreen(
    editing: ProfileRecord?,
    fromInvite: InvitePreview?,
    existingProfiles: List<ProfileRecord>,
    defaultHostname: String,
    initialLanDiscovery: Boolean,
    isBusy: Boolean,
    onBack: () -> Unit,
    onSave: (
        editing: ProfileRecord?,
        name: String,
        subnet: String,
        hostname: String,
        ip: String,
        mtu: Int,
        invite: InvitePreview?,
        lanDiscovery: Boolean,
        onError: (String) -> Unit,
    ) -> Unit,
) {
    val imported = fromInvite != null || (editing != null && editing.imported)
    val lockedCidr = fromInvite?.subnet ?: editing?.subnet ?: NetworkCidr.DEFAULT_SUBNET

    var name by remember { mutableStateOf(fromInvite?.name ?: editing?.name ?: "") }
    var subnet by remember { mutableStateOf(lockedCidr) }
    var hostname by remember { mutableStateOf(editing?.hostname ?: defaultHostname) }
    var ip by remember { mutableStateOf(editing?.ip ?: "") }
    var mtu by remember { mutableStateOf((editing?.mtu ?: 1280).toString()) }
    var lanDiscovery by remember { mutableStateOf(initialLanDiscovery) }

    var nameErr by remember { mutableStateOf<String?>(null) }
    var subnetErr by remember { mutableStateOf<String?>(null) }
    var hostErr by remember { mutableStateOf<String?>(null) }
    var ipErr by remember { mutableStateOf<String?>(null) }
    var mtuErr by remember { mutableStateOf<String?>(null) }
    var generalErr by remember { mutableStateOf<String?>(null) }

    val screenTitle = when {
        fromInvite != null -> "Review invite"
        editing != null -> "Edit profile"
        else -> "Create profile"
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(screenTitle) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
            )
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (fromInvite != null) {
                Surface(
                    shape = MaterialTheme.shapes.large,
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = if (fromInvite.hub) "Hub-and-spoke network invite" else "Peer-to-peer mesh invite",
                            style = MaterialTheme.typography.titleSmallEmphasized,
                        )
                        Text(
                            text = "Subnet ${fromInvite.subnet} · ${fromInvite.bootstrapCount} bootstrap peer(s)",
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        )
                    }
                }
            }

            if (generalErr != null) {
                Surface(
                    shape = MaterialTheme.shapes.medium,
                    color = MaterialTheme.colorScheme.errorContainer,
                    contentColor = MaterialTheme.colorScheme.onErrorContainer,
                ) {
                    Text(
                        text = generalErr!!,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.padding(12.dp),
                    )
                }
            }

            OutlinedTextField(
                value = name,
                onValueChange = { name = it; nameErr = null; generalErr = null },
                label = { Text("Network name") },
                placeholder = { Text("Home lab") },
                isError = nameErr != null,
                supportingText = nameErr?.let { msg -> { Text(msg) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            if (imported) {
                Surface(
                    shape = MaterialTheme.shapes.medium,
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text("IPv4 subnet", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(lockedCidr, style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace))
                    }
                }
            } else {
                OutlinedTextField(
                    value = subnet,
                    onValueChange = { subnet = it; subnetErr = null; generalErr = null },
                    label = { Text("IPv4 subnet") },
                    placeholder = { Text("10.100.0.0/16") },
                    isError = subnetErr != null,
                    supportingText = subnetErr?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            OutlinedTextField(
                value = hostname,
                onValueChange = { hostname = it; hostErr = null; generalErr = null },
                label = { Text("Device hostname") },
                isError = hostErr != null,
                supportingText = hostErr?.let { msg -> { Text(msg) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            OutlinedTextField(
                value = ip,
                onValueChange = { ip = it; ipErr = null; generalErr = null },
                label = { Text("Virtual IPv4 address (optional)") },
                placeholder = { Text("Automatic") },
                isError = ipErr != null,
                supportingText = ipErr?.let { msg -> { Text(msg) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            OutlinedTextField(
                value = mtu,
                onValueChange = { mtu = it.filter(Char::isDigit).take(4); mtuErr = null; generalErr = null },
                label = { Text("MTU (bytes)") },
                isError = mtuErr != null,
                supportingText = mtuErr?.let { msg -> { Text(msg) } },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            SegmentedItemSurface(index = 0, count = 1) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("LAN & Minecraft discovery", style = MaterialTheme.typography.titleSmall)
                        Text(
                            text = "Forward 224.0.2.60/32 multicast LAN discovery packets.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(checked = lanDiscovery, onCheckedChange = { lanDiscovery = it })
                }
            }

            Button(
                onClick = {
                    val cleanName = name.trim()
                    if (!NetworkCidr.validName(cleanName)) {
                        nameErr = "Enter 1–64 characters without control characters or invite prefixes."
                        return@Button
                    }
                    if (existingProfiles.any { it.id != editing?.id && it.name.equals(cleanName, ignoreCase = true) }) {
                        nameErr = "A profile with this name already exists."
                        return@Button
                    }
                    val parsedNet = try {
                        NetworkCidr.parse(if (imported) lockedCidr else subnet.trim())
                    } catch (_: Exception) {
                        subnetErr = "Use a network CIDR from /8 to /30, like 10.100.0.0/16."
                        return@Button
                    }
                    val cleanHost = hostname.trim()
                    if (!NetworkCidr.validHost(cleanHost)) {
                        hostErr = "Use 1–64 letters, digits, dots, underscores, or hyphens."
                        return@Button
                    }
                    val cleanIp = ip.trim()
                    if (cleanIp.isNotEmpty()) {
                        val ok = runCatching { parsedNet.assignable(cleanIp) }.getOrDefault(false)
                        if (!ok) {
                            ipErr = "Must be an assignable host IP inside $parsedNet."
                            return@Button
                        }
                    }
                    val parsedMtu = mtu.toIntOrNull()
                    if (parsedMtu == null || parsedMtu !in 576..9000) {
                        mtuErr = "Enter a number from 576 to 9000."
                        return@Button
                    }
                    onSave(
                        editing,
                        cleanName,
                        parsedNet.toString(),
                        cleanHost,
                        cleanIp,
                        parsedMtu,
                        fromInvite,
                        lanDiscovery,
                    ) { msg -> generalErr = msg }
                },
                enabled = !isBusy,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 52.dp),
                shapes = actionButtonShapes(),
            ) {
                Text(if (editing == null) "Save profile" else "Save changes")
            }
        }
    }
}

@Composable
fun ShareTokenBottomSheet(
    sheet: ShareTokenSheetState,
    onDismiss: () -> Unit,
    onSystemShare: (String, String) -> Unit,
    onCopied: (String) -> Unit,
) {
    val context = LocalContext.current
    val haptics = LocalHapticFeedback.current
    val sheetState = rememberBottomSheetState(
        initialValue = SheetValue.Hidden,
        enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded),
    )

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                text = sheet.title,
                style = MaterialTheme.typography.headlineSmallEmphasized,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                text = sheet.subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.fillMaxWidth(),
            )

            QrCodeCard(
                content = sheet.token,
                modifier = Modifier.size(236.dp),
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                FilledTonalButton(
                    onClick = {
                        copyToClipboard(context, sheet.title, sheet.token, sensitive = sheet.isSensitive)
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onCopied("Copied to clipboard")
                    },
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.ContentCopy, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Copy")
                }
                Button(
                    onClick = { onSystemShare(sheet.title, sheet.token) },
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Rounded.Share, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Share")
                }
            }
        }
    }
}

@Composable
fun SplitTunnelingScreen(
    apps: List<InstalledAppInfo>,
    excluded: Set<String>,
    loading: Boolean,
    isVpnRunning: Boolean,
    onToggleApp: (String) -> Unit,
    onClearAll: () -> Unit,
    onBack: () -> Unit,
) {
    var query by remember { mutableStateOf("") }
    var showSystem by remember { mutableStateOf(false) }

    val visibleApps = remember(apps, excluded, query, showSystem) {
        val q = query.trim()
        apps.filter { app ->
            (showSystem || !app.isSystem || excluded.contains(app.packageName)) &&
                (q.isEmpty() || app.label.contains(q, ignoreCase = true) || app.packageName.contains(q, ignoreCase = true))
        }.sortedWith(
            compareByDescending<InstalledAppInfo> { excluded.contains(it.packageName) }
                .thenBy { it.label.lowercase() }
        )
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Excluded apps") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
                actions = {
                    if (excluded.isNotEmpty()) {
                        TextButton(onClick = onClearAll) {
                            Text("Clear (${excluded.size})")
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = if (isVpnRunning) {
                        "Checked apps bypass the mesh VPN tunnel. Reconnect for changes to take effect."
                    } else {
                        "Checked apps bypass the mesh VPN tunnel."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = { Text("Search installed apps") },
                    leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
                    trailingIcon = {
                        if (query.isNotEmpty()) {
                            IconButton(onClick = { query = "" }) {
                                Icon(Icons.Rounded.Close, contentDescription = "Clear")
                            }
                        }
                    },
                    singleLine = true,
                    shape = pillShape(),
                    modifier = Modifier.fillMaxWidth(),
                )
                FilterChip(
                    selected = showSystem,
                    onClick = { showSystem = !showSystem },
                    label = { Text("Show system apps") },
                )
            }

            if (loading) {
                Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    AppLoadingIndicator()
                }
            } else {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 32.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    itemsIndexed(visibleApps, key = { _, app -> app.packageName }) { idx, app ->
                        val isExcluded = excluded.contains(app.packageName)
                        SegmentedItemSurface(
                            index = idx,
                            count = visibleApps.size,
                            onClick = { onToggleApp(app.packageName) },
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 16.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = app.label,
                                        style = MaterialTheme.typography.titleSmall,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = app.packageName,
                                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Checkbox(
                                    checked = isExcluded,
                                    onCheckedChange = { onToggleApp(app.packageName) },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
