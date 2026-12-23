package app.meowwave.client

import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import java.time.Instant
import java.util.UUID

/** Native cumulative listening events, sampled only while Media3 reports
 * actual playback. Position jumps and buffering are not counted as listening.
 */
internal class PlaybackJournal(private val emit: (PlaybackProfile, JSONObject) -> Unit) {
    private data class Range(val start: Long, val end: Long)
    private data class Attempt(
        val profile: PlaybackProfile, val entry: PlaybackEntry, val id: String,
        var sequence: Long = 0, var played: Long = 0, var position: Long,
        var duration: Long, var sampledAt: Long, var running: Boolean = true,
        val ranges: MutableList<Range> = mutableListOf()
    )
    private var current: Attempt? = null
    private var lastCheckpoint = 0L

    private fun sample(attempt: Attempt, position: Long, duration: Long, now: Long) {
        if (duration in 1..MAX_MS) attempt.duration = duration
        val next = position.coerceIn(0, attempt.duration)
        val elapsed = (now - attempt.sampledAt).coerceIn(0, MAX_MS)
        val delta = next - attempt.position
        if (attempt.running && delta in 1..(elapsed + 250)) {
            val audible = minOf(delta, elapsed)
            attempt.played = (attempt.played + audible).coerceAtMost(MAX_MS)
            if (audible > 0) merge(attempt.ranges, Range(next - audible, next))
        }
        attempt.position = next
        attempt.sampledAt = now
    }

    private fun merge(ranges: MutableList<Range>, added: Range) {
        val sorted = (ranges + added).sortedBy { it.start }
        ranges.clear()
        for (next in sorted) {
            val previous = ranges.lastOrNull()
            if (previous != null && previous.end >= next.start) ranges[ranges.lastIndex] = Range(previous.start,maxOf(previous.end,next.end))
            else ranges.add(next)
        }
        // Keep at most the server's 512 intervals; never fabricate the gaps.
        while (ranges.size > 512) ranges.removeAt(ranges.indices.minBy { ranges[it].end - ranges[it].start })
    }

    private fun event(attempt: Attempt, kind: String) {
        val ranges = JSONArray(attempt.ranges.filter { it.end <= attempt.duration }
            .map { JSONObject().put("start_ms",it.start).put("end_ms",it.end) })
        val value = JSONObject().put("event_id",UUID.randomUUID().toString())
            .put("attempt_id",attempt.id).put("recording_id",attempt.entry.track.recording)
            .put("seq",++attempt.sequence).put("occurred_at",Instant.now().toString())
            .put("kind",kind).put("played_ms",attempt.played).put("position_ms",attempt.position)
            .put("ranges",ranges).put("speed",1).put("context",JSONObject().put("kind","queue"))
        if (attempt.duration < MAX_MS) value.put("duration_ms",attempt.duration)
        emit(attempt.profile,value)
    }

    fun update(profile: PlaybackProfile?, entry: PlaybackEntry?, position: Long, duration: Long, playing: Boolean) {
        val now = SystemClock.elapsedRealtime()
        val previous = current
        if (previous != null && (previous.profile != profile || previous.entry.id != entry?.id)) {
            event(previous,"interrupted")
            current = null
        }
        val active = current
        if (active == null) {
            if (playing && profile != null && entry != null) {
                val limit = duration.takeIf { it in 1..MAX_MS } ?: entry.track.duration.takeIf { it in 1..MAX_MS } ?: MAX_MS
                current = Attempt(profile,entry,UUID.randomUUID().toString(),position=position.coerceIn(0,limit),
                    duration=limit,sampledAt=now).also { event(it,"start") }
                lastCheckpoint = now
            }
            return
        }
        sample(active,position,duration,now)
        if (active.running != playing) {
            active.running = playing
            event(active,if (playing) "resume" else "pause")
            lastCheckpoint = now
        } else if (playing && now - lastCheckpoint >= 10_000) {
            event(active,"checkpoint")
            lastCheckpoint = now
        }
    }

    fun seek(oldPosition: Long, newPosition: Long, duration: Long) {
        val attempt = current ?: return
        sample(attempt,oldPosition,duration,SystemClock.elapsedRealtime())
        attempt.position = newPosition.coerceIn(0,attempt.duration)
        event(attempt,"seek")
    }

    fun transition(oldPosition: Long, duration: Long, kind: String) {
        val attempt = current ?: return
        sample(attempt,oldPosition,duration,SystemClock.elapsedRealtime())
        event(attempt,kind)
        current = null
    }

    fun finish(kind: String) {
        current?.let { event(it,kind) }
        current = null
    }

    companion object {
        private const val MAX_MS = 7L * 24 * 60 * 60 * 1000
    }
}
