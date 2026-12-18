package dev.ytui.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class ParkedSessionsTest {
    private fun state(json: String) = PlayerState(JSONObject(json))

    private val song =
        state(
            """{"media":{"url":"https://music.test/song","kind":"song","title":"Song"},
               "position":42.5,"playing":true,"shuffle":true,"repeat_one":true}"""
        )

    @Test
    fun aVideoWithSoundParksTheLoadedSongWithItsPositionAndModes() {
        val plan = ParkedSessions.plan(song, resume = null, video = true)!!
        assertNull(plan.resume)
        val current = plan.current!!
        assertEquals("https://music.test/song", current.getJSONObject("media").getString("url"))
        assertEquals(42.5, current.getDouble("position"), 0.0)
        assertEquals(true, current.getBoolean("shuffle"))
        assertEquals(true, current.getBoolean("repeat"))
        assertEquals(false, current.getBoolean("video"))
    }

    @Test
    fun musicQueuedPreviewsAndVideoToVideoNeverPark() {
        assertNull(ParkedSessions.plan(song, resume = null, video = false))
        assertNull(ParkedSessions.plan(PlayerState(), resume = null, video = true))
        val preview = state("""{"media":{"url":"https://music.test/song"},"preview":true}""")
        assertNull(ParkedSessions.plan(preview, resume = null, video = true))
        val video = state("""{"media":{"url":"https://video.test/v"},"video":true}""")
        assertNull(ParkedSessions.plan(video, resume = null, video = true))
        val recovered = state("""{"media":{"url":"https://music.test/song"},"recovered":true}""")
        assertNull(ParkedSessions.plan(recovered, resume = null, video = true))
    }

    @Test
    fun resumingSwapsWithWhateverIsLoadedOrNothing() {
        val parked = JSONObject("""{"id":"p","media":{"url":"https://music.test/song"}}""")
        val video = state("""{"media":{"url":"https://video.test/v"},"video":true,"position":7}""")
        val swap = ParkedSessions.plan(video, parked, video = false)!!
        assertSame(parked, swap.resume)
        assertEquals(true, swap.current!!.getBoolean("video"))
        assertNull(ParkedSessions.plan(PlayerState(), parked, video = false)!!.current)
    }
}
