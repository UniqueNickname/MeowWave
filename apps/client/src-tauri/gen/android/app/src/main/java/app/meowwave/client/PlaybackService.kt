package app.meowwave.client

import android.app.PendingIntent
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Process
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.source.ShuffleOrder
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionCommands
import androidx.media3.session.SessionResult
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicReference

/** The only Android audio engine. No Activity, WebView or external provider is
 * required for a transition, seek, notification, audio focus or queue restore.
 */
@UnstableApi
class PlaybackService : MediaSessionService() {
    private val worker = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())
    private val pins = PlaybackAssetPins()
    private lateinit var account: PlaybackAccountBridge
    private lateinit var store: PlaybackCheckpointStore
    private lateinit var player: ExoPlayer
    private lateinit var session: MediaSession
    private lateinit var journal: PlaybackJournal
    private var owner: PlaybackProfile? = null
    private var entries = emptyList<PlaybackEntry>()
    private val unavailablePersonalEntries=mutableSetOf<String>()
    private var order = IntArray(0)
    private var queueId = UUID.randomUUID().toString()
    private var revision = 0L
    private var sequence = 0L
    private var generation = 0L
    private var error: String? = null
    private var loadingOwner = true
    private var destroyed = false
    private var restoring = false
    private val pendingSave = AtomicReference<PlaybackCheckpoint?>()
    private var tickCount = 0
    private val tick = object : Runnable {
        override fun run() {
            sampleJournal()
            if (player.isPlaying) {
                val count = ++tickCount
                if (count % 10 == 0) checkpoint()
                if (count % 30 == 0) validateOwner()
            }
            if (!destroyed) main.postDelayed(this, 1000)
        }
    }

    override fun onCreate() {
        super.onCreate()
        account = PlaybackAccountBridge(applicationContext)
        store = PlaybackCheckpointStore(applicationContext)
        journal = PlaybackJournal { profile, event ->
            worker.execute {
                if (PlaybackOwnership.current() != profile) return@execute
                val result = runCatching { account.request(JSONObject().put("action","journal")
                    .put("profile", profile.json()).put("event",event)) }
                if (result.isFailure || result.getOrNull()?.has("error") == true) {
                    main.post { if (!destroyed && owner == profile) { error = "AUDIO_HISTORY_UNAVAILABLE"; sequence++ } }
                }
            }
        }
        player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(this).setDataSourceFactory(PlaybackDataSource.Factory(account, pins, VerifiedLocalAudio(applicationContext))))
            .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_LOCAL)
            .build()
        player.addListener(object : Player.Listener {
            override fun onEvents(player: Player, events: Player.Events) {
                sequence++
                if (!restoring) sampleJournal()
                if (player.isPlaying) unavailablePersonalEntries.clear()
                if (!restoring && events.containsAny(Player.EVENT_MEDIA_ITEM_TRANSITION,
                    Player.EVENT_POSITION_DISCONTINUITY, Player.EVENT_PLAY_WHEN_READY_CHANGED,
                    Player.EVENT_REPEAT_MODE_CHANGED, Player.EVENT_SHUFFLE_MODE_ENABLED_CHANGED)) checkpoint()
            }
            override fun onPositionDiscontinuity(oldPosition: Player.PositionInfo, newPosition: Player.PositionInfo, reason: Int) {
                if (restoring) return
                if (oldPosition.mediaItem?.mediaId != newPosition.mediaItem?.mediaId ||
                    reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION) {
                    val oldDuration = entries.firstOrNull { it.id == oldPosition.mediaItem?.mediaId }?.track?.duration ?: 0L
                    journal.transition(oldPosition.positionMs, oldDuration,
                        if (reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION) "finish" else "skip")
                } else if (reason == Player.DISCONTINUITY_REASON_SEEK) {
                    journal.seek(oldPosition.positionMs, newPosition.positionMs, player.duration)
                }
            }
            override fun onPlaybackStateChanged(playbackState: Int) {
                if (!restoring && playbackState == Player.STATE_ENDED) {
                    journal.transition(player.currentPosition,player.duration,"finish")
                }
            }
            override fun onPlayerError(failure: PlaybackException) {
                journal.transition(player.currentPosition,player.duration,"error")
                error = generateSequence(failure as Throwable?) { it.cause }
                    .filterIsInstance<PlaybackFailure>().firstOrNull()?.code ?: "AUDIO_PLAYBACK_FAILED"
                if (error=="STORAGE_AUDIO_NOT_READY" && skipUnavailablePersonal()) return
                player.pause()
                sequence++
                checkpoint()
            }
        })
        val activity = PendingIntent.getActivity(this, 0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        session = MediaSession.Builder(this, player).setCallback(Callbacks()).setSessionActivity(activity).build()
        PlaybackOwnership.listen { main.post { if (!destroyed) refreshOwner() } }
        refreshOwner()
        main.postDelayed(tick, 1000)
    }

    private fun skipUnavailablePersonal():Boolean {
        val current=entries.getOrNull(player.currentMediaItemIndex)?:return false
        if(current.context.kind !in personalContextKinds || !player.playWhenReady)return false
        unavailablePersonalEntries.add(current.id)
        val indices=if(player.shuffleModeEnabled)order.toList() else entries.indices.toList()
        val start=indices.indexOf(player.currentMediaItemIndex)
        if(start<0)return false
        val unavailable=entries.indices.filter{entries[it].id in unavailablePersonalEntries}.toSet()
        val next=nextPersonalIndex(indices,player.currentMediaItemIndex,player.repeatMode==Player.REPEAT_MODE_ALL,unavailable)?:return false
        // Post after the error notification; do not fight a user's pause,
        // queue replacement or profile switch while preparing the next item.
        val attempt=generation;val profile=owner
        main.post {
            if(destroyed || attempt!=generation || profile!=owner || profile!=PlaybackOwnership.current() || !player.playWhenReady || player.currentMediaItemIndex!=indices[start])return@post
            error=null;player.seekTo(next,0);player.prepare();player.play();sequence++;checkpoint()
        }
        return true
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? =
        if (isOwn(controllerInfo) || controllerInfo.isTrusted) session else null

    private fun isOwn(controller: MediaSession.ControllerInfo) =
        controller.uid == Process.myUid() && controller.packageName == packageName

    private fun validateOwner() {
        val expected = owner ?: return
        worker.execute {
            if (PlaybackOwnership.current() != expected) return@execute
            // Detect online revocation even when the Activity has been removed.
            // Network loss alone permits the existing signed offline session.
            runCatching { account.request(JSONObject().put("action","validate")) }
        }
    }

    private fun sampleJournal() {
        journal.update(owner,entries.getOrNull(player.currentMediaItemIndex),player.currentPosition,
            player.duration,player.isPlaying)
    }

    private fun refreshOwner() {
        if (owner != null && owner == PlaybackOwnership.current()) return
        val attempt = ++generation
        journal.finish("interrupted")
        restoring = true
        player.pause()
        player.clearMediaItems()
        pins.clear()
        owner = null
        entries = emptyList()
        order = IntArray(0)
        error = null
        loadingOwner = true
        sequence++
        restoring = false
        worker.execute {
            val result = runCatching {
                val reply = account.request(JSONObject().put("action", "profile"))
                val profile = reply.optJSONObject("value")?.let(PlaybackProfile::fromJson)
                profile?.let { it to store.load(it) }
            }
            main.post {
                if (destroyed || attempt != generation) return@post
                loadingOwner = false
                val restored = result.getOrNull()
                if (restored != null && restored.first == PlaybackOwnership.current()) {
                    owner = restored.first
                    restored.second?.let { applyCheckpoint(it, false) }
                }
                if (result.isFailure) error = "AUDIO_CHECKPOINT_INVALID"
                sequence++
            }
        }
    }

    private fun applyCheckpoint(value: PlaybackCheckpoint, start: Boolean) {
        journal.transition(player.currentPosition,player.duration,"skip")
        restoring = true
        try {
            player.pause()
            entries = value.entries
            order = value.order
            queueId = value.queueId
            revision = value.revision
            val profile = value.profile
            pins.retain(entries.map { it.address(profile) }.toSet())
            if (entries.isEmpty()) player.clearMediaItems()
            else player.setMediaItems(entries.map { it.item(profile) }, value.index, value.position)
            player.setShuffleOrder(ShuffleOrder.DefaultShuffleOrder(order, 0L))
            player.shuffleModeEnabled = value.shuffle
            player.repeatMode = value.repeat
            error = null
            // Restore paused; do not make a network request on service startup.
            if (start && entries.isNotEmpty()) {
                player.prepare()
                player.play()
            }
            sequence++
        } finally { restoring = false }
        checkpoint()
    }

    private fun snapshot(offset: Int = 0, limit: Int = 50): JSONObject {
        val authorized = owner != null && owner == PlaybackOwnership.current()
        val current = if (authorized) entries.getOrNull(player.currentMediaItemIndex) else null
        val indices = if (player.shuffleModeEnabled) order else IntArray(entries.size) { it }
        val size = if (authorized) entries.size else 0
        val rows = (offset until minOf(offset + limit, size)).map { entries[indices[it]].json() }
        return JSONObject().put("loaded", !loadingOwner).put("queue_id", queueId)
            .put("revision", revision).put("sequence", sequence).put("size", size)
            .put("current", current?.json() ?: JSONObject.NULL)
            .put("position_ms", player.currentPosition.coerceAtLeast(0))
            .put("duration_ms", player.duration.takeIf { it >= 0 } ?: current?.track?.duration ?: 0L)
            .put("playing", player.isPlaying).put("play_when_ready", player.playWhenReady)
            .put("buffering", player.playbackState == Player.STATE_BUFFERING)
            .put("shuffle", player.shuffleModeEnabled).put("repeat", player.repeatMode)
            .put("error", error ?: JSONObject.NULL).put("items", JSONArray(rows))
            .put("next_offset", if (offset + rows.size < size) offset + rows.size else JSONObject.NULL)
    }

    private fun checkpoint() {
        if (destroyed || restoring) return
        val profile = owner ?: return
        if (profile != PlaybackOwnership.current()) return
        val value = PlaybackCheckpoint(profile, queueId, revision, entries,
            if (entries.isEmpty()) 0 else player.currentMediaItemIndex.coerceIn(entries.indices),
            player.currentPosition.coerceAtLeast(0), player.shuffleModeEnabled, order.copyOf(), player.repeatMode)
        if (pendingSave.getAndSet(value) == null) {
            worker.execute {
                while (true) {
                    val next = pendingSave.getAndSet(null) ?: break
                    try { store.save(next) } catch (_: Exception) {
                        main.post { if (!destroyed && owner == next.profile) { error = "AUDIO_CHECKPOINT_UNAVAILABLE"; sequence++ } }
                    }
                }
            }
        }
    }

    private fun queue(args: JSONObject): ListenableFuture<SessionResult> {
        val profile = owner ?: return Futures.immediateFuture(failure("AUTH_SESSION_EXPIRED"))
        if (profile != PlaybackOwnership.current()) return Futures.immediateFuture(failure("AUTH_SESSION_EXPIRED"))
        val source = args.getJSONObject("source")
        val shuffled = args.optBoolean("shuffle", false)
        val selected = if (args.isNull("start_recording_id")) null else canonicalUuid(args.getString("start_recording_id"))
        val attempt = ++generation
        val future = SettableFuture.create<SessionResult>()
        worker.execute {
            val result = runCatching {
                val reply = account.request(JSONObject().put("action", "queue").put("profile", profile.json()).put("source", source))
                reply.optString("error").takeIf { it.isNotBlank() }?.let { throw PlaybackFailure(it) }
                val rows = reply.getJSONObject("value").getJSONArray("entries")
                require(rows.length() in 1..MAX_PLAYBACK_ENTRIES)
                (0 until rows.length()).map { PlaybackEntry.fromJson(rows.getJSONObject(it)) }
            }
            main.post {
                if (destroyed || attempt != generation || owner != profile || PlaybackOwnership.current() != profile) {
                    future.set(failure("AUTH_SESSION_EXPIRED")); return@post
                }
                val next = result.getOrNull()
                if (next == null) {
                    val code = (result.exceptionOrNull() as? PlaybackFailure)?.code ?: "AUDIO_QUEUE_EMPTY"
                    future.set(failure(code)); return@post
                }
                unavailablePersonalEntries.clear()
                val seed = kotlin.random.Random.nextLong()
                val selectedIndex = selected?.let { id -> next.indexOfFirst { it.track.recording == id } } ?: -1
                if (selected != null && selectedIndex < 0) { future.set(failure("AUDIO_QUEUE_EMPTY")); return@post }
                val index = if (selectedIndex >= 0) selectedIndex else if (shuffled) kotlin.random.Random.nextInt(next.size) else 0
                val nextOrder = if (shuffled) shuffleIndices(next.size, index, seed) else IntArray(next.size) { it }
                applyCheckpoint(PlaybackCheckpoint(profile, UUID.randomUUID().toString(), revision + 1,
                    next, index, 0, shuffled, nextOrder, player.repeatMode), true)
                future.set(success(snapshot()))
            }
        }
        return future
    }

    private fun insert(args: JSONObject): ListenableFuture<SessionResult> {
        val profile = owner ?: return Futures.immediateFuture(failure("AUTH_SESSION_EXPIRED"))
        if (profile != PlaybackOwnership.current()) return Futures.immediateFuture(failure("AUTH_SESSION_EXPIRED"))
        if (entries.size >= MAX_PLAYBACK_ENTRIES) return Futures.immediateFuture(failure("VALIDATION_FAILED"))
        val id=canonicalUuid(args.getString("recording_id"))
        val next=args.getString("action")=="play_next"
        val attempt=generation
        val future=SettableFuture.create<SessionResult>()
        worker.execute {
            val result=runCatching {
                val source=JSONObject().put("source","single").put("recording_id",id)
                val response=account.request(JSONObject().put("action","queue").put("profile",profile.json()).put("source",source))
                response.optString("error").takeIf{it.isNotBlank()}?.let{throw PlaybackFailure(it)}
                val rows=response.getJSONObject("value").getJSONArray("entries")
                require(rows.length()==1)
                PlaybackEntry.fromJson(rows.getJSONObject(0))
            }
            main.post {
                if(destroyed || attempt!=generation || owner!=profile || PlaybackOwnership.current()!=profile) {
                    future.set(failure("AUTH_SESSION_EXPIRED"));return@post
                }
                val entry=result.getOrNull()
                if(entry==null || entries.size>=MAX_PLAYBACK_ENTRIES) {
                    future.set(failure((result.exceptionOrNull() as? PlaybackFailure)?.code ?: "AUDIO_QUEUE_EMPTY"));return@post
                }
                // Append/insert preserves current MediaItem and live playback.
                // A new empty queue is paused until explicit Play.
                val insertion=queueInsertion(entries.size,player.currentMediaItemIndex,player.shuffleModeEnabled,order,next)
                restoring=true
                try {
                    if(entries.isEmpty()) player.pause()
                    entries=entries.toMutableList().apply{add(insertion.index,entry)}
                    order=insertion.order
                    player.addMediaItem(insertion.index,entry.item(profile))
                    player.setShuffleOrder(ShuffleOrder.DefaultShuffleOrder(order,0L))
                    revision++
                    sequence++
                } finally { restoring=false }
                checkpoint()
                future.set(success(snapshot()))
            }
        }
        return future
    }

    private fun control(args: JSONObject): SessionResult {
        if (owner == null || owner != PlaybackOwnership.current()) return failure("AUTH_SESSION_EXPIRED")
        if (entries.isEmpty()) return failure("AUDIO_QUEUE_EMPTY")
        when (args.getString("action")) {
            "play" -> {
                error = null
                if (player.playbackState == Player.STATE_IDLE) player.prepare()
                player.play()
            }
            "pause" -> player.pause()
            "next" -> if (player.hasNextMediaItem()) {
                val retry = error != null
                player.seekToNextMediaItem()
                if (retry) { error = null; player.prepare(); player.play() }
            }
            "previous" -> player.seekToPrevious()
            "seek" -> player.seekTo(args.getLong("position_ms").coerceIn(0, player.duration.takeIf { it > 0 } ?: Long.MAX_VALUE))
            "shuffle" -> {
                val enabled = args.getBoolean("enabled")
                if (enabled != player.shuffleModeEnabled) {
                    order = if (enabled) shuffleIndices(entries.size, player.currentMediaItemIndex, kotlin.random.Random.nextLong()) else IntArray(entries.size) { it }
                    player.setShuffleOrder(ShuffleOrder.DefaultShuffleOrder(order, 0L))
                    player.shuffleModeEnabled = enabled
                    revision++
                }
            }
            "repeat" -> player.repeatMode = args.getInt("mode").also { require(it in 0..2) }
            "select" -> {
                val entry = canonicalUuid(args.getString("entry_id"))
                val index = entries.indexOfFirst { it.id == entry }
                require(index >= 0)
                player.seekTo(index, 0)
                if (player.playbackState == Player.STATE_IDLE) player.prepare()
                player.play()
            }
            else -> return failure("VALIDATION_FAILED")
        }
        sequence++
        checkpoint()
        return success(snapshot())
    }

    private inner class Callbacks : MediaSession.Callback {
        override fun onConnectAsync(session: MediaSession, controller: MediaSession.ControllerInfo): ListenableFuture<MediaSession.ConnectionResult> {
            if (!isOwn(controller) && !controller.isTrusted) return Futures.immediateFuture(MediaSession.ConnectionResult.reject())
            val commands = Player.Commands.Builder().addAll(
                Player.COMMAND_PLAY_PAUSE, Player.COMMAND_PREPARE, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
                Player.COMMAND_GET_TIMELINE, Player.COMMAND_GET_METADATA, Player.COMMAND_STOP,
                Player.COMMAND_GET_AUDIO_ATTRIBUTES, Player.COMMAND_SET_REPEAT_MODE
            ).build()
            val custom = if (isOwn(controller)) SessionCommands.Builder().add(REQUEST).build() else SessionCommands.EMPTY
            return Futures.immediateFuture(MediaSession.ConnectionResult.AcceptedResultBuilder(session, controller)
                .setAvailablePlayerCommands(commands).setAvailableSessionCommands(custom).build())
        }
        override fun onAddMediaItems(session: MediaSession, controller: MediaSession.ControllerInfo,
            mediaItems: List<MediaItem>): ListenableFuture<List<MediaItem>> =
            Futures.immediateFailedFuture(SecurityException("Use native queue request"))

        override fun onCustomCommand(session: MediaSession, controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand, args: Bundle): ListenableFuture<SessionResult> {
            if (!isOwn(controller) || customCommand != REQUEST) return Futures.immediateFuture(failure("AUTH_FORBIDDEN"))
            return try {
                val raw = args.getString("request") ?: return Futures.immediateFuture(failure("VALIDATION_FAILED"))
                require(raw.length <= 64 * 1024)
                val request = JSONObject(raw)
                when (request.getString("kind")) {
                    "queue" -> queue(request)
                    "snapshot" -> Futures.immediateFuture(success(snapshot(request.optInt("offset",0).coerceIn(0, MAX_PLAYBACK_ENTRIES),
                        request.optInt("limit",50).coerceIn(1,100))))
                    "control" -> if(request.getString("action") in setOf("play_next","append")) insert(request) else Futures.immediateFuture(control(request))
                    else -> Futures.immediateFuture(failure("VALIDATION_FAILED"))
                }
            } catch (_: Exception) { Futures.immediateFuture(failure("VALIDATION_FAILED")) }
        }
    }

    override fun onDestroy() {
        journal.transition(player.currentPosition,player.duration,"interrupted")
        checkpoint()
        destroyed = true
        PlaybackOwnership.listen(null)
        main.removeCallbacks(tick)
        session.release()
        player.release()
        worker.shutdown()
        super.onDestroy()
    }

    companion object {
        // The native x86_64 app and universal instrumentation APK have
        // different Kotlin module suffixes; retain one stable JVM field.
        @JvmField
        internal val REQUEST = SessionCommand("app.meowwave.client.PLAYBACK_REQUEST", Bundle.EMPTY)
        private fun success(value: JSONObject) = SessionResult(SessionResult.RESULT_SUCCESS, Bundle().apply { putString("response", value.toString()) })
        private fun failure(code: String) = SessionResult(SessionResult.RESULT_ERROR_INVALID_STATE, Bundle().apply { putString("error",code) })
    }
}
