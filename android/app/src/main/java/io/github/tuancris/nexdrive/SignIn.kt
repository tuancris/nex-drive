package io.github.tuancris.nexdrive

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.telephony.TelephonyManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Dialling codes of the countries that write national numbers with a leading zero, or that use Telegram most. */
private val DIAL = mapOf(
    "vn" to "84", "us" to "1", "ca" to "1", "gb" to "44", "de" to "49", "fr" to "33", "jp" to "81", "kr" to "82", "th" to "66", "id" to "62",
    "my" to "60", "sg" to "65", "ph" to "63", "in" to "91", "ru" to "7", "kz" to "7", "ua" to "380", "tr" to "90", "br" to "55", "mx" to "52",
    "es" to "34", "it" to "39", "nl" to "31", "pl" to "48", "au" to "61", "tw" to "886", "hk" to "852", "cn" to "86", "ae" to "971", "ir" to "98",
    "uz" to "998", "eg" to "20", "ng" to "234", "za" to "27", "la" to "856", "kh" to "855", "mm" to "95", "pt" to "351", "se" to "46", "ch" to "41",
)
private fun dial(c: Context): String {
    val m = c.getSystemService(TelephonyManager::class.java)
    val iso = listOf(m?.simCountryIso, m?.networkCountryIso, java.util.Locale.getDefault().country).firstOrNull { !it.isNullOrEmpty() }?.lowercase()
    return DIAL[iso] ?: ""
}
/** `0912…` typed the way it is said at home becomes `+84912…`. */
internal fun phone(raw: String, dial: String): String {
    val d = raw.filter(Char::isDigit)
    return when {
        raw.trim().startsWith("+") -> "+$d"
        d.startsWith("00") -> "+${d.drop(2)}"
        d.startsWith("0") && dial.isNotEmpty() -> "+$dial${d.drop(1)}"
        else -> "+$d"
    }
}
/** The code inside "Login code: 12345. Do not give…", or on its own. */
internal fun codeIn(s: String): String? = Regex("(?<!\\d)\\d{5,6}(?!\\d)").find(s.take(400))?.value

/** Opens the chat where Telegram delivers login codes. */
private fun openTelegram(c: Context) {
    for (u in listOf("tg://openmessage?user_id=777000", "https://telegram.org/dl")) {
        if (runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(u)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isSuccess) return
    }
}

@Composable
fun SignInScreen() {
    val l = Nex.login
    val more = Nex.accounts.isNotEmpty()
    BackHandler(l.step != "phone" || more) {
        if (l.step != "phone") { l.step = "phone"; l.error = ""; l.busy = false } else Nex.send("login_cancel")
    }
    Box(Modifier.fillMaxSize().background(th.bg).systemBarsPadding().imePadding()) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
                if (l.step != "phone" && l.step != "vault") Link("←  ${t("Quay lại", "Back")}") { l.step = "phone"; l.error = ""; l.busy = false }
                else if (more) Link("←  ${t("Quay lại NexDrive", "Back to NexDrive")}") { Nex.send("login_cancel") }
                else Spacer(Modifier.size(1.dp))
                Link(if (Nex.english) "Tiếng Việt" else "English") { Nex.send("set", "english" to !Nex.english) }
            }
            Spacer(Modifier.height(20.dp))
            Pic(R.drawable.logo, 84.dp)
            AnimatedContent(
                l.step, Modifier.widthIn(max = 420.dp),
                transitionSpec = {
                    val d = if (targetState == "phone") -1 else 1
                    (slideInHorizontally { it / 4 * d } + fadeIn()) togetherWith (slideOutHorizontally { -it / 4 * d } + fadeOut())
                },
                label = "step",
            ) { step ->
                Column(Modifier.fillMaxWidth().padding(top = 22.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    when (step) {
                        "code" -> Code(l)
                        "password" -> Password(l)
                        "qr" -> Qr(l)
                        "vault" -> Wait(t("Đang chuẩn bị kho của bạn…", "Preparing your vault…"))
                        else -> Phone(l)
                    }
                }
            }
            if (l.error.isNotEmpty()) Txt(l.error, Modifier.padding(top = 14.dp), color = th.danger, align = TextAlign.Center)
        }
    }
}

@Composable
private fun Head(title: String, sub: String) {
    Txt(title, size = 26.sp, weight = FontWeight.Bold, align = TextAlign.Center)
    Txt(sub, Modifier.padding(top = 8.dp, bottom = 26.dp), color = th.sub, align = TextAlign.Center)
}

@Composable
fun Wait(s: String) = Column(horizontalAlignment = Alignment.CenterHorizontally) {
    CircularProgressIndicator(Modifier.padding(24.dp).size(34.dp), th.accent, strokeWidth = 3.dp)
    Txt(s, color = th.sub, align = TextAlign.Center)
}

@Composable
private fun Phone(l: Login) {
    val c = LocalContext.current
    val dial = remember { dial(c) }
    var v by remember { mutableStateOf(TextFieldValue(if (dial.isEmpty()) "+" else "+$dial ").let { it.copy(selection = TextRange(it.text.length)) }) }
    val ok = phone(v.text, dial).length > 8
    val go = {
        if (ok && !l.busy) {
            l.busy = true
            l.error = ""
            Nex.send("login_phone", "v" to phone(v.text, dial))
        }
    }
    Head(t("Đăng nhập bằng Telegram", "Sign in with Telegram"), t("Ảnh, video và tài liệu của bạn, cất trong chính tài khoản Telegram của bạn.", "Your photos, videos and documents, kept in your own Telegram account."))
    Field(v, { v = it }, t("Số điện thoại", "Phone number"), icon = R.drawable.i_phone, keys = KeyboardOptions(keyboardType = KeyboardType.Phone, imeAction = ImeAction.Go), done = go)
    Spacer(Modifier.height(14.dp))
    Btn(t("Tiếp tục", "Continue"), Modifier.fillMaxWidth(), busy = l.busy, enabled = ok, on = go)
    Txt(
        t("Mã đăng nhập sẽ tới trong app Telegram trên điện thoại này.", "The login code arrives in the Telegram app on this phone."),
        Modifier.padding(vertical = 16.dp), color = th.sub, size = 13.sp, align = TextAlign.Center,
    )
    Link(t("Telegram nằm ở máy khác? Quét mã QR", "Telegram on another device? Use a QR code")) {
        l.step = "qr"
        l.qr = emptyList()
        l.error = ""
        Nex.send("login_qr")
    }
    Link(t("Dùng thử không cần Telegram", "Try it without Telegram"), color = th.sub) { Nex.send("demo") }
    Txt(t("Ứng dụng độc lập dùng Telegram API, không thuộc Telegram.", "Independent app using the Telegram API, not affiliated with Telegram."), Modifier.padding(top = 18.dp), color = th.sub, size = 12.sp, align = TextAlign.Center)
}

@Composable
private fun Code(l: Login) {
    val c = LocalContext.current
    var v by remember { mutableStateOf(TextFieldValue("")) }
    var pasted by remember { mutableStateOf("") }
    val go = { s: String ->
        if (s.length >= 5 && !l.busy) {
            l.busy = true
            l.error = ""
            Nex.send("login_code", "v" to s)
        }
    }
    // Back from Telegram with the code copied: take it over. Only looks at something copied after the code was sent.
    val focused = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(focused) {
        if (!focused) return@LaunchedEffect
        val cb = c.getSystemService(ClipboardManager::class.java)
        if ((cb.primaryClipDescription?.timestamp ?: 0) < l.asked) return@LaunchedEffect
        val s = cb.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(c)?.let { codeIn(it.toString()) }
        if (s != null && s != pasted) {
            pasted = s
            v = TextFieldValue(s, TextRange(s.length))
            go(s)
        }
    }
    Head(
        t("Nhập mã đăng nhập", "Enter the login code"),
        if (l.byApp) t("Telegram vừa gửi mã vào khung chat “Telegram”. Copy tin nhắn đó rồi quay lại đây, mã sẽ tự điền.", "Telegram just sent a code to your “Telegram” chat. Copy that message and come back: the code fills itself in.")
        else t("Telegram gửi mã cho bạn qua SMS hoặc cuộc gọi.", "Telegram sent you a code by SMS or call."),
    )
    if (l.byApp) {
        Btn(t("Mở Telegram lấy mã", "Open Telegram to get the code"), Modifier.fillMaxWidth(), R.drawable.i_send_f) { openTelegram(c) }
        Spacer(Modifier.height(14.dp))
    }
    Field(
        v, { x -> val d = x.text.filter(Char::isDigit).take(6); if (d == x.text) v = x else v = TextFieldValue(d, TextRange(d.length)); if (d.length == 5) go(d) },
        t("Mã đăng nhập", "Login code"), size = 22.sp, keys = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Go), done = { go(v.text) },
    )
    Spacer(Modifier.height(14.dp))
    Btn(t("Đăng nhập", "Sign in"), Modifier.fillMaxWidth(), primary = !l.byApp, busy = l.busy, enabled = v.text.length >= 5) { go(v.text) }
    Txt(t("Chỉ dán mã vào đây, đừng gửi mã cho bất kỳ ai.", "Only enter the code here. Never send it to anyone."), Modifier.padding(top = 16.dp), color = th.sub, size = 13.sp, align = TextAlign.Center)
}

@Composable
private fun Password(l: Login) {
    var v by remember { mutableStateOf(TextFieldValue("")) }
    var see by remember { mutableStateOf(false) }
    val go = {
        if (v.text.isNotEmpty() && !l.busy) {
            l.busy = true
            l.error = ""
            Nex.send("login_password", "v" to v.text)
        }
    }
    Head(t("Mật khẩu Telegram", "Telegram password"), t("Tài khoản có xác minh hai bước. Nhập mật khẩu Telegram của bạn.", "Two-step verification is on. Enter your Telegram password."))
    Field(
        v, { v = it }, t("Mật khẩu", "Password"), icon = R.drawable.i_lock_closed, keys = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go), done = go,
        look = if (see) VisualTransformation.None else PasswordVisualTransformation(),
    ) { IconBtn(if (see) R.drawable.i_eye_off else R.drawable.i_eye, t("Hiện mật khẩu", "Show password"), tint = th.sub, size = 20.dp) { see = !see } }
    if (l.hint.isNotEmpty()) Txt("${t("Gợi ý", "Hint")}: ${l.hint}", Modifier.padding(top = 10.dp), color = th.sub, size = 13.sp)
    Spacer(Modifier.height(14.dp))
    Btn(t("Đăng nhập", "Sign in"), Modifier.fillMaxWidth(), busy = l.busy, enabled = v.text.isNotEmpty(), on = go)
}

@Composable
private fun Qr(l: Login) {
    Head(t("Quét bằng máy khác", "Scan with another device"), t("Trên máy có Telegram, mở Cài đặt › Thiết bị › Liên kết thiết bị rồi quét mã này.", "On the device with Telegram, open Settings › Devices › Link Desktop Device and scan this code."))
    Box(Modifier.size(272.dp).clip(RoundedCornerShape(22.dp)).background(Color.White).padding(20.dp).semantics { contentDescription = "QR" }, Alignment.Center) {
        val q = l.qr
        if (q.isEmpty()) CircularProgressIndicator(color = th.accent)
        else Canvas(Modifier.fillMaxSize()) {
            val k = size.width / q.size
            q.forEachIndexed { y, row -> row.forEachIndexed { x, b -> if (b == '1') drawRect(Color(0xFF14213D), Offset(x * k, y * k), Size(k + 0.6f, k + 0.6f)) } }
        }
    }
    Spacer(Modifier.height(12.dp))
    Link(t("Dùng số điện thoại", "Use phone number")) { l.step = "phone"; l.error = "" }
}

/** Only in builds without an API key. */
@Composable
fun SetupScreen() {
    var id by remember { mutableStateOf(TextFieldValue("")) }
    var hash by remember { mutableStateOf(TextFieldValue("")) }
    val ok = id.text.trim().toIntOrNull() != null && hash.text.trim().length == 32
    Column(Modifier.fillMaxSize().background(th.bg).systemBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(24.dp), Arrangement.Center, Alignment.CenterHorizontally) {
        Pic(R.drawable.logo, 84.dp)
        Spacer(Modifier.height(20.dp))
        Head(t("Kết nối Telegram API", "Connect the Telegram API"), t("Bản tự build cần api_id và api_hash của bạn, tạo tại my.telegram.org.", "A build of your own needs your api_id and api_hash from my.telegram.org."))
        Field(id, { id = it }, "api_id", keys = KeyboardOptions(keyboardType = KeyboardType.Number))
        Spacer(Modifier.height(12.dp))
        Field(hash, { hash = it }, "api_hash")
        Spacer(Modifier.height(14.dp))
        Btn(t("Tiếp tục", "Continue"), Modifier.fillMaxWidth(), enabled = ok) { Nex.send("creds", "id" to id.text.trim().toInt(), "hash" to hash.text.trim()) }
        Link(t("Dùng thử không cần Telegram", "Try it without Telegram")) { Nex.send("demo") }
    }
}
