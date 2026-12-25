package app.meowwave.client

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.tauri.plugin.JSObject
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AccountProjectionTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val server = UUID.randomUUID().toString()
    private val account = UUID.randomUUID().toString()

    private fun call(action: String, data: JSONObject = JSONObject(), owner: String = account): JSObject {
        val args = JSObject(data.toString()).apply {
            put("server", server)
            put("account", owner)
            put("action", action)
        }
        // Every call opens the real app-specific SQLite file anew.
        return AccountProjection(context).run(args)
    }

    private fun openSnapshot(): String {
        val request = UUID.randomUUID().toString()
        val snapshot = UUID.randomUUID().toString()
        call("begin", JSONObject().put("request_id", request))
        call("opened", JSONObject().put("request_id", request).put("snapshot_id", snapshot).put("snapshot_cursor", "watermark"))
        return snapshot
    }

    private fun recording(id: String): JSONObject = JSONObject()
        .put("kind", "recording").put("key", id).put("version", 1)
        .put("payload", JSONObject().put("id", id)).put("playlist_id", JSONObject.NULL)

    private fun stage(snapshot: String, row: JSONObject, count: Int, expected: String?, next: String?): JSObject =
        call("stage", JSONObject().put("snapshot_id", snapshot)
            .put("rows", JSONArray().put(row)).put("bytes", 100)
            .put("expected_count", count)
            .put("expected_page", expected ?: JSONObject.NULL)
            .put("next_page", next ?: JSONObject.NULL))

    @Test
    fun interruptedSnapshotAndDuplicateStageDoNotExposePartialCache() {
        try {
            val snapshot = openSnapshot()
            val first = recording(UUID.randomUUID().toString())
            stage(snapshot, first, 0, null, "page2")
            var state = call("state")
            assertEquals(1, state.getInt("staged_count"))
            assertTrue(state.isNull("cursor"))
            assertFalse(state.has("recording_count"))
            // Wrong expected page and duplicate row must roll back, not clear.
            try {
                stage(snapshot, first, 1, "page2", null)
                fail("Duplicate row was accepted")
            } catch (_: Exception) {
                // Constraint failure leaves the staged page/checkpoint intact.
            }
            state = call("state")
            assertEquals("page2", state.getString("page_cursor"))
            assertEquals(1, state.getInt("staged_count"))
            stage(snapshot, recording(UUID.randomUUID().toString()), 1, "page2", null)
            state = call("state")
            assertEquals(2, state.getInt("recording_count"))
            assertEquals("watermark", state.getString("cursor"))
            assertTrue(state.isNull("snapshot_id"))
        } finally {
            call("purge")
        }
    }

    @Test
    fun accountIsolationOfflineOutboxReceiptAndPullAreDurable() {
        val other = UUID.randomUUID().toString()
        try {
            val id = UUID.randomUUID().toString()
            stage(openSnapshot(), recording(id), 0, null, null)
            val operation = UUID.randomUUID().toString()
            val queued = call("enqueue_like", JSONObject().put("entity_id", id).put("active", true).put("op_id", operation))
            assertTrue(queued.getBoolean("active"))
            assertTrue(queued.getBoolean("pending"))
            val pending = call("pending").getJSONArray("operations")
            assertEquals(operation, pending.getJSONObject(0).getString("op_id"))
            assertEquals(pending.toString(), call("pending").getJSONArray("operations").toString())
            assertFalse(call("state", owner = other).has("recording_count"))
            assertEquals(0, call("pending", owner = other).getJSONArray("operations").length())
            call("receipts", JSONObject().put("receipts", JSONArray().put(JSONObject()
                .put("op_id", operation).put("status", "applied").put("version", 1))))
            assertEquals(0, call("pending").getJSONArray("operations").length())
            assertTrue(call("like_state", JSONObject().put("entity_id", id)).getBoolean("pending"))
            call("pull", JSONObject().put("expected_cursor", "watermark").put("next_cursor", "new")
                .put("complete", true).put("rows", JSONArray().put(JSONObject().put("kind", "like")
                    .put("key", id).put("version", 1).put("payload", JSONObject().put("active", true)).put("playlist_id", JSONObject.NULL))))
            val after = call("like_state", JSONObject().put("entity_id", id))
            assertTrue(after.getBoolean("active"))
            assertFalse(after.getBoolean("pending"))
            assertEquals("new", call("state").getString("cursor"))
            // Purge only this owner. An independent profile remains openable.
            call("purge")
            assertTrue(call("state").isNull("cursor"))
            assertTrue(call("state", owner = other).isNull("cursor"))
        } finally {
            call("purge")
            call("purge", owner = other)
        }
    }

    @Test
    fun selectedPlaylistCoverSurvivesSnapshotPullAndReopen() {
        try {
            val playlist = UUID.randomUUID().toString()
            val first = UUID.randomUUID().toString()
            val selected = UUID.randomUUID().toString()
            fun card(cover: String, version: Int) = JSONObject()
                .put("kind", "playlist").put("key", playlist).put("version", version)
                .put("payload", JSONObject().put("id", playlist).put("title", "Cover")
                    .put("revision", version).put("item_count", 2).put("cover", cover)
                    .put("cover_tracks", JSONArray().put(first).put(selected)))
                .put("playlist_id", JSONObject.NULL)
            val firstItem = UUID.randomUUID().toString()
            val selectedItem = UUID.randomUUID().toString()
            fun item(id: String, recording: String, position: Int, version: Int): JSONObject {
                return JSONObject().put("kind", "playlist_item").put("key", id).put("version", version)
                    .put("playlist_id", playlist).put("payload", JSONObject().put("id", id)
                        .put("playlist_id", playlist).put("recording_id", recording).put("position", position))
            }
            val snapshot = openSnapshot()
            call("stage", JSONObject().put("snapshot_id", snapshot).put("expected_count", 0)
                .put("expected_page", JSONObject.NULL).put("next_page", JSONObject.NULL).put("bytes", 1000)
                .put("rows", JSONArray().put(recording(first)).put(recording(selected))
                    .put(card("auto", 3)).put(item(firstItem, first, 0, 3)).put(item(selectedItem, selected, 1, 3))))
            fun checkCover(expected: String) {
                val page = call("playlist_read", JSONObject().put("entity_id", playlist).put("limit", 1))
                assertEquals(1, page.getJSONArray("items").length())
                assertEquals(first, page.getJSONArray("items").getJSONObject(0).getString("recording_id"))
                assertEquals(1, page.getInt("next_offset"))
                val nextPage = call("playlist_read", JSONObject().put("entity_id", playlist).put("offset", 1).put("limit", 1))
                assertEquals(selected, nextPage.getJSONArray("items").getJSONObject(0).getString("recording_id"))
                assertTrue(nextPage.isNull("next_offset"))
                assertEquals(expected, page.getJSONObject("playlist").getString("cover_recording_id"))
                assertEquals(expected, call("playlist_list").getJSONArray("items")
                    .getJSONObject(0).getString("cover_recording_id"))
            }
            // Android sync expands every playlist change into a card and its
            // complete, version-matched positions before calling projection pull.
            fun updateRows(cover: String, version: Int) = JSONArray().put(card(cover, version))
                .put(item(firstItem, first, 0, version)).put(item(selectedItem, selected, 1, version))
            checkCover(first)
            call("pull", JSONObject().put("expected_cursor", "watermark").put("next_cursor", "selected")
                .put("complete", true).put("rows", updateRows(selected, 4)))
            checkCover(selected)
            call("pull", JSONObject().put("expected_cursor", "selected").put("next_cursor", "reset")
                .put("complete", true).put("rows", updateRows("auto", 5)))
            checkCover(first)
        } finally {
            call("purge")
        }
    }

    @Test
    fun playlistStreamRebasesSuccessorsAndRetriesConflictWithoutChangingOriginal() {
        try {
            val recordingId = UUID.randomUUID().toString()
            stage(openSnapshot(), recording(recordingId), 0, null, null)
            val playlist = UUID.randomUUID().toString()
            val create = UUID.randomUUID().toString()
            val insert = UUID.randomUUID().toString()
            val item = UUID.randomUUID().toString()
            fun mutation(kind: String, op: String, payload: JSONObject): JSObject =
                call("playlist_mutate", JSONObject().put("entity_id", playlist).put("kind", kind).put("op_id", op).put("payload", payload))
            mutation("playlist_create", create, JSONObject().put("title", "Offline"))
            val local = mutation("playlist_item", insert, JSONObject().put("action", "insert")
                .put("item_id", item).put("recording_id", recordingId).put("after_item_id", JSONObject.NULL))
            assertEquals(1, local.getJSONArray("items").length())
            val before = call("pending").getJSONArray("operations")
            assertEquals(1, before.length())
            assertEquals(create, before.getJSONObject(0).getString("op_id"))
            call("receipts", JSONObject().put("receipts", JSONArray().put(JSONObject()
                .put("op_id", create).put("status", "applied").put("version", 1))))
            val after = call("pending").getJSONArray("operations").getJSONObject(0)
            assertEquals(insert, after.getString("op_id"))
            assertEquals(1, after.getInt("base_version"))
            call("receipts", JSONObject().put("receipts", JSONArray().put(JSONObject()
                .put("op_id", insert).put("status", "conflict").put("version", 2))))
            val card = JSONObject().put("id", playlist).put("title", "Server").put("revision", 2).put("item_count", 0)
            call("pull", JSONObject().put("expected_cursor", "watermark").put("next_cursor", "server_version").put("complete", true)
                .put("rows", JSONArray().put(JSONObject().put("kind", "playlist").put("key", playlist)
                    .put("version", 2).put("payload", card).put("playlist_id", JSONObject.NULL))))
            val conflict = call("playlist_read", JSONObject().put("entity_id", playlist))
            assertTrue(conflict.getBoolean("conflict"))
            assertEquals(0, conflict.getJSONArray("items").length())
            call("retry_conflict", JSONObject().put("kind", "playlist_item").put("entity_id", playlist))
            val retried = call("pending").getJSONArray("operations").getJSONObject(0)
            assertNotEquals(insert, retried.getString("op_id"))
            assertEquals(2, retried.getInt("base_version"))
            assertEquals(item, retried.getJSONObject("payload").getString("item_id"))
            assertEquals(1, call("playlist_read",JSONObject().put("entity_id",playlist)).getJSONArray("items").length())
            assertEquals("Server", call("playlist_read",JSONObject().put("entity_id",playlist)).getJSONObject("playlist").getString("title"))
        } finally { call("purge") }
    }

    @Test
    fun conflictedCreationRetryUsesNewIdAndKeepsExistingPlaylist() {
        try {
            val playlist = UUID.randomUUID().toString()
            val operation = UUID.randomUUID().toString()
            call("playlist_mutate", JSONObject().put("entity_id", playlist).put("kind", "playlist_create")
                .put("op_id", operation).put("payload", JSONObject().put("title", "My draft")))
            call("receipts", JSONObject().put("receipts", JSONArray().put(JSONObject().put("op_id", operation)
                .put("status", "conflict").put("version", 1))))
            // Publish the current server copy with the occupied UUID.
            val snapshot = openSnapshot()
            val row = JSONObject().put("kind", "playlist").put("key", playlist).put("version", 1)
                .put("payload", JSONObject().put("id",playlist).put("title","Existing").put("revision",1).put("item_count",0))
                .put("playlist_id",JSONObject.NULL)
            stage(snapshot, row, 0, null, null)
            call("retry_conflict", JSONObject().put("kind","playlist_item").put("entity_id",playlist))
            val pending=call("pending").getJSONArray("operations").getJSONObject(0)
            assertNotEquals(playlist,pending.getString("entity_id"))
            assertNotEquals(operation,pending.getString("op_id"))
            assertEquals("Existing",call("playlist_read",JSONObject().put("entity_id",playlist)).getJSONObject("playlist").getString("title"))
            assertEquals("My draft",call("playlist_read",JSONObject().put("entity_id",pending.getString("entity_id"))).getJSONObject("playlist").getString("title"))
        } finally { call("purge") }
    }


    @Test
    fun inconsistentlyPagedPlaylistCannotReplacePublishedSnapshot() {
        try {
            stage(openSnapshot(), recording(UUID.randomUUID().toString()), 0, null, null)
            val snapshot = openSnapshot()
            val id=UUID.randomUUID().toString()
            val incomplete=JSONObject().put("kind","playlist").put("key",id).put("version",1)
                .put("payload",JSONObject().put("id",id).put("title","Incomplete").put("revision",1).put("item_count",1))
                .put("playlist_id",JSONObject.NULL)
            try {
                stage(snapshot,incomplete,0,null,null)
                fail("Incomplete playlist was published")
            } catch (_:Exception) {}
            assertEquals(1,call("state").getInt("recording_count"))
            assertEquals(snapshot, call("state").getString("snapshot_id"))
        } finally { call("purge") }
    }

    @Test
    fun metadataBrowseKeepsUnicodeAndFullReleaseOrderWithoutPopulation() {
        val artist=UUID.randomUUID().toString()
        val group=UUID.randomUUID().toString()
        val release=UUID.randomUUID().toString()
        val first=UUID.randomUUID().toString()
        val second=UUID.randomUUID().toString()
        val credit=JSONObject().put("id",artist).put("name","Ёлка 音楽")
        fun track(id:String,title:String)=recording(id).apply{
            getJSONObject("payload").put("title",title).put("artists",JSONArray().put(credit)).put("duration_ms",1000)
        }
        fun browse(query:JSONObject)=call("browse",JSONObject().put("browse",query))
        try {
            val snapshot=openSnapshot()
            stage(snapshot,track(second,"Вторая"),0,null,"2")
            stage(snapshot,track(first,"Первая"),1,"2","3")
            // A UUID in unrelated text is not an artist identity.
            val decoy=recording(UUID.randomUUID().toString()).apply {
                getJSONObject("payload").put("title",artist).put("artists",JSONArray())
            }
            stage(snapshot,decoy,2,"3","4")
            val edition=JSONObject().put("id",release).put("group_id",group).put("title","音楽").put("artists",JSONArray().put(credit)).put("type","album")
            val placements=JSONArray().put(JSONObject().put("recording_id",second).put("disc",1).put("position",2))
                .put(JSONObject().put("recording_id",first).put("disc",1).put("position",1))
            val row=JSONObject().put("kind","release").put("key",release).put("version",1)
                .put("payload",JSONObject().put("release",edition).put("tracks",placements)).put("playlist_id",JSONObject.NULL)
            stage(snapshot,row,3,"4",null)
            val identity=browse(JSONObject().put("action","artist").put("id",artist))
            assertEquals("Ёлка 音楽",identity.getString("name"))
            val hits=browse(JSONObject().put("action","search").put("query","ЁЛКА").put("limit",1))
            assertEquals("artist",hits.getJSONArray("items").getJSONObject(0).getString("kind"))
            assertTrue(hits.getString("next_cursor").startsWith("local:"))
            val next=browse(JSONObject().put("action","search").put("query","ЁЛКА").put("limit",1).put("cursor",hits.getString("next_cursor")))
            assertNotEquals("artist",next.getJSONArray("items").getJSONObject(0).getString("kind"))
            val page=browse(JSONObject().put("action","release_tracks").put("id",release).put("limit",1))
            assertEquals(first,page.getJSONArray("items").getJSONObject(0).getString("id"))
            assertEquals("local:1",page.getString("next_cursor"))
            val native=call("playback_queue",JSONObject().put("source","release").put("release_id",release)).getJSONArray("entries")
            assertEquals(2,native.length())
            assertEquals(first,native.getJSONObject(0).getString("recording_id"))
            assertEquals(second,native.getJSONObject(1).getString("recording_id"))
            val artistQueue=call("playback_queue",JSONObject().put("source","artist").put("artist_id",artist)).getJSONArray("entries")
            assertEquals(2,artistQueue.length())
            val personalQueue=call("playback_queue",JSONObject().put("source","personal").put("collection_id",group).put("context_kind","radio").put("recording_ids",JSONArray().put(second).put(first))).getJSONArray("entries")
            assertEquals(second,personalQueue.getJSONObject(0).getString("recording_id"))
            assertEquals("radio",personalQueue.getJSONObject(0).getJSONObject("context").getString("kind"))
            assertEquals(group,personalQueue.getJSONObject(0).getJSONObject("context").getString("id"))
            val save=JSONObject().put("entity_id",group).put("active",true).put("op_id",UUID.randomUUID().toString()).put("kind","save_album")
            call("enqueue_collection",save)
            val saved=call("collection_page",JSONObject().put("kind","save_album").put("offset",0).put("limit",10)).getJSONArray("items")
            assertEquals(release,saved.getJSONObject(0).getJSONObject("metadata").getString("id"))
            call("enqueue_collection",JSONObject().put("entity_id",artist).put("active",true).put("op_id",UUID.randomUUID().toString()).put("kind","follow_artist"))
            val followed=call("collection_page",JSONObject().put("kind","follow_artist").put("offset",0).put("limit",10)).getJSONArray("items")
            assertEquals(artist,followed.getJSONObject(0).getJSONObject("metadata").getString("id"))
            val operations=call("pending").getJSONArray("operations")
            assertTrue((0 until operations.length()).none{operations.getJSONObject(it).getString("kind")=="storage_audio"})
        } finally { call("purge") }
    }

    @Test
    fun personalCacheIsScopedBoundedAndNeverQueuesAcquisition() {
        val other=UUID.randomUUID().toString()
        val key="v1/me/recommendations/collections?limit=50&kind=daily_mix"
        val snapshot=JSONObject().put("items",JSONArray().put(JSONObject().put("id",UUID.randomUUID().toString())))
        try {
            assertTrue(call("personal_cache_read",JSONObject().put("key",key)).isNull("value"))
            call("personal_cache_write",JSONObject().put("key",key).put("value",snapshot))
            assertEquals(snapshot.toString(),call("personal_cache_read",JSONObject().put("key",key)).getJSONObject("value").toString())
            assertTrue(call("personal_cache_read",JSONObject().put("key",key),other).isNull("value"))
            for(i in 0..64)call("personal_cache_write",JSONObject().put("key","radio/artist/$i").put("value",snapshot))
            assertTrue(call("personal_cache_read",JSONObject().put("key",key)).isNull("value"))
            assertEquals(0,call("pending").getJSONArray("operations").length())
        }finally{call("purge");call("purge",owner=other)}
    }

}
