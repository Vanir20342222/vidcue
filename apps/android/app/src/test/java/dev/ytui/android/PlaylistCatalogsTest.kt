package dev.ytui.android

import androidx.lifecycle.ViewModelStore
import kotlinx.coroutines.*
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Music versus video playlists: grouping and routing. Offline; no native requests. */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE, sdk = [35])
@OptIn(ExperimentalCoroutinesApi::class)
class PlaylistCatalogsTest {
    private fun playlist(id: String, host: String = "www.youtube.com", kind: String = "playlist") =
        MediaCard(
            json(
                "id" to id,
                "title" to id,
                "kind" to kind,
                "url" to "https://$host/playlist?list=$id",
                "browse_id" to "VL$id",
            )
        )

    @Test
    fun musicCollectionsOpenThroughMusicOutsideTheMusicTab() {
        val music = playlist("PLmusic", "music.youtube.com")
        val album = playlist("OLAK5uy_album", "music.youtube.com", kind = "album")
        val video = playlist("PLvideo")
        assertEquals(true, PlaylistCatalogs.musicOverride(0, music))
        assertEquals(true, PlaylistCatalogs.musicOverride(1, album))
        // The Music tab already uses the Music client; video playlists keep today's path.
        assertNull(PlaylistCatalogs.musicOverride(2, music))
        assertNull(PlaylistCatalogs.musicOverride(0, video))
        // A song is not a collection page.
        assertNull(
            PlaylistCatalogs.musicOverride(
                0,
                MediaCard(json("id" to "s", "kind" to "song", "url" to "https://music.youtube.com/watch?v=s")),
            )
        )
    }

    @Test
    fun libraryPlaylistsSplitIntoMusicThenVideosShelves() {
        val music = playlist("PLmusic", "music.youtube.com")
        val video = playlist("PLvideo")
        val album = playlist("OLAK5uy_album", "music.youtube.com", kind = "album")
        assertTrue(PlaylistCatalogs.splitsByCatalog(0, "Playlists"))
        assertFalse(PlaylistCatalogs.splitsByCatalog(0, "Liked"))
        assertFalse(PlaylistCatalogs.splitsByCatalog(1, "Playlists"))
        assertEquals(
            listOf("Music" to listOf(music, album), "Videos" to listOf(video)),
            PlaylistCatalogs.shelves(listOf(video, music, album)),
        )
        // One kind only: no split, the list stays as it is.
        assertNull(PlaylistCatalogs.shelves(listOf(video)))
    }

    @Test
    fun verdictsMoveOnlyTheJudgedPlaylistsToMusic() {
        val cards = listOf(playlist("PLmusic"), playlist("PLvideo"), playlist("LL"))
        val updated = PlaylistCatalogs.withMusicVerdicts(cards, setOf("PLmusic"))
        assertEquals("https://music.youtube.com/playlist?list=PLmusic", updated[0].url)
        assertTrue(updated[0].musicSource)
        assertSame(cards[1], updated[1])
        assertSame(cards[2], updated[2])
        // The original card is not mutated.
        assertFalse(cards[0].musicSource)
    }

    @Test
    fun viewModelRoutesMusicPlaylistsThroughMusicAndAppliesProbedVerdicts() = runBlocking {
        Dispatchers.setMain(Dispatchers.Unconfined)
        val offline = MediaBridge.offlineUi
        MediaBridge.offlineUi = true
        val plain = mutableListOf<String>()
        val withClient = mutableListOf<Pair<String, Boolean>>()
        val probed = mutableListOf<List<String>>()
        val library =
            json(
                "title" to "Playlists",
                "items" to JSONArray().put(playlist("PLmusic").value).put(playlist("PLvideo").value),
                "catalog_pending" to JSONArray().put("PLmusic").put("PLvideo"),
            )
        val model =
            YtuiViewModel(
                browsePage = { _, request, _ ->
                    plain += request.toString()
                    if (request == "Playlists") library else JSONObject()
                },
                browseWithClient = { _, request, _, music ->
                    withClient += request.toString() to music
                    JSONObject()
                },
                resolvePlaylistCatalogs = { ids ->
                    probed += ids
                    setOf("PLmusic")
                },
                readHistory = { emptyList() },
            )
        val store = ViewModelStore().apply { put("catalogs", model) }
        try {
            model.tab.value = 0
            model.navigate(0, "Playlists", remember = false)
            withTimeout(5_000) {
                while (model.feeds[0].value.loading || !model.feeds[0].value.cards.first().musicSource) delay(1)
            }
            assertEquals(listOf(listOf("PLmusic", "PLvideo")), probed)
            val (music, video) = model.feeds[0].value.cards
            assertFalse(video.musicSource)

            model.play(music)
            withTimeout(5_000) { while (model.feeds[0].value.loading) delay(1) }
            assertEquals(listOf(json("Collection" to "VLPLmusic").toString() to true), withClient)
            assertEquals(true, model.feeds[0].value.music)

            model.play(video)
            withTimeout(5_000) { while (model.feeds[0].value.loading) delay(1) }
            assertEquals(json("Collection" to "VLPLvideo").toString(), plain.last())
            assertEquals(1, withClient.size)
            assertNull(model.feeds[0].value.music)
        } finally {
            store.clear()
            MediaBridge.offlineUi = offline
            Dispatchers.resetMain()
        }
    }
}
