package dev.ytui.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Synthetic engine replies only; no network or account is involved. */
@RunWith(RobolectricTestRunner::class)
class CommentsTest {
    private fun comment(id: String, vararg fields: Pair<String, Any>) =
        JSONObject().put("id", id).put("author", "@author-$id").put("text", "Text $id").apply {
            fields.forEach { (key, value) -> put(key, value) }
        }

    private fun page(vararg comments: JSONObject, next: String? = null) =
        JSONObject().put("comments", JSONArray(comments.toList())).apply {
            if (next != null) put("continuation", next)
        }

    @Test
    fun engineCommentMapsToCardFields() {
        val card =
            CommentCard(
                comment(
                    "a",
                    "avatar" to "https://yt3.ggpht.com/a",
                    "published_text" to "2 days ago",
                    "like_text" to "1.2K",
                    "reply_count_text" to "1",
                    "creator" to true,
                    "verified" to true,
                )
            )
        assertEquals("a", card.id)
        assertEquals("@author-a", card.author)
        assertEquals("Text a", card.text)
        assertEquals("2 days ago", card.published)
        assertEquals("https://yt3.ggpht.com/a", card.avatar)
        assertEquals("1.2K likes · 1 reply", card.engagement)
        assertTrue(card.creator)
        assertTrue(card.verified)
    }

    @Test
    fun missingAndUnsafeFieldsStayBlank() {
        val card = CommentCard(comment("b", "avatar" to "http://insecure.invalid/b").put("published_text", JSONObject.NULL))
        assertEquals("", card.avatar)
        assertEquals("", card.published)
        assertEquals("", card.engagement)
        assertFalse(card.creator)
        assertEquals("1 like", CommentCard(comment("c", "like_text" to "1")).engagement)
    }

    @Test
    fun firstPageKeepsHeaderNoticeAndToken() {
        val first =
            CommentPages.first(
                "https://media.invalid/v",
                page(comment("a"), comment("a"), JSONObject().put("author", "no id"), next = "p2")
                    .put("count_text", "1,234 Comments"),
            )
        assertEquals("https://media.invalid/v", first.url)
        assertEquals(listOf("a"), first.items.map { it.id })
        assertEquals("p2", first.continuation)
        assertEquals("1,234 Comments", first.countText)
        assertNull(first.notice)
        assertTrue(first.canLoadMore)

        val off = CommentPages.first("u", JSONObject().put("comments", JSONArray()).put("notice", "Comments are turned off."))
        assertEquals("Comments are turned off.", off.notice)
        assertTrue(off.items.isEmpty())
        assertFalse(off.canLoadMore)
    }

    @Test
    fun appendAddsOnlyNewCommentsAndStopsOnARepeatedPage() {
        val first = CommentPages.first("u", page(comment("a"), comment("b"), next = "p2").put("count_text", "3 Comments"))
        val loading = first.copy(loading = true)
        val second = CommentPages.append(loading, page(comment("b"), comment("c"), next = "p3"))
        assertEquals(listOf("a", "b", "c"), second.items.map { it.id })
        assertEquals("p3", second.continuation)
        assertEquals("3 Comments", second.countText)
        assertFalse(second.loading)
        // Nothing new: the list must not keep requesting the same page.
        val repeated = CommentPages.append(second, page(comment("a"), comment("c"), next = "p4"))
        assertEquals(3, repeated.items.size)
        assertNull(repeated.continuation)
        // The last page has no token.
        val last = CommentPages.append(second, page(comment("d")))
        assertEquals(listOf("a", "b", "c", "d"), last.items.map { it.id })
        assertNull(last.continuation)
        assertFalse(last.canLoadMore)
    }

    @Test
    fun aFailedPageBlocksAutomaticLoadingUntilRetried() {
        val state = CommentsState(url = "u", continuation = "p2", error = "Offline")
        assertFalse(state.canLoadMore)
        assertFalse(state.copy(error = null, loading = true).canLoadMore)
        assertTrue(state.copy(error = null).canLoadMore)
    }
}
