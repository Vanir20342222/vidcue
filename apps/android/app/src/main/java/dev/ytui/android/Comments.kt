package dev.ytui.android

import androidx.compose.runtime.Immutable
import org.json.JSONObject

/**
 * The Watch screen's comments for one video ([url]). They load only when the Comments pane is
 * opened, one page at a time; [continuation] is the next page's token, null after the last.
 */
internal data class CommentsState(
    val url: String = "",
    val items: List<CommentCard> = emptyList(),
    val continuation: String? = null,
    val countText: String = "",
    /** YouTube's own message in place of comments, e.g. "Comments are turned off." */
    val notice: String? = null,
    val loading: Boolean = false,
    /** The last request's failure; the list keeps what it already showed. */
    val error: String? = null,
) {
    val canLoadMore: Boolean
        get() = continuation != null && !loading && error == null
}

/** One top-level comment from the engine's `comments` op. Treated as immutable. */
@Immutable
internal data class CommentCard(val value: JSONObject) {
    val id: String get() = value.optString("id")
    val author: String by lazy { value.commentText("author") }
    val text: String by lazy { value.commentText("text") }
    val published: String by lazy { value.commentText("published_text") }
    val likes: String by lazy { value.commentText("like_text") }
    val replies: String by lazy { value.commentText("reply_count_text") }
    /** An https picture only; anything else keeps the initial. */
    val avatar: String by lazy { value.commentText("avatar").takeIf { it.startsWith("https://") }.orEmpty() }
    val creator: Boolean get() = value.optBoolean("creator")
    val verified: Boolean get() = value.optBoolean("verified")

    /** "1.2K likes · 12 replies", leaving out what YouTube did not give. */
    val engagement: String by lazy {
        listOfNotNull(
                likes.takeIf { it.isNotBlank() }?.let { "$it ${if (it == "1") "like" else "likes"}" },
                replies.takeIf { it.isNotBlank() }?.let { "$it ${if (it == "1") "reply" else "replies"}" },
            )
            .joinToString(" · ")
    }
}

private fun JSONObject.commentText(key: String): String =
    optString(key).takeUnless { it == "null" }.orEmpty().trim()

/** Engine replies to [CommentsState]; no Android or network access, so it is unit tested. */
internal object CommentPages {
    fun cards(page: JSONObject): List<CommentCard> {
        val list = page.optJSONArray("comments") ?: return emptyList()
        return list.objects().map(::CommentCard).filter { it.id.isNotBlank() }.distinctBy { it.id }
    }

    /** The first page for [url]. */
    fun first(url: String, page: JSONObject): CommentsState =
        CommentsState(
            url = url,
            items = cards(page),
            continuation = page.token(),
            countText = page.commentText("count_text"),
            notice = page.commentText("notice").ifBlank { null },
        )

    /**
     * [state] with the next [page] added after it. Comments already shown are not repeated (a
     * page boundary can shift when new comments arrive); the header and notice stay as they were.
     */
    fun append(state: CommentsState, page: JSONObject): CommentsState {
        val shown = state.items.mapTo(HashSet()) { it.id }
        val added = cards(page).filter { it.id !in shown }
        val next = page.token()
        return state.copy(
            items = state.items + added,
            // A page that repeats only known comments must not loop on its own token.
            continuation = next?.takeIf { added.isNotEmpty() && it != state.continuation },
            countText = state.countText.ifBlank { page.commentText("count_text") },
            loading = false,
            error = null,
        )
    }

    private fun JSONObject.token(): String? = commentText("continuation").ifBlank { null }
}
