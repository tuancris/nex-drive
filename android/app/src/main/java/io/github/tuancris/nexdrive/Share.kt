package io.github.tuancris.nexdrive

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.PersistableBundle
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val LINK = Regex("""\S*t\.me/\S+#nx1\S+""")

/** The NexDrive link inside a text, if there is one. */
fun shareLink(s: String): String? = LINK.find(s)?.value

private fun clipboard(c: Context) = c.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

private fun copy(c: Context, s: Share) {
    val d = ClipData.newPlainText("NexDrive", s.link)
    // The link opens the files, so Android should not show it in its preview.
    if (Build.VERSION.SDK_INT >= 33) d.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    clipboard(c).setPrimaryClip(d)
    Nex.note(true, t("Đã sao chép link", "Link copied"))
}

private fun send(c: Context, s: Share) {
    runCatching { c.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, s.link), null)) }
}

fun askShare(v: List<Item>) {
    if (v.isEmpty()) return
    val p = Nex.place
    val inside = if (v.size > 1 && p?.view == "folder") p.crumbs.lastOrNull()?.second else null
    Ui.busy = false
    Ui.viewer = null
    Ui.dialog = Dialog.NewShare(v.map { it.id }, inside ?: v[0].name)
    Nex.sel.clear()
}

private fun askOpen(c: Context) {
    // Whoever comes here usually has just copied the link.
    val s = runCatching { clipboard(c).primaryClip?.getItemAt(0)?.coerceToText(c)?.toString() }.getOrNull()
    Ui.busy = false
    Ui.dialog = Dialog.OpenLink(s?.let(::shareLink) ?: "")
}

private fun files(n: Int) = "$n ${t("file", if (n == 1) "file" else "files")}"

/** The share button of the viewer: a link, or the file itself. */
@Composable
fun SendSheet(i: Item) = Sheet({ Ui.sheet = null }) {
    if (Nex.guest == null) MenuRow(R.drawable.i_share_android_f, t("Chia sẻ bằng link…", "Share with a link…"), sub = t("Album Telegram hoặc link mã hoá", "Telegram album or encrypted link")) { Ui.sheet = null; askShare(listOf(i)) }
    MenuRow(R.drawable.i_send_f, t("Gửi file qua app khác", "Send the file to another app")) { Ui.sheet = null; Ui.dialog = Dialog.Send(i, true) }
}

// ---- the list ----

@Composable
fun SharesPage() = Page(t("Chia sẻ", "Shared")) {
    val c = LocalContext.current
    Btn(t("Mở link được chia sẻ", "Open a shared link"), Modifier.fillMaxWidth().padding(top = 4.dp), R.drawable.i_link) { askOpen(c) }
    val (guest, mine) = Nex.shares.partition { it.kind == 2 }
    if (Nex.shares.isEmpty()) Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 56.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Pic(R.drawable.c_people, 84.dp)
        Txt(t("Chưa chia sẻ gì", "Nothing is shared yet"), Modifier.padding(top = 18.dp), size = 18.sp, weight = FontWeight.SemiBold)
        Txt(
            t("Bấm nút ba chấm ở thư mục hoặc file rồi chọn “Chia sẻ bằng link…”. Người nhận chỉ cần Telegram để xem album ảnh.", "Tap the three dots of a folder or file and choose “Share with a link…”. To look at a photo album, people only need Telegram."),
            Modifier.padding(top = 6.dp), color = th.sub, align = TextAlign.Center,
        )
    }
    for ((head, v) in listOf(t("Được chia sẻ với tôi", "Shared with me") to guest, t("Tôi chia sẻ", "Shared by me") to mine)) {
        if (v.isEmpty()) continue
        Head(head)
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) { v.forEach { One(it) } }
    }
}

private fun state(s: Share): String {
    if (s.error.isNotEmpty()) return s.error
    if (!s.ready) return when {
        s.kind == 2 -> t("Người chia sẻ vẫn đang đưa file lên", "The owner is still adding files")
        s.total > 0 -> "${t("Đang đưa lên", "Posting")} ${s.done} / ${s.total} · ${human(s.doneBytes)} / ${human(s.allBytes)}"
        else -> t("Đang được đưa lên từ thiết bị khác", "Being posted by another device")
    }
    return listOfNotNull(
        files(s.files), human(s.bytes),
        when { s.kind == 0 -> t("Album Telegram", "Telegram album"); s.kind == 2 -> null; s.locked -> t("Link NexDrive, có mật khẩu", "NexDrive link with password"); else -> t("Link NexDrive", "NexDrive link") },
        if (s.skipped > 0) "${files(s.skipped)} ${t("không gửi được", "left out")}" else null,
        if (s.until == 0L) null else if (s.until < System.currentTimeMillis() / 1000) t("link đã hết hạn", "link expired") else "${t("link hết hạn", "link expires")} ${date(s.until)}",
    ).joinToString(" · ")
}

@Composable
private fun One(s: Share) {
    val c = LocalContext.current
    val enter = { if (!Ui.busy) { Ui.busy = true; Nex.send("share_open", "link" to s.link, "pass" to null) } }
    Column(Modifier.panel().then(if (s.kind == 2) Modifier.clickable(role = Role.Button, onClick = enter) else Modifier).padding(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Pic(when (s.kind) { 0 -> R.drawable.c_send; 1 -> R.drawable.c_lock; else -> R.drawable.c_people }, 34.dp)
            Column(Modifier.weight(1f).padding(start = 14.dp)) {
                Txt(s.name, size = 16.sp, weight = FontWeight.SemiBold, lines = 2)
                Txt(state(s), size = 13.sp, color = if (s.error.isNotEmpty()) th.danger else th.sub)
            }
            if (s.kind == 2) IconBtn(R.drawable.i_dismiss, t("Bỏ khỏi danh sách", "Remove from the list"), tint = th.sub, size = 18.dp) { askStop(s) }
        }
        if (s.kind == 2) return@Column
        if (!s.ready && s.error.isEmpty() && s.total > 0) Bar(s.doneBytes.toFloat() / s.allBytes.coerceAtLeast(1), Modifier.fillMaxWidth().padding(top = 12.dp))
        Row(Modifier.fillMaxWidth().padding(top = 6.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            Link(t("Gửi", "Send")) { send(c, s) }
            Link(t("Sao chép", "Copy")) { copy(c, s) }
            if (s.error.isNotEmpty()) Link(t("Thử lại", "Retry")) { Nex.send("share_retry", "id" to s.id) }
            Link(t("Ngừng", "Stop"), color = th.danger) { askStop(s) }
        }
    }
}

private fun askStop(s: Share) {
    Ui.dialog = if (s.kind == 2) Dialog.Confirm(
        t("Bỏ khỏi danh sách?", "Remove from the list?"),
        t("Bạn sẽ rời kênh chia sẻ này. Những gì đã tải hoặc đã lưu vào kho vẫn còn.", "You will leave this share. What you downloaded or saved to your library stays."), t("Bỏ", "Remove"),
    ) { Nex.send("share_stop", "id" to s.id) }
    else Dialog.Confirm(
        t("Ngừng chia sẻ?", "Stop sharing?"),
        t(
            "Kênh chia sẻ bị xoá và link hết tác dụng. File trong kho của bạn vẫn còn. Những gì người khác đã tải về thì không lấy lại được.",
            "The share's channel is deleted and its link stops working. Your own files stay. What others have already downloaded cannot be taken back.",
        ),
        t("Ngừng chia sẻ", "Stop sharing"),
    ) { Nex.send("share_stop", "id" to s.id) }
}

// ---- dialogs ----

@Composable
private fun Kind(icon: Int, title: String, body: String, on: Boolean, pick: () -> Unit) {
    val s = RoundedCornerShape(16.dp)
    Row(
        Modifier.fillMaxWidth().clip(s).background(if (on) th.sel else Color.Transparent).border(if (on) 2.dp else 1.dp, if (on) th.accent else th.line, s)
            .clickable(role = Role.RadioButton, onClick = pick).semantics { selected = on }.padding(14.dp),
    ) {
        Pic(icon, 28.dp)
        Column(Modifier.padding(start = 12.dp)) {
            Txt(title, weight = FontWeight.SemiBold)
            Txt(body, Modifier.padding(top = 2.dp), size = 13.sp, color = th.sub)
        }
    }
}

@Composable
private fun Flip(label: String, on: Boolean, set: (Boolean) -> Unit) =
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(role = Role.Switch) { set(!on) }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Txt(label, Modifier.weight(1f).padding(end = 12.dp), size = 14.sp)
        Switch(on, set, colors = SwitchDefaults.colors(checkedTrackColor = th.accent, checkedThumbColor = Color.White, uncheckedTrackColor = th.line, uncheckedThumbColor = th.sub, uncheckedBorderColor = th.line))
    }

@Composable
fun ShareForm(d: Dialog.NewShare) = Sheet({ Ui.dialog = null }, true) {
    var album by remember { mutableStateOf(true) }
    var full by remember { mutableStateOf(false) }
    var ask by remember { mutableStateOf(false) }
    var days by remember { mutableIntStateOf(0) }
    var name by remember { mutableStateOf(TextFieldValue(d.name)) }
    var pass by remember { mutableStateOf(TextFieldValue("")) }
    val go = {
        if (!Ui.busy && name.text.isNotBlank()) {
            Ui.busy = true
            Nex.send("share", "ids" to d.ids, "name" to name.text.trim(), "album" to album, "full" to full, "pass" to if (album) "" else pass.text, "days" to days, "ask" to ask)
        }
    }
    Title(if (d.ids.size == 1) t("Chia sẻ", "Share") else "${t("Chia sẻ", "Share")} ${d.ids.size} ${t("mục", "items")}")
    Column(Modifier.weight(1f, false).verticalScroll(rememberScrollState()).imePadding().padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp)) {
        Kind(
            R.drawable.c_send, t("Album Telegram", "Telegram album"),
            t("Ai có Telegram cũng xem được ngay, cả iPhone. Không mã hoá: Telegram và người có link đọc được.", "Anybody with Telegram can look at it, iPhone too. Not encrypted: Telegram and everyone with the link can see it."), album,
        ) { album = true }
        Kind(
            R.drawable.c_lock, t("Link NexDrive", "NexDrive link"),
            t("File gốc, được mã hoá. Người nhận mở bằng app NexDrive trên Windows hoặc Android.", "Original files, encrypted. People open it in the NexDrive app for Windows or Android."), !album,
        ) { album = false }
        Field(name, { name = it }, t("Tên hiện cho người nhận", "Name the others will see"), size = 16.sp, keys = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done))
        if (album) Flip(t("Gửi ảnh gốc dạng file (lâu hơn, giữ nguyên chất lượng)", "Send original photos as files (slower, full quality)"), full) { full = it }
        else Field(
            pass, { pass = it }, t("Mật khẩu (không bắt buộc)", "Password (optional)"), icon = R.drawable.i_lock_closed, size = 16.sp,
            keys = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done), look = PasswordVisualTransformation(),
        )
        Txt(t("Link hết hạn sau", "Link expires after"), size = 14.sp, color = th.sub)
        val all = listOf(0 to t("Không", "Never"), 1 to t("1 ngày", "1 day"), 7 to t("7 ngày", "7 days"), 30 to t("30 ngày", "30 days"))
        Choice(all.map { it.second to (it.first == days) }) { days = all[it].first }
        Flip(t("Tôi duyệt từng người trong Telegram", "I approve everyone in Telegram first"), ask) { ask = it }
        Btn(if (Ui.busy) t("Đang tạo link…", "Creating the link…") else t("Tạo link", "Create link"), Modifier.fillMaxWidth(), R.drawable.i_link, busy = Ui.busy, enabled = name.text.isNotBlank(), on = go)
        Spacer(Modifier.height(4.dp))
    }
}

@Composable
fun SharedLink(id: String) {
    val c = LocalContext.current
    val s = Nex.shares.find { it.id == id } ?: return
    val shut = { Ui.dialog = null }
    AlertDialog(
        shut, { Btn(t("Gửi link", "Send link"), icon = R.drawable.i_send_f) { send(c, s) } },
        dismissButton = { Link(t("Sao chép", "Copy")) { copy(c, s); shut() } },
        title = { Txt(t("Link đã sẵn sàng", "The link is ready"), size = 20.sp, weight = FontWeight.Bold) }, containerColor = th.card, shape = RoundedCornerShape(24.dp),
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(if (th.dark) th.bg else th.side).padding(12.dp)) { Txt(s.link, size = 13.sp, lines = 2) }
                Txt(
                    when {
                        s.kind == 0 -> t("Người nhận bấm vào link là Telegram mở album.", "When people tap the link, Telegram opens the album.")
                        s.locked -> t("Mật khẩu thì gửi qua đường khác. Người nhận mở NexDrive, vào Chia sẻ rồi chọn “Mở link được chia sẻ”.", "Send the password some other way. People open NexDrive, go to Shared and choose “Open a shared link”.")
                        else -> t("Ai có nguyên cả link này đều xem được. Họ mở NexDrive, vào Chia sẻ rồi chọn “Mở link được chia sẻ”.", "Everyone who has this whole link can see the files. They open NexDrive, go to Shared and choose “Open a shared link”.")
                    },
                    size = 14.sp, color = th.sub,
                )
                Txt(
                    when {
                        s.error.isNotEmpty() -> s.error
                        s.ready -> "${t("Đã đưa lên đủ", "Everything is there:")} ${files(s.files)}"
                        else -> "${t("Đang đưa file lên:", "Posting files:")} ${s.done} / ${s.total}. ${t("Cứ gửi link trước cũng được.", "You can already send the link.")}"
                    },
                    size = 14.sp, weight = FontWeight.SemiBold, color = if (s.error.isNotEmpty()) th.danger else if (s.ready) th.ok else th.text,
                )
            }
        },
    )
}

@Composable
fun OpenLinkForm(d: Dialog.OpenLink) {
    var v by remember(d) { mutableStateOf(TextFieldValue(d.link)) }
    val go = { if (!Ui.busy && v.text.isNotBlank()) { Ui.busy = true; Nex.send("share_open", "link" to v.text, "pass" to null) } }
    Box2(t("Mở link được chia sẻ", "Open a shared link"), if (Ui.busy) t("Đang mở…", "Opening…") else t("Mở", "Open"), false, v.text.isNotBlank(), go, Ui.busy) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Txt(t("Dán nguyên link bạn nhận được, kể cả phần sau dấu #.", "Paste the whole link you were given, including the part after the #."), size = 14.sp, color = th.sub)
            Field(v, { v = it }, "https://t.me/+…#nx1…", size = 15.sp, keys = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go), done = go)
        }
    }
}

@Composable
fun SharePassForm(d: Dialog.SharePass) {
    var v by remember(d) { mutableStateOf(TextFieldValue("")) }
    val go = { if (!Ui.busy && v.text.isNotEmpty()) { Ui.busy = true; Nex.send("share_open", "link" to d.link, "pass" to v.text) } }
    val focus = remember { FocusRequester() }
    LaunchedEffect(d) { kotlinx.coroutines.delay(80); runCatching { focus.requestFocus() } }
    Box2(t("Link này có mật khẩu", "This link has a password"), if (Ui.busy) t("Đang mở…", "Opening…") else t("Mở", "Open"), false, v.text.isNotEmpty(), go, Ui.busy) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Txt(t("Hỏi mật khẩu từ người đã gửi link cho bạn.", "Ask the person who sent you the link."), size = 14.sp, color = th.sub)
            Field(
                v, { v = it }, t("Mật khẩu của link", "Password of the link"), Modifier.focusRequester(focus), icon = R.drawable.i_lock_closed, size = 16.sp,
                keys = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go), look = PasswordVisualTransformation(), done = go,
            )
            if (d.wrong && !Ui.busy) Txt(t("Mật khẩu không đúng", "Wrong password"), size = 14.sp, color = th.danger)
        }
    }
}
