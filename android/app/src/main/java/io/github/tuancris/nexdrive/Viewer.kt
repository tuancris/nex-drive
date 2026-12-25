package io.github.tuancris.nexdrive

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.view.WindowManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.ByteArrayInputStream
import java.io.File

private val Ink = Color(0xFF0B0D12)

/** Files one after another, over everything else. */
@Composable
fun Viewer(all: List<Item>, first: Int) {
    val c = LocalContext.current
    val close = { Ui.viewer = null }
    BackHandler(onBack = close)
    val pager = rememberPagerState(first) { all.size }
    var bars by remember { mutableStateOf(true) }
    var zoomed by remember { mutableStateOf(false) }
    val at = all[pager.currentPage.coerceIn(all.indices)]
    // The list keeps changing underneath; stars should follow.
    val i = Nex.place?.items?.find { it.id == at.id } ?: at
    val media = i.kind in 1..3
    LaunchedEffect(pager.currentPage) { bars = true; zoomed = false }
    LaunchedEffect(pager.settledPage) {
        // Have the smaller copies of the neighbors ready.
        for (n in listOf(pager.settledPage + 1, pager.settledPage - 1)) all.getOrNull(n)?.takeIf { it.kind == 1 }?.let { Nex.send("warm", "id" to it.id) }
    }
    // White status bar icons on the dark background, whatever the theme.
    val window = LocalActivity.current?.window
    DisposableEffect(window) {
        val bar = window?.let { androidx.core.view.WindowCompat.getInsetsController(it, it.decorView) }
        val old = bar?.isAppearanceLightStatusBars
        bar?.isAppearanceLightStatusBars = false
        onDispose { if (old != null) bar?.isAppearanceLightStatusBars = old }
    }
    Box(Modifier.fillMaxSize().background(Ink)) {
        HorizontalPager(pager, Modifier.fillMaxSize(), key = { all[it].id }, pageSpacing = 12.dp, userScrollEnabled = !zoomed && i.kind !in 4..5) { n ->
            val x = all[n]
            val here = pager.settledPage == n
            Box(Modifier.fillMaxSize(), Alignment.Center) {
                when (x.kind) {
                    1 -> Picture(x, bars, { bars = !bars }) { if (here) zoomed = it }
                    2, 3 -> Movie(x, here) { bars = it }
                    4 -> Loaded(x) { Pdf(x, it) }
                    5 -> Loaded(x) { Doc(x, it) }
                    else -> Unknown(x)
                }
            }
        }
        AnimatedVisibility(bars, Modifier.align(Alignment.TopCenter), enter = fadeIn(), exit = fadeOut()) {
            Row(Modifier.fillMaxWidth().background(Ink.copy(alpha = if (media) 0.55f else 1f)).statusBarsPadding().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconBtn(R.drawable.i_arrow_left, t("Đóng", "Close"), tint = Color.White, on = close)
                Column(Modifier.weight(1f).padding(horizontal = 6.dp)) {
                    Txt(i.name, color = Color.White, size = 15.sp, weight = FontWeight.SemiBold, lines = 1)
                    Txt("${human(i.size)} · ${stamp(i.created)}", color = Color.White.copy(alpha = 0.65f), size = 12.sp, lines = 1)
                }
                if (Nex.guest == null) IconBtn(if (i.starred) R.drawable.i_star else R.drawable.i_star_regular, if (i.starred) t("Bỏ gắn sao", "Unstar") else t("Gắn sao", "Star"), tint = if (i.starred) Color(0xFFF6B73C) else Color.White, size = 22.dp) { Nex.send("star", "ids" to listOf(i.id), "on" to !i.starred) }
                IconBtn(R.drawable.i_more_vertical_f, t("Tuỳ chọn", "Options"), tint = Color.White, size = 20.dp) { Ui.item = i; Ui.sheet = "item" }
            }
        }
        AnimatedVisibility(bars && i.kind == 1, Modifier.align(Alignment.BottomCenter), enter = fadeIn(), exit = fadeOut()) {
            val save = saver()
            Row(Modifier.fillMaxWidth().background(Ink.copy(alpha = 0.55f)).navigationBarsPadding().padding(6.dp), Arrangement.SpaceEvenly) {
                IconBtn(R.drawable.i_share_android_f, t("Chia sẻ", "Share"), tint = Color.White) { Ui.item = i; Ui.sheet = "share" }
                IconBtn(R.drawable.i_arrow_download, t("Tải xuống", "Download"), tint = Color.White) { save(listOf(i.id)) }
                IconBtn(R.drawable.i_info, t("Chi tiết", "Details"), tint = Color.White) { Ui.dialog = Dialog.Info(i) }
                if (Nex.guest == null) IconBtn(R.drawable.i_delete, t("Chuyển vào thùng rác", "Move to trash"), tint = Color.White) { close(); Nex.trash(listOf(i.id)) }
            }
        }
    }
}

/** Waits for the original file. */
@Composable
private fun Loaded(i: Item, content: @Composable (String) -> Unit) {
    val f = remember(i.id) { Nex.view(i.id, true) }
    DisposableEffect(i.id) { onDispose { Nex.unview(i.id) } }
    val path = f.path
    val e = f.error
    when {
        path != null -> Box(Modifier.fillMaxSize().statusBarsPadding().padding(top = 54.dp)) { content(path) }
        e != null -> Problem(i, e)
        else -> Column(Modifier.width(240.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Pic(iconOf(i), 72.dp)
            Bar(f.progress, Modifier.fillMaxWidth().padding(top = 24.dp))
            Txt(if (f.wait > 0) rest(f.wait) else "${human((i.size * f.progress).toLong())} / ${human(i.size)}", Modifier.padding(top = 10.dp), color = Color.White.copy(alpha = 0.7f), size = 13.sp)
        }
    }
}

@Composable
private fun Problem(i: Item, text: String) = Column(Modifier.padding(36.dp), horizontalAlignment = Alignment.CenterHorizontally) {
    Pic(iconOf(i), 84.dp)
    Txt(text, Modifier.padding(vertical = 20.dp), color = Color.White.copy(alpha = 0.8f), align = TextAlign.Center)
    Btn(t("Mở bằng app khác", "Open with another app"), icon = R.drawable.i_open) { Ui.dialog = Dialog.Send(i, false) }
}

@Composable
private fun Unknown(i: Item) = Problem(i, "${i.name}\n${t("Loại file này không xem trong app được.", "This type of file cannot be shown in the app.")}")

// ---- pictures ----

@Composable
private fun Picture(i: Item, bars: Boolean, tap: () -> Unit, zoom: (Boolean) -> Unit) {
    val f = remember(i.id) { Nex.view(i.id, false) }
    DisposableEffect(i.id) { onDispose { Nex.unview(i.id) } }
    val small = remember(i.id) { Thumbs.of(i.id) }.image
    var bad by remember(i.id) { mutableStateOf(false) }
    val full by produceState<ImageBitmap?>(null, f.path) {
        val p = f.path ?: return@produceState
        value = withContext(Dispatchers.IO) { runCatching { Pictures.decode(p, 3000, true).asImageBitmap() }.getOrNull() }
        bad = value == null
    }
    val medium by produceState<ImageBitmap?>(null, f.medium) {
        val p = f.medium ?: return@produceState
        value = withContext(Dispatchers.IO) { runCatching { Pictures.decode(p, 2048, true).asImageBitmap() }.getOrNull() }
    }
    val scale = remember { Animatable(1f) }
    // Enlarging is when the details of the original matter.
    val big by remember { derivedStateOf { scale.value > 1.2f } }
    LaunchedEffect(big) { if (big) Nex.view(i.id, true) }
    var off by remember { mutableStateOf(Offset.Zero) }
    val go = rememberCoroutineScope()
    BoxWithConstraints(Modifier.fillMaxSize(), Alignment.Center) {
        val w = constraints.maxWidth.toFloat()
        val h = constraints.maxHeight.toFloat()
        val fit = { o: Offset, k: Float -> Offset(o.x.coerceIn(-w * (k - 1) / 2, w * (k - 1) / 2), o.y.coerceIn(-h * (k - 1) / 2, h * (k - 1) / 2)) }
        val m = Modifier.fillMaxSize()
            .pointerInput(i.id) {
                detectTapGestures(onTap = { tap() }, onDoubleTap = { p ->
                    val to = if (scale.value > 1.1f) 1f else 2.8f
                    val target = if (to == 1f) Offset.Zero else fit(Offset(w / 2 - p.x, h / 2 - p.y) * (to - 1), to)
                    zoom(to > 1f)
                    go.launch {
                        val (from, o) = scale.value to off
                        scale.animateTo(to) { val k = if (to == from) 1f else (value - from) / (to - from); off = o + (target - o) * k }
                    }
                })
            }
            .pointerInput(i.id) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    do {
                        val e = awaitPointerEvent()
                        // One finger on a picture that is not enlarged belongs to the pager.
                        if (e.changes.count { it.pressed } > 1 || scale.value > 1.01f) {
                            val k = (scale.value * e.calculateZoom()).coerceIn(1f, 8f)
                            val mid = e.calculateCentroid(useCurrent = false).let { if (it == Offset.Unspecified) Offset(w / 2, h / 2) else it } - Offset(w / 2, h / 2)
                            val r = k / scale.value
                            off = fit((off - mid) * r + mid + e.calculatePan(), k)
                            go.launch { scale.snapTo(k) }
                            zoom(k > 1.01f)
                            e.changes.forEach { if (it.positionChanged()) it.consume() }
                        }
                    } while (e.changes.any { it.pressed })
                }
            }
            .graphicsLayer { scaleX = scale.value; scaleY = scale.value; translationX = off.x; translationY = off.y }
        val b = full ?: medium ?: small
        if (b != null) Image(b, i.name, m, contentScale = ContentScale.Fit)
        if (full == null) {
            val e = f.error
            val ask = medium != null && !f.full
            if ((e != null || bad) && medium == null) Problem(i, e ?: t("Điện thoại không đọc được định dạng này", "This phone cannot decode this format"))
            else if (!ask || bars) Column(
                Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 76.dp).clip(RoundedCornerShape(18.dp)).background(Ink.copy(alpha = 0.72f))
                    .clickable(ask || e != null) { Nex.view(i.id, true) }.padding(horizontal = 16.dp, vertical = 9.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Txt(when {
                    e != null || bad -> t("Không tải được ảnh gốc, chạm để thử lại", "The original could not be loaded. Tap to retry")
                    ask -> "${t("Xem ảnh gốc", "Load the original")} · ${human(i.size)}"
                    f.wait > 0 -> rest(f.wait)
                    else -> "${t("Đang tải ảnh gốc", "Loading the original")} ${(f.progress * 100).toInt()}%"
                }, color = Color.White, size = 13.sp, lines = 1)
                if (!ask && e == null && !bad) Bar(f.progress, Modifier.padding(top = 7.dp).width(170.dp), Color.White)
            }
        }
    }
}

// ---- video and music ----

@SuppressLint("UnsafeOptInUsageError")
@Composable
private fun Movie(i: Item, here: Boolean, bars: (Boolean) -> Unit) {
    val c = LocalContext.current
    val small = remember(i.id) { Thumbs.of(i.id) }.image
    val url = Nex.streams[i.id]
    var error by remember(i.id) { mutableStateOf(false) }
    LaunchedEffect(here) { if (here && url == null) Nex.send("stream", "id" to i.id) }
    if (error) return Problem(i, t("Điện thoại không phát được định dạng này", "This phone cannot play this format"))
    if (!here || url == null) {
        Box(Modifier.fillMaxSize(), Alignment.Center) {
            if (small != null) Image(small, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit) else Pic(iconOf(i), 96.dp)
        }
        return
    }
    val window = LocalActivity.current?.window
    val player = remember(url) {
        ExoPlayer.Builder(c).setHandleAudioBecomingNoisy(true).build().apply {
            setAudioAttributes(androidx.media3.common.AudioAttributes.DEFAULT, true)
            setMediaItem(MediaItem.fromUri(url))
            playWhenReady = true
            prepare()
        }
    }
    DisposableEffect(player) {
        val l = object : Player.Listener {
            override fun onPlayerError(e: PlaybackException) { error = true }
            override fun onIsPlayingChanged(on: Boolean) {
                if (on) window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) else window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
        }
        player.addListener(l)
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            player.release()
        }
    }
    // Leaving the app pauses a video; music goes on.
    val life = androidx.lifecycle.compose.LocalLifecycleOwner.current
    DisposableEffect(life) {
        val o = androidx.lifecycle.LifecycleEventObserver { _, e -> if (e == androidx.lifecycle.Lifecycle.Event.ON_STOP && i.kind == 2) player.pause() }
        life.lifecycle.addObserver(o)
        onDispose { life.lifecycle.removeObserver(o) }
    }
    Box(Modifier.fillMaxSize(), Alignment.Center) {
        if (i.kind == 3) Pic(R.drawable.f_audio, 120.dp)
        AndroidView({ x ->
            PlayerView(x).apply {
                this.player = player
                setShowNextButton(false)
                setShowPreviousButton(false)
                setShowBuffering(PlayerView.SHOW_BUFFERING_WHEN_PLAYING)
                setBackgroundColor(0)
                setShutterBackgroundColor(0)
                if (i.kind == 3) { videoSurfaceView?.visibility = android.view.View.GONE; controllerHideOnTouch = false; controllerShowTimeoutMs = 0; showController() }
                else setControllerVisibilityListener(PlayerView.ControllerVisibilityListener { v -> bars(v == android.view.View.VISIBLE) })
            }
        }, Modifier.fillMaxSize().navigationBarsPadding(), onRelease = { it.player = null })
    }
}

// ---- PDF ----

private class PdfFile(path: String) {
    private val d = PdfRenderer(ParcelFileDescriptor.open(File(path), ParcelFileDescriptor.MODE_READ_ONLY))
    private val one = Mutex()
    private var closed = false
    val count = d.pageCount
    /** Height by width; read page by page as it comes into view. */
    val ratios = HashMap<Int, Float>()

    val first = if (count > 0) d.openPage(0).use { it.height.toFloat() / it.width } else 1.414f

    suspend fun page(n: Int, w: Int): ImageBitmap? = one.withLock {
        withContext(Dispatchers.IO) {
            if (closed) null else runCatching {
                d.openPage(n).use { p ->
                    val r = p.height.toFloat() / p.width.coerceAtLeast(1)
                    val b = Bitmap.createBitmap(w, (w * r).toInt().coerceIn(1, 8000), Bitmap.Config.ARGB_8888)
                    b.eraseColor(-1)
                    p.render(b, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                    ratios[n] = r
                    b.asImageBitmap()
                }
            }.getOrNull()
        }
    }
    suspend fun close() = one.withLock { closed = true; runCatching { d.close() }; Unit }
}

@OptIn(kotlinx.coroutines.DelicateCoroutinesApi::class)
@Composable
private fun Pdf(i: Item, path: String) {
    val r by produceState<Result<PdfFile>?>(null, path) { value = withContext(Dispatchers.IO) { runCatching { PdfFile(path) } } }
    val f = r?.getOrNull()
    if (r?.isFailure == true) return Box(Modifier.fillMaxSize(), Alignment.Center) {
        Problem(i, if (r?.exceptionOrNull() is SecurityException) t("File PDF này có mật khẩu.", "This PDF is password protected.") else t("Không đọc được file PDF này.", "This PDF cannot be read."))
    }
    f ?: return
    DisposableEffect(f) { onDispose { kotlinx.coroutines.GlobalScope.launch(Dispatchers.IO) { f.close() } } }
    val list = rememberLazyListState()
    val side = rememberScrollState()
    var zoom by remember { mutableFloatStateOf(1f) }
    BoxWithConstraints(Modifier.fillMaxSize().pointerInput(Unit) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            do {
                // Seen before the list, so that two fingers never scroll.
                val e = awaitPointerEvent(PointerEventPass.Initial)
                if (e.changes.count { it.pressed } > 1) {
                    val old = zoom
                    zoom = (zoom * e.calculateZoom()).coerceIn(1f, 5f)
                    val mid = e.calculateCentroid()
                    val pan = e.calculatePan()
                    val k = zoom / old - 1
                    side.dispatchRawDelta((side.value + mid.x) * k - pan.x)
                    list.dispatchRawDelta((list.firstVisibleItemScrollOffset + mid.y) * k - pan.y)
                    e.changes.forEach { it.consume() }
                }
            } while (e.changes.any { it.pressed })
        }
    }) {
        val w = maxWidth
        val px = with(LocalDensity.current) { w.toPx() }
        // Sharp enough for the current zoom, redrawn only when it doubles.
        val res = (px * if (zoom > 2.4f) 3f else if (zoom > 1.3f) 2f else 1f).toInt().coerceAtMost(3200)
        Box(Modifier.fillMaxSize().horizontalScroll(side)) {
            LazyColumn(Modifier.width(w * zoom).fillMaxHeight(), list, PaddingValues(bottom = 40.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                items(f.count) { n ->
                    var bmp by remember { mutableStateOf<ImageBitmap?>(null) }
                    LaunchedEffect(res) { f.page(n, res)?.let { bmp = it } }
                    val b = bmp
                    Box(Modifier.fillMaxWidth().aspectRatio(1f / (b?.let { it.height.toFloat() / it.width } ?: f.ratios[n] ?: f.first)).background(Color.White)) {
                        if (b != null) Image(b, "${t("Trang", "Page")} ${n + 1}", Modifier.fillMaxSize(), contentScale = ContentScale.FillWidth)
                    }
                }
            }
        }
        Txt("${list.firstVisibleItemIndex + 1} / ${f.count}", Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 18.dp).clip(RoundedCornerShape(12.dp)).background(Ink.copy(alpha = 0.7f)).padding(horizontal = 12.dp, vertical = 5.dp), color = Color.White, size = 13.sp)
    }
}

// ---- Office files and text ----

/** The core turns the document into plain web pages. Scripts are off and the view cannot reach the network. */
@SuppressLint("ClickableViewAccessibility")
@Composable
private fun Doc(i: Item, path: String) {
    val out = remember(path) { File(NexApp.it.cacheDir, "pages/${path.hashCode()}") }
    var tab by remember { mutableIntStateOf(0) }
    val r by produceState<Result<Array<String>>?>(null, path) {
        value = withContext(Dispatchers.IO) {
            runCatching { Native.render(path, out.path, t("Chỉ hiện phần đầu. Tải về để xem toàn bộ.", "Only the beginning is shown. Download the file to see all of it."))!! }
        }
    }
    DisposableEffect(out) { onDispose { Thread { out.deleteRecursively() }.start() } }
    val names = r?.getOrNull()
    if (r?.isFailure == true) return Box(Modifier.fillMaxSize(), Alignment.Center) {
        Problem(i, t("Không đọc được file này. File có thể bị hỏng hoặc có mật khẩu.", "This file cannot be read. It may be damaged or password protected."))
    }
    if (names == null) return Box(Modifier.fillMaxSize(), Alignment.Center) { Wait(t("Đang mở…", "Opening…")) }
    var drawn by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().background(Color.White)) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
        AndroidView({ c ->
            WebView(c).apply {
                settings.javaScriptEnabled = false
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.blockNetworkLoads = true
                settings.useWideViewPort = true
                // Pages fit the screen. A spreadsheet starts at a readable size instead.
                settings.loadWithOverviewMode = names[0].isEmpty()
                settings.setSupportZoom(true)
                settings.builtInZoomControls = true
                settings.displayZoomControls = false
                webViewClient = object : WebViewClient() {
                    override fun onPageCommitVisible(v: WebView, u: String) { drawn = true }
                    override fun shouldOverrideUrlLoading(v: WebView, q: WebResourceRequest) = true
                    override fun shouldInterceptRequest(v: WebView, q: WebResourceRequest): WebResourceResponse {
                        val n = q.url.lastPathSegment?.toIntOrNull()
                        val f = if (q.url.host == "nexdrive.invalid" && n != null) File(out, "$n.html") else null
                        return WebResourceResponse("text/html", "utf-8", f?.takeIf { it.exists() }?.inputStream() ?: ByteArrayInputStream(ByteArray(0)))
                    }
                }
            }
        }, Modifier.fillMaxSize(), onRelease = { it.destroy() }) { v ->
            val u = "https://nexdrive.invalid/$tab"
            if (v.tag != u) { v.tag = u; v.loadUrl(u) }
        }
        if (!drawn) androidx.compose.material3.CircularProgressIndicator(Modifier.align(Alignment.Center), th.accent)
        }
        if (names.size > 1) Row(Modifier.fillMaxWidth().background(Ink).horizontalScroll(rememberScrollState()).navigationBarsPadding().height(48.dp).padding(horizontal = 8.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
            names.forEachIndexed { n, s ->
                Box(Modifier.clip(RoundedCornerShape(10.dp)).background(if (n == tab) th.accent else Color.White.copy(alpha = 0.1f)).clickable { tab = n }.padding(horizontal = 14.dp, vertical = 7.dp)) { Txt(s, color = Color.White, size = 13.sp, lines = 1) }
            }
        }
    }
}
