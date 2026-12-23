package app.meowwave.client

import org.json.JSONObject

/** Process-wide owner signal published only after a successful vault read or
 * write. A running stream stops exposing former-account audio immediately on
 * logout, revocation or deletion, even if a Storage connection is still open.
 */
internal object PlaybackOwnership {
    private var profile: PlaybackProfile? = null
    private var listener: (() -> Unit)? = null

    @Synchronized
    fun publish(vaultJson: String?) {
        val next = try {
            vaultJson?.let { JSONObject(it).optJSONObject("session") }?.let { session ->
                val user = session.getJSONObject("user")
                if (user.getString("status") != "active") null else PlaybackProfile(
                    canonicalUuid(session.getString("server")), canonicalUuid(user.getString("id"))
                )
            }
        } catch (_: Exception) { null }
        if (next != profile) {
            profile = next
            listener?.invoke()
        }
    }

    @Synchronized
    fun current(): PlaybackProfile? = profile

    @Synchronized
    fun listen(callback: (() -> Unit)?) {
        listener = callback
    }

    @Synchronized
    fun <T> whileOwned(expected: PlaybackProfile, action: () -> T): T {
        if (profile != expected) throw PlaybackFailure("AUTH_SESSION_EXPIRED")
        return action()
    }
}
