package dev.ytui.android

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

/** The Watch screen's Up next | Comments switch with synthetic lists; no engine or network. */
class CommentsUiTest {
    @get:Rule val compose = createComposeRule()

    private val related =
        MediaCard(
            JSONObject()
                .put("url", "https://example.test/watch?v=related")
                .put("title", "Fixture related video")
                .put("creator", "Fixture Channel")
                .put("kind", "video")
        )

    private fun comments(vararg ids: String, next: String? = null) =
        CommentPages.first(
            "https://example.test/watch?v=fixture",
            JSONObject()
                .put("count_text", "2 Comments")
                .put(
                    "comments",
                    JSONArray(
                        ids.map {
                            JSONObject().put("id", it).put("author", "@viewer-$it")
                                .put("text", "Comment $it at 1:23").put("like_text", "5")
                        }
                    ),
                )
                .apply { if (next != null) put("continuation", next) },
        )

    @Test
    fun switchShowsUpNextThenCommentsAndBack() {
        var loaded = 0
        compose.setContent {
            MaterialTheme {
                var pane by remember { mutableStateOf(WatchPane.UpNext) }
                Column(Modifier.fillMaxSize()) {
                    WatchPaneSwitch(pane, { pane = it; if (it == WatchPane.Comments) loaded++ })
                    if (pane == WatchPane.UpNext)
                        UpNext(
                            emptyList(),
                            UpNextState(context = listOf(related), related = true, autoplay = false),
                            null,
                            shuffle = false,
                            thumbnails = false,
                            showCreator = true,
                            Modifier.fillMaxWidth().weight(1f),
                            onManage = null,
                            showHeader = false,
                            play = { _, _ -> },
                        )
                    else
                        CommentsList(
                            comments("a", "b"),
                            thumbnails = false,
                            Modifier.fillMaxWidth().weight(1f),
                            onMore = {},
                            onRetry = {},
                        )
                }
            }
        }
        compose.onNodeWithTag("watch-pane-up-next").assertIsSelected()
        compose.onNodeWithTag("watch-pane-comments").assertIsNotSelected()
        compose.onNodeWithTag("up-next").assertIsDisplayed()
        compose.onNodeWithText("Fixture related video").assertIsDisplayed()

        compose.onNodeWithTag("watch-pane-comments").performClick()
        compose.onNodeWithTag("watch-pane-comments").assertIsSelected()
        compose.onNodeWithTag("comments").assertIsDisplayed()
        compose.onNodeWithTag("comments-count").assertIsDisplayed()
        compose.onNodeWithTag("comment-a").assertIsDisplayed()
        compose.onNodeWithText("@viewer-b").assertIsDisplayed()
        compose.onNodeWithText("5 likes").assertExists()
        assertEquals(1, loaded)

        compose.onNodeWithTag("watch-pane-up-next").performClick()
        compose.onNodeWithTag("up-next").assertIsDisplayed()
        compose.onNodeWithTag("comments").assertDoesNotExist()
    }

    @Test
    fun noticeErrorAndRetryStatesAreShown() {
        var state by mutableStateOf(CommentsState(url = "u", notice = "Comments are turned off."))
        var retried = 0
        compose.setContent {
            MaterialTheme {
                CommentsList(state, thumbnails = false, Modifier.fillMaxSize(), onMore = {}, onRetry = { retried++ })
            }
        }
        compose.onNodeWithTag("comments-notice").assertIsDisplayed()
        compose.onNodeWithText("Comments are turned off.").assertIsDisplayed()

        state = CommentsState(url = "u", error = "Comments could not load")
        compose.onNodeWithTag("comments-error").assertIsDisplayed()
        compose.onNodeWithTag("comments-retry").performClick()
        assertEquals(1, retried)

        state = CommentsState(url = "u", loading = true)
        compose.onNodeWithTag("comments-loading").assertIsDisplayed()
    }

    @Test
    fun reachingTheEndRequestsTheNextPageOnce() {
        var more = 0
        compose.setContent {
            MaterialTheme {
                CommentsList(comments("a", next = "p2"), thumbnails = false, Modifier.fillMaxSize(), onMore = { more++ }, onRetry = {})
            }
        }
        compose.waitForIdle()
        assertEquals(1, more)
    }
}
