package io.github.tuancris.nexdrive

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb

class MainActivity : ComponentActivity() {
    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        setContent {
            val dark = when (Nex.theme) { 1 -> false; 2 -> true; else -> isSystemInDarkTheme() }
            LaunchedEffect(dark) {
                val clear = android.graphics.Color.TRANSPARENT
                val s = if (dark) SystemBarStyle.dark(clear) else SystemBarStyle.light(clear, clear)
                enableEdgeToEdge(s, s)
                if (Build.VERSION.SDK_INT >= 29) window.isNavigationBarContrastEnforced = false
            }
            NexTheme(dark) {
                window.decorView.setBackgroundColor(th.bg.toArgb())
                Crossfade(Nex.phase, Modifier.fillMaxSize().background(th.bg), label = "phase") {
                    when (it) {
                        "main" -> HomeScreen()
                        "login" -> SignInScreen()
                        "setup" -> SetupScreen()
                        else -> Box(Modifier.fillMaxSize(), Alignment.Center) { Wait(t("Đang mở kho của bạn…", "Opening your vault…")) }
                    }
                }
            }
        }
        if (b == null) take(intent)
        Update.auto()
    }

    override fun onNewIntent(i: Intent) {
        super.onNewIntent(i)
        take(i)
    }

    /** Files shared from another app, or a tap on the notification. */
    private fun take(i: Intent?) {
        i ?: return
        if (i.getStringExtra("open") == "transfers") Ui.sheet = "transfers"
        @Suppress("DEPRECATION")
        val v: List<Uri> = when (i.action) {
            Intent.ACTION_SEND -> listOfNotNull(i.getParcelableExtra(Intent.EXTRA_STREAM))
            Intent.ACTION_SEND_MULTIPLE -> i.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
            else -> return
        }
        if (v.isNotEmpty()) Ui.shared = v
        // A NexDrive link sent from a chat.
        else i.getStringExtra(Intent.EXTRA_TEXT)?.let { s ->
            val link = shareLink(s)
            if (link != null) Ui.dialog = Dialog.OpenLink(link)
            else Nex.note(false, t("Không thấy link NexDrive trong nội dung này", "There is no NexDrive link in this text"))
        }
    }

    override fun onStart() {
        super.onStart()
        visible = true
        Nex.shown()
    }

    override fun onStop() {
        super.onStop()
        visible = false
        Nex.hidden()
    }

    companion object {
        var visible = false
    }
}
