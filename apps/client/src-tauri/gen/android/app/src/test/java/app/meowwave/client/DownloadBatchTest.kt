package app.meowwave.client

import org.junit.Assert.*
import org.junit.Test

class DownloadBatchTest {
    @Test fun foregroundTransferKeepsGoingAfterTenMinutesUntilProgressStops() {
        val batch = DownloadBatch(0, 0)
        batch.enteredForeground()
        batch.committedChunk()
        repeat(16) { assertTrue(batch.beginStep(610_000L + it)) }
        assertFalse(batch.beginStep(611_000))
    }

    @Test fun activeTransferContinuesAcrossOldBatchLimitsButHasAFixedDeadline() {
        val batch = DownloadBatch(100, 100)
        repeat(100) {
            assertTrue(batch.beginStep(100L + it * 3000))
            batch.committedChunk()
        }
        assertFalse(batch.beginStep(480_100))
    }

    @Test fun waitingAndFailedAttemptsStayBounded() {
        val batch = DownloadBatch(0, 60_000)
        assertTrue(batch.beginStep(60_000))
        assertFalse(batch.beginStep(105_000))
        val stalled = DownloadBatch(0, 0)
        stalled.committedChunk()
        repeat(16) { assertTrue(stalled.beginStep(50_000)) }
        assertFalse(stalled.beginStep(50_000))
    }
}
