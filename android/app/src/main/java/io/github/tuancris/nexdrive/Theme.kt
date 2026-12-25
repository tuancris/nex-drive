package io.github.tuancris.nexdrive

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.DateFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** The same colors as on Windows (app/src/theme.rs). */
@Immutable
class Colors(
    val dark: Boolean, val bg: Color, val side: Color, val card: Color, val line: Color, val text: Color, val sub: Color,
    val accent: Color, val accent2: Color, val sel: Color, val danger: Color, val ok: Color, val star: Color,
)
private val Dark = Colors(
    true, Color(0xFF11141B), Color(0xFF0C0F15), Color(0xFF1A1F29), Color(0xFF282F3D), Color(0xFFE9ECF3), Color(0xFF8D97AA),
    Color(0xFF3E8BFF), Color(0xFF22C7D6), Color(0x333E8BFF), Color(0xFFF0616D), Color(0xFF3CC48A), Color(0xFFF6B73C),
)
private val Light = Colors(
    false, Color(0xFFFFFFFF), Color(0xFFF4F6FA), Color(0xFFFFFFFF), Color(0xFFE3E8F0), Color(0xFF182033), Color(0xFF64708A),
    Color(0xFF1F6BEB), Color(0xFF12AFC0), Color(0x211F6BEB), Color(0xFFD13B4A), Color(0xFF1E9E68), Color(0xFFE09A13),
)
private val Local = staticCompositionLocalOf { Light }
val th: Colors @Composable get() = Local.current
val brand = Brush.linearGradient(listOf(Color(0xFF2F6BFF), Color(0xFF12AFC0)))

@Composable
fun NexTheme(dark: Boolean, content: @Composable () -> Unit) {
    val c = if (dark) Dark else Light
    val m = if (dark) darkColorScheme(primary = c.accent, background = c.bg, surface = c.card, onSurface = c.text, surfaceContainerLow = c.card, surfaceContainerHigh = c.card, onPrimary = Color.White, onSurfaceVariant = c.sub, outline = c.line)
    else lightColorScheme(primary = c.accent, background = c.bg, surface = c.card, onSurface = c.text, surfaceContainerLow = c.card, surfaceContainerHigh = c.card, onSurfaceVariant = c.sub, outline = c.line)
    MaterialTheme(colorScheme = m) { CompositionLocalProvider(Local provides c, content = content) }
}

fun human(n: Long): String {
    var v = n.toDouble()
    for (u in listOf("B", "KB", "MB", "GB")) {
        if (v < 1024) return if (u == "B" || v >= 100) "%.0f %s".format(Locale.ROOT, v, u) else "%.1f %s".format(Locale.ROOT, v, u)
        v /= 1024
    }
    return "%.2f TB".format(Locale.ROOT, v)
}
fun date(s: Long): String = DateFormat.getDateInstance(DateFormat.MEDIUM, if (Nex.english) Locale.ENGLISH else Locale("vi")).format(Date(s * 1000))

fun pausedText(n: Int) = "$n ${t("file đang tạm dừng", if (n == 1) "file paused" else "files paused")}"

/** Telegram wants a pause of this many seconds. */
fun rest(s: Long): String =
    if (s < 60) "${t("Telegram cho nghỉ", "Telegram asked for a break of")} ${s}s"
    else "${t("Telegram cho nghỉ, tự chạy tiếp lúc", "Telegram break, continues at")} ${SimpleDateFormat("HH:mm", Locale.ENGLISH).format(Date(System.currentTimeMillis() + s * 1000))}"
/** Date and time of day. */
fun stamp(s: Long): String = SimpleDateFormat(if (Nex.english) "d MMM yyyy, HH:mm" else "dd/MM/yyyy HH:mm", Locale.ENGLISH).format(Date(s * 1000))

fun iconOf(i: Item) = iconOf(i.cat, i.name)
fun iconOf(cat: Int, name: String): Int = when (cat) {
    0 -> R.drawable.c_folder
    1 -> R.drawable.c_image
    2 -> R.drawable.c_video
    3 -> R.drawable.f_audio
    5 -> R.drawable.f_archive
    6 -> R.drawable.f_code
    else -> when (name.substringAfterLast('.', "").lowercase()) {
        "pdf" -> R.drawable.f_pdf
        "doc", "docx", "docm", "rtf", "odt" -> R.drawable.f_word
        "xls", "xlsx", "xlsm", "xlsb", "ods", "csv", "tsv" -> R.drawable.f_excel
        "ppt", "pptx", "pptm", "ppsx", "odp" -> R.drawable.f_slides
        "txt", "md", "log", "epub", "ini", "srt" -> R.drawable.f_text
        "exe", "msi", "apk", "dmg", "deb" -> R.drawable.f_app
        else -> R.drawable.f_other
    }
}
val catColors = listOf(0xFFF2B440, 0xFF2FA4F5, 0xFF9A6BF0, 0xFFD9669E, 0xFF3E7BE8, 0xFFC08A4B, 0xFF22B3C4, 0xFF8492A9).map(::Color)

// ---- building blocks ----

@Composable
fun Txt(
    s: String, modifier: Modifier = Modifier, size: TextUnit = 15.sp, color: Color = th.text, weight: FontWeight = FontWeight.Normal,
    lines: Int = Int.MAX_VALUE, align: TextAlign = TextAlign.Start,
) = Text(s, modifier, color, fontSize = size, fontWeight = weight, maxLines = lines, overflow = TextOverflow.Ellipsis, textAlign = align, lineHeight = size * 1.38f)

@Composable
fun Ico(id: Int, modifier: Modifier = Modifier, tint: Color = th.text, size: Dp = 24.dp, label: String? = null) =
    Icon(painterResource(id), label, modifier.size(size), tint)

/** A colored icon. */
@Composable
fun Pic(id: Int, size: Dp, modifier: Modifier = Modifier) =
    androidx.compose.foundation.Image(painterResource(id), null, modifier.size(size))

@Composable
fun IconBtn(id: Int, label: String, modifier: Modifier = Modifier, tint: Color = th.text, size: Dp = 24.dp, on: () -> Unit) =
    Box(modifier.size(46.dp).clip(CircleShape).clickable(role = Role.Button, onClickLabel = label, onClick = on).semantics { contentDescription = label }, Alignment.Center) {
        Ico(id, tint = tint, size = size)
    }

@Composable
fun Btn(label: String, modifier: Modifier = Modifier, icon: Int? = null, primary: Boolean = true, danger: Boolean = false, busy: Boolean = false, enabled: Boolean = true, on: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val down by src.collectIsPressedAsState()
    val k by animateFloatAsState(if (down) 0.97f else 1f, label = "press")
    val shape = RoundedCornerShape(14.dp)
    val fg = when { primary || danger -> Color.White; else -> th.text }
    Row(
        modifier
            .graphicsLayer { scaleX = k; scaleY = k; alpha = if (enabled) 1f else 0.45f }
            .clip(shape)
            .then(if (danger) Modifier.background(th.danger) else if (primary) Modifier.background(brand) else Modifier.background(th.card).border(1.dp, th.line, shape))
            .clickable(src, null, enabled = enabled && !busy, role = Role.Button, onClick = on)
            .heightIn(min = 50.dp)
            .padding(horizontal = 20.dp),
        Arrangement.Center, Alignment.CenterVertically,
    ) {
        if (busy) {
            CircularProgressIndicator(Modifier.size(18.dp), fg, strokeWidth = 2.dp)
            Spacer(Modifier.width(10.dp))
        } else if (icon != null) {
            Ico(icon, tint = fg, size = 20.dp)
            Spacer(Modifier.width(8.dp))
        }
        Txt(label, color = fg, weight = FontWeight.SemiBold, lines = 1)
    }
}

@Composable
fun Link(label: String, modifier: Modifier = Modifier, color: Color = th.accent, on: () -> Unit) =
    Box(modifier.clip(RoundedCornerShape(10.dp)).clickable(role = Role.Button, onClick = on).heightIn(min = 44.dp).padding(horizontal = 14.dp), Alignment.Center) {
        Txt(label, color = color, weight = FontWeight.Medium, align = TextAlign.Center)
    }

@Composable
fun Field(
    value: TextFieldValue, set: (TextFieldValue) -> Unit, hint: String, modifier: Modifier = Modifier, icon: Int? = null, size: TextUnit = 17.sp,
    keys: KeyboardOptions = KeyboardOptions.Default, done: () -> Unit = {}, look: VisualTransformation = VisualTransformation.None,
    end: @Composable () -> Unit = {},
) {
    val shape = RoundedCornerShape(14.dp)
    CompositionLocalProvider(LocalTextSelectionColors provides androidx.compose.foundation.text.selection.TextSelectionColors(th.accent, th.accent.copy(alpha = 0.3f))) {
        BasicTextField(
            value, set, modifier.fillMaxWidth().semantics { contentDescription = hint }, singleLine = true,
            textStyle = TextStyle(th.text, size), cursorBrush = SolidColor(th.accent), keyboardOptions = keys,
            keyboardActions = KeyboardActions { done() }, visualTransformation = look,
        ) { inner ->
            Row(Modifier.clip(shape).background(if (th.dark) th.card else th.side).border(1.dp, th.line, shape).height(54.dp).padding(start = 16.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (icon != null) {
                    Ico(icon, tint = th.sub, size = 20.dp)
                    Spacer(Modifier.width(12.dp))
                }
                Box(Modifier.weight(1f)) {
                    if (value.text.isEmpty()) Txt(hint, color = th.sub, size = size, lines = 1)
                    inner()
                }
                end()
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Sheet(close: () -> Unit, full: Boolean = false, content: @Composable ColumnScope.() -> Unit) =
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = full), containerColor = th.card, contentColor = th.text, contentWindowInsets = { androidx.compose.foundation.layout.WindowInsets(0) }) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 12.dp), content = content)
    }

@Composable
fun MenuRow(icon: Int, label: String, modifier: Modifier = Modifier, colored: Boolean = false, tint: Color = th.text, sub: String? = null, end: @Composable () -> Unit = {}, on: () -> Unit) =
    Row(modifier.fillMaxWidth().clickable(role = Role.Button, onClick = on).heightIn(min = 54.dp).padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (colored) Pic(icon, 26.dp) else Ico(icon, tint = tint)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Txt(label, color = tint, size = 16.sp)
            if (sub != null) Txt(sub, color = th.sub, size = 13.sp)
        }
        end()
    }

@Composable
fun Bar(progress: Float, modifier: Modifier = Modifier, color: Color = th.accent) =
    Box(modifier.height(4.dp).clip(CircleShape).background(th.line)) {
        Box(Modifier.fillMaxWidth(progress.coerceIn(0f, 1f)).height(4.dp).clip(CircleShape).background(color))
    }
