package io.github.tuancris.nexdrive

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.pdf.PdfRenderer
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.util.LruCache
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.Executors
import kotlin.math.max

object Pictures {
    private const val SIDE = 320

    private fun fd(path: String): ParcelFileDescriptor? =
        if (path.startsWith("content:")) NexApp.it.contentResolver.openFileDescriptor(Uri.parse(path), "r")
        else ParcelFileDescriptor.open(File(path), ParcelFileDescriptor.MODE_READ_ONLY)

    /** JPEG with a long side of at most 320 px, uploaded next to the file. */
    fun thumbnail(path: String): ByteArray? {
        val bmp = picture(path) ?: video(path) ?: pdf(path) ?: return null
        val k = SIDE.toFloat() / max(bmp.width, bmp.height)
        val small = if (k < 1) Bitmap.createScaledBitmap(bmp, max(1, (bmp.width * k).toInt()), max(1, (bmp.height * k).toInt()), true) else bmp
        return ByteArrayOutputStream().also { small.compress(Bitmap.CompressFormat.JPEG, 82, it) }.toByteArray()
    }

    /** JPEG that fills a screen, uploaded in packs so that looking through photos does not need the originals. */
    fun preview(path: String): ByteArray =
        ByteArrayOutputStream().also { decode(path, 1600, false).compress(Bitmap.CompressFormat.JPEG, 80, it) }.toByteArray()

    private fun picture(path: String) = runCatching { decode(path, SIDE, false) }.getOrNull()

    private fun video(path: String): Bitmap? = runCatching {
        val r = MediaMetadataRetriever()
        try {
            fd(path)!!.use { r.setDataSource(it.fileDescriptor) }
            r.getScaledFrameAtTime(1_000_000, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, 640, 640) ?: r.embeddedPicture?.let {
                ImageDecoder.decodeBitmap(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(it))) { d, _, _ -> d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE }
            }
        } finally {
            r.release()
        }
    }.getOrNull()

    private fun pdf(path: String): Bitmap? = runCatching {
        PdfRenderer(fd(path)!!).use { d ->
            d.openPage(0).use { p ->
                Bitmap.createBitmap(SIDE, (SIDE * p.height / p.width.coerceAtLeast(1)).coerceIn(1, SIDE * 2), Bitmap.Config.ARGB_8888).also {
                    it.eraseColor(-1)
                    p.render(it, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                }
            }
        }
    }.getOrNull()

    /** Turned upright, with a long side of at most `side`. */
    fun decode(path: String, side: Int, screen: Boolean): Bitmap {
        val src = if (path.startsWith("content:")) ImageDecoder.createSource(NexApp.it.contentResolver, Uri.parse(path)) else ImageDecoder.createSource(File(path))
        return ImageDecoder.decodeBitmap(src) { d, info, _ ->
            val k = side.toFloat() / max(info.size.width, info.size.height)
            if (k < 1) d.setTargetSize(max(1, (info.size.width * k).toInt()), max(1, (info.size.height * k).toInt()))
            // Hardware bitmaps scroll faster but cannot be compressed again.
            d.allocator = if (screen) ImageDecoder.ALLOCATOR_DEFAULT else ImageDecoder.ALLOCATOR_SOFTWARE
        }
    }
}

class Thumb {
    var image by mutableStateOf<ImageBitmap?>(null)
    var asked = false
}

/** Thumbnails that were on screen recently. */
object Thumbs {
    private val cache = LruCache<String, Thumb>(300)
    private val pool = Executors.newFixedThreadPool(3)

    fun of(id: String): Thumb {
        val h = cache[id] ?: Thumb().also { cache.put(id, it) }
        if (!h.asked) {
            h.asked = true
            Nex.send("thumb", "id" to id)
        }
        return h
    }

    fun ready(id: String, path: String?) {
        path ?: return
        pool.execute {
            val b = runCatching { Pictures.decode(path, 480, true).asImageBitmap() }.getOrNull() ?: return@execute
            NexApp.main.post { cache[id]?.image = b }
        }
    }

    /** Thumbnails that were missing may exist now. Pictures on screen hold on to their entry, so ask again for those. */
    fun again() {
        for ((id, h) in cache.snapshot()) if (h.asked && h.image == null) Nex.send("thumb", "id" to id)
    }

    fun clear() = cache.evictAll()
}
