package dev.brtlyrics.app

import android.app.Activity
import android.app.ActivityManager
import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.text.Editable
import android.text.TextWatcher
import android.view.WindowManager
import android.widget.ArrayAdapter
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ListView
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import uniffi.brtlyrics_mobile.LyricsEngine
import uniffi.brtlyrics_mobile.MobileIdleMode
import uniffi.brtlyrics_mobile.MobileTextMode
import uniffi.brtlyrics_mobile.createEngine
import kotlin.math.abs

class MainActivity : Activity(), LyricsViewCallbacks {
    private val handler = Handler(Looper.getMainLooper())
    private val mediaExecutor = Executors.newSingleThreadScheduledExecutor()
    private var mediaPollTask: ScheduledFuture<*>? = null
    private lateinit var engine: LyricsEngine
    private lateinit var mediaTracker: MediaTracker
    private lateinit var lyricsView: LyricsView

    @Volatile private var hasLivePlayer = false
    private var activeDialog: AlertDialog? = null
    private val pinCheckRunnable = Runnable {
        if (!isDestroyed && !isFinishing && hasWindowFocus() && !isSystemPinned()) {
            offerPinFallback()
        }
    }

    private var bgIndex = Constants.WHITE_INDEX
    private var autoBw = false
    private var style = StyleMode.BRAT
    private var idleMode = MobileIdleMode.TITLE
    private var textMode = MobileTextMode.NORMAL
    private var targetLang = "en"
    private val syncOffsets = LinkedHashMap<String, Long>()
    private var forcedDemo = false
    private var wasUsingDemo = true
    private var lastBlockKey: String? = null
    private var touchLocked = false
    private var permissionPromptShown = false

    private var demoParaIdx = 0
    private var demoWordIdx = 0
    private var demoWords: List<String> = emptyList()
    private var demoPlaying = true
    private var demoNextAt = 0L

    private var hudShown = true
    private var hudAlpha = 1f
    private var hudHideAt = 0L
    private var hudAnimAt = 0L
    private var toastText: String? = null
    private var toastHideAt = 0L
    private var toastFadeEnd = 0L
    private var dialogOpen = false

    private val frameRunnable = object : Runnable {
        override fun run() {
            val now = SystemClock.elapsedRealtime()
            val delay = stepAndDraw(now)
            handler.postDelayed(this, delay)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        applyImmersiveFullscreen()

        engine = createEngine()
        mediaTracker = MediaTracker(this)
        lyricsView = LyricsView(this, this)
        setContentView(lyricsView)

        val now = SystemClock.elapsedRealtime()
        hudAnimAt = now
        hudHideAt = now + Constants.HUD_IDLE_MS
        startDemoParagraph(now)
    }

    override fun onResume() {
        super.onResume()
        applyImmersiveFullscreen()
        if (!dialogOpen) {
            scheduleHudHide(SystemClock.elapsedRealtime())
        }
        if (!mediaTracker.hasAccess() && !permissionPromptShown) {
            permissionPromptShown = true
            showNotificationAccessDialog()
        }
        mediaPollTask?.cancel(false)
        mediaPollTask = mediaExecutor.scheduleWithFixedDelay(
            {
                if (!::engine.isInitialized) return@scheduleWithFixedDelay
                val sample = mediaTracker.readActive()
                hasLivePlayer = sample != null
                engine.updatePlayback(sample)
            },
            0L,
            200L,
            TimeUnit.MILLISECONDS,
        )
        requestFrameNow()
    }

    override fun onPause() {
        super.onPause()
        handler.removeCallbacks(frameRunnable)
        handler.removeCallbacks(pinCheckRunnable)
        mediaPollTask?.cancel(false)
        mediaPollTask = null
    }

    override fun onDestroy() {
        handler.removeCallbacks(frameRunnable)
        handler.removeCallbacks(pinCheckRunnable)
        mediaPollTask?.cancel(false)
        mediaExecutor.shutdownNow()
        activeDialog?.dismiss()
        activeDialog = null
        if (::engine.isInitialized) {
            engine.shutdown()
            engine.close()
        }
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            applyImmersiveFullscreen()
        }
    }

    private fun applyImmersiveFullscreen() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
    }

    private fun isSystemPinned(): Boolean {
        val am = getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        return am.lockTaskModeState != ActivityManager.LOCK_TASK_MODE_NONE
    }

    private fun requestFrameNow() {
        handler.removeCallbacks(frameRunnable)
        handler.post(frameRunnable)
    }

    private fun showManagedDialog(dialog: AlertDialog) {
        activeDialog?.dismiss()
        activeDialog = dialog
        dialogOpen = true
        hudHideAt = 0L
        dialog.setOnDismissListener {
            if (activeDialog === dialog) {
                activeDialog = null
                dialogOpen = false
                applyImmersiveFullscreen()
                scheduleHudHide(SystemClock.elapsedRealtime())
                requestFrameNow()
            }
        }
        dialog.show()
    }

    private fun isAppPinningSettingEnabled(): Boolean? = try {
        when (Settings.Secure.getInt(contentResolver, "lock_to_app_enabled")) {
            1 -> true
            0 -> false
            else -> null
        }
    } catch (_: Exception) {
        null
    }

    private fun togglePin() {
        handler.removeCallbacks(pinCheckRunnable)
        if (isSystemPinned()) {
            try {
                stopLockTask()
            } catch (_: Exception) {
                // Ignore if already unpinned by system gesture.
            }
            requestFrameNow()
            return
        }
        if (isAppPinningSettingEnabled() == false) {
            offerPinFallback()
            return
        }
        try {
            startLockTask()
        } catch (_: Exception) {
            offerPinFallback()
            return
        }
        handler.postDelayed(pinCheckRunnable, 1_500L)
    }

    private fun offerPinFallback() {
        val dialog = AlertDialog.Builder(this)
            .setTitle("App pinning is off")
            .setMessage("Enable App Pinning in Security settings to lock system bars, or lock taps inside this app instead.")
            .setPositiveButton("Security settings") { _, _ ->
                try {
                    startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS))
                } catch (_: Exception) {
                    startActivity(Intent(Settings.ACTION_SETTINGS))
                }
            }
            .setNeutralButton("Lock taps here") { _, _ ->
                touchLocked = true
                toastText = null
                hudShown = false
                requestFrameNow()
            }
            .setNegativeButton("Cancel", null)
            .create()
        showManagedDialog(dialog)
    }

    private fun showNotificationAccessDialog() {
        val dialog = AlertDialog.Builder(this)
            .setTitle("Allow media access")
            .setMessage(
                "br#tlyrics needs Notification Access to read the playing track from Spotify, YouTube Music, etc. " +
                    "On Android 13+ sideloaded APKs, open App Info → Allow restricted settings first if the toggle is disabled.",
            )
            .setPositiveButton("Open settings") { _, _ ->
                try {
                    startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                } catch (_: Exception) {
                    startActivity(Intent(Settings.ACTION_SETTINGS))
                }
            }
            .setNegativeButton("Demo mode", null)
            .create()
        showManagedDialog(dialog)
    }

    private fun showLangPicker() {
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            val pad = (16 * resources.displayMetrics.density).toInt()
            setPadding(pad, pad, pad, 0)
        }
        val search = EditText(this).apply {
            hint = "search language or code..."
            isSingleLine = true
        }
        val list = ListView(this)
        var filtered = Constants.TARGET_LANGS
        val labels = ArrayList(filtered.map { "${it.second.lowercase()} (${it.first.lowercase()})" })
        val adapter = ArrayAdapter(this, android.R.layout.simple_list_item_1, labels)
        list.adapter = adapter
        container.addView(search)
        container.addView(list)

        val dialog = AlertDialog.Builder(this)
            .setTitle("Translation language")
            .setView(container)
            .setNegativeButton("Close", null)
            .create()

        search.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                val q = s?.toString().orEmpty().trim().lowercase()
                filtered = if (q.isEmpty()) {
                    Constants.TARGET_LANGS
                } else {
                    Constants.TARGET_LANGS.filter {
                        it.second.lowercase().contains(q) || it.first.lowercase().contains(q)
                    }
                }
                labels.clear()
                labels.addAll(filtered.map { "${it.second.lowercase()} (${it.first.lowercase()})" })
                adapter.notifyDataSetChanged()
            }
        })

        list.setOnItemClickListener { _, _, position, _ ->
            val chosen = filtered.getOrNull(position) ?: return@setOnItemClickListener
            targetLang = chosen.first
            dialog.dismiss()
            if (!isUsingDemo()) {
                textMode = MobileTextMode.TRANSLATION
                lastBlockKey = null
                syncEngineMode()
            }
            showToast("tl · ${chosen.first.lowercase()}", SystemClock.elapsedRealtime())
            requestFrameNow()
        }

        showManagedDialog(dialog)
    }

    private fun showControlsSheet() {
        val items = arrayOf(
            "sync −100ms",
            "sync −25ms",
            "sync reset",
            "sync +25ms",
            "sync +100ms",
            if (autoBw) "auto b/w: on" else "auto b/w: off",
            if (forcedDemo) "demo mode: on" else "demo mode: off",
            if (touchLocked) "unlock taps" else "lock taps",
            if (isSystemPinned()) "unpin app" else "pin app",
            "media access settings",
        )
        val dialog = AlertDialog.Builder(this)
            .setTitle("Controls")
            .setItems(items) { d, which ->
                d.dismiss()
                val now = SystemClock.elapsedRealtime()
                when (which) {
                    0 -> changeOffset(-100L, now)
                    1 -> changeOffset(-25L, now)
                    2 -> changeOffset(0L, now)
                    3 -> changeOffset(25L, now)
                    4 -> changeOffset(100L, now)
                    5 -> toggleAutoBw(now)
                    6 -> toggleDemo(now)
                    7 -> {
                        touchLocked = !touchLocked
                        if (touchLocked) {
                            toastText = null
                            hudShown = false
                        }
                    }
                    8 -> togglePin()
                    9 -> showNotificationAccessDialog()
                }
                requestFrameNow()
            }
            .create()
        showManagedDialog(dialog)
    }

    private fun isUsingDemo(): Boolean = forcedDemo || !hasLivePlayer

    private fun currentOffset(): Long {
        val tid = engine.currentTrackId() ?: return 0L
        return syncOffsets[tid] ?: 0L
    }

    private fun changeOffset(delta: Long, now: Long) {
        val tid = engine.currentTrackId() ?: return
        val next = if (delta == 0L) {
            0L
        } else {
            (currentOffset() + delta).coerceIn(-Constants.MAX_OFFSET_MS, Constants.MAX_OFFSET_MS)
        }
        if (next == 0L) {
            syncOffsets.remove(tid)
            showToast("sync · reset", now)
        } else {
            if (!syncOffsets.containsKey(tid) && syncOffsets.size >= Constants.MAX_SAVED_OFFSETS) {
                val first = syncOffsets.entries.iterator()
                if (first.hasNext()) {
                    first.next()
                    first.remove()
                }
            }
            syncOffsets[tid] = next
            val sign = if (next > 0L) "+" else ""
            showToast("sync · ${sign}${next}ms", now)
        }
    }

    private fun toggleAutoBw(now: Long) {
        autoBw = !autoBw
        val name = Constants.BG_COLORS[bgIndex].name
        if (autoBw && name != "white" && name != "black") {
            bgIndex = Constants.WHITE_INDEX
        }
        showToast(if (autoBw) "auto b/w · on" else "auto b/w · off", now)
    }

    private fun toggleDemo(now: Long) {
        forcedDemo = !forcedDemo
        syncEngineMode()
        showToast(if (forcedDemo) "demo · on" else "demo · off", now)
    }

    private fun syncEngineMode() {
        val mode = if (forcedDemo) MobileTextMode.NORMAL else textMode
        engine.setMode(mode, targetLang)
    }

    private fun showToast(text: String, now: Long) {
        if (!hudShown) return
        toastText = text
        toastHideAt = now + Constants.TOAST_MS
        toastFadeEnd = toastHideAt + Constants.FADE_MS.toLong()
    }

    private fun scheduleHudHide(now: Long) {
        hudHideAt = if (dialogOpen || touchLocked) 0L else now + Constants.HUD_IDLE_MS
    }

    private fun setHudShown(shown: Boolean, now: Long) {
        if (hudShown != shown) {
            hudShown = shown
            if (!shown) {
                toastText = null
            }
            hudAnimAt = now
        }
    }

    private fun checkAutoBw(blockKey: String?) {
        if (blockKey == null || blockKey == lastBlockKey) return
        val hadPrev = lastBlockKey != null
        lastBlockKey = blockKey
        if (autoBw && hadPrev) {
            bgIndex = if (Constants.BG_COLORS[bgIndex].name == "white") {
                Constants.BLACK_INDEX
            } else {
                Constants.WHITE_INDEX
            }
        }
    }

    private fun startDemoParagraph(now: Long) {
        demoWords = Constants.DEMO_PARAGRAPHS[demoParaIdx].split(Regex("\\s+")).filter { it.isNotEmpty() }
        demoWordIdx = 0
        if (demoPlaying) {
            advanceDemo(now)
        } else {
            demoWordIdx = if (demoWords.isNotEmpty()) 1 else 0
            demoNextAt = 0L
        }
        checkAutoBw("demo::$demoParaIdx")
    }

    private fun advanceDemo(now: Long) {
        if (demoWordIdx < demoWords.size) {
            val w = demoWords[demoWordIdx]
            demoWordIdx += 1
            var wait = (150L + w.length * 32L).coerceIn(200L, 460L)
            if (demoWordIdx == demoWords.size) {
                wait += 1300L
            }
            demoNextAt = now + wait
        } else {
            demoParaIdx = (demoParaIdx + 1) % Constants.DEMO_PARAGRAPHS.size
            startDemoParagraph(now)
        }
    }

    private fun stepAndDraw(now: Long): Long {
        val usingDemo = isUsingDemo()
        if (usingDemo != wasUsingDemo) {
            lastBlockKey = null
            if (usingDemo) {
                demoPlaying = true
                startDemoParagraph(now)
            }
            wasUsingDemo = usingDemo
        }

        if (usingDemo && demoPlaying && demoNextAt > 0L && now >= demoNextAt) {
            advanceDemo(now)
        }

        if (hudHideAt > 0L && now >= hudHideAt) {
            hudHideAt = 0L
            if (!dialogOpen) {
                setHudShown(false, now)
            }
        }

        val targetAlpha = if (hudShown && !touchLocked) 1f else 0f
        val dt = (now - hudAnimAt).coerceIn(0L, 34L).toFloat()
        hudAnimAt = now
        val hudAnimating = abs(hudAlpha - targetAlpha) > 0.005f
        if (hudAnimating) {
            val step = dt / Constants.FADE_MS
            hudAlpha = if (targetAlpha > hudAlpha) {
                (hudAlpha + step).coerceAtMost(1f)
            } else {
                (hudAlpha - step).coerceAtLeast(0f)
            }
        } else {
            hudAlpha = targetAlpha
        }

        var toastAnimating = false
        val tAlpha = when {
            toastText == null -> 0f
            now < toastHideAt -> 1f
            now < toastFadeEnd -> {
                toastAnimating = true
                ((toastFadeEnd - now).toFloat() / Constants.FADE_MS).coerceIn(0f, 1f)
            }
            else -> {
                toastText = null
                0f
            }
        }

        val idleLabel = when (idleMode) {
            MobileIdleMode.TITLE -> "title"
            MobileIdleMode.DOTS -> "..."
            MobileIdleMode.NOTE -> "note"
        }

        val frame = if (!usingDemo) {
            engine.pollDisplay(idleMode, currentOffset())
        } else {
            null
        }

        val modeMatches = frame != null &&
            (frame.textMode ?: "normal").equals(textMode.name, ignoreCase = true) &&
            (textMode != MobileTextMode.TRANSLATION || (frame.targetLang ?: "").equals(targetLang, ignoreCase = true))
        val quotaWarn = modeMatches && frame!!.quotaFinished
        val modeLabel = when {
            usingDemo -> ""
            frame != null && (frame.transitioning || (textMode != MobileTextMode.NORMAL && frame.textMode != null && !modeMatches)) ->
                if (textMode == MobileTextMode.TRANSLATION) "${targetLang.lowercase()}..." else "${textMode.name.lowercase()}..."
            textMode == MobileTextMode.TRANSLATION ->
                if (quotaWarn) "${targetLang.lowercase()} !" else targetLang.lowercase()
            textMode == MobileTextMode.ROMAJI ->
                if (quotaWarn) "romaji !" else "romaji"
            else -> "normal"
        }

        if (frame != null) {
            checkAutoBw(frame.blockKey)
        }

        val viewState = if (frame != null && !usingDemo) {
            ViewState(
                bgIndex = bgIndex,
                style = style,
                idleLabel = idleLabel,
                modeLabel = modeLabel,
                targetLang = targetLang,
                isDemo = false,
                playing = frame.playing,
                pinned = isSystemPinned(),
                touchLocked = touchLocked,
                sourceLabel = frame.baseSource,
                trackLabel = frame.hudTrack,
                lyricText = frame.text,
                lyricSingle = frame.single,
                offsetMs = currentOffset(),
                quotaWarn = quotaWarn,
                progress = frame.progress?.toFloat(),
                hudAlpha = hudAlpha,
                toastText = toastText,
                toastAlpha = tAlpha,
            )
        } else {
            val demoTrack = when {
                forcedDemo -> ""
                !mediaTracker.hasAccess() -> "tap ··· → media access"
                else -> "no player running"
            }
            ViewState(
                bgIndex = bgIndex,
                style = style,
                idleLabel = idleLabel,
                modeLabel = "",
                targetLang = targetLang,
                isDemo = true,
                playing = demoPlaying,
                pinned = isSystemPinned(),
                touchLocked = touchLocked,
                sourceLabel = "demo",
                trackLabel = demoTrack,
                lyricText = demoWords.take(demoWordIdx).joinToString(" "),
                lyricSingle = false,
                offsetMs = 0L,
                quotaWarn = false,
                progress = null,
                hudAlpha = hudAlpha,
                toastText = toastText,
                toastAlpha = tAlpha,
            )
        }

        lyricsView.updateState(viewState)

        return when {
            hudAnimating || toastAnimating -> 16L
            frame?.nextChangeMs != null -> frame.nextChangeMs!!.toLong().coerceIn(16L, 200L)
            usingDemo && demoPlaying && demoNextAt > 0L -> (demoNextAt - now).coerceIn(16L, 200L)
            else -> 120L
        }
    }

    override fun onAction(action: HudAction) {
        val now = SystemClock.elapsedRealtime()
        if (action == HudAction.HUD_TOGGLE) {
            if (hudShown) {
                setHudShown(false, now)
                hudHideAt = 0L
            } else {
                setHudShown(true, now)
                scheduleHudHide(now)
            }
            requestFrameNow()
            return
        }
        setHudShown(true, now)
        scheduleHudHide(now)
        when (action) {
            HudAction.COLOR_NEXT -> {
                autoBw = false
                bgIndex = (bgIndex + 1) % Constants.BG_COLORS.size
                showToast("${Constants.BG_COLORS[bgIndex].name} ${bgIndex + 1}/${Constants.BG_COLORS.size}", now)
            }
            HudAction.COLOR_PREV -> {
                autoBw = false
                bgIndex = (bgIndex - 1 + Constants.BG_COLORS.size) % Constants.BG_COLORS.size
                showToast("${Constants.BG_COLORS[bgIndex].name} ${bgIndex + 1}/${Constants.BG_COLORS.size}", now)
            }
            HudAction.STYLE_TOGGLE -> {
                style = style.toggle()
                showToast("style · ${style.label}", now)
            }
            HudAction.OFFSET_RESET -> changeOffset(0L, now)
            HudAction.MODE_CYCLE -> {
                if (!isUsingDemo()) {
                    textMode = when (textMode) {
                        MobileTextMode.NORMAL -> MobileTextMode.ROMAJI
                        MobileTextMode.ROMAJI -> MobileTextMode.TRANSLATION
                        MobileTextMode.TRANSLATION -> MobileTextMode.NORMAL
                    }
                    lastBlockKey = null
                    syncEngineMode()
                    val label = if (textMode == MobileTextMode.TRANSLATION) targetLang.lowercase() else textMode.name.lowercase()
                    showToast("mode · $label", now)
                }
            }
            HudAction.IDLE_CYCLE -> {
                idleMode = when (idleMode) {
                    MobileIdleMode.TITLE -> MobileIdleMode.DOTS
                    MobileIdleMode.DOTS -> MobileIdleMode.NOTE
                    MobileIdleMode.NOTE -> MobileIdleMode.TITLE
                }
                val label = when (idleMode) {
                    MobileIdleMode.TITLE -> "title"
                    MobileIdleMode.DOTS -> "..."
                    MobileIdleMode.NOTE -> "note"
                }
                showToast("idle · $label", now)
            }
            HudAction.PREV -> {
                if (isUsingDemo()) {
                    demoParaIdx = (demoParaIdx - 1 + Constants.DEMO_PARAGRAPHS.size) % Constants.DEMO_PARAGRAPHS.size
                    startDemoParagraph(now)
                } else {
                    mediaTracker.sendControl(TransportAction.PREV)
                }
            }
            HudAction.PLAY_PAUSE -> {
                if (isUsingDemo()) {
                    demoPlaying = !demoPlaying
                    if (demoPlaying) {
                        demoNextAt = now + 200L
                    } else {
                        demoNextAt = 0L
                    }
                } else {
                    mediaTracker.sendControl(TransportAction.TOGGLE)
                }
            }
            HudAction.NEXT -> {
                if (isUsingDemo()) {
                    demoParaIdx = (demoParaIdx + 1) % Constants.DEMO_PARAGRAPHS.size
                    startDemoParagraph(now)
                } else {
                    mediaTracker.sendControl(TransportAction.NEXT)
                }
            }
            HudAction.LANG_OPEN -> showLangPicker()
            HudAction.CONTROLS_OPEN -> showControlsSheet()
            HudAction.ROTATE_TOGGLE -> {
                val isLandscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
                requestedOrientation = if (isLandscape) {
                    ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                } else {
                    ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                }
            }
            HudAction.PIN_TOGGLE -> togglePin()
            HudAction.HUD_TOGGLE -> Unit
        }
        requestFrameNow()
    }

    override fun onStageTap() {
        val now = SystemClock.elapsedRealtime()
        if (hudShown) {
            setHudShown(false, now)
            hudHideAt = 0L
        } else {
            setHudShown(true, now)
            scheduleHudHide(now)
        }
        requestFrameNow()
    }

    override fun onStageSwipe(forward: Boolean) {
        val now = SystemClock.elapsedRealtime()
        if (isUsingDemo()) {
            val delta = if (forward) 1 else -1
            demoParaIdx = (demoParaIdx + delta + Constants.DEMO_PARAGRAPHS.size) % Constants.DEMO_PARAGRAPHS.size
            startDemoParagraph(now)
        } else {
            mediaTracker.sendControl(if (forward) TransportAction.FORWARD else TransportAction.BACK)
        }
        requestFrameNow()
    }

    override fun onTouchUnlock() {
        val now = SystemClock.elapsedRealtime()
        touchLocked = false
        setHudShown(true, now)
        scheduleHudHide(now)
        showToast("unlocked", now)
        requestFrameNow()
    }
}
