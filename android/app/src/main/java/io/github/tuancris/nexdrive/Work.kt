package io.github.tuancris.nexdrive

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.provider.MediaStore

/** Keeps the app alive while files are moving, with the progress in a notification. */
class TransferService : Service() {
    private var cpu: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null

    override fun onBind(i: Intent?): IBinder? = null

    override fun onCreate() {
        it = this
        cpu = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "nexdrive:transfer").apply { acquire(6 * 3600_000L) }
        @Suppress("DEPRECATION")
        wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "nexdrive:transfer").apply { acquire() }
    }

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        // Android gives an app a few seconds to do this after it asked for the service.
        runCatching {
            if (Build.VERSION.SDK_INT >= 29) startForeground(1, note(this), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC) else startForeground(1, note(this))
        }
        if (i?.action == "pause") Nex.send("pause", "id" to null)
        if (!Nex.busy) stopSelf()
        return START_NOT_STICKY
    }

    /** Android 15 limits this kind of work to six hours a day. Transfers go on whenever the app is open. */
    override fun onTimeout(id: Int, type: Int) = stopSelf()

    override fun onDestroy() {
        it = null
        cpu?.takeIf { l -> l.isHeld }?.release()
        wifi?.takeIf { l -> l.isHeld }?.release()
    }

    companion object {
        private var it: TransferService? = null
        private var shown = 0L

        private fun note(c: Context): Notification {
            val nm = c.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(NotificationChannel("transfers", t("Truyền file", "Transfers"), NotificationManager.IMPORTANCE_LOW))
            val v = Nex.transfers.values.toList()
            val left = v.sumOf { it.active + it.queued }
            val speed = v.sumOf { x -> x.rows.sumOf { it.speed } }
            val flood = v.maxOfOrNull { it.flood } ?: 0
            val open = PendingIntent.getActivity(c, 0, Intent(c, MainActivity::class.java).putExtra("open", "transfers"), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val pause = PendingIntent.getService(c, 0, Intent(c, TransferService::class.java).setAction("pause"), PendingIntent.FLAG_IMMUTABLE)
            return Notification.Builder(c, "transfers")
                .setSmallIcon(R.drawable.i_upload)
                .setColor(0xFF2F6BFF.toInt())
                .setContentTitle("${t("Đang truyền", "Transferring")} $left ${t("file", if (left == 1) "file" else "files")}")
                .setContentText(if (flood > 0) "${t("Telegram bắt chờ", "Telegram asked to wait")} ${flood}s" else "${human(speed)}/s")
                .setProgress(1000, ((Nex.transfers[Nex.current] ?: Transfers()).progress() * 1000).toInt(), false)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(open)
                .addAction(Notification.Action.Builder(Icon.createWithResource(c, R.drawable.i_pause), t("Tạm dừng", "Pause"), pause).build())
                .build()
        }

        /** Called on the main thread whenever a transfer list changes. */
        fun update() {
            val c = NexApp.it
            val s = it
            if (Nex.busy && s == null) {
                // Not allowed while the app is in the background; the job that started the transfer keeps it alive then.
                if (MainActivity.visible) runCatching { c.startForegroundService(Intent(c, TransferService::class.java)) }
            } else if (!Nex.busy) {
                s?.stopSelf()
            } else if (s != null && System.currentTimeMillis() - shown > 900) {
                shown = System.currentTimeMillis()
                runCatching { c.getSystemService(NotificationManager::class.java).notify(1, note(c)) }
            }
        }
    }
}

/** Uploads new photos while the app is closed: shortly after one is taken, and about once an hour in any case. */
class BackupJob : JobService() {
    private var quiet = 0
    private var run: Runnable? = null

    override fun onStartJob(p: JobParameters): Boolean {
        // A job that waits for new photos runs once, so ask for the next one right away. It needs the other number:
        // Android stops a running job when its own number is scheduled again.
        if (p.jobId != HOURLY) watch(this, if (p.jobId == PHOTOS) PHOTOS_TOO else PHOTOS)
        quiet = 0
        var step = 0
        val r = object : Runnable {
            override fun run() {
                step++
                if (step == 2) Nex.send("backup_now")
                quiet = if (Nex.busy) 0 else quiet + 1
                if (step > 6 && quiet > 4) jobFinished(p, false) else NexApp.main.postDelayed(this, 2000)
            }
        }
        run = r
        // Photos need a moment to be written completely; see the ten-second rule in the core.
        NexApp.main.postDelayed(r, if (p.jobId != HOURLY) 11_000 else 1000)
        return true
    }

    override fun onStopJob(p: JobParameters): Boolean {
        run?.let(NexApp.main::removeCallbacks)
        return true
    }

    companion object {
        private const val HOURLY = 1
        private const val PHOTOS = 2
        private const val PHOTOS_TOO = 3
        private var state = ""

        private fun network() = if (Nex.mobile) JobInfo.NETWORK_TYPE_ANY else JobInfo.NETWORK_TYPE_UNMETERED
        private fun job(c: Context, id: Int) = JobInfo.Builder(id, ComponentName(c, BackupJob::class.java)).setRequiredNetworkType(network())

        private fun watch(c: Context, id: Int) {
            val j = job(c, id).setTriggerContentUpdateDelay(5000).setTriggerContentMaxDelay(60_000)
            for (u in listOf(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, MediaStore.Video.Media.EXTERNAL_CONTENT_URI))
                j.addTriggerContentUri(JobInfo.TriggerContentUri(u, JobInfo.TriggerContentUri.FLAG_NOTIFY_FOR_DESCENDANTS))
            runCatching { c.getSystemService(JobScheduler::class.java).schedule(j.build()) }
        }

        /** `sure`: every account has reported, so an empty answer means there is nothing to watch. */
        fun plan(on: Boolean, sure: Boolean) {
            if (!on && !sure) return
            val s = "$on ${Nex.mobile}"
            if (s == state) return
            state = s
            val c = NexApp.it
            val js = c.getSystemService(JobScheduler::class.java)
            if (!on) return js.cancelAll()
            // This also runs when a job has just started the app, and that job must not be replaced.
            @Suppress("DEPRECATION")
            val known = js.allPendingJobs.filter { it.networkType == network() }.map { it.id }
            if (HOURLY !in known) runCatching { js.schedule(job(c, HOURLY).setPeriodic(3600_000).setPersisted(true).build()) }
            if (PHOTOS !in known && PHOTOS_TOO !in known) {
                js.cancel(PHOTOS_TOO)
                watch(c, PHOTOS)
            }
        }
    }
}
