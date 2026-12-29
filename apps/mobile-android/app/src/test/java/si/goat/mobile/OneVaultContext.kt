package si.goat.mobile

import android.content.Context
import android.content.ContextWrapper
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.nio.file.Files

/**
 * The app's context with one state folder for the whole test process. The Rust library binds a vault to the first folder it gets, as an app has
 * only one, and Robolectric gives every test another. A class whose tests open more than one live client takes its context from here.
 */
internal fun oneVaultContext(): Context = object : ContextWrapper(ApplicationProvider.getApplicationContext<Context>()) {
    override fun getNoBackupFilesDir(): File = vaultDir
}

private val vaultDir: File by lazy {
    Files.createTempDirectory("goat2-test-vault").toFile().also { dir -> Runtime.getRuntime().addShutdownHook(Thread { dir.deleteRecursively() }) }
}
