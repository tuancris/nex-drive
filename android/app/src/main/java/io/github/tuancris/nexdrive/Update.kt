package io.github.tuancris.nexdrive

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL

/** New versions from GitHub. Only a manifest signed with the release key counts. */
object Update {
    private const val MANIFEST = "https://github.com/tuancris/nex-drive/releases/latest/download/update-android.json"

    /** idle, checking, latest, found, failed. */
    var state by mutableStateOf("idle")
    var version by mutableStateOf("")
    private var found: JSONObject? = null

    fun auto() {
        val last = Nex.prefs.getLong("update", 0)
        if (Nex.updates && System.currentTimeMillis() - last > 6 * 3600_000L && state == "idle") check()
    }

    fun check() {
        state = "checking"
        Thread {
            val b = ByteArrayOutputStream()
            val m = runCatching { get(MANIFEST, 64 shl 10, b); Native.update(b.toByteArray()) }.getOrNull()
            if (m != null) Nex.prefs.edit().putLong("update", System.currentTimeMillis()).apply()
            NexApp.main.post {
                when {
                    m == null -> state = "failed"
                    m.isEmpty() -> state = "latest"
                    else -> { found = JSONObject(m); version = found!!.getString("version"); state = "found" }
                }
            }
        }.start()
    }

    /**
     * The browser downloads the new APK and Android installs it, so NexDrive does not need permission to install apps.
     * Android refuses an APK that is not signed like the installed one.
     */
    fun open(c: Context) {
        val url = found?.getString("url") ?: return
        runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }.onFailure { state = "failed" }
    }

    private fun get(url: String, max: Int, out: OutputStream) {
        val c = URL(url).openConnection() as HttpURLConnection
        c.connectTimeout = 15_000
        c.readTimeout = 30_000
        c.setRequestProperty("User-Agent", "NexDrive/${Nex.version}")
        try {
            check(c.responseCode == 200) { "HTTP ${c.responseCode}" }
            c.inputStream.use { i ->
                val b = ByteArray(1 shl 16)
                var n = 0L
                while (true) {
                    val k = i.read(b)
                    if (k < 0) break
                    n += k
                    check(n <= max) { "size" }
                    out.write(b, 0, k)
                }
            }
        } finally {
            c.disconnect()
        }
    }
}
