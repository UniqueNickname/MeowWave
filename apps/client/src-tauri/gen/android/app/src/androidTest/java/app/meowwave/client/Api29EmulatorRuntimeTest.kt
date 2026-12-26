package app.meowwave.client

import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class Api29EmulatorRuntimeTest {
    @Test
    fun artDoesNotUseTheEarlyBootFallbackHeap() {
        val maximumMiB = Runtime.getRuntime().maxMemory() / (1024L * 1024L)
        assertTrue("Actual app ART maximum heap is only $maximumMiB MiB", maximumMiB >= 128)
    }
}
