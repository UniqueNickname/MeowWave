package app.meowwave.client

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** The CI-only emulator keeps this real private fixture across APK update.
 * No account, secret or bypass is shipped in the release application. */
@RunWith(AndroidJUnit4::class)
class ReleaseUpgradeFixtureTest {
    @Test fun seedReleaseUpgrade() {
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val vault=AccountVault(context)
        assertNotNull(vault.read())
        val profile=PlaybackFixture.profile
        File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account).deleteRecursively()
        AmbientNativeUiTest().seed()
        vault.write(PlaybackFixture.vault)
    }
}
