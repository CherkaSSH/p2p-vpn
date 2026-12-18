package tech.p2pvpn

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import tech.p2pvpn.data.ThemeMode
import tech.p2pvpn.ui.AppViewModel
import tech.p2pvpn.ui.P2pVpnApp
import tech.p2pvpn.ui.theme.P2pVpnTheme

class MainActivity : ComponentActivity() {
    companion object {
        const val EXTRA_AUTO_CONNECT = "tech.p2pvpn.AUTO_CONNECT"
    }

    private val viewModel: AppViewModel by viewModels()
    private var pendingConsentProfileId: String? = null

    private val vpnConsentLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val id = pendingConsentProfileId
            if (result.resultCode == RESULT_OK && id != null) {
                continueAfterVpnConsent(id)
            } else {
                pendingConsentProfileId = null
                viewModel.emitMessage(getString(R.string.consent_required))
            }
        }

    private val notificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            // Notifications are optional; VPN consent was already granted.
            val id = pendingConsentProfileId
            pendingConsentProfileId = null
            if (id != null) {
                viewModel.startVpnApproved(id)
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        if (savedInstanceState == null) {
            handleIntent(intent)
        }

        setContent {
            val state by viewModel.uiState.collectAsStateWithLifecycle()
            val systemDark = isSystemInDarkTheme()
            val darkTheme = when (state.themeMode) {
                ThemeMode.System -> systemDark
                ThemeMode.Light -> false
                ThemeMode.Dark -> true
            }

            LaunchedEffect(darkTheme) {
                val style = if (darkTheme) {
                    SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
                } else {
                    SystemBarStyle.light(
                        android.graphics.Color.TRANSPARENT,
                        android.graphics.Color.TRANSPARENT,
                    )
                }
                enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
            }

            P2pVpnTheme(
                themeMode = state.themeMode,
                dynamicColor = state.dynamicColor,
            ) {
                P2pVpnApp(
                    viewModel = viewModel,
                    onSetSecureWindow = { secure ->
                        if (secure) {
                            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                        } else {
                            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                        }
                    },
                    onRequestVpnConsent = ::beginVpnConsent,
                    onShareText = ::shareText,
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        viewModel.refreshSelectedConfig()
    }

    private fun handleIntent(intent: Intent?) {
        if (intent == null) return
        when (intent.action) {
            Intent.ACTION_VIEW -> {
                intent.dataString?.takeIf { it.isNotBlank() }?.let { uri ->
                    viewModel.handleIncomingText(uri)
                }
            }
            Intent.ACTION_SEND -> {
                if (intent.type?.startsWith("text/") == true) {
                    intent.getStringExtra(Intent.EXTRA_TEXT)?.takeIf { it.isNotBlank() }?.let { shared ->
                        viewModel.handleIncomingText(shared)
                    }
                }
            }
        }
        if (intent.getBooleanExtra(EXTRA_AUTO_CONNECT, false)) {
            intent.removeExtra(EXTRA_AUTO_CONNECT)
            viewModel.requestConnect()
        }
    }

    private fun beginVpnConsent(profileId: String) {
        pendingConsentProfileId = profileId
        try {
            val consent = VpnService.prepare(this)
            if (consent != null) {
                vpnConsentLauncher.launch(consent)
            } else {
                continueAfterVpnConsent(profileId)
            }
        } catch (_: ActivityNotFoundException) {
            pendingConsentProfileId = null
            viewModel.emitMessage(getString(R.string.consent_unavailable))
        } catch (_: SecurityException) {
            pendingConsentProfileId = null
            viewModel.emitMessage(getString(R.string.consent_unavailable))
        }
    }

    private fun continueAfterVpnConsent(profileId: String) {
        if (Build.VERSION.SDK_INT >= 33 &&
            !viewModel.hasAskedNotifications() &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            viewModel.markAskedNotifications()
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            pendingConsentProfileId = null
            viewModel.startVpnApproved(profileId)
        }
    }

    private fun shareText(title: String, text: String) {
        try {
            val send = Intent(Intent.ACTION_SEND)
                .setType("text/plain")
                .putExtra(Intent.EXTRA_TEXT, text)
            startActivity(Intent.createChooser(send, title))
        } catch (_: ActivityNotFoundException) {
            viewModel.emitMessage(getString(R.string.share_unavailable))
        } catch (_: SecurityException) {
            viewModel.emitMessage(getString(R.string.share_unavailable))
        }
    }
}
