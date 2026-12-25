package io.github.tuancris.nexdrive

import android.content.Context
import android.content.SharedPreferences
import android.os.SystemClock
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

class Account(val id: Long, val name: String, val phone: String)

/** `kind`: 1 picture, 2 video, 3 audio, 4 PDF, 5 document, 0 cannot be shown. */
class Item(
    val id: String, val parent: String, val cat: Int, val name: String, val size: Long, val mtime: Long, val created: Long,
    val starred: Boolean, val trashed: Long, val enc: Boolean, val kind: Int,
) {
    val folder get() = cat == 0
}
class Album(val id: String, val name: String, val count: Int)
class Backup(val id: Long, val path: String, val last: Long)
class Transfer(val id: Long, val up: Boolean, val name: String, val size: Long, val done: Long, val speed: Long, val state: Int, val error: String, val at: Long)
class Transfers(
    val active: Int = 0, val queued: Int = 0, val paused: Int = 0, val failed: Int = 0, val done: Int = 0, val flood: Long = 0,
    val rows: List<Transfer> = emptyList(),
) {
    val busy get() = active + queued > 0
    val any get() = active + queued + paused + failed + done > 0
    fun progress(): Float {
        val v = rows.filter { it.state < 3 }
        val all = v.sumOf { it.size }
        return if (all == 0L) 0f else (v.sumOf { it.done }.toDouble() / all).toFloat()
    }
}
/** `kind`: 0 Telegram album, 1 NexDrive link, 2 made by somebody else. */
class Share(
    val id: String, val kind: Int, val name: String, val link: String, val locked: Boolean, val until: Long, val files: Int, val bytes: Long, val skipped: Int, val ready: Boolean,
    val done: Int, val total: Int, val doneBytes: Long, val allBytes: Long, val error: String,
)
class Note(val ok: Boolean, val text: String, val action: String? = null, val run: () -> Unit = {})

/** A screen with files. It keeps its contents and scroll position while others are on top of it. */
class Place(val view: String, val arg: String = "", val title: String = "") {
    var items by mutableStateOf<List<Item>?>(null)
    var crumbs by mutableStateOf<List<Pair<String, String>>>(emptyList())
    val grid = LazyGridState()
    var seq = 0L
}

/** An original file on its way to the phone. */
class Fetch {
    var progress by mutableFloatStateOf(0f)
    var path by mutableStateOf<String?>(null)
    var error by mutableStateOf<String?>(null)
    /** A smaller copy of a picture. */
    var medium by mutableStateOf<String?>(null)
    /** Seconds until Telegram lets the download go on. */
    var wait by mutableLongStateOf(0)
    /** The original was asked for, not only the smaller copy. */
    var full by mutableStateOf(false)
    var asked = false
}

class Login {
    /** phone, code, password, qr, vault. */
    var step by mutableStateOf("phone")
    var online by mutableStateOf(false)
    var busy by mutableStateOf(false)
    var error by mutableStateOf("")
    var hint by mutableStateOf("")
    var byApp by mutableStateOf(true)
    var qr by mutableStateOf<List<String>>(emptyList())
    var asked = 0L
}

/** Everything the interface shows. Written on the main thread only. */
object Nex {
    lateinit var prefs: SharedPreferences
    lateinit var root: File

    var phase by mutableStateOf("boot")
    var accounts by mutableStateOf<List<Account>>(emptyList())
    /** Whose files are on screen: an account, or a share that has been entered. */
    var current by mutableLongStateOf(0)
    /** The account in use, also while a share is on screen. */
    var account by mutableLongStateOf(0)
    /** Name of the share on screen. It is read-only. */
    var guest by mutableStateOf<String?>(null)
    var shares by mutableStateOf<List<Share>>(emptyList())
    @Volatile var mobile = false
    var mobileOn by mutableStateOf(false)
    var english by mutableStateOf(systemEnglish())
    var theme by mutableIntStateOf(0)
    var list by mutableStateOf(false)
    var updates by mutableStateOf(true)
    var version by mutableStateOf("")

    val login = Login()
    var albums by mutableStateOf<List<Album>>(emptyList())
    var backups by mutableStateOf<List<Backup>>(emptyList())
    var files by mutableLongStateOf(0)
    var bytes by mutableLongStateOf(0)
    var cats by mutableStateOf<List<Long>>(emptyList())
    var encrypted by mutableStateOf(false)
    var locked by mutableStateOf(false)
    var wrongKey by mutableStateOf(false)
    var syncing by mutableStateOf(false)
    var syncError by mutableStateOf<String?>(null)
    var folders by mutableStateOf<List<Item>>(emptyList())
    val transfers = mutableStateMapOf<Long, Transfers>()
    /** The message on screen, and a plain one that waits for it. */
    var note by mutableStateOf<Note?>(null)
        private set
    private var next: Note? = null
    val fetches = mutableStateMapOf<String, Fetch>()
    val streams = mutableStateMapOf<String, String>()

    /** Screens of each tab; the last one is visible. */
    val stacks = mapOf(
        "files" to mutableStateListOf(Place("folder")),
        "photos" to mutableStateListOf(Place("photos")),
        "albums" to mutableStateListOf<Place>(),
        "menu" to mutableStateListOf<Place>(),
    )
    var tab by mutableStateOf("files")
    val place: Place? get() = stacks[tab]!!.lastOrNull()
    val sel = mutableStateListOf<String>()
    /** 0 name, 1 upload time, 2 size, 3 type, 4 modification time. */
    var sort by mutableIntStateOf(1)
    var desc by mutableStateOf(true)
    private var seq = 0L
    private val waiting = HashMap<Long, Place>()
    /** Watched folders of each account, as far as they have reported. */
    private val watched = HashMap<Long, List<String>>()

    val now: Transfers get() = transfers[current] ?: Transfers()
    val busy get() = transfers.values.any { it.busy }

    fun start(c: Context) {
        prefs = c.getSharedPreferences("nexdrive", Context.MODE_PRIVATE)
        root = File(c.filesDir, "nexdrive")
        sort = prefs.getInt("sort", 1)
        desc = prefs.getBoolean("desc", true)
        Native.start(root.path, "NexDrive (${deviceName()})", systemEnglish())
    }

    fun send(c: String, vararg v: Pair<String, Any?>) {
        val o = JSONObject().put("c", c)
        for ((k, x) in v) o.put(k, if (x is Collection<*>) JSONArray(x) else x ?: JSONObject.NULL)
        Native.send(o.toString())
    }

    // ---- navigation ----

    fun load(p: Place) {
        p.seq = ++seq
        waiting[p.seq] = p
        // Photos are grouped by month and "recent" is a timeline, so both ignore the chosen order.
        val timeline = p.view == "photos" || p.view == "recent"
        send("list", "seq" to p.seq, "view" to p.view, "arg" to p.arg, "sort" to if (timeline) 1 else sort, "desc" to if (timeline) true else desc)
    }
    fun reload() = place?.let(::load)
    fun go(p: Place) {
        sel.clear()
        stacks[tab]!!.add(p)
        load(p)
    }
    fun back(): Boolean {
        val s = stacks[tab]!!
        val root = if (tab == "files" || tab == "photos") 1 else 0
        when {
            sel.isNotEmpty() -> sel.clear()
            s.size > root -> { s.removeAt(s.lastIndex); reload() }
            tab != "files" -> show("files")
            guest != null -> leave()
            else -> return false
        }
        return true
    }
    fun leave() {
        send("share_exit")
        Ui.page = "shares"
    }
    /** Copies files of the share on screen into the account's library. */
    fun keep(ids: List<String>) {
        send("share_save", "ids" to ids)
        note(true, "${t("Đang lưu vào thư mục", "Saving to the folder")} “$guest”")
        sel.clear()
    }
    fun show(to: String) {
        sel.clear()
        if (tab == to) {
            val s = stacks[to]!!
            val root = if (to == "files" || to == "photos") 1 else 0
            while (s.size > root) s.removeAt(s.lastIndex)
        }
        tab = to
        reload()
    }
    fun order(s: Int, d: Boolean) {
        sort = s
        desc = d
        prefs.edit().putInt("sort", s).putBoolean("desc", d).apply()
        reload()
    }
    private fun reset() {
        sel.clear()
        waiting.clear()
        stacks["files"]!!.apply { clear(); add(Place("folder")) }
        stacks["photos"]!!.apply { clear(); add(Place("photos")) }
        stacks["albums"]!!.clear()
        stacks["menu"]!!.clear()
        tab = "files"
        albums = emptyList(); backups = emptyList(); cats = emptyList(); folders = emptyList()
        files = 0; bytes = 0
        encrypted = false; locked = false; wrongKey = false; syncError = null; syncing = false
        fetches.clear(); streams.clear()
        // An Undo button belongs to the account it was made in.
        if (note?.action != null) { note = next; next = null }
        Thumbs.clear()
    }

    /** Folder that new files go to. */
    val here: String get() = place?.takeIf { it.view == "folder" }?.arg ?: ""

    fun picked(): List<Item> = place?.items.orEmpty().filter { it.id in sel }

    fun note(ok: Boolean, text: String, action: String? = null, run: () -> Unit = {}) {
        val n = Note(ok, text, action, run)
        val now = note
        // Good news does not push away an error or an Undo button. Anything else replaces what is there.
        if (now != null && ok && action == null && (!now.ok || now.action != null)) next = n
        else { note = n; next = null }
    }
    /** Takes `n` off the screen. */
    fun close(n: Note) {
        if (note === n) { note = next; next = null }
    }

    fun trash(ids: List<String>) {
        val gone = ids.toSet()
        val from = place
        val before = from?.items
        // The screen changes at once. The core reports back a moment later and has the last word.
        if (from != null && from.view != "trash") from.items = before?.filter { it.id !in gone }
        send("trash", "ids" to ids, "on" to true)
        note(true, "${t("Đã chuyển", "Moved")} ${ids.size} ${t("mục vào thùng rác", if (ids.size == 1) "item to trash" else "items to trash")}", t("Hoàn tác", "Undo")) {
            if (from != null && from.view != "trash") from.items = before
            restore(ids)
        }
        sel.clear()
    }

    fun restore(ids: List<String>) {
        val back = ids.toSet()
        place?.takeIf { it.view == "trash" }?.let { p -> p.items = p.items?.filter { it.id !in back } }
        send("trash", "ids" to ids, "on" to false)
        sel.clear()
    }

    /** Loads a file for the viewer. For pictures that have a smaller copy, that is enough unless `full`. */
    fun view(id: String, full: Boolean): Fetch {
        val f = fetches[id]?.takeIf { it.error == null && (it.path == null || File(it.path!!).exists()) } ?: Fetch().also { fetches[id] = it }
        if (f.path == null && (!f.asked || full && !f.full)) {
            f.asked = true
            f.full = f.full || full
            send("view", "id" to id, "full" to f.full)
        }
        return f
    }
    /** The viewer moved on. The core keeps what has arrived and continues there next time. */
    fun unview(id: String) {
        val f = fetches[id]?.takeIf { it.path == null } ?: return
        f.asked = false
        f.full = false
        f.wait = 0
        send("unview", "id" to id)
    }

    // ---- events ----

    private fun <T> JSONArray.map(f: (JSONArray) -> T) = List(length()) { f(getJSONArray(it)) }
    private fun item(a: JSONArray) = Item(
        a.getString(0), a.getString(1), a.getInt(2), a.getString(3), a.getLong(4), a.getLong(5), a.getLong(6),
        a.getBoolean(7), a.getLong(8), a.getBoolean(9), a.getInt(10),
    )
    private fun JSONObject.str(k: String) = if (isNull(k)) null else getString(k)

    /** Long lists are read here, on the caller's thread, so that scrolling stays smooth. */
    fun onEvent(json: String) {
        val o = JSONObject(json)
        val who = o.optLong("who", -1)
        val run: () -> Unit = when (o.getString("e")) {
            "state" -> {
                val a = o.getJSONArray("accounts")
                val v = List(a.length()) { i -> a.getJSONObject(i).let { Account(it.getLong("id"), it.getString("name"), it.getString("phone")) } }
                mobile = o.getBoolean("mobile");
                { state(o, v) }
            }
            "login" -> ({ login(o) })
            "list" -> {
                val items = o.getJSONArray("items").map(::item)
                val crumbs = o.getJSONArray("crumbs").map { it.getString(0) to it.getString(1) }
                val n = o.getLong("seq");
                {
                    waiting.remove(n)?.takeIf { it.seq == n }?.let {
                        it.items = items
                        it.crumbs = crumbs
                        if (it === place) sel.retainAll(items.mapTo(HashSet()) { i -> i.id })
                    }
                }
            }
            "folders" -> {
                val items = o.getJSONArray("items").map(::item);
                { folders = items }
            }
            "side" -> ({ side(who, o) })
            "transfers" -> {
                val rows = o.getJSONArray("rows").map {
                    Transfer(it.getLong(0), it.getBoolean(1), it.getString(2), it.getLong(3), it.getLong(4), it.getLong(5), it.getInt(6), it.getString(7), it.getLong(8))
                }
                val v = Transfers(o.getInt("active"), o.getInt("queued"), o.getInt("paused"), o.getInt("failed"), o.getInt("done"), o.getLong("flood"), rows);
                {
                    val was = busy
                    transfers[who] = v
                    TransferService.update()
                    if (was && !busy) idle(v)
                }
            }
            "changed" -> ({ if (who == current) reload() })
            "thumb" -> {
                Thumbs.ready(o.getString("id"), o.str("path"));
                {}
            }
            "ready" -> ({
                fetches[o.getString("id")]?.let {
                    it.error = o.str("error")
                    it.path = o.str("path")
                }
            })
            "progress" -> ({
                fetches[o.getString("id")]?.let {
                    it.progress = (o.getLong("done").toDouble() / o.getLong("total").coerceAtLeast(1)).toFloat()
                    it.wait = o.getLong("wait")
                }
            })
            "medium" -> ({ fetches[o.getString("id")]?.medium = o.str("path") })
            "thumbs" -> ({ if (who == current) Thumbs.again() })
            "stream" -> {
                val u = o.getString("url");
                { streams[u.split('/')[4]] = u }
            }
            "saved" -> {
                Folders.saved(o.getString("path"));
                {}
            }
            "sync" -> ({
                if (who == current) {
                    syncing = o.getBoolean("busy")
                    if (!syncing) syncError = o.str("error")
                }
            })
            "shares" -> {
                val v = o.getJSONArray("items").map {
                    Share(
                        it.getString(0), it.getInt(1), it.getString(2), it.getString(3), it.getBoolean(4), it.getLong(5), it.getInt(6), it.getLong(7), it.getInt(8), it.getBoolean(9),
                        it.getInt(10), it.getInt(11), it.getLong(12), it.getLong(13), it.getString(14),
                    )
                };
                { if (who == account) shares = v }
            }
            "shared" -> ({
                if (who == account) {
                    Ui.busy = false
                    Ui.dialog = Dialog.Shared(o.getString("id"))
                }
            })
            "share_pass" -> ({
                if (who == account) {
                    Ui.busy = false
                    Ui.dialog = Dialog.SharePass(o.getString("link"), o.getBoolean("wrong"))
                }
            })
            "share_opened" -> ({
                Ui.busy = false
                if (Ui.dialog is Dialog.OpenLink || Ui.dialog is Dialog.SharePass) Ui.dialog = null
                if (guest != null) Ui.page = null
            })
            "need_key" -> ({
                if (who == current) {
                    locked = true
                    wrongKey = o.getBoolean("wrong")
                    login.busy = false
                }
            })
            "key_ready" -> ({
                if (who == current) {
                    locked = false
                    wrongKey = false
                    login.busy = false
                }
            })
            "toast" -> ({
                // Other accounts only speak up when something is wrong.
                val name = accounts.find { it.id == who }?.name?.takeIf { who != current }
                if (name == null || !o.getBoolean("ok")) note(o.getBoolean("ok"), if (name == null) o.getString("text") else "$name: ${o.getString("text")}")
                login.busy = false
                Ui.busy = false
                // For example: the owner has to approve first.
                if (o.getBoolean("ok") && who == account && (Ui.dialog is Dialog.OpenLink || Ui.dialog is Dialog.SharePass)) Ui.dialog = null
            })
            else -> ({})
        }
        NexApp.main.post(run)
    }

    private fun state(o: JSONObject, v: List<Account>) {
        english = o.getBoolean("english")
        theme = o.getInt("theme")
        list = o.getBoolean("list")
        mobileOn = mobile
        updates = o.getBoolean("updates")
        version = o.getString("version")
        accounts = v
        val guests = o.getJSONArray("guests").let { a -> List(a.length()) { a.getLong(it) } }
        transfers.keys.retainAll(v.mapTo(HashSet()) { it.id } + guests)
        watched.keys.retainAll(v.mapTo(HashSet()) { it.id })
        val p = o.getString("phase")
        val who = o.getLong("current")
        if (who != current || p == "main" && phase != "main") reset()
        val acc = o.getLong("account")
        if (acc != account) shares = emptyList()
        account = acc
        guest = o.str("guest")
        if (p == "login" && phase != "login") login.apply { step = "phone"; busy = false; error = ""; online = false }
        current = who
        phase = p
    }

    private fun login(o: JSONObject) {
        val l = login
        when (val s = o.getString("step")) {
            "online" -> l.online = true
            "qr" -> { l.qr = o.getJSONArray("rows").let { a -> List(a.length()) { a.getString(it) } }; l.error = "" }
            "code" -> { l.byApp = o.getBoolean("app"); l.step = s; l.busy = false; l.error = ""; l.asked = System.currentTimeMillis() }
            "password" -> { l.hint = o.getString("hint"); l.step = s; l.busy = false; l.error = "" }
            "vault" -> l.step = s
            "error" -> { l.error = o.getString("text"); l.busy = false }
            "failed" -> { l.error = o.getString("text"); l.busy = false; l.online = false; if (l.step != "phone") l.step = "phone" }
        }
    }

    private fun side(who: Long, o: JSONObject) {
        // Shares have no folders to back up.
        if (accounts.any { it.id == who }) watch(who, o)
        if (who != current) return
        albums = o.getJSONArray("albums").map { Album(it.getString(0), it.getString(1), it.getInt(2)) }
        files = o.getLong("files")
        bytes = o.getLong("bytes")
        cats = o.getJSONArray("cats").let { a -> List(a.length()) { a.getLong(it) } }
        encrypted = o.getBoolean("encrypted")
    }

    private fun watch(who: Long, o: JSONObject) {
        val b = o.getJSONArray("backups").map { Backup(it.getLong(0), it.getString(1), it.getLong(2)) }
        watched[who] = b.map { it.path }
        BackupJob.plan(watched.values.any { it.isNotEmpty() }, watched.size >= accounts.size)
        if (who == current) backups = b
    }

    private fun idle(v: Transfers) {
        if (v.failed > 0) note(false, "${v.failed} ${t("file lỗi, mở Truyền file để thử lại", "failed, open Transfers to retry")}")
        else if (v.done > 0) note(true, t("Đã truyền xong mọi file", "All transfers finished"))
        if (transfers.values.all { it.active + it.queued + it.paused + it.failed == 0 } && watched.size >= accounts.size) Folders.release(watched.values.flatten().toSet())
    }

    // ---- lifecycle ----

    private var left = 0L
    fun shown() {
        val away = SystemClock.elapsedRealtime() - left
        if (left > 0 && away > 3000) send("wake", "reconnect" to (away > 60_000 && !busy))
        TransferService.update()
    }
    fun hidden() {
        left = SystemClock.elapsedRealtime()
    }
}
