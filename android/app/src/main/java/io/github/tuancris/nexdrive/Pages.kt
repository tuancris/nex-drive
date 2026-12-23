package io.github.tuancris.nexdrive

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS
import android.util.Size
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val SITE = "https://github.com/tuancris/nex-drive"

@Composable
private fun Modifier.panel() = fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(th.card).border(1.dp, th.line, RoundedCornerShape(18.dp))

@Composable
fun Albums() = Column(Modifier.fillMaxSize().statusBarsPadding()) {
    Row(Modifier.padding(start = 18.dp, end = 8.dp, top = 12.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Txt(t("Bộ sưu tập", "Collections"), Modifier.weight(1f), size = 24.sp, weight = FontWeight.Bold)
        IconBtn(R.drawable.i_add, t("Bộ sưu tập mới", "New collection"), tint = th.accent) { askAlbum(emptyList()) }
    }
    if (Nex.albums.isEmpty()) Column(Modifier.fillMaxSize().padding(40.dp), Arrangement.Center, Alignment.CenterHorizontally) {
        Pic(R.drawable.c_collections, 84.dp)
        Txt(t("Chưa có bộ sưu tập nào", "No collections yet"), Modifier.padding(top = 18.dp), size = 18.sp, weight = FontWeight.SemiBold)
        Txt(t("Gom ảnh và file từ nhiều thư mục vào một chỗ.", "Group files from any folder in one place."), Modifier.padding(top = 6.dp, bottom = 22.dp), color = th.sub, align = TextAlign.Center)
        Btn(t("Tạo bộ sưu tập", "New collection"), icon = R.drawable.i_add) { askAlbum(emptyList()) }
    } else LazyVerticalGrid(GridCells.Adaptive(158.dp), contentPadding = PaddingValues(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        items(Nex.albums, { it.id }) { a ->
            Column(Modifier.panel().clickable { Nex.go(Place("album", a.id, a.name)) }.padding(16.dp)) {
                Pic(R.drawable.c_collections, 44.dp)
                Txt(a.name, Modifier.padding(top = 14.dp), weight = FontWeight.SemiBold, lines = 1)
                Txt("${a.count} ${t("file", if (a.count == 1) "file" else "files")}", size = 13.sp, color = th.sub)
            }
        }
    }
}

@Composable
fun Menu() = Column(Modifier.fillMaxSize().statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp), Arrangement.spacedBy(14.dp)) {
    val a = Nex.accounts.find { it.id == Nex.current }
    Row(Modifier.panel().clickable { Ui.sheet = "accounts" }.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
        Avatar(a?.name ?: "N", 50)
        Column(Modifier.weight(1f).padding(start = 14.dp)) {
            Txt(a?.name ?: "", size = 18.sp, weight = FontWeight.Bold, lines = 1)
            Txt(if (Nex.current == 0L) t("Chạy thử trên máy", "Local demo") else "+${a?.phone}", size = 13.sp, color = th.sub)
        }
        Ico(R.drawable.i_chevron_down, tint = th.sub, size = 20.dp)
    }
    Column(Modifier.panel().padding(16.dp)) {
        Row(verticalAlignment = Alignment.Bottom) {
            Txt(human(Nex.bytes), size = 26.sp, weight = FontWeight.Bold)
            Txt("${Nex.files} ${t("file", if (Nex.files == 1L) "file" else "files")}", Modifier.padding(start = 10.dp, bottom = 4.dp), color = th.sub)
        }
        val all = Nex.cats.sum().coerceAtLeast(1)
        Row(Modifier.padding(vertical = 12.dp).fillMaxWidth().height(10.dp).clip(CircleShape).background(th.line), Arrangement.spacedBy(2.dp)) {
            Nex.cats.forEachIndexed { i, v -> if (v * 100 > all) Box(Modifier.weight(v.toFloat() / all).height(10.dp).background(catColors[i])) }
        }
        val names = listOf("", t("Ảnh", "Photos"), "Video", t("Nhạc", "Audio"), t("Tài liệu", "Documents"), t("File nén", "Archives"), "Code", t("Khác", "Other"))
        Nex.cats.withIndex().filter { it.value > 0 }.sortedByDescending { it.value }.take(5).forEach { (i, v) ->
            Row(Modifier.padding(vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(9.dp).clip(CircleShape).background(catColors[i]))
                Txt(names[i], Modifier.weight(1f).padding(start = 10.dp), size = 14.sp)
                Txt(human(v), size = 14.sp, color = th.sub)
            }
        }
    }
    Column(Modifier.panel()) {
        MenuRow(R.drawable.i_cloud_bidirectional, t("Truyền file", "Transfers"), tint = th.text, sub = Nex.now.let { v -> if (v.busy) "${v.active + v.queued} ${t("đang truyền", "in progress")}" else if (v.failed > 0) "${v.failed} ${t("file lỗi", "failed")}" else null }) { Ui.sheet = "transfers" }
        MenuRow(R.drawable.i_camera_f, t("Tự sao lưu ảnh", "Photo backup"), sub = if (Nex.backups.isEmpty()) t("Đang tắt", "Off") else "${Nex.backups.size} ${t("thư mục", if (Nex.backups.size == 1) "folder" else "folders")}") { Ui.page = "backup" }
    }
    Column(Modifier.panel()) {
        MenuRow(R.drawable.c_history, t("Gần đây", "Recent"), colored = true) { Nex.go(Place("recent")) }
        MenuRow(R.drawable.c_star, t("Gắn sao", "Starred"), colored = true) { Nex.go(Place("starred")) }
        MenuRow(R.drawable.c_delete, t("Thùng rác", "Trash"), colored = true) { Nex.go(Place("trash")) }
    }
    Column(Modifier.panel()) {
        if (Update.state == "found" || Update.state == "ready") MenuRow(R.drawable.i_arrow_sync_f, "${t("Có bản mới", "New version")} ${Update.version}", tint = th.accent) { Ui.page = "settings" }
        MenuRow(R.drawable.c_settings, t("Cài đặt", "Settings"), colored = true) { Ui.page = "settings" }
    }
}

// ---- full pages ----

@Composable
private fun Page(title: String, content: @Composable ColumnScope.() -> Unit) {
    BackHandler { Ui.page = null }
    Column(Modifier.fillMaxSize().background(th.bg).clickable(enabled = false) {}.statusBarsPadding()) {
        Row(Modifier.padding(horizontal = 6.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconBtn(R.drawable.i_arrow_left, t("Quay lại", "Back")) { Ui.page = null }
            Txt(title, Modifier.padding(start = 6.dp), size = 20.sp, weight = FontWeight.Bold)
        }
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).navigationBarsPadding().padding(bottom = 24.dp), content = content)
    }
}
@Composable
private fun Head(s: String) = Txt(s, Modifier.padding(start = 4.dp, top = 22.dp, bottom = 8.dp), size = 13.sp, weight = FontWeight.SemiBold, color = th.sub)

@Composable
private fun Toggle(icon: Int, label: String, sub: String?, on: Boolean, set: (Boolean) -> Unit) =
    MenuRow(icon, label, sub = sub, end = { Switch(on, set, colors = SwitchDefaults.colors(checkedTrackColor = th.accent, checkedThumbColor = Color.White, uncheckedTrackColor = th.line, uncheckedThumbColor = th.sub, uncheckedBorderColor = th.line)) }) { set(!on) }

@Composable
private fun Choice(v: List<Pair<String, Boolean>>, pick: (Int) -> Unit) =
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(if (th.dark) th.card else th.side).padding(4.dp)) {
        v.forEachIndexed { i, (s, on) ->
            Box(Modifier.weight(1f).clip(RoundedCornerShape(11.dp)).background(if (on) th.accent else Color.Transparent).clickable { pick(i) }.height(42.dp), Alignment.Center) {
                Txt(s, size = 14.sp, weight = FontWeight.Medium, color = if (on) Color.White else th.text, lines = 1)
            }
        }
    }

@Composable
fun Settings() = Page(t("Cài đặt", "Settings")) {
    val c = LocalContext.current
    Head(t("Giao diện", "Appearance"))
    Choice(listOf(t("Theo máy", "System") to (Nex.theme == 0), t("Sáng", "Light") to (Nex.theme == 1), t("Tối", "Dark") to (Nex.theme == 2))) { Nex.send("set", "theme" to it) }
    Spacer(Modifier.height(10.dp))
    Choice(listOf("English" to Nex.english, "Tiếng Việt" to !Nex.english)) { Nex.send("set", "english" to (it == 0)) }

    Head(t("Tự sao lưu", "Backup"))
    Column(Modifier.panel()) {
        MenuRow(R.drawable.i_camera_f, t("Thư mục ảnh tự tải lên", "Photo folders that upload by themselves"), sub = if (Nex.backups.isEmpty()) t("Chưa chọn", "None yet") else Nex.backups.joinToString { it.path.substringAfterLast('/') }) { Ui.page = "backup" }
    }

    Head(t("Mã hoá đầu cuối", "End-to-end encryption"))
    Column(Modifier.panel()) {
        if (Nex.encrypted) MenuRow(R.drawable.i_shield_checkmark_f, t("Đang bật cho mọi file mới", "On for every new file"), tint = th.ok) {}
        else {
            MenuRow(R.drawable.i_lock_closed, t("Bật mã hoá", "Turn on encryption"), sub = t("Đang tắt. Telegram đọc được tên và nội dung file của bạn.", "Off. Telegram can see your file names and contents.")) { Ui.page = null; Lock.create = true }
        }
    }

    Head(t("Tài khoản", "Account"))
    Column(Modifier.panel()) {
        MenuRow(R.drawable.i_person, t("Đổi hoặc thêm tài khoản", "Switch or add an account")) { Ui.page = null; Ui.sheet = "accounts" }
        MenuRow(R.drawable.i_arrow_sync_circle, t("Dựng lại từ Telegram", "Rebuild from Telegram"), sub = t("Đọc lại toàn bộ kho nếu danh sách bị thiếu", "Reads the whole vault again if something is missing")) { Nex.note(true, t("Đang đọc lại từ Telegram…", "Reading back from Telegram…")); Nex.send("rebuild") }
        MenuRow(R.drawable.i_sign_out, t("Đăng xuất", "Sign out"), tint = th.danger) {
            Ui.dialog = Dialog.Confirm(
                t("Đăng xuất?", "Sign out?"),
                t("File vẫn nằm trên Telegram. Dữ liệu trên máy này, hàng đợi truyền và danh sách thư mục sao lưu sẽ bị xoá.", "Your files stay on Telegram. Local data, queued transfers and the backup folder list on this phone will be removed."),
                t("Đăng xuất", "Sign out"),
            ) { Ui.page = null; Nex.send("logout") }
        }
    }

    Head(t("Cập nhật", "Updates"))
    Column(Modifier.panel()) {
        Toggle(R.drawable.i_arrow_sync_f, t("Tự tìm bản mới", "Look for new versions"), t("Tải từ GitHub, có kiểm tra chữ ký", "From GitHub, with a signature check"), Nex.updates) { Nex.send("set", "updates" to it) }
        val u = Update
        val (s, sub) = when (u.state) {
            "checking" -> t("Đang kiểm tra…", "Checking…") to null
            "latest" -> t("Kiểm tra lại", "Check again") to t("Bạn đang dùng bản mới nhất", "You have the latest version")
            "found" -> "${t("Tải bản", "Download")} ${u.version}" to t("Có bản mới", "A new version is out")
            "loading" -> "${t("Đang tải", "Downloading")} ${(u.progress * 100).toInt()}%" to null
            "ready" -> "${t("Cài bản", "Install")} ${u.version}" to t("Đã tải xong", "Downloaded")
            "failed" -> t("Thử lại", "Try again") to t("Không kiểm tra được bản mới", "Could not check for updates")
            else -> t("Kiểm tra ngay", "Check now") to null
        }
        MenuRow(R.drawable.i_arrow_download, s, tint = if (u.state == "found" || u.state == "ready") th.accent else th.text, sub = sub) {
            when (u.state) { "found" -> u.load(c); "ready" -> u.install(c); "checking", "loading" -> {}; else -> u.check() }
        }
    }
    Txt("NexDrive ${Nex.version}", Modifier.padding(top = 24.dp).fillMaxWidth(), color = th.sub, size = 13.sp, align = TextAlign.Center)
    Link("github.com/tuancris/nex-drive", Modifier.align(Alignment.CenterHorizontally)) { runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(SITE))) } }
}

@Composable
fun BackupPage() = Page(t("Tự sao lưu ảnh", "Photo backup")) {
    val c = LocalContext.current
    val focused = LocalWindowInfo.current.isWindowFocused
    var ok by remember { mutableStateOf(Folders.allowed()) }
    var refused by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { ok = Folders.allowed(); refused = !ok }
    LaunchedEffect(focused) { ok = Folders.allowed() }
    val dirs by produceState<List<Folders.Media>?>(null, ok) { if (ok) value = withContext(Dispatchers.IO) { runCatching { Folders.media(c) }.getOrDefault(emptyList()) } }
    Txt(t("Chọn thư mục một lần. Ảnh và video mới trong đó sẽ tự tải lên, kể cả khi bạn đã đóng app.", "Choose folders once. New photos and videos in them upload by themselves, even when the app is closed."), Modifier.padding(4.dp), color = th.sub)
    if (!ok) {
        Column(Modifier.fillMaxWidth().padding(top = 40.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Pic(R.drawable.c_image, 84.dp)
            Txt(
                if (refused) t("NexDrive cần quyền xem tất cả ảnh. Mở Cài đặt › Quyền › Ảnh và video rồi chọn “Luôn cho phép tất cả”.", "NexDrive needs access to all photos. Open Settings › Permissions › Photos and videos and choose “Always allow all”.")
                else t("NexDrive cần quyền xem ảnh và video để biết khi nào có ảnh mới.", "NexDrive needs access to your photos and videos to notice new ones."),
                Modifier.padding(vertical = 20.dp), align = TextAlign.Center,
            )
            Btn(if (refused) t("Mở Cài đặt", "Open settings") else t("Cho phép", "Allow")) {
                if (refused) c.startActivity(Intent(ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", c.packageName, null))) else ask.launch(Folders.mediaPermissions)
            }
        }
        return@Page
    }
    Head(t("Cách tải", "How"))
    Column(Modifier.panel()) {
        Toggle(R.drawable.i_send_f, t("Dùng cả dữ liệu di động", "Use mobile data too"), t("Tắt: chỉ tải khi có Wi-Fi", "Off: only upload on Wi-Fi"), Nex.mobileOn) { Nex.send("set", "mobile" to it); BackupJob.plan(Nex.backups.isNotEmpty(), true) }
        if (Nex.backups.isNotEmpty()) MenuRow(R.drawable.i_arrow_clockwise, t("Quét ngay", "Scan now")) { Nex.send("backup_now"); Nex.note(true, t("Đang quét thư mục sao lưu", "Scanning backup folders")) }
    }
    Head(t("Thư mục trên máy", "Folders on this phone"))
    val list = dirs
    // A folder can be empty now and still be watched.
    val known = list.orEmpty().map { it.path }.toSet()
    Column(Modifier.panel()) {
        for (b in Nex.backups.filter { it.path !in known }) Toggle(R.drawable.i_folder, b.path.substringAfterLast('/'), b.path, true) { Nex.send("backup_del", "id" to b.id) }
        if (list?.isEmpty() == true && Nex.backups.isEmpty()) Txt(t("Chưa có ảnh hay video nào trên máy.", "There are no photos or videos on this phone yet."), Modifier.padding(20.dp), color = th.sub)
        list.orEmpty().forEach { m ->
            val b = Nex.backups.find { it.path == m.path }
            val set = {
                if (b != null) Nex.send("backup_del", "id" to b.id) else Nex.send("backup_add", "path" to m.path, "name" to "${m.name} (${deviceName()})")
            }
            Row(Modifier.fillMaxWidth().clickable { set() }.padding(horizontal = 16.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
                val cover by produceState<ImageBitmap?>(null, m.cover) { value = withContext(Dispatchers.IO) { runCatching { cover(m.cover) }.getOrNull() } }
                Box(Modifier.size(52.dp).clip(RoundedCornerShape(12.dp)).background(th.sel), Alignment.Center) {
                    cover?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) } ?: Pic(R.drawable.c_image, 28.dp)
                }
                Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                    Txt(m.name, weight = FontWeight.SemiBold, lines = 1)
                    Txt("${m.count} ${t("ảnh, video", if (m.count == 1) "item" else "items")}", size = 13.sp, color = th.sub)
                }
                Switch(b != null, { set() }, colors = SwitchDefaults.colors(checkedTrackColor = th.accent, checkedThumbColor = Color.White, uncheckedTrackColor = th.line, uncheckedThumbColor = th.sub, uncheckedBorderColor = th.line))
            }
        }
    }
    Txt(t("Tắt ở đây không xoá gì đã tải lên. Xoá ảnh trên máy cũng không xoá bản trong NexDrive.", "Turning a folder off deletes nothing. Deleting a photo from the phone does not delete it from NexDrive."), Modifier.padding(4.dp, 14.dp), size = 13.sp, color = th.sub)
}

private fun cover(u: Uri): ImageBitmap =
    if (Build.VERSION.SDK_INT >= 29) NexApp.it.contentResolver.loadThumbnail(u, Size(200, 200), null).asImageBitmap()
    else Pictures.decode(u.toString(), 200, true).asImageBitmap()

// ---- encryption ----

object Lock {
    var create by mutableStateOf(false)
}

/** Covers the vault until its password is entered on this phone; also creates that password. */
@Composable
fun Unlock() = Box(Modifier.fillMaxSize().background(th.bg).clickable(enabled = false) {}) { KeyForm(false) }

@Composable
fun KeyForm(create: Boolean) {
    var a by remember { mutableStateOf(TextFieldValue("")) }
    var b by remember { mutableStateOf(TextFieldValue("")) }
    var err by remember { mutableStateOf("") }
    val l = Nex.login
    val go = {
        err = when {
            create && a.text.length < 8 -> t("Mật khẩu cần ít nhất 8 ký tự", "Use at least 8 characters")
            create && a.text != b.text -> t("Hai lần nhập không giống nhau", "Passwords do not match")
            else -> ""
        }
        if (err.isEmpty() && a.text.isNotEmpty()) {
            l.busy = true
            Nex.wrongKey = false
            Nex.send("key", "pass" to a.text)
            if (create) Lock.create = false
        }
    }
    Column(Modifier.fillMaxSize().systemBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(28.dp), Arrangement.Center, Alignment.CenterHorizontally) {
        Box(Modifier.size(84.dp).clip(RoundedCornerShape(26.dp)).background(brand), Alignment.Center) { Ico(R.drawable.i_lock_closed, tint = Color.White, size = 40.dp) }
        Txt(if (create) t("Bật mã hoá", "Turn on encryption") else t("Mở khoá kho", "Unlock vault"), Modifier.padding(top = 20.dp), size = 24.sp, weight = FontWeight.Bold)
        Txt(
            if (create) t("Tên và nội dung file mới sẽ được mã hoá trên máy trước khi gửi đi. Quên mật khẩu này là mất dữ liệu, không ai khôi phục được.", "Names and contents of new files are encrypted before they leave this phone. If you forget this password, nobody can recover the data.")
            else t("Kho này đã được mã hoá trên máy khác.", "This vault was encrypted on another device."),
            Modifier.padding(top = 8.dp, bottom = 24.dp), color = th.sub, align = TextAlign.Center,
        )
        val keys = KeyboardOptions(keyboardType = KeyboardType.Password)
        Field(a, { a = it }, t("Mật khẩu kho", "Vault password"), icon = R.drawable.i_lock_closed, keys = keys, look = PasswordVisualTransformation(), done = { if (!create) go() })
        if (create) {
            Spacer(Modifier.height(12.dp))
            Field(b, { b = it }, t("Nhập lại mật khẩu", "Repeat password"), icon = R.drawable.i_lock_closed, keys = keys, look = PasswordVisualTransformation(), done = go)
        }
        val e = if (Nex.wrongKey) t("Mật khẩu không đúng", "Wrong password") else err
        if (e.isNotEmpty()) Txt(e, Modifier.padding(top = 12.dp), color = th.danger)
        Spacer(Modifier.height(16.dp))
        Btn(if (create) t("Bật mã hoá", "Turn on") else t("Mở khoá", "Unlock"), Modifier.fillMaxWidth(), busy = l.busy, on = go)
        if (create) Link(t("Huỷ", "Cancel"), color = th.sub) { Lock.create = false }
        else Link(t("Đổi hoặc thêm tài khoản", "Switch or add an account"), color = th.sub) { Ui.sheet = "accounts" }
    }
}
