package io.github.tuancris.nexdrive

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.database.Cursor
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** Files on their way in and out: picked documents, shared files, watched folders and the Download folder. */
object Folders {
    val out: File get() = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "NexDrive")

    private fun has(p: String) = NexApp.it.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED
    fun canSave() = Build.VERSION.SDK_INT > 29 || has(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)

    // ---- watched folders ----

    /** Where the system's folder picker starts. */
    val camera: Uri = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:DCIM/Camera")

    /** Folders chosen since the app started: the core may not have reported them yet, but [release] must keep them. */
    private val chosen = HashSet<String>()

    fun watch(c: Context, tree: Uri) {
        chosen.add(tree.toString())
        c.contentResolver.takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        Nex.send("backup_add", "path" to tree.toString(), "name" to "${label(tree.toString()).substringAfterLast('/')} (${deviceName()})")
    }

    /** `DCIM/Camera` for a chosen folder. */
    fun label(path: String): String {
        if (!path.startsWith("content:")) return path
        val id = runCatching { DocumentsContract.getTreeDocumentId(Uri.parse(path)) }.getOrDefault(path)
        return id.substringAfter(':').trim('/').ifEmpty { t("Thẻ nhớ", "SD card") }
    }

    /** `false` if the user took the permission back or the folder was chosen in 0.4.0, which worked differently. */
    fun readable(path: String) = NexApp.it.contentResolver.persistedUriPermissions.any { it.isReadPermission && it.uri.toString() == path }

    /** Everything below a watched folder, for the core: `[address, name, size, seconds, [folders]]`. */
    fun list(path: String): ByteArray? {
        if (!readable(path)) return null
        val tree = Uri.parse(path)
        val out = JSONArray()
        // Dot files are thumbnail caches, and photos that are still being written or already in the trash.
        walk(NexApp.it, tree, emptyList(), { !it.startsWith(".") }) { u, n, size, at, dirs ->
            if (size > 0) out.put(JSONArray().put(u.toString()).put(n).put(size).put(at / 1000).put(JSONArray(dirs)))
        }
        return out.toString().toByteArray()
    }

    private fun walk(c: Context, tree: Uri, top: List<String>, take: (String) -> Boolean, file: (Uri, String, Long, Long, List<String>) -> Unit) {
        val cols = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE, DocumentsContract.Document.COLUMN_SIZE, DocumentsContract.Document.COLUMN_LAST_MODIFIED,
        )
        val todo = ArrayDeque(listOf(DocumentsContract.getTreeDocumentId(tree) to top))
        while (todo.isNotEmpty()) {
            val (id, dirs) = todo.removeFirst()
            val q: Cursor = c.contentResolver.query(DocumentsContract.buildChildDocumentsUriUsingTree(tree, id), cols, null, null, null) ?: continue
            q.use {
                while (it.moveToNext()) {
                    val n = it.getString(1) ?: continue
                    if (!take(n)) continue
                    if (it.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                        if (dirs.size < 60) todo.add(it.getString(0) to dirs + n)
                    } else {
                        file(DocumentsContract.buildDocumentUriUsingTree(tree, it.getString(0)), n, it.getLong(3), it.getLong(4), dirs)
                    }
                }
            }
        }
    }

    // ---- uploads ----

    private class Doc(val uri: String, val name: String, val size: Long, val dirs: List<String>)

    private fun work(f: () -> Unit) = Thread {
        runCatching(f).onFailure { e -> NexApp.main.post { Nex.note(false, e.message ?: e.toString()) } }
    }.start()

    private fun enqueue(parent: String, v: List<Doc>, bad: Int) {
        // In slices, so that a folder with thousands of files starts uploading at once.
        for (part in v.chunked(500)) {
            val a = JSONArray()
            for (d in part) a.put(JSONArray().put(d.uri).put(d.name).put(d.size).put(JSONArray(d.dirs)))
            Native.send(JSONObject().put("c", "upload").put("parent", parent).put("docs", a).toString())
        }
        NexApp.main.post {
            // The transfer bar shows what is on its way, so only problems need a message.
            if (bad > 0) Nex.note(false, "$bad ${t("file không đọc được", "could not be read")}")
            else if (v.isEmpty()) Nex.note(false, t("Không có file để tải lên", "Nothing to upload"))
        }
    }

    private fun size(c: Context, u: Uri) = runCatching {
        c.contentResolver.openFileDescriptor(u, "r")!!.use { val s = Os.fstat(it.fileDescriptor); if (OsConstants.S_ISREG(s.st_mode)) s.st_size else -1L }
    }.getOrDefault(-1L)

    private fun name(c: Context, u: Uri): String =
        runCatching { c.contentResolver.query(u, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } }.getOrNull()
            ?: u.lastPathSegment?.substringAfterLast('/') ?: "file"

    /**
     * `keep`: the address stays readable after a restart, so the file does not have to be copied.
     * Files that arrive as a stream (cloud apps) are copied either way: resuming needs random access.
     */
    fun upload(c: Context, uris: List<Uri>, parent: String, keep: Boolean) {
        val cr = c.contentResolver
        if (keep) uris.forEach { runCatching { cr.takePersistableUriPermission(it, Intent.FLAG_GRANT_READ_URI_PERMISSION) } }
        work {
            var bad = 0
            val v = uris.mapNotNull { u ->
                // Another app must not make NexDrive read its own private files.
                if (u.scheme != "content" || u.authority?.startsWith(c.packageName) == true) return@mapNotNull null.also { bad++ }
                val n = name(c, u).replace('/', '_')
                val size = size(c, u)
                if (keep && size > 0) return@mapNotNull Doc(u.toString(), n, size, emptyList())
                val f = File(Nex.root, "inbox/${UUID.randomUUID()}/${n.takeLast(80).trimStart('.').ifEmpty { "file" }}")
                runCatching {
                    f.parentFile!!.mkdirs()
                    cr.openInputStream(u)!!.use { i -> f.outputStream().use { i.copyTo(it, 1 shl 20) } }
                    Doc(f.path, n, f.length(), emptyList())
                }.getOrElse { f.parentFile?.deleteRecursively(); bad++; null }
            }
            enqueue(parent, v, bad)
        }
    }

    /** A whole folder, with everything below it. */
    fun uploadTree(c: Context, tree: Uri, parent: String) {
        val cr = c.contentResolver
        runCatching { cr.takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
        work {
            val root = name(c, DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree)))
            val v = ArrayList<Doc>()
            walk(c, tree, listOf(root), { true }) { u, n, size, _, dirs -> v.add(Doc(u.toString(), n, size, dirs)) }
            enqueue(parent, v, 0)
        }
    }

    /** Nothing is waiting any more, so the grants from the file picker can go. Android keeps only a limited number. */
    fun release(watched: Set<String>) {
        val cr = NexApp.it.contentResolver
        for (p in cr.persistedUriPermissions) if (p.uri.toString().let { it !in watched && it !in chosen }) runCatching { cr.releasePersistableUriPermission(p.uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
    }

    /** Downloaded photos show up in the gallery. */
    fun saved(path: String) = MediaScannerConnection.scanFile(NexApp.it, arrayOf(path), null, null)
}
