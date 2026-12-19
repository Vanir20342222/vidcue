package dev.ytui.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

/**
 * An audio or music play that is still resolving. Video has [PreparingVideo]; audio stays in
 * the mini player, so without this a tap showed nothing until the service took the stream and
 * people tapped again, each retap cancelling the last. Keyed by the startup timing token.
 */
@Immutable
internal data class PendingAudio(val token: Long, val media: MediaCard) {
    val url: String
        get() = media.url
}

internal object AudioTapPending {
    /** Audio plays started by a tap show the pending state; downloads and previews never do. */
    fun shows(audio: Boolean, download: Boolean, preview: Boolean, token: Long): Boolean =
        audio && !download && !preview && token != 0L

    /**
     * A tap on the song that is still resolving is ignored instead of restarting it. A retry
     * (recovery) always restarts, and a different item supersedes the pending one.
     */
    fun repeatTap(
        pending: PendingAudio?,
        media: MediaCard,
        audio: Boolean,
        download: Boolean,
        preview: Boolean,
        recovery: Boolean,
        resolving: Boolean,
    ): Boolean =
        pending != null &&
            resolving &&
            audio &&
            !download &&
            !preview &&
            !recovery &&
            media.url.isNotBlank() &&
            pending.url == media.url

    /** Clears only the request [token] started, so an older request never clears a newer one. */
    fun cleared(current: PendingAudio?, token: Long): PendingAudio? =
        current?.takeUnless { it.token == token }

    /** The player snapshot has taken over the request [token] started. */
    fun handedOff(player: JSONObject, token: Long): Boolean =
        token != 0L && player.optLong("startup_token") == token
}

/** The pending audio play, read by song rows to mark the tapped one. */
internal val LocalPendingAudio = staticCompositionLocalOf<State<PendingAudio?>> { mutableStateOf(null) }

/** Whether [media] is the audio play still resolving. */
@Composable
internal fun pendingAudioFor(media: MediaCard): Boolean {
    val pending = LocalPendingAudio.current.value ?: return false
    return media.url.isNotBlank() && pending.url == media.url
}

/** A small spinner on the same dark disc as [PlayingBars], for a row whose song is resolving. */
@Composable
internal fun PendingAudioMark(modifier: Modifier = Modifier) {
    Box(
        modifier
            .padding(8.dp)
            .size(30.dp)
            .shadow(6.dp, androidx.compose.foundation.shape.CircleShape)
            .background(MediaTokens.videoScrim, androidx.compose.foundation.shape.CircleShape)
            .semantics { contentDescription = "Loading" },
        contentAlignment = Alignment.Center,
    ) {
        MediaSpinner(Modifier.size(16.dp), color = MediaTokens.videoInk)
    }
}

/** The mini player while an audio tap resolves: the tapped song's cover and title, and a spinner. */
@Composable
internal fun PendingAudioDock(vm: YtuiViewModel, pending: PendingAudio) {
    val config by vm.config.collectAsState()
    val thumbnails = config.optBoolean("thumbnails", true)
    val media = pending.media
    val colors = MaterialTheme.colorScheme
    val base = lerp(colors.background, colors.surfaceContainerHigh, 0.92f)
    val card = lerp(base, rememberArtworkTint(media, base, thumbnails), 0.62f)
    val ink = mediaReadableText(colors.onSurface, card)
    val muted = mediaReadableText(colors.onSurfaceVariant, card)
    Box(
        Modifier.fillMaxWidth()
            .padding(start = MediaTokens.textInset, end = MediaTokens.textInset, top = 4.dp, bottom = 8.dp)
            .shadow(MediaTokens.floatingShadow, MediaTokens.miniPlayer, ambientColor = Color.Black, spotColor = Color.Black)
            .clip(MediaTokens.miniPlayer)
            .background(card)
            .testTag("mini-player-pending")
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = 8.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Artwork(media, Modifier.size(40.dp).clip(MediaTokens.small), thumbnails, shape = MediaTokens.small)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(
                    MusicTitles.clean(media.title, media.creator),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.titleSmall,
                    color = ink,
                )
                val byline = cleanByline(media.creator)
                if (byline.isNotBlank())
                    Text(
                        byline,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodySmall,
                        color = muted,
                    )
            }
            Box(
                Modifier.size(48.dp).semantics { contentDescription = "Loading" },
                contentAlignment = Alignment.Center,
            ) {
                MediaSpinner(Modifier.size(22.dp), color = ink)
            }
        }
    }
}
