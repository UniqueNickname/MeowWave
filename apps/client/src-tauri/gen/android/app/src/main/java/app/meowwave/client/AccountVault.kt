package app.meowwave.client

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.io.FileNotFoundException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The only persistent copy of auth tokens, pairing and refresh receipts. */
internal class AccountVault(context: Context) {
    private val file = AtomicFile(File(context.noBackupFilesDir, "account-v1.bin"))
    private val alias = "meowwave.account.v1"
    private val aad = "MeowWave Android account v1".toByteArray(Charsets.UTF_8)
    private val version: Byte = 1

    private fun key(create: Boolean): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val existing = store.getKey(alias, null)
        if (existing is SecretKey) return existing
        check(existing == null && create)
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(
                KeyGenParameterSpec.Builder(
                    alias,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
                ).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .setRandomizedEncryptionRequired(true)
                    .build()
            )
        }.generateKey()
    }

    private fun seal(bytes: ByteArray, key: SecretKey): ByteArray {
        require(bytes.size <= MAX_BYTES)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        cipher.updateAAD(aad)
        check(cipher.iv.size == IV_BYTES)
        return byteArrayOf(version) + cipher.iv + cipher.doFinal(bytes)
    }

    private fun open(bytes: ByteArray, key: SecretKey): ByteArray {
        require(bytes.size in (1 + IV_BYTES + TAG_BYTES)..(MAX_BYTES + 1 + IV_BYTES + TAG_BYTES))
        require(bytes[0] == version)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 1, IV_BYTES))
        cipher.updateAAD(aad)
        return cipher.doFinal(bytes, 1 + IV_BYTES, bytes.size - 1 - IV_BYTES)
    }

    private fun encrypted(): ByteArray? {
        return try {
            file.openRead().use { input ->
                readBounded(input, MAX_BYTES + 1 + IV_BYTES + TAG_BYTES)
            }
        } catch (_: FileNotFoundException) {
            // AtomicFile.openRead also restores the previous committed file.
            check(!file.baseFile.exists())
            null
        }
    }

    fun read(): String? {
        val sealed = encrypted()
        val key = key(sealed == null)
        // Verify actual Android Keystore encryption/decryption even on first run.
        val probe = "meowwave-vault-probe".toByteArray(Charsets.UTF_8)
        check(open(seal(probe, key), key).contentEquals(probe))
        return sealed?.let {
            val plain = open(it, key)
            try {
                plain.toString(Charsets.UTF_8)
            } finally {
                plain.fill(0)
            }
        }
    }

    fun write(value: String) {
        val bytes = value.toByteArray(Charsets.UTF_8)
        val sealed = try {
            seal(bytes, key(encrypted() == null))
        } finally {
            bytes.fill(0)
        }
        val stream = file.startWrite()
        try {
            stream.write(sealed)
            file.finishWrite(stream)
        } catch (error: Exception) {
            file.failWrite(stream)
            throw error
        }
        // AtomicFile may report an I/O failure to logcat rather than throw.
        // Confirm that the exact ciphertext was published before using tokens.
        check(encrypted()?.contentEquals(sealed) == true)
    }

    companion object {
        private const val MAX_BYTES = 64 * 1024
        private const val IV_BYTES = 12
        private const val TAG_BYTES = 16
    }
}
