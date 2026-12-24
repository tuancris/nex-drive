package io.github.tuancris.nexdrive

import android.net.Uri
import android.os.ParcelFileDescriptor
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The Rust core. Commands and events are JSON; see crates/nex-android. */
object Native {
    init {
        System.loadLibrary("nexdrive")
    }

    @JvmStatic external fun start(dir: String, device: String, english: Boolean)
    @JvmStatic external fun send(json: String)
    @JvmStatic external fun update(raw: ByteArray): String?
    @JvmStatic external fun render(file: String, out: String, note: String): Array<String>?

    // Everything below is called by Rust, from any thread.

    @JvmStatic fun onEvent(json: String) = Nex.onEvent(json)

    /** A key that never leaves the phone's secure hardware wraps the Telegram session and the vault key. */
    private val key: SecretKey by lazy {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        ks.getKey("nexdrive", null) as? SecretKey ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(
                KeyGenParameterSpec.Builder("nexdrive", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setKeySize(256)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build()
            )
            generateKey()
        }
    }

    @JvmStatic fun seal(b: ByteArray): ByteArray? = runCatching {
        synchronized(this) {
            val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key) }
            c.iv + c.doFinal(b)
        }
    }.getOrNull()

    @JvmStatic fun open(b: ByteArray): ByteArray? = runCatching {
        synchronized(this) {
            val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, b, 0, 12)) }
            c.doFinal(b, 12, b.size - 12)
        }
    }.getOrNull()

    @JvmStatic fun thumb(path: String): ByteArray? = runCatching { Pictures.thumbnail(path) }.getOrNull()

    @JvmStatic fun preview(path: String): ByteArray? = runCatching { Pictures.preview(path) }.getOrNull()

    @JvmStatic fun openFd(uri: String): Int =
        runCatching { NexApp.it.contentResolver.openFileDescriptor(Uri.parse(uri), "r")?.let(ParcelFileDescriptor::detachFd) }.getOrNull() ?: -1

    @JvmStatic fun tree(path: String): ByteArray? = runCatching { Folders.list(path) }.getOrNull()

    @JvmStatic fun mayBackup(): Boolean = Net.mayBackup()
}
