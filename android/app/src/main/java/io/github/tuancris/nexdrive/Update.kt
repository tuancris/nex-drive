package io.github.tuancris.nexdrive

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** New versions from GitHub. Only a manifest signed with the release key counts, and the APK must match it. */
object Update {
    private const val MANIFEST = "https://github.com/tuancris/nex-drive/releases/latest/download/update-android.json"

    /** idle, checking, latest, found, loading, ready, failed. */
    var state by mutableStateOf("idle")
    var version by mutableStateOf("")
    var progress by mutableFloatStateOf(0f)
    private var found: JSONObject? = null
    private var apk: File? = null

    private fun set(s: String) = NexApp.main.post { state = s }

    fun auto() {
        val last = Nex.prefs.getLong("update", 0)
        if (Nex.updates && System.currentTimeMillis() - last > 6 * 3600_000L && state == "idle") check()
    }

    fun check() {
        state = "checking"
        Thread {
            val b = ByteArrayOutputStream()
            val m = runCatching { get(MANIFEST, 64 shl 10, b) {}; Native.update(b.toByteArray()) }.getOrNull()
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

    fun load(c: Context) {
        val m = found ?: return
        state = "loading"
        progress = 0f
        Thread {
            val dir = File(c.cacheDir, "update")
            val f = File(dir, "NexDrive-${m.getString("version")}.apk")
            val ok = runCatching {
                if (!intact(f, m)) {
                    dir.deleteRecursively()
                    dir.mkdirs()
                    val size = m.getLong("size")
                    f.outputStream().use { get(m.getString("url"), size.toInt(), it) { n -> NexApp.main.post { progress = n.toFloat() / size } } }
                }
                intact(f, m)
            }.getOrDefault(false)
            if (!ok) f.delete()
            NexApp.main.post { apk = f; state = if (ok) "ready" else "failed"; if (ok) install(c) }
        }.start()
    }

    /** Android asks the user, and refuses an APK that is not signed like the installed one. */
    fun install(c: Context) {
        val f = apk ?: return
        val u = FileProvider.getUriForFile(c, "${c.packageName}.files", f)
        try {
            c.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(u, "application/vnd.android.package-archive").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (_: ActivityNotFoundException) {
            state = "failed"
        }
    }

    private fun intact(f: File, m: JSONObject): Boolean {
        if (f.length() != m.getLong("size")) return false
        val d = MessageDigest.getInstance("SHA-256")
        f.inputStream().use { i -> val b = ByteArray(1 shl 16); while (true) { val n = i.read(b); if (n < 0) break; d.update(b, 0, n) } }
        return d.digest().joinToString("") { "%02x".format(it) } == m.getString("sha256").lowercase()
    }

    private fun get(url: String, max: Int, out: OutputStream, tell: (Long) -> Unit) {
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
                    tell(n)
                }
            }
        } finally {
            c.disconnect()
        }
    }
}
