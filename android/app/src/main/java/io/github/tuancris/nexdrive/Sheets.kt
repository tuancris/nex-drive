package io.github.tuancris.nexdrive

import android.content.Context
import android.content.Intent
import android.webkit.MimeTypeMap
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.FileProvider
import kotlinx.coroutines.delay
import java.io.File

sealed interface Dialog {
    class Confirm(val title: String, val text: String, val yes: String, val danger: Boolean = true, val run: () -> Unit) : Dialog
    class Prompt(val title: String, val hint: String, val yes: String, val text: String = "", val run: (String) -> Unit) : Dialog
    class Info(val i: Item) : Dialog
    class AlbumMenu(val id: String, val name: String) : Dialog
    class Send(val i: Item, val share: Boolean) : Dialog
    class NewShare(val ids: List<String>, val name: String) : Dialog
    class Shared(val id: String) : Dialog
    class OpenLink(val link: String) : Dialog
    class SharePass(val link: String, val wrong: Boolean) : Dialog
}

fun askPurge(ids: List<String>) {
    Ui.dialog = Dialog.Confirm(t("Xoá vĩnh viễn?", "Delete forever?"), "${ids.size} ${t("mục sẽ bị xoá khỏi Telegram và không lấy lại được.", "item(s) will be removed from Telegram for good.")}", t("Xoá vĩnh viễn", "Delete forever")) {
        Nex.send("purge", "ids" to ids)
        Nex.sel.clear()
    }
}
fun askEmpty() {
    Ui.dialog = Dialog.Confirm(t("Dọn sạch thùng rác?", "Empty trash?"), t("Mọi thứ trong thùng rác sẽ bị xoá khỏi Telegram và không lấy lại được.", "Everything in the trash will be removed from Telegram for good."), t("Dọn sạch", "Empty trash")) { Nex.send("empty_trash") }
}
private fun askFolder(parent: String) {
    Ui.dialog = Dialog.Prompt(t("Thư mục mới", "New folder"), t("Tên thư mục", "Folder name"), t("Tạo", "Create")) { Nex.send("mkdir", "name" to it, "parent" to parent) }
}
fun askAlbum(ids: List<String>) {
    Ui.dialog = Dialog.Prompt(t("Bộ sưu tập mới", "New collection"), t("Tên bộ sưu tập", "Collection name"), t("Tạo", "Create")) { Nex.send("album_new", "name" to it, "ids" to ids); Nex.sel.clear() }
}
private fun askRename(i: Item) {
    Ui.dialog = Dialog.Prompt(t("Đổi tên", "Rename"), t("Tên mới", "New name"), t("Lưu", "Save"), i.name) { Nex.send("rename", "id" to i.id, "name" to it) }
}

private fun close() {
    Ui.sheet = null
}

@Composable
fun Title(s: String) = Txt(s, Modifier.padding(horizontal = 20.dp, vertical = 8.dp), size = 18.sp, weight = FontWeight.Bold)

@Composable
fun AddSheet(pick: (Array<String>) -> Unit, tree: () -> Unit) = Sheet(::close) {
    MenuRow(R.drawable.c_image, t("Tải ảnh & video lên", "Upload photos & videos"), colored = true) { close(); pick(arrayOf("image/*", "video/*")) }
    MenuRow(R.drawable.f_other, t("Tải file lên", "Upload files"), colored = true) { close(); pick(arrayOf("*/*")) }
    MenuRow(R.drawable.c_folder, t("Tải cả thư mục lên", "Upload a whole folder"), colored = true) { close(); tree() }
    MenuRow(R.drawable.i_camera_f, t("Tự sao lưu ảnh mới chụp", "Back up new photos automatically"), tint = th.accent) { close(); Ui.page = "backup" }
    Box(Modifier.padding(horizontal = 20.dp, vertical = 6.dp).fillMaxWidth().heightIn(max = 1.dp))
    MenuRow(R.drawable.i_folder_add, t("Thư mục mới", "New folder")) { close(); askFolder(Nex.here) }
    MenuRow(R.drawable.i_collections, t("Bộ sưu tập mới", "New collection")) { close(); askAlbum(emptyList()) }
}

@Composable
fun SortSheet() = Sheet(::close) {
    Title(t("Sắp xếp", "Sort"))
    listOf(t("Tên", "Name"), t("Ngày tải lên", "Date uploaded"), t("Dung lượng", "Size"), t("Loại", "Type"), t("Ngày sửa file", "Date modified")).forEachIndexed { n, label ->
        val on = Nex.sort == n
        MenuRow(if (on) R.drawable.i_checkmark else R.drawable.i_text_sort_ascending, label, tint = if (on) th.accent else th.text, sub = if (on) if (Nex.desc) t("Giảm dần, bấm để đảo", "Descending, tap to reverse") else t("Tăng dần, bấm để đảo", "Ascending, tap to reverse") else null) {
            Nex.order(n, if (on) !Nex.desc else n == 1 || n == 2 || n == 4)
            if (!on) close()
        }
    }
}

@Composable
fun ItemSheet(i: Item) = Sheet(::close, true) {
    val save = saver()
    Row(Modifier.padding(start = 20.dp, end = 20.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Pic(iconOf(i), 40.dp)
        Column(Modifier.padding(start = 14.dp)) {
            Txt(i.name, weight = FontWeight.SemiBold, lines = 2)
            Txt(if (i.folder) t("Thư mục", "Folder") else "${human(i.size)} · ${stamp(i.created)}", size = 13.sp, color = th.sub)
        }
    }
    val one = listOf(i.id)
    if (i.trashed > 0) {
        MenuRow(R.drawable.i_arrow_undo, t("Khôi phục", "Restore")) { close(); Nex.restore(one) }
        MenuRow(R.drawable.i_delete, t("Xoá vĩnh viễn", "Delete forever"), tint = th.danger) { close(); askPurge(one) }
        return@Sheet
    }
    MenuRow(R.drawable.i_arrow_download, t("Tải xuống", "Download")) { close(); save(one) }
    val guest = Nex.guest != null
    if (guest) MenuRow(R.drawable.i_upload, t("Lưu vào kho của tôi", "Save to my library")) { close(); Nex.keep(one) }
    else MenuRow(R.drawable.i_share_android_f, t("Chia sẻ bằng link…", "Share with a link…")) { close(); askShare(listOf(i)) }
    if (!i.folder) {
        MenuRow(R.drawable.i_send_f, t("Gửi file qua app khác", "Send the file to another app")) { close(); Ui.dialog = Dialog.Send(i, true) }
        MenuRow(R.drawable.i_open, t("Mở bằng app khác", "Open with another app")) { close(); Ui.dialog = Dialog.Send(i, false) }
    }
    if (guest) {
        MenuRow(R.drawable.i_info, t("Chi tiết", "Details")) { close(); Ui.dialog = Dialog.Info(i) }
        return@Sheet
    }
    MenuRow(if (i.starred) R.drawable.i_star else R.drawable.i_star_regular, if (i.starred) t("Bỏ gắn sao", "Unstar") else t("Gắn sao", "Star")) { close(); Nex.send("star", "ids" to one, "on" to !i.starred) }
    MenuRow(R.drawable.i_rename, t("Đổi tên", "Rename")) { close(); askRename(i) }
    MenuRow(R.drawable.i_folder_arrow_right, t("Chuyển đến…", "Move to…")) { Nex.sel.clear(); Nex.sel.add(i.id); Nex.send("folders"); Ui.sheet = "move" }
    if (!i.folder) MenuRow(R.drawable.i_collections, t("Thêm vào bộ sưu tập…", "Add to collection…")) { Nex.sel.clear(); Nex.sel.add(i.id); Ui.sheet = "album" }
    val p = Nex.place
    if (p?.view == "album") MenuRow(R.drawable.i_subtract_circle, t("Bỏ khỏi bộ sưu tập", "Remove from collection")) { close(); Nex.send("album_items", "id" to p.arg, "ids" to one, "on" to false) }
    MenuRow(R.drawable.i_info, t("Chi tiết", "Details")) { close(); Ui.dialog = Dialog.Info(i) }
    MenuRow(R.drawable.i_delete, t("Chuyển vào thùng rác", "Move to trash"), tint = th.danger) { close(); Nex.trash(one) }
}

@Composable
fun MoveSheet() {
    val ids = remember { Nex.sel.toList() }
    val done = { Nex.sel.clear(); close() }
    Sheet(done, true) {
        Title(t("Chuyển đến", "Move to"))
        // Depth-first, without the folders being moved.
        val tree = remember(Nex.folders) {
            val kids = Nex.folders.groupBy { it.parent }
            val out = ArrayList<Triple<String, String, Int>>()
            fun walk(p: String, d: Int) {
                if (d < 40) kids[p].orEmpty().forEach { if (it.id !in ids) { out.add(Triple(it.id, it.name, d)); walk(it.id, d + 1) } }
            }
            walk("", 1)
            listOf(Triple("", t("Tất cả file", "All files"), 0)) + out
        }
        LazyColumn(Modifier.heightIn(max = 460.dp)) {
            items(tree, { it.first }) { (id, name, d) ->
                Row(
                    Modifier.fillMaxWidth().clickable { Nex.send("move", "ids" to ids, "parent" to id); Nex.note(true, "${t("Đã chuyển đến", "Moved to")} “$name”"); done() }
                        .padding(start = (20 + 18 * d.coerceAtMost(8)).dp, end = 20.dp, top = 11.dp, bottom = 11.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Pic(R.drawable.c_folder, 26.dp)
                    Txt(name, Modifier.padding(start = 12.dp), lines = 1)
                }
            }
        }
        MenuRow(R.drawable.i_folder_add, t("Thư mục mới", "New folder"), tint = th.accent) { done(); askFolder(Nex.here) }
    }
}

@Composable
fun AlbumSheet() {
    val ids = remember { Nex.sel.toList() }
    val done = { Nex.sel.clear(); close() }
    Sheet(done, true) {
        Title(t("Thêm vào bộ sưu tập", "Add to collection"))
        LazyColumn(Modifier.heightIn(max = 420.dp)) {
            items(Nex.albums, { it.id }) { a ->
                MenuRow(R.drawable.c_collections, a.name, colored = true, sub = "${a.count} ${t("file", if (a.count == 1) "file" else "files")}") {
                    Nex.send("album_items", "id" to a.id, "ids" to ids, "on" to true)
                    Nex.note(true, "${t("Đã thêm vào", "Added to")} “${a.name}”")
                    done()
                }
            }
        }
        MenuRow(R.drawable.i_add, t("Bộ sưu tập mới", "New collection"), tint = th.accent) { done(); askAlbum(ids) }
    }
}

@Composable
fun AccountsSheet() = Sheet(::close) {
    Title(t("Tài khoản", "Accounts"))
    Nex.accounts.forEach { a ->
        Row(Modifier.fillMaxWidth().clickable { close(); if (a.id != Nex.account || Nex.guest != null) Nex.send("switch", "id" to a.id) }.padding(horizontal = 20.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Avatar(a.name, 42)
            Column(Modifier.weight(1f).padding(start = 14.dp)) {
                Txt(a.name, weight = FontWeight.SemiBold, lines = 1)
                Txt(if (a.id == 0L) t("Chạy thử trên máy", "Local demo") else "+${a.phone}", size = 13.sp, color = th.sub)
            }
            if (a.id == Nex.account) Ico(R.drawable.i_checkmark_circle_f, tint = th.accent)
        }
    }
    MenuRow(R.drawable.i_person_add, t("Thêm tài khoản", "Add account")) { close(); Nex.send("login_start") }
    MenuRow(R.drawable.i_settings, t("Cài đặt", "Settings")) { close(); Ui.page = "settings" }
}

@Composable
fun TransfersSheet() = Sheet(::close, true) {
    val v = Nex.now
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        val left = v.active + v.queued
        val s = when {
            v.flood > 0 && v.busy -> rest(v.flood)
            v.busy -> "${t("Đang truyền", "Transferring")} $left · ${human(v.rows.sumOf { it.speed })}/s"
            v.failed > 0 -> "${v.failed} ${t("file lỗi", "failed")}"
            v.paused > 0 -> pausedText(v.paused)
            v.done > 0 -> t("Đã xong", "All done")
            else -> t("Truyền file", "Transfers")
        }
        Txt(s, Modifier.weight(1f), size = 18.sp, weight = FontWeight.Bold, lines = 1)
        if (v.done > 0) IconBtn(R.drawable.i_broom, t("Xoá mục đã xong", "Clear finished"), tint = th.sub, size = 20.dp) { Nex.send("clear_done") }
        if (v.busy) IconBtn(R.drawable.i_pause, t("Tạm dừng tất cả", "Pause all"), tint = th.sub, size = 20.dp) { Nex.send("pause", "id" to null) }
        else if (v.paused > 0) Btn(t("Tiếp tục", "Resume"), Modifier.padding(end = 8.dp), R.drawable.i_play) { Nex.send("resume", "id" to null) }
        else if (v.failed > 0) IconBtn(R.drawable.i_play, t("Tiếp tục tất cả", "Resume all"), tint = th.sub, size = 20.dp) { Nex.send("resume", "id" to null) }
    }
    if (!v.any) Txt(t("Chưa có file nào đang tải lên hay tải xuống.", "Nothing is being uploaded or downloaded."), Modifier.padding(20.dp), color = th.sub)
    LazyColumn(Modifier.heightIn(max = 520.dp)) {
        items(v.rows, { it.id }) { Row(it) }
    }
}

@Composable
private fun Row(x: Transfer) = Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
    Ico(if (x.up) R.drawable.i_upload else R.drawable.i_arrow_download, tint = if (x.state == 4) th.danger else if (x.state == 3) th.ok else th.accent, size = 22.dp)
    Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
        Txt(x.name, size = 14.sp, weight = FontWeight.Medium, lines = 1)
        val s = when (x.state) {
            0 -> t("Đang chờ", "Queued")
            1 -> if (x.done == 0L) t("Đang chuẩn bị…", "Preparing…") else if (x.up && x.done >= x.size) t("Đã tải lên, chờ Telegram nhận", "Uploaded, waiting for Telegram") else "${human(x.done)} / ${human(x.size)} · ${human(x.speed)}/s"
            2 -> "${t("Tạm dừng", "Paused")} · ${human(x.done)} / ${human(x.size)}"
            3 -> if (x.at > 0) "${human(x.size)} · ${stamp(x.at)}" else human(x.size)
            else -> x.error
        }
        Txt(s, size = 12.sp, color = if (x.state == 4) th.danger else th.sub, lines = 2)
        if (x.state in 1..2) Bar(x.done.toFloat() / x.size.coerceAtLeast(1), Modifier.fillMaxWidth().padding(top = 5.dp))
    }
    when (x.state) {
        0, 1 -> IconBtn(R.drawable.i_pause, t("Tạm dừng", "Pause"), Modifier.size(40.dp), th.sub, 18.dp) { Nex.send("pause", "id" to x.id) }
        2 -> IconBtn(R.drawable.i_play, t("Tiếp tục", "Resume"), Modifier.size(40.dp), th.sub, 18.dp) { Nex.send("resume", "id" to x.id) }
        4 -> IconBtn(R.drawable.i_arrow_clockwise, t("Thử lại", "Retry"), Modifier.size(40.dp), th.sub, 18.dp) { Nex.send("resume", "id" to x.id) }
        else -> {}
    }
    if (x.state != 3) IconBtn(R.drawable.i_dismiss, t("Huỷ", "Cancel"), Modifier.size(40.dp), th.sub, 18.dp) { Nex.send("cancel", "id" to x.id) }
}

// ---- dialogs ----

@Composable
fun Box2(title: String, yes: String, danger: Boolean, enabled: Boolean, run: () -> Unit, busy: Boolean = false, content: @Composable () -> Unit) = AlertDialog(
    { Ui.dialog = null }, { Btn(yes, primary = !danger, danger = danger, busy = busy, enabled = enabled, on = run) },
    dismissButton = { Link(t("Huỷ", "Cancel"), color = th.sub) { Ui.dialog = null } },
    title = { Txt(title, size = 20.sp, weight = FontWeight.Bold) }, text = content, containerColor = th.card, shape = RoundedCornerShape(24.dp),
)

@Composable
fun Dialogs(d: Dialog) {
    val shut = { Ui.dialog = null }
    when (d) {
        is Dialog.Confirm -> Box2(d.title, d.yes, d.danger, true, { shut(); d.run() }) { Txt(d.text, color = th.sub) }
        is Dialog.Prompt -> {
            // The name is selected without its extension, as in a file manager.
            var v by remember(d) { mutableStateOf(TextFieldValue(d.text, TextRange(0, d.text.lastIndexOf('.').takeIf { it > 0 } ?: d.text.length))) }
            val focus = remember { FocusRequester() }
            val ok = v.text.isNotBlank()
            val go = { if (ok) { shut(); d.run(v.text.trim()) } }
            LaunchedEffect(d) { delay(80); focus.requestFocus() }
            Box2(d.title, d.yes, false, ok, go) {
                Field(v, { v = it }, d.hint, Modifier.focusRequester(focus), size = 16.sp, keys = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done), done = go)
            }
        }
        is Dialog.Info -> AlertDialog(
            shut, { Link(t("Đóng", "Close"), on = shut) }, title = { Txt(t("Chi tiết", "Details"), size = 20.sp, weight = FontWeight.Bold) }, containerColor = th.card, shape = RoundedCornerShape(24.dp),
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    val i = d.i
                    for ((k, x) in listOf(
                        t("Tên", "Name") to i.name, t("Dung lượng", "Size") to if (i.folder) "—" else "${human(i.size)} (${i.size} byte)",
                        t("Ngày sửa", "Modified") to stamp(i.mtime), t("Ngày thêm", "Added") to stamp(i.created), t("Mã hoá", "Encrypted") to if (i.enc) t("Có", "Yes") else t("Không", "No"),
                    )) Column { Txt(k, size = 12.sp, color = th.sub); Txt(x) }
                }
            },
        )
        is Dialog.AlbumMenu -> Sheet(shut) {
            Title(d.name)
            val v = Nex.place?.items.orEmpty()
            if (v.isNotEmpty()) MenuRow(R.drawable.i_share_android_f, t("Chia sẻ bằng link…", "Share with a link…")) { Ui.dialog = Dialog.NewShare(v.map { it.id }, d.name) }
            MenuRow(R.drawable.i_rename, t("Đổi tên", "Rename")) {
                Ui.dialog = Dialog.Prompt(t("Đổi tên", "Rename"), t("Tên bộ sưu tập", "Collection name"), t("Lưu", "Save"), d.name) { Nex.send("album_rename", "id" to d.id, "name" to it) }
            }
            MenuRow(R.drawable.i_delete, t("Xoá bộ sưu tập", "Delete collection"), tint = th.danger, sub = t("File bên trong vẫn còn", "The files inside are kept")) {
                shut()
                Nex.send("album_del", "id" to d.id)
                if (Nex.place?.arg == d.id) Nex.back()
            }
        }
        is Dialog.NewShare -> ShareForm(d)
        is Dialog.Shared -> SharedLink(d.id)
        is Dialog.OpenLink -> OpenLinkForm(d)
        is Dialog.SharePass -> SharePassForm(d)
        is Dialog.Send -> {
            val c = LocalContext.current
            val f = remember(d) { Nex.view(d.i.id, true) }
            LaunchedEffect(f.path) { f.path?.let { shut(); hand(c, d.i, it, d.share) } }
            LaunchedEffect(f.error) { f.error?.let { shut(); Nex.note(false, it) } }
            AlertDialog(shut, { Link(t("Huỷ", "Cancel"), color = th.sub, on = shut) }, containerColor = th.card, shape = RoundedCornerShape(24.dp),
                title = { Txt(t("Đang tải về…", "Downloading…"), size = 18.sp, weight = FontWeight.Bold) },
                text = { Column { Txt(d.i.name, color = th.sub, lines = 1); Bar(f.progress, Modifier.fillMaxWidth().padding(top = 14.dp)) } })
        }
    }
}

fun mime(name: String): String = MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream"

/** Gives the file to another app. */
fun hand(c: Context, i: Item, path: String, share: Boolean) {
    val u = FileProvider.getUriForFile(c, "${c.packageName}.files", File(path), i.name)
    val m = mime(i.name)
    val n = if (share) Intent.createChooser(Intent(Intent.ACTION_SEND).setType(m).putExtra(Intent.EXTRA_STREAM, u).apply { clipData = android.content.ClipData.newRawUri("", u) }.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), null)
    else Intent(Intent.ACTION_VIEW).setDataAndType(u, m).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    runCatching { c.startActivity(n) }.onFailure { Nex.note(false, t("Máy chưa có app nào mở được file này", "No app on this phone opens this file")) }
}
