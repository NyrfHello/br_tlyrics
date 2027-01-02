package dev.brtlyrics.app

import android.content.Context
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.SystemClock
import uniffi.brtlyrics_mobile.MobilePlaybackSample

enum class TransportAction {
    TOGGLE,
    NEXT,
    PREV,
    BACK,
    FORWARD,
}

class MediaTracker(private val context: Context) {
    private val manager = context.getSystemService(Context.MEDIA_SESSION_SERVICE) as MediaSessionManager
    @Volatile private var lastPackage: String? = null
    @Volatile private var activeController: MediaController? = null

    fun hasAccess(): Boolean = LyricsNotificationListener.hasAccess(context)

    fun readActive(): MobilePlaybackSample? {
        if (!hasAccess()) {
            lastPackage = null
            activeController = null
            return null
        }

        val controllers = try {
            manager.getActiveSessions(LyricsNotificationListener.componentName(context))
        } catch (_: SecurityException) {
            lastPackage = null
            activeController = null
            return null
        }

        if (controllers.isEmpty()) {
            lastPackage = null
            activeController = null
            return null
        }

        val candidates = controllers.mapNotNull { controller ->
            val meta = controller.metadata ?: return@mapNotNull null
            val title = meta.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty()
            if (title.isEmpty()) return@mapNotNull null
            val artist = meta.getString(MediaMetadata.METADATA_KEY_ARTIST)
                ?: meta.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST)
                ?: ""
            val album = meta.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty()
            val durationMs = meta.getLong(MediaMetadata.METADATA_KEY_DURATION).coerceAtLeast(0L)
            val state = controller.playbackState
            val isPlaying = state?.state == PlaybackState.STATE_PLAYING
            val posMs = extrapolatePosition(state, durationMs)
            val pkg = controller.packageName.orEmpty()
            Candidate(
                controller = controller,
                pkg = pkg,
                isPlaying = isPlaying,
                sample = MobilePlaybackSample(
                    trackId = "$pkg::$artist::$title::$album",
                    title = title,
                    artist = artist,
                    album = album,
                    positionMs = posMs.toULong(),
                    durationMs = durationMs.toULong(),
                    isPlaying = isPlaying,
                    precise = state != null && state.lastPositionUpdateTime > 0L,
                    readLatencyMs = 0UL,
                ),
            )
        }

        if (candidates.isEmpty()) {
            lastPackage = null
            activeController = null
            return null
        }

        val chosen = candidates.firstOrNull { it.pkg == lastPackage && it.isPlaying }
            ?: candidates.firstOrNull { it.isPlaying }
            ?: candidates.firstOrNull { it.pkg == lastPackage }
            ?: candidates.first()

        lastPackage = chosen.pkg
        activeController = chosen.controller
        return chosen.sample
    }

    fun sendControl(action: TransportAction): Boolean {
        val controller = activeController ?: run {
            readActive()
            activeController
        } ?: return false
        val controls = controller.transportControls
        val state = controller.playbackState
        val durationMs = controller.metadata?.getLong(MediaMetadata.METADATA_KEY_DURATION)?.coerceAtLeast(0L) ?: 0L
        return when (action) {
            TransportAction.TOGGLE -> {
                if (state?.state == PlaybackState.STATE_PLAYING) {
                    controls.pause()
                } else {
                    controls.play()
                }
                true
            }
            TransportAction.NEXT -> {
                controls.skipToNext()
                true
            }
            TransportAction.PREV -> {
                controls.skipToPrevious()
                true
            }
            TransportAction.FORWARD -> {
                val cur = extrapolatePosition(state, durationMs)
                val target = if (durationMs > 0L) (cur + 5_000L).coerceAtMost(durationMs) else cur + 5_000L
                controls.seekTo(target)
                true
            }
            TransportAction.BACK -> {
                val cur = extrapolatePosition(state, durationMs)
                controls.seekTo((cur - 5_000L).coerceAtLeast(0L))
                true
            }
        }
    }

    private fun extrapolatePosition(state: PlaybackState?, durationMs: Long): Long {
        if (state == null) return 0L
        var pos = state.position.coerceAtLeast(0L)
        if (state.state == PlaybackState.STATE_PLAYING && state.lastPositionUpdateTime > 0L) {
            val elapsed = (SystemClock.elapsedRealtime() - state.lastPositionUpdateTime).coerceAtLeast(0L)
            val speed = if (state.playbackSpeed > 0f) state.playbackSpeed.toDouble() else 1.0
            pos += (elapsed * speed).toLong()
        }
        return if (durationMs > 0L) pos.coerceIn(0L, durationMs) else pos.coerceAtLeast(0L)
    }

    private class Candidate(
        val controller: MediaController,
        val pkg: String,
        val isPlaying: Boolean,
        val sample: MobilePlaybackSample,
    )
}
