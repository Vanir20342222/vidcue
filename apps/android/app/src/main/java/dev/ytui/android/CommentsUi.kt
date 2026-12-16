package dev.ytui.android

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selectableGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** What the list under the inline video shows. */
internal enum class WatchPane(val label: String, val tag: String) {
    UpNext("Up next", "watch-pane-up-next"),
    Comments("Comments", "watch-pane-comments"),
}

/**
 * Two chips above the list under the video, with an optional trailing action (Edit queue) at the
 * row's end. Same chips as the page filters, so the switch reads as part of the page.
 */
@Composable
internal fun WatchPaneSwitch(
    pane: WatchPane,
    onSelect: (WatchPane) -> Unit,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null,
) {
    Row(
        modifier.fillMaxWidth().padding(start = MediaTokens.textInset, end = 4.dp).testTag("watch-panes"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).semantics { selectableGroup() },
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            for (option in WatchPane.entries)
                MediaChip(option.label, option == pane, Modifier.testTag(option.tag)) { onSelect(option) }
        }
        trailing?.invoke()
    }
}

/**
 * The video's comments, as YouTube's watch page lists them: picture, name and age, the comment
 * (timestamps seek this video, links open as in the description), then likes and replies. The
 * next page loads as the end comes into view.
 */
@Composable
internal fun CommentsList(
    state: CommentsState,
    thumbnails: Boolean,
    modifier: Modifier = Modifier,
    durationSeconds: Double = 0.0,
    onMore: () -> Unit,
    onRetry: () -> Unit,
    openLink: (DescriptionTarget) -> Unit = {},
) {
    val list = rememberLazyListState()
    val nearEnd by remember(state.items.size) {
        derivedStateOf {
            val last = list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: -1
            last >= list.layoutInfo.totalItemsCount - 3
        }
    }
    LaunchedEffect(nearEnd, state.canLoadMore, state.items.size) {
        if (nearEnd && state.canLoadMore) onMore()
    }
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    LazyColumn(
        modifier.fillMaxWidth().testTag("comments"),
        state = list,
        contentPadding = PaddingValues(horizontal = MediaTokens.textInset, vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        if (state.countText.isNotBlank())
            item(key = "comments-count") {
                Text(
                    state.countText,
                    Modifier.testTag("comments-count"),
                    style = MaterialTheme.typography.labelLarge,
                    color = muted,
                )
            }
        items(state.items, key = { "comment:${it.id}" }) { comment ->
            CommentRow(comment, thumbnails, durationSeconds, openLink)
        }
        val empty = state.items.isEmpty()
        when {
            state.loading ->
                item(key = "comments-loading") {
                    Box(Modifier.fillMaxWidth().padding(vertical = 12.dp), contentAlignment = Alignment.Center) {
                        MediaSpinner(Modifier.testTag("comments-loading"))
                    }
                }
            state.error != null ->
                item(key = "comments-error") {
                    Column(
                        Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("comments-error"),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(state.error, style = MaterialTheme.typography.bodyMedium, color = muted)
                        Pill(
                            "Try again",
                            Modifier.testTag("comments-retry"),
                            style = PillStyle.Tonal,
                            glyph = Glyph.Refresh,
                            onClick = if (empty) onRetry else onMore,
                        )
                    }
                }
            state.notice != null && empty ->
                item(key = "comments-notice") {
                    Text(
                        state.notice,
                        Modifier.padding(vertical = 8.dp).testTag("comments-notice"),
                        style = MaterialTheme.typography.bodyMedium,
                        color = muted,
                    )
                }
            empty && state.url.isNotBlank() ->
                item(key = "comments-empty") {
                    Text(
                        "No comments yet",
                        Modifier.padding(vertical = 8.dp).testTag("comments-empty"),
                        style = MaterialTheme.typography.bodyMedium,
                        color = muted,
                    )
                }
        }
    }
}

@Composable
private fun CommentRow(
    comment: CommentCard,
    thumbnails: Boolean,
    durationSeconds: Double,
    openLink: (DescriptionTarget) -> Unit,
) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val link = mediaReadableText(MaterialTheme.colorScheme.primary, MaterialTheme.colorScheme.background)
    Row(
        Modifier.fillMaxWidth().testTag("comment-${comment.id}"),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ChannelAvatar(comment.author.removePrefix("@"), 32.dp, comment.avatar, thumbnails)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    comment.author,
                    Modifier.weight(1f, fill = false),
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = if (comment.creator) FontWeight.Bold else FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (comment.verified)
                    MediaIcon(Glyph.Check, Modifier.padding(start = 4.dp).size(14.dp), muted)
                if (comment.published.isNotBlank())
                    Text(
                        " · ${comment.published}",
                        style = MaterialTheme.typography.labelMedium,
                        color = muted,
                        maxLines = 1,
                    )
            }
            val body =
                remember(comment.text, link, durationSeconds) {
                    linkedDescription(comment.text, link, durationSeconds, openLink)
                }
            Text(body, style = MaterialTheme.typography.bodyMedium, maxLines = 12, overflow = TextOverflow.Ellipsis)
            if (comment.engagement.isNotBlank())
                Text(comment.engagement, style = MaterialTheme.typography.labelMedium, color = muted)
        }
    }
}
