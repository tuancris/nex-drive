package io.github.tuancris.nexdrive

import android.app.Application
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.Looper
import java.util.Locale

class NexApp : Application() {
    override fun onCreate() {
        super.onCreate()
        it = this
        Nex.start(this)
        Net.watch(this)
    }

    companion object {
        lateinit var it: NexApp
        val main = Handler(Looper.getMainLooper())
    }
}

/** Text in the current language. */
fun t(vi: String, en: String) = if (Nex.english) en else vi

fun systemEnglish() = Locale.getDefault().language != "vi"
fun deviceName(): String {
    val m = Build.MODEL ?: "Android"
    val b = (Build.MANUFACTURER ?: "").replaceFirstChar { it.uppercase() }
    return if (m.startsWith(b, true)) m else "$b $m"
}

object Net {
    private var cm: ConnectivityManager? = null
    private var last: Network? = null

    /** Watched folders wait for Wi-Fi unless mobile data is allowed. */
    fun mayBackup() = Folders.allowed() && (Nex.mobile || cm?.isActiveNetworkMetered == false)

    fun watch(c: Context) {
        cm = c.getSystemService(ConnectivityManager::class.java)
        cm?.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(n: Network) {
                // Connections made on the previous network are dead but would take a minute to notice.
                if (last != null && last != n) Nex.send("wake", "reconnect" to true)
                last = n
            }
        })
    }
}
