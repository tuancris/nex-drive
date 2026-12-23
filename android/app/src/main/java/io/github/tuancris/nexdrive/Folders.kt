package io.github.tuancris.nexdrive

import android.Manifest.permission.ACCESS_MEDIA_LOCATION
import android.Manifest.permission.READ_EXTERNAL_STORAGE
import android.Manifest.permission.READ_MEDIA_IMAGES
import android.Manifest.permission.READ_MEDIA_VIDEO
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.database.Cursor
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** Files on their way in and out: picked documents, shared files, camera folders and the Download folder. */
object Folders {
    val out: File get() = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "NexDrive")

    val mediaPermissions: Array<String>
        get() = if (Build.VERSION.SDK_INT >= 33) arrayOf(READ_MEDIA_IMAGES, READ_MEDIA_VIDEO, ACCESS_MEDIA_LOCATION)
        else if (Build.VERSION.SDK_INT >= 29) arrayOf(READ_EXTERNAL_STORAGE, ACCESS_MEDIA_LOCATION)
        else arrayOf(READ_EXTERNAL_STORAGE)

    private fun has(p: String) = NexApp.it.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED
    /** Access to all photos, not just to a few chosen ones. */
    fun allowed() = if (Build.VERSION.SDK_INT >= 33) has(READ_MEDIA_IMAGES) && has(READ_MEDIA_VIDEO) else has(READ_EXTERNAL_STORAGE)
    fun canSave() = Build.VERSION.SDK_INT > 29 || has(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)

    class Media(val path: String, val name: String, val count: Int, val cover: Uri)

    /** Folders with photos or videos, the fullest first. */
    fun media(c: Context): List<Media> {
        val m = LinkedHashMap<String, Pair<Int, Uri>>()
        for (base in listOf(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, MediaStore.Video.Media.EXTERNAL_CONTENT_URI)) {
            @Suppress("DEPRECATION")
            c.contentResolver.query(base, arrayOf(MediaStore.MediaColumns._ID, MediaStore.MediaColumns.DATA), null, null, "${MediaStore.MediaColumns.DATE_ADDED} DESC")?.use {
                while (it.moveToNext()) {
                    val dir = it.getString(1)?.let(::File)?.parent ?: continue
                    val old = m[dir]
                    m[dir] = (old?.first ?: 0) + 1 to (old?.second ?: Uri.withAppendedPath(base, it.getString(0)))
                }
            }
        }
        return m.map { (k, v) -> Media(k, File(k).name, v.first, v.second) }.sortedByDescending { it.count }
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
            if (v.isNotEmpty()) Nex.note(true, "${t("Đang tải lên", "Uploading")} ${v.size} ${t("file", if (v.size == 1) "file" else "files")}")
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
            val top = DocumentsContract.getTreeDocumentId(tree)
            val cols = arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE, DocumentsContract.Document.COLUMN_SIZE,
            )
            val root = name(c, DocumentsContract.buildDocumentUriUsingTree(tree, top))
            val v = ArrayList<Doc>()
            val todo = ArrayDeque(listOf(top to listOf(root)))
            while (todo.isNotEmpty()) {
                val (id, dirs) = todo.removeFirst()
                val q: Cursor = cr.query(DocumentsContract.buildChildDocumentsUriUsingTree(tree, id), cols, null, null, null) ?: continue
                q.use {
                    while (it.moveToNext()) {
                        val n = it.getString(1) ?: continue
                        if (it.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                            if (dirs.size < 60) todo.add(it.getString(0) to dirs + n)
                        } else {
                            v.add(Doc(DocumentsContract.buildDocumentUriUsingTree(tree, it.getString(0)).toString(), n, it.getLong(3), dirs))
                        }
                    }
                }
            }
            enqueue(parent, v, 0)
        }
    }

    /** Nothing is waiting any more, so the grants from the file picker can go. Android keeps only a limited number. */
    fun release() {
        val cr = NexApp.it.contentResolver
        for (p in cr.persistedUriPermissions) runCatching { cr.releasePersistableUriPermission(p.uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
    }

    /** Downloaded photos show up in the gallery. */
    fun saved(path: String) = MediaScannerConnection.scanFile(NexApp.it, arrayOf(path), null, null)
}
