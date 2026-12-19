package dev.ytui.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class AudioTapPendingTest {
    private fun card(url: String) = MediaCard(JSONObject().put("url", url).put("kind", "song"))

    private val song = card("https://music.test/song")
    private val other = card("https://music.test/other")
    private val pending = PendingAudio(7L, song)

    private fun repeat(
        media: MediaCard = song,
        current: PendingAudio? = pending,
        audio: Boolean = true,
        download: Boolean = false,
        preview: Boolean = false,
        recovery: Boolean = false,
        resolving: Boolean = true,
    ) = AudioTapPending.repeatTap(current, media, audio, download, preview, recovery, resolving)

    @Test
    fun onlyTappedAudioPlaysShowThePendingState() {
        assertTrue(AudioTapPending.shows(audio = true, download = false, preview = false, token = 7L))
        assertFalse(AudioTapPending.shows(audio = false, download = false, preview = false, token = 7L))
        assertFalse(AudioTapPending.shows(audio = true, download = true, preview = false, token = 0L))
        assertFalse(AudioTapPending.shows(audio = true, download = false, preview = true, token = 0L))
        assertFalse(AudioTapPending.shows(audio = true, download = false, preview = false, token = 0L))
    }

    @Test
    fun aRepeatTapOnTheResolvingSongIsIgnored() {
        assertTrue(repeat())
    }

    @Test
    fun aDifferentItemOrAFinishedRequestStartsANewPlay() {
        assertFalse(repeat(media = other))
        assertFalse(repeat(current = null))
        assertFalse(repeat(resolving = false))
    }

    @Test
    fun videoDownloadsPreviewsAndRetriesAreNeverSwallowed() {
        assertFalse(repeat(audio = false))
        assertFalse(repeat(download = true))
        assertFalse(repeat(preview = true))
        assertFalse(repeat(recovery = true))
        assertFalse(repeat(media = card(""), current = PendingAudio(7L, card(""))))
    }

    @Test
    fun onlyTheOwningRequestClearsThePendingState() {
        assertNull(AudioTapPending.cleared(pending, 7L))
        val newer = PendingAudio(8L, other)
        assertEquals(newer, AudioTapPending.cleared(newer, 7L))
        assertNull(AudioTapPending.cleared(null, 7L))
    }

    @Test
    fun handoffNeedsThePlayerToCarryThisRequestToken() {
        assertTrue(AudioTapPending.handedOff(JSONObject().put("startup_token", 7L), 7L))
        assertFalse(AudioTapPending.handedOff(JSONObject().put("startup_token", 6L), 7L))
        assertFalse(AudioTapPending.handedOff(JSONObject(), 7L))
        assertFalse(AudioTapPending.handedOff(JSONObject(), 0L))
    }
}
