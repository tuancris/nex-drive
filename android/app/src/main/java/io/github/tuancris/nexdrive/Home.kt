package io.github.tuancris.nexdrive

import android.app.Activity
import android.net.Uri
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Calendar
import kotlinx.coroutines.delay

/** What is open on top of the lists. */
object Ui {
    /** add, sort, transfers, accounts, item, move, album, settings, backup. */
    var sheet by mutableStateOf<String?>(null)
    var item by mutableStateOf<Item?>(null)
    var dialog by mutableStateOf<Dialog?>(null)
    var search by mutableStateOf<Place?>(null)
    var viewer by mutableStateOf<Pair<List<Item>, Int>?>(null)
    var page by mutableStateOf<String?>(null)
    var shared by mutableStateOf<List<Uri>>(emptyList())
    /** A link is being made or opened. */
    var busy by mutableStateOf(false)
}

fun open(i: Item, all: List<Item>) {
    if (i.folder) return Nex.go(Place("folder", i.id, i.name))
    val v = all.filter { !it.folder }
    Ui.viewer = v to v.indexOf(i).coerceAtLeast(0)
}

@Composable
fun HomeScreen() {
    val c = LocalContext.current
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { if (it.isNotEmpty()) Folders.upload(c, it, Nex.here, true) }
    val tree = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { if (it != null) Folders.uploadTree(c, it, Nex.here) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    // The progress notification needs permission. Asking makes sense only once something is moving.
    LaunchedEffect(Nex.busy) {
        if (Nex.busy && Build.VERSION.SDK_INT >= 33 && !Nex.prefs.getBoolean("asked", false)) {
            Nex.prefs.edit().putBoolean("asked", true).apply()
            ask.launch(android.Manifest.permission.POST_NOTIFICATIONS)
        }
    }
    LaunchedEffect(Ui.shared) {
        val v = Ui.shared
        if (v.isNotEmpty()) {
            Ui.shared = emptyList()
            Folders.upload(c, v, "", false)
        }
    }
    // Height of the bars at the bottom; messages stay above them.
    var bottom by remember { mutableIntStateOf(0) }
    // Three seconds for every message, unless the phone's accessibility settings ask for more.
    val access = LocalAccessibilityManager.current
    LaunchedEffect(Nex.note) {
        val n = Nex.note ?: return@LaunchedEffect
        delay(access?.calculateRecommendedTimeoutMillis(3000, containsIcons = true, containsText = true, containsControls = n.action != null) ?: 3000)
        Nex.close(n)
    }
    BackHandler { if (!Nex.back()) (c as Activity).moveTaskToBack(true) }

    Box(Modifier.fillMaxSize().background(th.bg)) {
        Column(Modifier.fillMaxSize()) {
            val p = Nex.place
            Box(Modifier.weight(1f)) {
                when {
                    p != null -> Files(p)
                    Nex.tab == "albums" -> Albums()
                    else -> Menu()
                }
            }
            Column(Modifier.onSizeChanged { bottom = it.height }) {
                AnimatedVisibility(Nex.now.busy || Nex.now.paused > 0, enter = expandVertically(), exit = shrinkVertically()) { MiniBar() }
                if (Nex.sel.isNotEmpty()) Actions() else if (Nex.guest != null) GuestTabs() else Tabs()
            }
        }
        if (Nex.locked) Unlock()
        else if (Lock.create) {
            BackHandler { Lock.create = false }
            Box(Modifier.fillMaxSize().background(th.bg).clickable(enabled = false) {}) { KeyForm(true) }
        }
        Ui.search?.let { Search(it) }
        Ui.page?.let { when (it) { "settings" -> Settings(); "shares" -> SharesPage(); else -> BackupPage() } }
        Ui.viewer?.let { (v, i) -> Viewer(v, i) }
        AnimatedContent(
            Nex.note, Modifier.align(Alignment.BottomCenter).padding(bottom = with(LocalDensity.current) { bottom.toDp() }),
            transitionSpec = { fadeIn(tween(150)) togetherWith fadeOut(tween(150)) }, label = "message",
        ) { if (it != null) Message(it) else Box(Modifier.fillMaxWidth()) }
    }
    when (Ui.sheet) {
        "add" -> AddSheet({ pick.launch(it) }, { tree.launch(null) })
        "sort" -> SortSheet()
        "transfers" -> TransfersSheet()
        "accounts" -> AccountsSheet()
        "item" -> Ui.item?.let { ItemSheet(it) }
        "share" -> Ui.item?.let { SendSheet(it) }
        "move" -> MoveSheet()
        "album" -> AlbumSheet()
    }
    Ui.dialog?.let { Dialogs(it) }
}

/** A short message in the colors of the app. */
@Composable
private fun Message(n: Note) {
    val s = RoundedCornerShape(16.dp)
    Row(
        Modifier.padding(horizontal = 16.dp, vertical = 10.dp).fillMaxWidth().shadow(10.dp, s).clip(s).background(th.card).border(1.dp, th.line, s).heightIn(min = 50.dp).padding(start = 14.dp, end = 8.dp, top = 6.dp, bottom = 6.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Ico(if (n.ok) R.drawable.i_checkmark_circle_f else R.drawable.i_warning_f, tint = if (n.ok) th.ok else th.danger, size = 22.dp)
        Txt(n.text, Modifier.weight(1f).padding(horizontal = 12.dp, vertical = 4.dp), size = 14.sp, weight = FontWeight.Medium, lines = 4)
        // Only once: the button can still be touched while the message fades out.
        n.action?.let { Link(it) { if (Nex.note === n) { Nex.close(n); n.run() } } }
    }
}

// ---- bottom ----

@Composable
private fun Tabs() {
    Column(Modifier.background(if (th.dark) th.side else th.bg)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(th.line))
        Row(Modifier.fillMaxWidth().navigationBarsPadding().height(64.dp), verticalAlignment = Alignment.CenterVertically) {
            Tab("files", t("File", "Files"), R.drawable.i_folder, R.drawable.i_folder_f)
            Tab("photos", t("Ảnh", "Photos"), R.drawable.i_image, R.drawable.i_image_f)
            Box(Modifier.weight(1f), Alignment.Center) {
                val label = t("Thêm mới", "Add")
                Box(
                    Modifier.size(52.dp).clip(RoundedCornerShape(18.dp)).background(brand).clickable { Ui.sheet = "add" }.semantics { contentDescription = label },
                    Alignment.Center,
                ) { Ico(R.drawable.i_add, tint = Color.White, size = 26.dp) }
            }
            Tab("albums", t("Bộ sưu tập", "Collections"), R.drawable.i_collections, R.drawable.i_collections)
            Tab("menu", "Menu", R.drawable.i_navigation_f, R.drawable.i_navigation_f)
        }
    }
}

/** Inside somebody else's share. */
@Composable
private fun GuestTabs() {
    Column(Modifier.background(if (th.dark) th.side else th.bg)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(th.line))
        Row(Modifier.fillMaxWidth().navigationBarsPadding().height(64.dp).padding(end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Tab("files", t("File", "Files"), R.drawable.i_folder, R.drawable.i_folder_f)
            Tab("photos", t("Ảnh", "Photos"), R.drawable.i_image, R.drawable.i_image_f)
            Btn(t("Lưu vào kho", "Save to library"), Modifier.padding(start = 8.dp), R.drawable.i_upload, enabled = Nex.files > 0) { Nex.keep(emptyList()) }
        }
    }
}

@Composable
private fun GuestBar() = Row(Modifier.fillMaxWidth().padding(start = 6.dp, end = 8.dp, top = 8.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
    IconBtn(R.drawable.i_dismiss, t("Về kho của tôi", "Back to my library")) { Nex.leave() }
    Column(Modifier.weight(1f).padding(horizontal = 6.dp)) {
        Txt(Nex.guest ?: "", size = 17.sp, weight = FontWeight.Bold, lines = 1)
        Txt("${t("Được chia sẻ với bạn", "Shared with you")} · ${Nex.files} ${t("file", if (Nex.files == 1L) "file" else "files")} · ${human(Nex.bytes)}", size = 12.5.sp, color = th.sub, lines = 1)
    }
    SyncDot()
    IconBtn(R.drawable.i_search, t("Tìm file", "Search files"), size = 22.dp) { Ui.search = Place("search") }
}

@Composable
private fun androidx.compose.foundation.layout.RowScope.Tab(id: String, label: String, icon: Int, full: Int) {
    val on = Nex.tab == id
    Column(
        Modifier.weight(1f).clip(RoundedCornerShape(16.dp)).clickable { Nex.show(id) }.padding(vertical = 8.dp).semantics { selected = on },
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Ico(if (on) full else icon, tint = if (on) th.accent else th.sub, size = 24.dp)
        Txt(label, size = 11.sp, color = if (on) th.accent else th.sub, weight = if (on) FontWeight.SemiBold else FontWeight.Normal, lines = 1)
    }
}

/** Stays while files are moving, and in amber while they are paused, so a paused queue is never out of sight. */
@Composable
private fun MiniBar() {
    val v = Nex.now
    if (!v.busy && v.paused > 0) return Row(
        Modifier.fillMaxWidth().background(th.star.copy(alpha = 0.16f)).clickable { Ui.sheet = "transfers" }.padding(start = 18.dp, end = 8.dp, top = 4.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Ico(R.drawable.i_pause, tint = th.star, size = 20.dp)
        Spacer(Modifier.width(12.dp))
        Txt(pausedText(v.paused), Modifier.weight(1f), size = 13.sp, lines = 1, weight = FontWeight.Medium)
        Link(t("Tiếp tục", "Resume")) { Nex.send("resume", "id" to null) }
    }
    val left = v.active + v.queued
    Column(Modifier.fillMaxWidth().background(th.sel).clickable { Ui.sheet = "transfers" }) {
        Row(Modifier.padding(horizontal = 18.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
            Ico(R.drawable.i_cloud_bidirectional, tint = th.accent, size = 20.dp)
            Spacer(Modifier.width(12.dp))
            val s = if (v.flood > 0) rest(v.flood)
            else "${t("Đang truyền", "Transferring")} $left ${t("file", if (left == 1) "file" else "files")} · ${human(v.rows.sumOf { it.speed })}/s"
            Txt(s, Modifier.weight(1f), size = 13.sp, lines = 1, weight = FontWeight.Medium)
            Ico(R.drawable.i_chevron_right, tint = th.sub, size = 18.dp)
        }
        Bar(v.progress(), Modifier.fillMaxWidth())
    }
}

@Composable
private fun Actions() {
    val trash = Nex.place?.view == "trash"
    val v = Nex.picked()
    val ids = Nex.sel.toList()
    Row(Modifier.fillMaxWidth().background(if (th.dark) th.side else th.bg).navigationBarsPadding().height(64.dp), Arrangement.SpaceEvenly, Alignment.CenterVertically) {
        if (trash) {
            Act(R.drawable.i_arrow_undo, t("Khôi phục", "Restore")) { Nex.restore(ids) }
            Act(R.drawable.i_delete, t("Xoá vĩnh viễn", "Delete forever"), th.danger) { askPurge(ids) }
        } else if (Nex.guest != null) {
            val save = saver()
            Act(R.drawable.i_arrow_download, t("Tải xuống", "Download")) { save(ids); Nex.sel.clear() }
            Act(R.drawable.i_upload, t("Lưu vào kho", "Save to library")) { Nex.keep(ids) }
        } else {
            val save = saver()
            Act(R.drawable.i_arrow_download, t("Tải xuống", "Download")) { save(ids); Nex.sel.clear() }
            Act(R.drawable.i_share_android_f, t("Chia sẻ", "Share")) { askShare(v) }
            val on = v.isNotEmpty() && v.all { it.starred }
            Act(if (on) R.drawable.i_star else R.drawable.i_star_regular, if (on) t("Bỏ sao", "Unstar") else t("Gắn sao", "Star")) { Nex.send("star", "ids" to ids, "on" to !on); Nex.sel.clear() }
            Act(R.drawable.i_folder_arrow_right, t("Chuyển", "Move")) { Nex.send("folders"); Ui.sheet = "move" }
            Act(R.drawable.i_collections, t("Sưu tập", "Collect")) { Ui.sheet = "album" }
            Act(R.drawable.i_delete, t("Xoá", "Delete"), th.danger) { Nex.trash(ids) }
        }
    }
}

@Composable
private fun androidx.compose.foundation.layout.RowScope.Act(icon: Int, label: String, tint: Color = th.text, on: () -> Unit) =
    Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).clickable(onClick = on).padding(vertical = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Ico(icon, tint = tint)
        Txt(label, size = 11.sp, color = tint, lines = 1)
    }

/** Saves into Download/NexDrive. Android 9 and 10 ask first. */
@Composable
fun saver(): (List<String>) -> Unit {
    var later by remember { mutableStateOf(emptyList<String>()) }
    val go = { ids: List<String> ->
        Nex.send("download", "ids" to ids, "dir" to Folders.out.path)
        Nex.note(true, t("Đang tải về Download/NexDrive", "Saving to Download/NexDrive"))
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { if (it) go(later) }
    return { ids -> if (Folders.canSave()) go(ids) else { later = ids; ask.launch(android.Manifest.permission.WRITE_EXTERNAL_STORAGE) } }
}

// ---- top ----

@Composable
fun Avatar(name: String, size: Int = 36) =
    Box(Modifier.size(size.dp).clip(CircleShape).background(brand), Alignment.Center) {
        Txt((name.firstOrNull() ?: 'N').uppercase(), color = Color.White, weight = FontWeight.Bold, size = (size * 0.42f).sp)
    }

@Composable
private fun SearchPill() {
    val label = t("Tìm file, gõ không dấu cũng được", "Search files")
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 6.dp).clip(RoundedCornerShape(26.dp)).background(if (th.dark) th.card else th.side)
            .clickable { Ui.search = Place("search") }.height(52.dp).padding(start = 16.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Ico(R.drawable.i_search, tint = th.sub, size = 21.dp)
        Spacer(Modifier.width(12.dp))
        Txt(label, Modifier.weight(1f), color = th.sub, lines = 1)
        SyncDot()
        Box(Modifier.clip(CircleShape).clickable { Ui.sheet = "accounts" }.semantics { contentDescription = t("Tài khoản", "Account") }) { Avatar(Nex.accounts.find { it.id == Nex.account }?.name ?: "N") }
    }
}

@Composable
private fun SyncDot() {
    val e = Nex.syncError
    when {
        Nex.syncing -> CircularProgressIndicator(Modifier.padding(12.dp).size(18.dp), th.accent, strokeWidth = 2.dp)
        e != null -> IconBtn(R.drawable.i_warning_f, t("Lỗi đồng bộ", "Sync problem"), tint = th.star, size = 20.dp) { Nex.note(false, e); Nex.send("sync") }
        else -> Box(Modifier.padding(12.dp)) { Ico(R.drawable.i_checkmark_circle_f, tint = th.ok, size = 18.dp, label = t("Đã đồng bộ", "In sync")) }
    }
}

private fun title(p: Place): String = when (p.view) {
    "photos" -> t("Ảnh & video", "Photos & videos")
    "recent" -> t("Gần đây", "Recent")
    "starred" -> t("Gắn sao", "Starred")
    "trash" -> t("Thùng rác", "Trash")
    "album" -> Nex.albums.find { it.id == p.arg }?.name ?: p.title
    else -> if (p.arg.isEmpty()) t("Tất cả file", "All files") else p.crumbs.lastOrNull()?.second ?: p.title
}

@Composable
private fun SelectBar(p: Place) =
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
        IconBtn(R.drawable.i_dismiss, t("Bỏ chọn", "Clear selection")) { Nex.sel.clear() }
        Txt("${Nex.sel.size} ${t("đã chọn", "selected")}", Modifier.weight(1f).padding(start = 6.dp), size = 18.sp, weight = FontWeight.SemiBold)
        IconBtn(R.drawable.i_select_all_on, t("Chọn tất cả", "Select all")) {
            val all = p.items.orEmpty().map { it.id }
            val done = Nex.sel.size == all.size
            Nex.sel.clear()
            if (!done) Nex.sel.addAll(all)
        }
    }

@Composable
private fun TitleBar(p: Place) {
    val root = p.view == "folder" && p.arg.isEmpty() || p.view == "photos"
    Column {
        Row(Modifier.fillMaxWidth().padding(start = if (root) 18.dp else 6.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (!root) IconBtn(R.drawable.i_arrow_left, t("Quay lại", "Back")) { Nex.back() }
            Txt(title(p), Modifier.weight(1f).padding(start = if (root) 0.dp else 4.dp), size = 20.sp, weight = FontWeight.Bold, lines = 1)
            when (p.view) {
                "trash" -> if (!p.items.isNullOrEmpty()) Link(t("Dọn sạch", "Empty"), color = th.danger) { askEmpty() }
                "photos", "recent" -> Spacer(Modifier.height(46.dp))
                else -> {
                    IconBtn(R.drawable.i_text_sort_ascending, t("Sắp xếp", "Sort"), tint = th.sub, size = 22.dp) { Ui.sheet = "sort" }
                    IconBtn(if (Nex.list) R.drawable.i_grid else R.drawable.i_apps_list, if (Nex.list) t("Xem dạng lưới", "Grid view") else t("Xem dạng danh sách", "List view"), tint = th.sub, size = 22.dp) { Nex.send("set", "list" to !Nex.list) }
                }
            }
            if (p.view == "album" && Nex.guest == null) IconBtn(R.drawable.i_more_vertical_f, t("Thêm", "More"), tint = th.sub, size = 20.dp) { Ui.dialog = Dialog.AlbumMenu(p.arg, title(p)) }
        }
        if (p.view == "folder" && p.crumbs.size > 1) {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Crumb(t("Tất cả file", "All files")) { Nex.show("files"); Nex.show("files") }
                p.crumbs.dropLast(1).forEach { (id, name) ->
                    Ico(R.drawable.i_chevron_right, tint = th.sub, size = 14.dp)
                    Crumb(name) {
                        val s = Nex.stacks[Nex.tab]!!
                        val at = s.indexOfLast { it.view == "folder" && it.arg == id }
                        if (at >= 0) { while (s.size > at + 1) s.removeAt(s.lastIndex); Nex.reload() } else Nex.go(Place("folder", id, name))
                    }
                }
            }
        }
    }
}

@Composable
private fun Crumb(s: String, on: () -> Unit) = Box(Modifier.clip(RoundedCornerShape(8.dp)).clickable(onClick = on).padding(horizontal = 6.dp, vertical = 5.dp)) { Txt(s, color = th.sub, size = 13.sp) }

// ---- lists ----

/** Rows of a list: a month heading or an item. */
private sealed interface Cell
private class Month(val s: String) : Cell
private class One(val i: Item) : Cell

private fun months(v: List<Item>): List<Cell> {
    val c = Calendar.getInstance()
    var last = ""
    val out = ArrayList<Cell>(v.size + 24)
    for (i in v) {
        c.timeInMillis = i.mtime * 1000
        val m = "%02d/%d".format(c.get(Calendar.MONTH) + 1, c.get(Calendar.YEAR))
        if (m != last) { out.add(Month(m)); last = m }
        out.add(One(i))
    }
    return out
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Files(p: Place, top: Boolean = true) {
    val items = p.items
    var pulled by remember { mutableStateOf(false) }
    LaunchedEffect(pulled, Nex.syncing) { if (pulled) { delay(700); if (!Nex.syncing) pulled = false } }
    LaunchedEffect(p) { if (p.items == null && p.seq == 0L) Nex.load(p) }
    Column(Modifier.fillMaxSize().then(if (top) Modifier.statusBarsPadding() else Modifier)) {
        if (top) {
            if (Nex.sel.isNotEmpty()) SelectBar(p) else if (Nex.guest != null) GuestBar() else SearchPill()
            TitleBar(p)
        }
        PullToRefreshBox(pulled, { pulled = true; Nex.send("sync") }, Modifier.weight(1f)) {
            when {
                items == null -> Box(Modifier.fillMaxSize())
                items.isEmpty() -> Empty(p)
                p.view == "photos" -> Photos(p, items)
                else -> Listing(p, items)
            }
        }
    }
}

@Composable
private fun Photos(p: Place, items: List<Item>) {
    val cells = remember(items) { months(items) }
    LazyVerticalGrid(
        GridCells.Adaptive(104.dp), state = p.grid, contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 20.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        items(cells, { if (it is One) it.i.id else "m" + (it as Month).s }, { if (it is Month) GridItemSpan(maxLineSpan) else GridItemSpan(1) }, { it is Month }) {
            if (it is Month) Txt(it.s, Modifier.padding(start = 4.dp, top = 16.dp, bottom = 8.dp), size = 15.sp, weight = FontWeight.SemiBold)
            else Photo((it as One).i, items)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Modifier.tap(i: Item, all: List<Item>): Modifier {
    val h = LocalHapticFeedback.current
    val on = i.id in Nex.sel
    return semantics { selected = on; contentDescription = i.name }.combinedClickable(
        onLongClick = { h.performHapticFeedback(HapticFeedbackType.LongPress); if (on) Nex.sel.remove(i.id) else Nex.sel.add(i.id) },
        onClick = { if (Nex.sel.isEmpty()) open(i, all) else if (on) Nex.sel.remove(i.id) else Nex.sel.add(i.id) },
    )
}

@Composable
private fun Check(on: Boolean, modifier: Modifier = Modifier) =
    Box(modifier.size(24.dp).clip(CircleShape).background(if (on) th.accent else Color.Black.copy(alpha = 0.28f)).border(1.5.dp, Color.White, CircleShape), Alignment.Center) {
        if (on) Ico(R.drawable.i_checkmark, tint = Color.White, size = 15.dp)
    }

@Composable
private fun Photo(i: Item, all: List<Item>) {
    val on = i.id in Nex.sel
    Box(Modifier.aspectRatio(1f).clip(RoundedCornerShape(10.dp)).background(if (th.dark) th.card else th.side).tap(i, all)) {
        Art(i, 40.dp)
        if (i.kind == 2) Box(Modifier.align(Alignment.BottomEnd).padding(6.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.45f)).padding(5.dp)) { Ico(R.drawable.i_play, tint = Color.White, size = 13.dp) }
        if (i.starred) Ico(R.drawable.i_star, Modifier.align(Alignment.BottomStart).padding(6.dp), Color(0xFFF6B73C), 16.dp)
        if (on) Box(Modifier.fillMaxSize().background(th.accent.copy(alpha = 0.3f)))
        if (Nex.sel.isNotEmpty()) Check(on, Modifier.align(Alignment.TopEnd).padding(6.dp))
    }
}

/** The picture of a file: its thumbnail if there is one, otherwise the icon of its type. */
@Composable
fun Art(i: Item, icon: androidx.compose.ui.unit.Dp, modifier: Modifier = Modifier) {
    val th = if (i.cat in 1..2 || i.cat == 4) remember(i.id) { Thumbs.of(i.id) } else null
    val b = th?.image
    Box(modifier.fillMaxSize(), Alignment.Center) {
        if (b != null) Image(b, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = if (i.cat == 4) Alignment.TopCenter else Alignment.Center)
        else Pic(iconOf(i), icon)
    }
}

@Composable
private fun Listing(p: Place, items: List<Item>) {
    val root = p.view == "folder" && p.arg.isEmpty() && Nex.tab == "files" && Nex.guest == null
    val dirs = remember(items) { items.filter { it.folder } }
    val files = remember(items) { items.filter { !it.folder } }
    val list = Nex.list
    LazyVerticalGrid(
        if (list) GridCells.Fixed(1) else GridCells.Adaptive(158.dp), Modifier.fillMaxSize(), p.grid,
        PaddingValues(start = if (list) 0.dp else 16.dp, end = if (list) 0.dp else 16.dp, top = 6.dp, bottom = 20.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(if (list) 0.dp else 12.dp),
    ) {
        if (root) item("chips", { GridItemSpan(maxLineSpan) }) {
            Chips(Modifier.padding(horizontal = if (list) 16.dp else 0.dp).padding(bottom = 4.dp))
        }
        if (list) items(items, { it.id }, contentType = { "row" }) { Line(it, items) }
        else {
            items(dirs, { it.id }, contentType = { "dir" }) { Dir(it, items) }
            // Files start on a row of their own.
            if (dirs.isNotEmpty() && files.isNotEmpty()) item("gap", { GridItemSpan(maxLineSpan) }) { Spacer(Modifier.height(0.dp)) }
            items(files, { it.id }, contentType = { "file" }) { Card(it, items) }
        }
    }
}

/** Three equal shortcuts across the screen, so none is cut off or wrapped. */
@Composable
private fun Chips(modifier: Modifier) = Row(modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
    Chip(R.drawable.c_history, t("Gần đây", "Recent"), "recent")
    Chip(R.drawable.c_star, t("Gắn sao", "Starred"), "starred")
    Chip(R.drawable.c_delete, t("Thùng rác", "Trash"), "trash")
}

@Composable
private fun androidx.compose.foundation.layout.RowScope.Chip(icon: Int, label: String, view: String) {
    val s = RoundedCornerShape(14.dp)
    Row(
        Modifier.weight(1f).clip(s).background(th.card).border(1.dp, th.line, s).clickable { Nex.go(Place(view)) }.heightIn(min = 42.dp).padding(horizontal = 6.dp),
        Arrangement.Center, Alignment.CenterVertically,
    ) {
        Pic(icon, 18.dp)
        Txt(label, Modifier.padding(start = 6.dp), size = 13.5.sp, weight = FontWeight.Medium, lines = 1)
    }
}

@Composable
private fun Modifier.card(on: Boolean): Modifier {
    val s = RoundedCornerShape(16.dp)
    return clip(s).background(if (on) th.sel else th.card).border(if (on) 1.5.dp else 1.dp, if (on) th.accent else th.line, s)
}

@Composable
private fun More(i: Item) = IconBtn(R.drawable.i_more_vertical_f, "${t("Tuỳ chọn", "Options")}: ${i.name}", Modifier.size(40.dp), th.sub, 18.dp) { Ui.item = i; Ui.sheet = "item" }

@Composable
private fun Dir(i: Item, all: List<Item>) {
    val on = i.id in Nex.sel
    Row(Modifier.fillMaxWidth().card(on).tap(i, all).height(60.dp).padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Pic(R.drawable.c_folder, 30.dp)
        Txt(i.name, Modifier.weight(1f).padding(start = 10.dp), size = 14.sp, weight = FontWeight.SemiBold, lines = 1)
        if (Nex.sel.isEmpty()) More(i) else Check(on, Modifier.padding(end = 10.dp))
    }
}

@Composable
private fun Card(i: Item, all: List<Item>) {
    val on = i.id in Nex.sel
    Column(Modifier.fillMaxWidth().card(on).tap(i, all)) {
        Box(Modifier.fillMaxWidth().padding(6.dp).aspectRatio(1.35f).clip(RoundedCornerShape(11.dp)).background(catColors[i.cat].copy(alpha = if (th.dark) 0.13f else 0.09f))) {
            Art(i, 52.dp)
            if (i.kind == 2) Box(Modifier.align(Alignment.Center).clip(CircleShape).background(Color.Black.copy(alpha = 0.45f)).padding(9.dp)) { Ico(R.drawable.i_play, tint = Color.White, size = 18.dp) }
            if (i.starred) Ico(R.drawable.i_star, Modifier.align(Alignment.TopStart).padding(7.dp), Color(0xFFF6B73C), 17.dp)
            if (Nex.sel.isNotEmpty()) Check(on, Modifier.align(Alignment.TopEnd).padding(7.dp))
        }
        Row(Modifier.padding(start = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Txt(i.name, size = 14.sp, weight = FontWeight.SemiBold, lines = 1)
                Txt(human(i.size), size = 12.sp, color = th.sub, lines = 1)
                Txt(stamp(i.created), size = 12.sp, color = th.sub, lines = 1)
            }
            More(i)
        }
    }
}

@Composable
private fun Line(i: Item, all: List<Item>) {
    val on = i.id in Nex.sel
    Row(Modifier.fillMaxWidth().background(if (on) th.sel else Color.Transparent).tap(i, all).padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(46.dp).clip(RoundedCornerShape(11.dp)).background(catColors[i.cat].copy(alpha = if (th.dark) 0.13f else 0.09f))) { Art(i, 28.dp) }
        Column(Modifier.weight(1f).padding(start = 14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Txt(i.name, Modifier.weight(1f, false), weight = FontWeight.Medium, lines = 1)
                if (i.starred) Ico(R.drawable.i_star, Modifier.padding(start = 6.dp), Color(0xFFF6B73C), 14.dp)
            }
            Txt(if (i.folder) stamp(i.created) else "${human(i.size)} · ${stamp(i.created)}", size = 12.5.sp, color = th.sub, lines = 1)
        }
        if (Nex.sel.isEmpty()) More(i) else Check(on, Modifier.padding(end = 14.dp))
    }
}

@Composable
private fun Empty(p: Place) {
    val (icon, a, b) = if (Nex.guest != null && p.view != "search") Triple(R.drawable.c_people, t("Chưa có file nào", "No files yet"), t("Danh sách đang được tải về, hoặc người chia sẻ vẫn đang đưa file lên.", "The list is still loading, or the owner is still adding files.")) else when (p.view) {
        "photos" -> Triple(R.drawable.c_image, t("Chưa có ảnh hay video", "No photos or videos yet"), t("Bật tự sao lưu để ảnh mới chụp tự lên đây.", "Turn on camera backup and new photos arrive by themselves."))
        "recent" -> Triple(R.drawable.c_history, t("Chưa có gì gần đây", "Nothing recent"), "")
        "starred" -> Triple(R.drawable.c_star, t("Chưa gắn sao mục nào", "Nothing starred"), t("Gắn sao những thứ hay dùng để tìm nhanh.", "Star the things you use often."))
        "album" -> Triple(R.drawable.c_collections, t("Bộ sưu tập đang trống", "This collection is empty"), t("Chọn file rồi bấm Sưu tập để thêm vào đây.", "Select files and tap Collect to add them."))
        "trash" -> Triple(R.drawable.c_delete, t("Thùng rác trống", "Trash is empty"), "")
        "search" -> Triple(R.drawable.c_folder, t("Không tìm thấy gì", "Nothing found"), t("Thử từ khoá ngắn hơn.", "Try a shorter keyword."))
        else -> Triple(R.drawable.c_folder, if (p.arg.isEmpty()) t("Kho đang trống", "Your vault is empty") else t("Thư mục trống", "This folder is empty"), t("Tải ảnh, video hay tài liệu lên để bắt đầu.", "Upload photos, videos or documents to get started."))
    }
    // Scrollable, so that pulling down to sync works here too.
    LazyVerticalGrid(GridCells.Fixed(1), Modifier.fillMaxSize()) {
        if (p.view == "folder" && p.arg.isEmpty() && Nex.tab == "files" && Nex.guest == null) item {
            Chips(Modifier.padding(horizontal = 16.dp, vertical = 6.dp))
        }
        item {
            Column(Modifier.fillMaxWidth().padding(horizontal = 40.dp, vertical = 72.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Pic(icon, 84.dp)
                Txt(a, Modifier.padding(top = 18.dp), size = 18.sp, weight = FontWeight.SemiBold, align = TextAlign.Center)
                if (b.isNotEmpty()) Txt(b, Modifier.padding(top = 6.dp), color = th.sub, align = TextAlign.Center)
                if (p.view == "folder" && Nex.guest == null) Btn(t("Tải lên", "Upload"), Modifier.padding(top = 22.dp), R.drawable.i_upload) { Ui.sheet = "add" }
                if (p.view == "photos" && Nex.guest == null) Btn(t("Tự sao lưu ảnh", "Back up photos"), Modifier.padding(top = 22.dp), R.drawable.i_camera_f) { Ui.page = "backup" }
            }
        }
    }
}

// ---- search ----

@Composable
private fun Search(p: Place) {
    var v by remember { mutableStateOf(TextFieldValue("")) }
    val focus = remember { FocusRequester() }
    var hits by remember { mutableStateOf<Place?>(null) }
    LaunchedEffect(Unit) { focus.requestFocus() }
    LaunchedEffect(v.text) {
        if (v.text.isBlank()) { hits = null; return@LaunchedEffect }
        delay(120)
        val n = Place("search", v.text.trim())
        // Keep the old results until the new ones are here.
        Nex.load(n)
        while (n.items == null) delay(16)
        hits = n
    }
    BackHandler { Ui.search = null }
    Column(Modifier.fillMaxSize().background(th.bg).clickable(enabled = false) {}.statusBarsPadding()) {
        Row(Modifier.padding(start = 6.dp, end = 16.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconBtn(R.drawable.i_arrow_left, t("Quay lại", "Back")) { Ui.search = null }
            Field(v, { v = it }, t("Tìm file, gõ không dấu cũng được", "Search files"), Modifier.weight(1f).focusRequester(focus), size = 16.sp, keys = KeyboardOptions(imeAction = ImeAction.Search)) {
                if (v.text.isNotEmpty()) IconBtn(R.drawable.i_dismiss, t("Xoá tìm kiếm", "Clear search"), tint = th.sub, size = 18.dp) { v = TextFieldValue("") }
            }
        }
        hits?.items?.let { r ->
            if (r.isEmpty()) Empty(p) else {
                Txt("${r.size} ${t("kết quả", if (r.size == 1) "result" else "results")}", Modifier.padding(horizontal = 18.dp, vertical = 6.dp), color = th.sub, size = 13.sp)
                LazyVerticalGrid(GridCells.Fixed(1), Modifier.fillMaxSize()) {
                    items(r, { it.id }) { i ->
                        Row(
                            Modifier.fillMaxWidth().clickable { if (i.folder) { Ui.search = null; Nex.tab = "files"; Nex.go(Place("folder", i.id, i.name)) } else open(i, r) }.padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(Modifier.size(46.dp).clip(RoundedCornerShape(11.dp)).background(catColors[i.cat].copy(alpha = 0.1f))) { Art(i, 28.dp) }
                            Column(Modifier.weight(1f).padding(start = 14.dp)) {
                                Txt(i.name, weight = FontWeight.Medium, lines = 1)
                                Txt(if (i.folder) t("Thư mục", "Folder") else "${human(i.size)} · ${stamp(i.created)}", size = 12.5.sp, color = th.sub, lines = 1)
                            }
                            More(i)
                        }
                    }
                }
            }
        }
    }
}
