package app.meowwave.client

internal class DownloadBatch(start: Long, ready: Long) {
    // Leave time for the last network read and checkpoint before WorkManager stops us.
    var transferDeadline = start + 8 * 60_000
        private set
    var deadline = minOf(ready + 45_000, transferDeadline)
        private set
    private var stepsWithoutProgress = 0

    fun enteredForeground() {
        transferDeadline = Long.MAX_VALUE
    }

    fun beginStep(now: Long): Boolean {
        if (now >= deadline || stepsWithoutProgress >= 16) return false
        stepsWithoutProgress++
        return true
    }

    fun committedChunk() {
        deadline = transferDeadline
        stepsWithoutProgress = 0
    }
}
