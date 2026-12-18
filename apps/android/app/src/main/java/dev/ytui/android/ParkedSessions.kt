package dev.ytui.android

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewModelScope
import kotlin.math.abs
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import org.json.JSONObject

/**
 * Music set aside while a video plays with sound (M9). Starting a video while a song or station is
 * loaded parks it: the item, its position, the manual queue, the playlist or radio context and the
 * shuffle/repeat modes move into the engine (`crates/vidcue-mobile/src/parked.rs`). The parked
 * session peeks out behind the mini player as a second card; tapping it or pulling it down swaps
 * the two sessions, swiping it sideways puts it away.
 */
internal object ParkedSessions {
    /** The parked session as the engine describes it, or null. */
    val session = MutableStateFlow<JSONObject?>(null)

    /** The id of a session being resumed, so its card leaves at once instead of after resolving. */
    val swapping = MutableStateFlow<String?>(null)

    /** What play() does to the parked slot just before it hands the new item to the player. */
    class Plan(val resume: JSONObject?, val current: JSONObject?)

    suspend fun refresh() {
        session.value = RustRpc.objectCall("parked_session").takeIf { it.has("id") }
    }

    /**
     * [resume] is the parked session play() was asked to resume. Otherwise a video (with sound,
     * started by the user rather than from the queue) parks a loaded song or station.
     */
    fun plan(player: PlayerState, resume: JSONObject?, video: Boolean): Plan? {
        if (resume != null) return Plan(resume, current(player))
        if (!video || player.preparing != null || player.value.optBoolean("video")) return null
        return current(player)?.let { Plan(null, it) }
    }

    /** The loaded item as the engine's park and swap requests take it, or null. */
    private fun current(player: PlayerState): JSONObject? {
        if (player.preview || player.value.optBoolean("recovered")) return null
        val service = PlaybackService.current
        val request = service?.currentRequest
        // The service's request is what is actually loaded; the published state can lag it.
        val media =
            request?.optJSONObject("media")?.takeUnless { request.optBoolean("preview") }
                ?: player.media
                ?: return null
        val url = media.optString("url")
        if (url.isEmpty()) return null
        val sameItem = player.media?.optString("url") == url
        val loaded = request?.optJSONObject("media")?.optString("url") == url
        return json(
            "media" to media,
            "position" to if (sameItem) player.position.toDouble() else 0.0,
            "video" to if (sameItem) player.value.optBoolean("video") else false,
            "context_id" to if (loaded) service?.contextId() else null,
            "descriptor" to if (loaded) request?.optJSONObject("context") else null,
            "shuffle" to player.value.optBoolean("shuffle"),
            "repeat" to player.value.optBoolean("repeat_one"),
        )
    }

    /** Runs in play()'s task after the new item resolved: failures leave both sessions as they were. */
    suspend fun apply(vm: YtuiViewModel, plan: Plan) {
        val modes = vm.player.value.value
        val resume = plan.resume
        if (resume != null) {
            try {
                val result =
                    RustRpc.objectCall("swap_parked", "id" to resume.optString("id"), "current" to plan.current)
                session.value = result.optJSONObject("parked")
            } finally {
                swapping.value = null
            }
            setModes(vm, modes, resume)
            return
        }
        val current = plan.current ?: return
        session.value = RustRpc.call(current.copyJson().put("op", "park_session")) as? JSONObject
        // The video starts with neither mode; the music gets its own back when it returns.
        setModes(vm, modes, JSONObject())
        Notices.show(Notice("Music parked", Glyph.Music, "Resume", { swap(vm) }))
    }

    private fun setModes(vm: YtuiViewModel, now: JSONObject, want: JSONObject) {
        if (now.optBoolean("shuffle") != want.optBoolean("shuffle")) vm.effect("shuffle")
        if (now.optBoolean("repeat_one") != want.optBoolean("repeat")) vm.effect("repeat")
    }

    /** Resume the parked session where it stopped; whatever is playing takes its place. */
    fun swap(vm: YtuiViewModel) {
        val parked = session.value ?: return
        val id = parked.optString("id")
        val media = parked.optJSONObject("media") ?: return
        if (swapping.value != null) return
        swapping.value = id
        vm.play(MediaCard(media), playContext = parked.optJSONObject("descriptor"), parked = parked)
        // play() reports its own failures; only the card's hidden state needs undoing then.
        vm.viewModelScope.launch {
            delay(15_000)
            swapping.compareAndSet(id, null)
        }
    }

    /** Put the parked session away; the notice offers Undo. */
    fun discard(vm: YtuiViewModel) {
        vm.viewModelScope.launch {
            val removed =
                try {
                    RustRpc.objectCall("discard_parked").opt("session")
                } catch (error: Exception) {
                    Notices.show(Notice(error.message ?: "Could not remove it", Glyph.Info, error = true))
                    return@launch
                }
            session.value = null
            Notices.show(
                Notice("Removed", Glyph.Close, "Undo", {
                    vm.viewModelScope.launch {
                        try {
                            session.value =
                                RustRpc.objectCall("restore_parked", "session" to removed).takeIf { it.has("id") }
                        } catch (error: Exception) {
                            Notices.show(Notice(error.message ?: "Could not restore it", Glyph.Info, error = true))
                        }
                    }
                })
            )
        }
    }
}

/**
 * The parked session above the mini player. With something playing it is a card tucked behind the
 * mini player, showing only its top edge; with nothing playing it takes the mini player's place.
 */
@Composable
internal fun ParkedDeck(vm: YtuiViewModel, attached: Boolean) {
    LaunchedEffect(Unit) { runCatching { ParkedSessions.refresh() } }
    val parked by ParkedSessions.session.collectAsState()
    val swapping by ParkedSessions.swapping.collectAsState()
    val session = parked?.takeUnless { it.optString("id") == swapping }
    val media = session?.optJSONObject("media")?.let(::MediaCard)
    val motion = LocalMotion.current
    val exit = remember { Animatable(0f) }
    androidx.compose.animation.AnimatedVisibility(
        media != null,
        enter =
            if (motion.animate)
                androidx.compose.animation.fadeIn(motion.fade(200)) +
                    androidx.compose.animation.expandVertically(motion.enter(260))
            else androidx.compose.animation.EnterTransition.None,
        exit =
            if (motion.animate)
                androidx.compose.animation.fadeOut(motion.fade(160)) +
                    androidx.compose.animation.shrinkVertically(motion.exit(220))
            else androidx.compose.animation.ExitTransition.None,
    ) {
        val shown = remember { arrayOf(session) }
        if (session != null) shown[0] = session
        val current = shown[0] ?: return@AnimatedVisibility
        val card = MediaCard(current.getJSONObject("media"))
        LaunchedEffect(current.optString("id")) { exit.snapTo(0f) }
        if (attached) DeckTab(vm, current, card, exit) else ParkedCard(vm, current, card, exit)
    }
}

@Composable
private fun deckColors(vm: YtuiViewModel, media: MediaCard): Pair<Color, Color> {
    val colors = MaterialTheme.colorScheme
    val config by vm.config.collectAsState()
    val base = lerp(colors.background, colors.surfaceContainerHigh, 0.92f)
    val tint = rememberArtworkTint(media, base, config.optBoolean("thumbnails", true))
    val card = lerp(base, tint, 0.62f)
    return card to mediaReadableText(colors.onSurface, card)
}

/** Only the top edge shows; the mini player drawn after it covers the rest. */
@Composable
private fun DeckTab(
    vm: YtuiViewModel,
    session: JSONObject,
    media: MediaCard,
    exit: Animatable<Float, androidx.compose.animation.core.AnimationVector1D>,
) {
    val motion = LocalMotion.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val width = with(density) { LocalConfiguration.current.screenWidthDp.dp.toPx() }
    val pull = remember { Animatable(0f) }
    val sideways = remember { Animatable(0f) }
    // Each newly parked session rises out from behind the mini player.
    val rise = remember(session.optString("id")) { Animatable(if (motion.animate) 1f else 0f) }
    LaunchedEffect(session.optString("id")) { rise.animateTo(0f, motion.spring()) }
    val (card, ink) = deckColors(vm, media)
    val behind = lerp(card, Color.Black, 0.22f)
    val count = session.optInt("count")
    val title = MusicTitles.clean(media.title, media.creator)
    val swap: suspend () -> Unit = {
        if (motion.animate) pull.animateTo(with(density) { 30.dp.toPx() }, motion.exit(160))
        exit.snapTo(1f)
        ParkedSessions.swap(vm)
        pull.snapTo(0f)
    }
    val source = remember { MutableInteractionSource() }
    val visible = 22.dp
    val tucked = 16.dp
    CompositionLocalProvider(LocalContentColor provides ink) {
        Box(
            Modifier.fillMaxWidth()
                // Report only the visible strip: the rest sits under the mini player's card.
                .layout { measurable, constraints ->
                    val placeable = measurable.measure(constraints)
                    val shown = (placeable.height - tucked.roundToPx()).coerceAtLeast(0)
                    layout(placeable.width, shown) { placeable.place(0, 0) }
                }
                .padding(horizontal = MediaTokens.textInset + 12.dp)
                .height(visible + tucked)
                .graphicsLayer {
                    translationX = sideways.value
                    translationY = pull.value.coerceAtLeast(0f) + rise.value * (visible + 4.dp).toPx()
                    alpha = (1f - exit.value) * (1f - (abs(sideways.value) / width).coerceIn(0f, 1f))
                    // The rear card of a deck: a little narrower, growing as it is pulled forward.
                    val grow = (pull.value / (30.dp.toPx())).coerceIn(0f, 1f)
                    scaleX = 0.97f + 0.03f * grow
                }
                .swipeAxis(
                    enabled = true,
                    horizontal = true,
                    offset = sideways,
                    threshold = with(density) { 72.dp.toPx() },
                    onSwipe = { direction ->
                        sideways.animateTo(direction * width, motion.exit(200))
                        ParkedSessions.discard(vm)
                        sideways.snapTo(0f)
                    },
                )
                .swipeAxis(
                    enabled = true,
                    horizontal = false,
                    offset = pull,
                    threshold = with(density) { 24.dp.toPx() },
                    // Down brings it forward; up has nowhere to go.
                    allow = { it > 0 },
                    onSwipe = { swap() },
                )
                .shadow(8.dp, RoundedCornerShape(14.dp), ambientColor = Color.Black, spotColor = Color.Black)
                .clip(RoundedCornerShape(14.dp))
                .background(behind)
                .clickable(source, SoftIndication, onClickLabel = "Swap", role = Role.Button) {
                    scope.launch { swap() }
                }
                .semantics {
                    contentDescription = "Parked: $title"
                    customActions =
                        listOf(
                            CustomAccessibilityAction("Remove") {
                                ParkedSessions.discard(vm)
                                true
                            }
                        )
                }
                .testTag("parked-deck")
        ) {
            Row(
                Modifier.fillMaxWidth().height(visible).padding(start = 8.dp, end = 10.dp, top = 3.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Artwork(media, Modifier.size(14.dp).clip(RoundedCornerShape(3.dp)), shape = RoundedCornerShape(3.dp))
                MediaIcon(Glyph.Play, Modifier.size(12.dp), ink)
                Spacer(Modifier.weight(1f))
                if (count > 0) {
                    MediaIcon(Glyph.Queue, Modifier.size(12.dp), ink.copy(alpha = 0.8f))
                    Text(
                        count.toString(),
                        style = MaterialTheme.typography.labelSmall,
                        color = ink.copy(alpha = 0.8f),
                    )
                }
            }
        }
    }
}

/** Nothing else playing: the parked session stands in for the mini player, paused. */
@Composable
private fun ParkedCard(
    vm: YtuiViewModel,
    session: JSONObject,
    media: MediaCard,
    exit: Animatable<Float, androidx.compose.animation.core.AnimationVector1D>,
) {
    val motion = LocalMotion.current
    val density = LocalDensity.current
    val width = with(density) { LocalConfiguration.current.screenWidthDp.dp.toPx() }
    val sideways = remember { Animatable(0f) }
    val (card, ink) = deckColors(vm, media)
    val muted = ink.copy(alpha = 0.72f)
    val count = session.optInt("count")
    val title =
        if (session.optBoolean("video")) media.title else MusicTitles.clean(media.title, media.creator)
    val resume = {
        ParkedSessions.swap(vm)
    }
    CompositionLocalProvider(LocalContentColor provides ink) {
        Box(
            Modifier.fillMaxWidth()
                .padding(start = MediaTokens.textInset, end = MediaTokens.textInset, top = 4.dp, bottom = 8.dp)
                .graphicsLayer {
                    translationX = sideways.value
                    alpha = (1f - exit.value) * (1f - (abs(sideways.value) / width).coerceIn(0f, 1f) * 0.6f)
                }
                .swipeAxis(
                    enabled = true,
                    horizontal = true,
                    offset = sideways,
                    threshold = with(density) { 72.dp.toPx() },
                    onSwipe = { direction ->
                        sideways.animateTo(direction * width, motion.exit(200))
                        ParkedSessions.discard(vm)
                        sideways.snapTo(0f)
                    },
                )
                .shadow(14.dp, MediaTokens.miniPlayer, ambientColor = Color.Black, spotColor = Color.Black)
                .clip(MediaTokens.miniPlayer)
                .background(card)
                .clickable(onClickLabel = "Resume", role = Role.Button) { resume() }
                .semantics {
                    customActions =
                        listOf(
                            CustomAccessibilityAction("Remove") {
                                ParkedSessions.discard(vm)
                                true
                            }
                        )
                }
                .testTag("parked-card")
        ) {
            Row(
                Modifier.fillMaxWidth().padding(start = 8.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Artwork(media, Modifier.size(40.dp).clip(MediaTokens.small), shape = MediaTokens.small)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        title,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.titleSmall,
                        color = ink,
                    )
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            media.creator,
                            Modifier.weight(1f, fill = false),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            style = MaterialTheme.typography.bodySmall,
                            color = muted,
                        )
                        if (count > 0) {
                            Spacer(Modifier.width(2.dp))
                            MediaIcon(Glyph.Queue, Modifier.size(12.dp), muted)
                            Text(count.toString(), style = MaterialTheme.typography.labelSmall, color = muted)
                        }
                    }
                }
                Box(
                    Modifier.size(48.dp)
                        .clip(CircleShape)
                        .clickable(role = Role.Button) { resume() }
                        .testTag("parked-resume")
                        .semantics { contentDescription = "Resume" },
                    contentAlignment = Alignment.Center,
                ) {
                    MediaIcon(Glyph.Play, Modifier.size(26.dp), ink, filled = true)
                }
            }
        }
    }
}
