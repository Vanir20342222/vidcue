package dev.ytui.android

import android.graphics.Bitmap
import android.net.Uri
import android.util.LruCache
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

internal fun json(vararg fields: Pair<String, Any?>) =
    JSONObject().apply { fields.forEach { (key, value) -> put(key, value ?: JSONObject.NULL) } }

internal fun JSONObject.copyJson() = JSONObject(toString())

internal fun JSONArray.objects() = (0 until length()).mapNotNull { optJSONObject(it) }

internal class RpcError(
    val code: String,
    message: String,
    val retryMs: Long = 0,
    val retryable: Boolean = false,
) : Exception(message) {
    fun retryDelay(attempt: Int): Long? =
        if (retryable && attempt in 0..2) maxOf(retryMs, 2000L shl attempt) else null
}

/** Blocking JNI never runs on Android's main thread; cancellation reaches Rust immediately. */
internal object RustRpc {
    private val ids = AtomicLong(10_000)
    private val workers = ThreadPoolExecutor(8, 8, 0L, TimeUnit.SECONDS, ArrayBlockingQueue(64))
    private val playbackWorkers =
        ThreadPoolExecutor(2, 2, 0L, TimeUnit.SECONDS, ArrayBlockingQueue(8))

    suspend fun call(request: JSONObject): Any? = suspendCancellableCoroutine { continuation ->
        val id = ids.incrementAndGet()
        val payload = request.copyJson().put("request_id", id).toString()
        val queuedAt = android.os.SystemClock.elapsedRealtime()
        val timing = request.optLong("startup_token")
        val pool =
            if (request.optString("op") == "resolve" && !request.optBoolean("speculative"))
                playbackWorkers
            else workers
        val future =
            try {
                pool.submit {
                    StartupTimings.stage(
                        timing,
                        "rpc_queue",
                        android.os.SystemClock.elapsedRealtime() - queuedAt,
                    )
                    try {
                        EngineStartup.current.await()
                        val reply = JSONObject(NativeBridge.request(payload))
                        if (!reply.optBoolean("ok"))
                            throw RpcError(
                                reply.optString("code"),
                                reply.optString("error", "Request failed"),
                                reply.optLong("retry_after_ms"),
                                reply.optBoolean("retryable"),
                            )
                        if (continuation.isActive)
                            continuation.resume(
                                reply.opt("data").takeUnless { it == JSONObject.NULL }
                            )
                    } catch (error: Exception) {
                        if (continuation.isActive) {
                            StartupTimings.ended(
                                timing,
                                "failed",
                                android.os.SystemClock.elapsedRealtime(),
                            )
                            continuation.resumeWithException(error)
                        }
                    }
                }
            } catch (busy: RejectedExecutionException) {
                continuation.resumeWithException(
                    RpcError("busy", "Too many requests. Please try again shortly.")
                )
                return@suspendCancellableCoroutine
            }
        continuation.invokeOnCancellation {
            StartupTimings.ended(timing, "cancelled", android.os.SystemClock.elapsedRealtime())
            if (EngineStartup.current.isReady()) NativeBridge.cancel(id)
            future.cancel(true)
            // Cancelled queued requests must not consume admission capacity while
            // older native calls finish; the latest tap still needs a slot.
            pool.purge()
        }
    }

    suspend fun objectCall(op: String, vararg fields: Pair<String, Any?>) =
        call(json("op" to op, *fields)) as? JSONObject ?: JSONObject()

    suspend fun arrayCall(op: String, vararg fields: Pair<String, Any?>) =
        call(json("op" to op, *fields)) as? JSONArray ?: JSONArray()
}

/** What plays after the current item: queue, then the active playback context. */
internal data class UpNextState(
    val context: List<MediaCard> = emptyList(),
    val contextId: String = "",
    /** Related videos for the current one, rather than the rest of a playlist. */
    val related: Boolean = false,
    /** False for recommendations shown while related autoplay is off. */
    val autoplay: Boolean = true,
    val more: Boolean = false,
    val loading: Boolean = false,
)

/** Treated as immutable: media JSON is copied (`copyJson`) before any change. */
@androidx.compose.runtime.Immutable
internal data class MediaCard(val value: JSONObject) {
    val estimatedBytes: Int by lazy { MediaSizeEstimates.bytes(value) }
    /** Artwork-only metadata, including a public cover URL when YouTube omitted one. */
    val artwork: JSONObject by lazy {
        val fallback =
            youtubeArtworkFallback(
                url,
                kind,
                value.optString("thumbnail"),
                (value.optJSONArray("thumbnails")?.length() ?: 0) > 0,
            )
        // Copy only the artwork request. Queue/history/playback metadata stays untouched.
        if (fallback == null) value else value.copyJson().put("thumbnail", fallback)
    }

    /** Thumbnail identity, computed once instead of re-serialising arrays per frame. */
    val artworkSource: String by lazy {
        "${artwork.optString("thumbnail")}:${artwork.optJSONArray("thumbnails")}"
    }

    val title: String
        get() = value.optString("title")

    val creator: String
        get() = value.optString("creator")

    /** Creator picture URL advertised by the provider; blank when the response had none. */
    val channelThumbnail: String
        get() = value.optString("channel_thumbnail")

    val url: String
        get() = value.optString("url")

    val kind: String
        get() = value.optString("kind", "video")

    val key: String
        get() = url.ifBlank { "$kind:${value.optString("id")}:$title" }

    val collection: Boolean
        get() = kind in setOf("playlist", "album", "artist", "channel")

    /** Channel that published this item (`UC…`), or blank when the provider did not link one. */
    val channelId: String
        get() = value.optString("channel_id").takeIf(::isChannelId).orEmpty()

    val audio: Boolean
        get() = kind == "song" || kind == "station"

    val live: Boolean
        get() = value.optBoolean("live")

    val musicSource: Boolean
        get() = Uri.parse(url).host.equals("music.youtube.com", ignoreCase = true)

    val collectionId: String
        get() {
            val id =
                value.optString("browse_id").takeUnless { it.isBlank() || it == "null" }
                    ?: value.optString("id")
            return if (kind == "playlist" && id.isNotBlank() && !id.startsWith("VL")) "VL$id"
            else id
        }
}

/** A YouTube channel browse ID: `UC` and 22 URL-safe characters, as the Rust provider checks. */
internal fun isChannelId(id: String): Boolean =
    id.length == 24 &&
        id.startsWith("UC") &&
        id.all { (it.code < 128 && it.isLetterOrDigit()) || it == '_' || it == '-' }

internal data class FeedState(
    val request: Any = "Home",
    val title: String = "For you",
    val cards: List<MediaCard> = emptyList(),
    val categories: List<JSONObject> = emptyList(),
    val continuation: String? = null,
    val loading: Boolean = false,
    val error: String? = null,
    val errorCode: String = "",
    val notice: String? = null,
    val generation: Long = 0,
    // Generations also advance on invalidation; they do not prove a load was started.
    val needsLoad: Boolean = true,
    val scrollIndex: Int = 0,
    val failedRequest: Any? = null,
    val failedAppend: Boolean = false,
    val instantContent: Boolean = false,
    /** Client override for this page (a Music collection opened outside the Music tab). */
    val music: Boolean? = null,
)

@androidx.compose.runtime.Immutable
internal data class PreparingVideo(val token: Long, val media: MediaCard, val restoreOpen: Boolean)

@androidx.compose.runtime.Immutable
internal data class PlayerState(
    val value: JSONObject = JSONObject(),
    val preparing: PreparingVideo? = null,
) {
    val title: String
        get() = value.optString("title")

    val media: JSONObject?
        get() = value.optJSONObject("media")

    val playing: Boolean
        get() = value.optBoolean("playing")

    val position: Float
        get() =
            value.optDouble("position", 0.0).toFloat().takeIf { it.isFinite() }?.coerceAtLeast(0f)
                ?: 0f

    val duration: Float
        get() =
            value.optDouble("duration", 0.0).toFloat().takeIf { it.isFinite() }?.coerceAtLeast(0f)
                ?: 0f

    val video: Boolean
        get() = preparing != null || value.optBoolean("video")

    val preview: Boolean
        get() = value.optBoolean("preview")
}

internal object ArtworkCache {
    private val memory =
        object : LruCache<String, Bitmap>(24 * 1024 * 1024) {
            override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
        }
    private val loader =
        ArtworkLoader<String, Bitmap>(
            CoroutineScope(SupervisorJob() + Dispatchers.IO),
            memory::get,
            { key, bitmap -> memory.put(key, bitmap) },
        )

    private val decodeSizes = intArrayOf(96, 160, 240, 320, 480, 640, 768)

    /**
     * Opt-in sizes above the feed cap, for full-width artwork such as the Movies hero. Feed
     * covers stay at 768 so a wide tablet grid does not double its bitmap memory.
     */
    private val largeDecodeSizes = intArrayOf(1024, 1280)
    private val allDecodeSizes = decodeSizes + largeDecodeSizes

    /**
     * Rounds a displayed size up to a shared decode size. Grid columns differ by a pixel of
     * rounding; exact widths fetched, decoded and cached the same cover once per column width.
     */
    fun decodeSize(pixels: Int, large: Boolean = false): Int {
        val sizes = if (large) allDecodeSizes else decodeSizes
        return sizes.firstOrNull { it >= pixels } ?: sizes.last()
    }

    fun hasArtwork(media: MediaCard): Boolean =
        media.artwork.optString("thumbnail").let { it.isNotBlank() && it != "null" } ||
            (media.artwork.optJSONArray("thumbnails")?.length() ?: 0) > 0

    /** Non-suspending memory lookup for the first frame; never decodes or fetches. */
    fun cached(media: MediaCard, pixels: Int, large: Boolean = false): Bitmap? {
        val size = decodeSize(pixels, large)
        // Reuse larger art from a player/detail view instead of flashing a placeholder.
        for (candidate in allDecodeSizes) {
            if (candidate < size) continue
            memory.get("${media.key}:${media.artworkSource}:$candidate")?.let {
                return it
            }
        }
        return null
    }

    /** The latest cover decoded for each item, at any size or source. */
    private val recentByItem =
        object : LruCache<String, Bitmap>(8 * 1024 * 1024) {
            override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
        }

    fun trimMemory() {
        // Do not recycle: visible Compose images can still reference these bitmaps.
        memory.evictAll()
        recentByItem.evictAll()
    }

    /**
     * Something to paint for [media] while its exact size or source loads: the last cover decoded
     * for the same item. Never decodes or fetches.
     */
    fun recent(media: MediaCard): Bitmap? = recentByItem.get(media.key)

    suspend fun load(media: MediaCard, pixels: Int, large: Boolean = false): Bitmap? {
        if (!hasArtwork(media)) return null
        val size = decodeSize(pixels, large)
        val key = "${media.key}:${media.artworkSource}:$size"
        cached(media, size, large)?.let {
            return it
        }
        return loader.load(key) fetch@{
            // YouTube's standard image exists for every video; a listed cover (for example a
            // max-resolution one) may not. Fall back to it rather than leaving the cover empty.
            val standard =
                youtubeArtworkFallback(media.url, if (media.kind == "song") "song" else "video")
                    ?.takeIf { it != media.artwork.optString("thumbnail") }
            val data =
                NativeBridge.thumbnail(media.artwork.toString(), size)
                    ?: standard?.let {
                        NativeBridge.thumbnail(
                            media.artwork.copyJson().put("thumbnail", it).put("thumbnails", JSONArray()).toString(),
                            size,
                        )
                    }
                    ?: return@fetch null
            if (
                data.size < 3 ||
                    data[0] !in 1..allDecodeSizes.last() ||
                    data[1] !in 1..allDecodeSizes.last() ||
                    data.size != data[0] * data[1] + 2
            )
                return@fetch null
            Bitmap.createBitmap(data, 2, data[0], data[0], data[1], Bitmap.Config.ARGB_8888).also {
                it.prepareToDraw()
                recentByItem.put(media.key, it)
            }
        }
    }
}

internal class YtuiViewModel(
    private val browsePage: suspend (Int, Any, Int) -> JSONObject = { index, request, offset ->
        RustRpc.objectCall("browse", "tab" to index, "request" to request, "offset" to offset)
    },
    /** [browsePage] with an explicit client: true opens a page through YouTube Music. */
    private val browseWithClient: suspend (Int, Any, Int, Boolean) -> JSONObject = { index, request, offset, music ->
        RustRpc.objectCall(
            "browse", "tab" to index, "request" to request, "offset" to offset, "music" to music,
        )
    },
    /** Probes ambiguous library playlists once (Rust caches verdicts); returns the Music ids. */
    private val resolvePlaylistCatalogs: suspend (List<String>) -> Set<String> = { ids ->
        RustRpc.objectCall("playlist_catalogs", "ids" to JSONArray(ids)).optJSONArray("music")?.let { music ->
            (0 until music.length()).map { music.optString(it) }.toSet()
        }.orEmpty()
    },
    clock: () -> Long = android.os.SystemClock::elapsedRealtime,
    private val pageDispatcher: CoroutineDispatcher = Dispatchers.Default,
    private val readHistory: suspend () -> List<MediaCard> = {
        RustRpc.arrayCall("history_list").objects().map(::MediaCard)
    },
    private val readThemes: suspend () -> List<String> = {
        RustRpc.arrayCall("themes").let { values ->
            (0 until values.length()).map { values.getString(it) }
        }
    },
) : ViewModel() {
    val tab = MutableStateFlow(1)
    // Tab 4 (Movies) has its own page and never loads a feed; its slot keeps tab-indexed state
    // (back history, search, scroll) in bounds.
    val feeds = Array(5) { MutableStateFlow(FeedState()) }
    private val history = Array(5) { PageHistory<FeedState>(12, 2 * 1024 * 1024) { page ->
        page.cards.sumOf { it.estimatedBytes.toLong() }
    } }
    private val feedJobs = arrayOfNulls<Job>(5)

    private data class FeedKey(val tab: Int, val request: String, val network: Long)

    private data class PreparedFeedPage(
        val title: String?,
        val cards: List<MediaCard>,
        val categories: List<JSONObject>,
        val continuation: String?,
        val notice: String?,
        val estimatedBytes: Int,
        /** Library playlists whose catalog the engine has not judged yet. */
        val pendingCatalogs: List<String> = emptyList(),
    )

    private suspend fun prepareFeedPage(
        index: Int,
        request: Any,
        offset: Int,
        cacheable: Boolean,
        music: Boolean? = null,
    ): PreparedFeedPage {
        val raw = if (music != null) browseWithClient(index, request, offset, music) else browsePage(index, request, offset)
        return withContext(pageDispatcher) {
            val items = raw.optJSONArray("items")?.objects().orEmpty()
            // Size each card here, off the main thread, so later queue/history accounting
            // finds the estimate cached instead of serializing the card again.
            items.forEach { MediaSizeEstimates.bytes(it) }
            val cards = items.map(::MediaCard)
            PreparedFeedPage(
                title = if (raw.has("title")) raw.optString("title") else null,
                cards = cards.distinctBy { it.key },
                categories = raw.optJSONArray("categories")?.objects().orEmpty(),
                continuation = raw.optString("continuation").takeUnless { it.isBlank() || it == "null" },
                notice = raw.optString("notice").takeUnless { it.isBlank() || it == "null" },
                estimatedBytes = if (cacheable) raw.toString().length * 2 else 0,
                pendingCatalogs =
                    raw.optJSONArray("catalog_pending")?.let { ids -> (0 until ids.length()).map { ids.optString(it) } }
                        .orEmpty(),
            )
        }
    }

    private val feedPages =
        FeedPageCache<FeedKey, PreparedFeedPage>(
            viewModelScope,
            clock,
            PreparedFeedPage::estimatedBytes,
            maxEntries = 64,
            maxBytes = 8 * 1024 * 1024,
            retainMs = 30 * 60_000L,
            sizingDispatcher = pageDispatcher,
        )
    private var categoryJob: Job? = null
    private val categoryPreloader = FeedPagePreloader(feedPages)
    private var playbackJob: Job? = null
    private var latestPlaybackIntent = -1L
    private var lastVideoPreparation: PreparingVideo? = null
    /** An audio play still resolving; the mini player and its row show a spinner (see [AudioTapPending]). */
    val pendingAudio = MutableStateFlow<PendingAudio?>(null)
    private var seekTarget: Pair<String, Float>? = null
    private var seekDeadline = 0L
    private var accountEpoch = 0L
    private val settingsLock = Mutex()
    private val snapshotLock = Mutex()
    private var lastPlayer = ""
    private var lastInformation = ""
    private var lastInformationCards = emptyList<List<MediaCard>>()
    private var lastDownloads = ""
    val mobile = MutableStateFlow(JSONObject())
    val config = MutableStateFlow(JSONObject())
    val palette = MutableStateFlow(JSONObject())
    val themes = MutableStateFlow<List<String>>(emptyList())
    /** Built-in palettes by theme name, loaded on demand for theme previews. */
    val palettes = MutableStateFlow(JSONObject())

    fun loadPalettes() = task {
        if (palettes.value.length() == 0) palettes.value = RustRpc.objectCall("palettes")
    }
    val account = MutableStateFlow(JSONObject())
    val player = MutableStateFlow(PlayerState())
    /** Account sync, friends, Jam and the other server features (docs/backend/PROTOCOL.md §9). */
    val sync = SyncController(this, viewModelScope)
    val downloads = MutableStateFlow<List<JSONObject>>(emptyList())
    val offlinePlaylists = MutableStateFlow<List<JSONObject>>(emptyList())
    val queue = MutableStateFlow<List<MediaCard>>(emptyList())
    val upNext = MutableStateFlow(UpNextState())
    private var upNextJob: Job? = null

    /**
     * Watch-page extras for the playing video (date, likes, subscribers), keyed by its URL. The
     * fast playback path does not return them; one `next` request after the video starts does.
     */
    val watchDetails = MutableStateFlow<Pair<String, JSONObject>?>(null)
    private var watchDetailsJob: Job? = null

    fun loadWatchDetails(media: JSONObject?) {
        val url = media?.optString("url").orEmpty()
        if (url.isBlank() || watchDetails.value?.first == url) return
        watchDetailsJob?.cancel()
        watchDetails.value = null
        if (MediaBridge.offlineUi || player.value.value.optBoolean("offline")) return
        watchDetailsJob =
            viewModelScope.launch {
                val found =
                    runCatching { RustRpc.objectCall("watch_details", "media" to media) }.getOrNull()
                        ?: return@launch
                watchDetails.value = url to found
                withWatchDetails(player.value.media?.takeIf { it.optString("url") == url }, found)
                    ?.let(::updateCardInformation)
            }
    }
    /** Comments for the playing video; see [CommentsState]. Nothing loads until asked. */
    val comments = MutableStateFlow(CommentsState())
    private var commentsJob: Job? = null

    /** Drops another video's comments so they neither show nor stay in memory. */
    fun clearComments(url: String?) {
        if (comments.value.url == url.orEmpty()) return
        commentsJob?.cancel()
        comments.value = CommentsState()
    }

    /**
     * The first comments page for [media], once per video; [retry] repeats a failed load. The
     * watch details' token (when they have arrived) saves fetching the watch response again.
     */
    fun loadComments(media: JSONObject?, retry: Boolean = false) {
        val url = media?.optString("url").orEmpty()
        if (url.isBlank()) return
        val current = comments.value
        if (current.url == url && (!retry || current.error == null || current.items.isNotEmpty())) return
        commentsJob?.cancel()
        if (MediaBridge.offlineUi || player.value.value.optBoolean("offline")) {
            comments.value = CommentsState(url, error = "Comments need a connection")
            return
        }
        val details = watchDetails.value?.takeIf { it.first == url }?.second
        val notice = details?.optString("comments_notice").orEmpty()
        if (notice.isNotBlank()) {
            comments.value = CommentsState(url, notice = notice)
            return
        }
        comments.value = CommentsState(url, loading = true)
        val token = details?.optString("comments_token")?.ifBlank { null }
        commentsJob =
            viewModelScope.launch {
                val next =
                    try {
                        val page =
                            RustRpc.objectCall("comments", "media" to media, "continuation" to token)
                        CommentPages.first(url, page)
                    } catch (cancelled: kotlinx.coroutines.CancellationException) {
                        throw cancelled
                    } catch (error: Exception) {
                        CommentsState(url, error = error.message ?: "Comments could not load")
                    }
                if (comments.value.url == url) comments.value = next
            }
    }

    /** The next comments page, when there is one and nothing is loading; also retries a failed page. */
    fun moreComments() {
        val state = comments.value
        val token = state.continuation ?: return
        if (state.loading || commentsJob?.isActive == true) return
        if (MediaBridge.offlineUi) return
        comments.value = state.copy(loading = true, error = null)
        commentsJob =
            viewModelScope.launch {
                val next =
                    try {
                        CommentPages.append(state, RustRpc.objectCall("comments", "continuation" to token))
                    } catch (cancelled: kotlinx.coroutines.CancellationException) {
                        throw cancelled
                    } catch (error: Exception) {
                        state.copy(loading = false, error = error.message ?: "More comments could not load")
                    }
                if (comments.value.url == state.url) comments.value = next
            }
    }

    private fun updateCardInformation(media: JSONObject) {
        val raw = media.toString()
        if (raw == lastInformation && feeds.indices.all {
                feeds[it].value.cards === lastInformationCards.getOrNull(it)
            }) return
        lastInformation = raw
        for (feed in feeds) {
            val before = feed.value
            var changed = false
            val cards = before.cards.map { card ->
                val enriched = withMediaInformation(card.value, media)
                if (enriched === card.value) card else {
                    changed = true
                    MediaCard(enriched)
                }
            }
            if (changed) feed.value = before.copy(cards = cards)
        }
        lastInformationCards = feeds.map { it.value.cards }
    }

    private var shownRelated: Pair<String, List<MediaCard>>? = null
    val recent = MutableStateFlow<List<MediaCard>>(emptyList())
    val status = MutableStateFlow("Ready")
    val actionError = MutableStateFlow<String?>(null)
    /** Completed actions as (sequence, kind) so the UI can confirm them without text. */
    val confirmed = MutableStateFlow(0L to "")

    fun confirm(kind: String) {
        confirmed.update { (it.first + 1) to kind }
    }
    val ready = MutableStateFlow(false)
    val playerOpen = MutableStateFlow(false)
    val sharedQuery = MutableStateFlow("")
    private var initialized = false

    /** Set while the root UI is STARTED and its own loop drains the snapshot. */
    @Volatile var uiStarted = false

    /**
     * While the UI is stopped, sync events (handoff, remote, Jam, inbox) and the player hooks
     * (Jam end-of-item, presence) still need the snapshot: the socket stays open in the
     * background exactly while audio plays or a Jam runs. Runs only when there is work.
     */
    private fun backgroundPump() {
        viewModelScope.launch {
            while (isActive) {
                delay(1_000)
                if (uiStarted) continue
                val work =
                    MediaBridge.events.isNotEmpty() || player.value.playing || sync.jam.room.value != null
                if (work) runCatching { snapshot() }
            }
        }
    }

    fun initialize(dark: Boolean) {
        if (initialized) return
        initialized = true
        backgroundPump()
        viewModelScope.launch {
            runCatching {
                    withContext(Dispatchers.IO) { EngineStartup.current.await() }
                    mobile.value = withContext(Dispatchers.IO) { MobileSettings.snapshot() }
                    config.value = RustRpc.objectCall("settings")
                    palette.value = RustRpc.objectCall("theme", "dark" to dark)
                    account.value = RustRpc.objectCall("account")
                    refreshWatchHistory()
                    account.value
                        .optString("notice")
                        .takeUnless { it.isBlank() || it == "null" }
                        ?.let { status.value = it }
                }
                .onFailure { status.value = EngineStartup.current.error() ?: it.message ?: "Could not load settings" }
            EngineStartup.current.claimNotice()?.let { actionError.value = it }
            ready.value = true
            loadFeedIfNeeded(tab.value)
            // Only the active palette is needed to draw the feed. A theme-picker catalog
            // request must not delay first content or prevent account/history initialization.
            task { themes.value = readThemes() }
        }
    }

    fun systemTheme(dark: Boolean) {
        task {
            settingsLock.withLock {
                if (config.value.optString("theme", "system") == "system")
                    palette.value = RustRpc.objectCall("theme", "dark" to dark)
            }
        }
    }

    suspend fun snapshot() =
        withContext(Dispatchers.Main.immediate) {
            snapshotLock.withLock {
                // Parse and fingerprint off the main thread: the service publishes five times a
                // second, and serialising its JSON on the UI thread costs scroll frames.
                val (value, playerRaw) =
                    withContext(Dispatchers.Default) {
                        val parsed = JSONObject(MediaBridge.snapshot())
                        parsed to parsed.optJSONObject("player")?.toString()
                    }
                value.optJSONObject("player")?.let {
                    val pending = seekTarget
                    if (pending != null) {
                        val same = pending.first == it.optJSONObject("media")?.optString("url")
                        if (
                            !same ||
                                kotlin.math.abs(it.optDouble("position") - pending.second) < 1.25 ||
                                android.os.SystemClock.elapsedRealtime() >= seekDeadline
                        )
                            seekTarget = null
                        else it.put("position", pending.second)
                    }
                    val preparing = player.value.preparing
                    val accepted =
                        preparing != null &&
                            it.optBoolean("video") &&
                            it.optJSONObject("media")?.optString("url") == preparing.media.url &&
                            it.optLong("startup_token") == preparing.token
                    // Deduplicate native snapshots without dropping a pending intent;
                    // acceptance and video mode still change in one state emission.
                    val raw = if (pending != null) it.toString() else playerRaw ?: it.toString()
                    if (raw != lastPlayer || accepted) {
                        lastPlayer = raw
                        player.value = PlayerState(it, preparing.takeUnless { accepted })
                    }
                    sync.onPlayer(player.value)
                    // A refreshed feed can need the same details even while playback is paused.
                    player.value.media?.let { media ->
                        val details = watchDetails.value?.takeIf { found ->
                            found.first == media.optString("url")
                        }?.second
                        updateCardInformation(withWatchDetails(media, details) ?: media)
                    }
                }
                value.optJSONArray("downloads")?.let {
                    val raw = it.toString()
                    if (raw != lastDownloads) {
                        lastDownloads = raw
                        downloads.value = it.objects()
                    }
                }
                value.optJSONArray("events")?.objects()?.forEach { event ->
                    if (sync.onEvent(event)) return@forEach
                    val text = event.optString("text")
                    when (event.optString("kind")) {
                        "storage_updated" -> {
                            mobile.value = withContext(Dispatchers.IO) { MobileSettings.snapshot() }
                            OfflineStore.dirty = true
                        }
                        "playback_start_failed" -> {
                            val preparing =
                                lastVideoPreparation?.takeIf {
                                    it.token == latestPlaybackIntent &&
                                        it.token.toString() == event.optString("request_token")
                                }
                            if (preparing != null) {
                                player.update { current ->
                                    if (current.preparing?.token == preparing.token)
                                        current.copy(preparing = null)
                                    else current
                                }
                                if (playerOpen.value) playerOpen.value = preparing.restoreOpen
                                status.value = text
                                actionError.value = text
                                lastVideoPreparation = null
                            } else if (
                                latestPlaybackIntent >= 0 &&
                                    latestPlaybackIntent.toString() ==
                                        event.optString("request_token")
                            ) {
                                // Audio and previews have no preparing-video panel,
                                // but their current start failures must remain visible.
                                pendingAudio.update {
                                    AudioTapPending.cleared(it, latestPlaybackIntent)
                                }
                                status.value = text
                                actionError.value = text
                            }
                        }
                        "show_player" -> playerOpen.value = true
                        "shared" -> sharedQuery.value = text
                        "offline_playlists_changed" -> loadOfflinePlaylists()
                        "error" -> {
                            status.value = text
                            actionError.value = text
                        }
                        "theme_file" ->
                            task {
                                settingsLock.withLock {
                                    palette.value =
                                        RustRpc.objectCall("import_theme", "text" to text)
                                    config.value = RustRpc.objectCall("settings")
                                    status.value = "Palette applied"
                                    confirm("palette")
                                }
                            }
                        "cookie_file" -> {
                            val intent = event.optLong("account_intent", -1)
                            if (intent == NativeBridge.accountIntent())
                                acceptAccount("import_cookie_file", intent, "text" to text)
                        }
                        "cookies" -> changeAccount("import_cookies", "header" to text)
                        "account_updated" -> refreshAccount()
                        "history_updated" -> {
                            loadHistory()
                            loadUpNext()
                        }
                        "up_next_changed" -> loadUpNext()
                        "history_cleared" -> loadHistory()
                        "lyrics_file" ->
                            if (event.optString("request_token") == lyricToken)
                                importedLyrics.value = text
                    }
                }
            }
        }

    fun chooseTab(index: Int) {
        if (index !in feeds.indices) return
        categoryJob?.cancel()
        tab.value = index
        loadFeedIfNeeded(index)
    }

    private fun loadFeedIfNeeded(index: Int) {
        // Wait for account/settings initialization, then load the tab currently on screen.
        if (index !in 1..3 || !ready.value || MediaBridge.offlineUi) return
        if (feeds[index].value.needsLoad)
            navigate(index, if (index == 3) "Cliamp" else "Home", remember = false)
        else if (index in 1..2 && !feeds[index].value.loading) preloadCategories(index)
    }

    fun rememberScroll(index: Int, position: Int) {
        feeds[index].value = feeds[index].value.copy(scrollIndex = position)
    }

    fun navigate(
        index: Int = tab.value,
        request: Any,
        append: Boolean = false,
        remember: Boolean = true,
        retry: Int = 0,
        autoPlay: Boolean = false,
        music: Boolean? = null,
    ) {
        // Tab 0 (Library) loads the account's own feeds: playlists, liked, watch later, saved.
        if (index !in 0..3) return
        val previous = feeds[index].value
        // More of a page keeps the client it was opened with.
        val client = if (append) previous.music else music
        if (append && (previous.loading || previous.continuation == null)) return
        feedJobs[index]?.cancel()
        categoryJob?.cancel()
        val epoch = accountEpoch
        val network = NetworkSettings.revision.get()
        val categoryNavigation =
            (request as? JSONObject)?.let { it.has("Category") || it.has("MusicSearch") } == true
        val cacheable =
            index in 1..2 &&
                !append &&
                request != "Favorites" &&
                (request as? JSONObject)?.has("SavedMedia") != true
        val cacheKey = FeedKey(index, request.toString() + if (client == true) "#music" else "", network)
        // Refresh is explicit (pull-to-refresh / menu / retry). Re-tapping a chip
        // should keep its prepared content instead of invalidating it.
        if (
            cacheable &&
                !remember &&
                retry == 0 &&
                previous.generation > 0 &&
                !previous.loading &&
                previous.request.toString() == request.toString()
        )
            feedPages.invalidate(cacheKey)
        if (
            !append &&
                remember &&
                previous.generation > 0 &&
                previous.request.toString() != request.toString()
        ) {
            history[index].addLast(previous.copy(loading = false))
        }
        val generation = previous.generation + 1
        val cached = if (cacheable) feedPages.peek(cacheKey, allowStale = true) else null
        val fresh = cached != null && feedPages.peek(cacheKey) != null
        var loading =
            if (append) previous.copy(loading = true, error = null, generation = generation)
            else
                FeedState(
                    request = request,
                    // A refresh of the same page keeps its chip strip while it reloads; clearing
                    // it made Music's categories blink out for a second.
                    categories =
                        if (categoryNavigation || previous.request.toString() == request.toString())
                            previous.categories
                        else emptyList(),
                    loading = true,
                    generation = generation,
                    needsLoad = false,
                    instantContent = categoryNavigation || cached != null,
                    music = client,
                )
        // Publish prepared cards in the tap itself, before launching any coroutine.
        // Stale cards stay visible while the same key refreshes in the background.
        if (cached != null) loading = pageState(cached, loading, previous, categoryNavigation)
        if (fresh) {
            feeds[index].value = loading
            if (autoPlay && tab.value == index)
                loading.cards.firstOrNull { !it.collection && !it.live }?.let { play(it) }
            if (index == tab.value) preloadCategories(index)
            return
        }
        feeds[index].value = loading
        feedJobs[index] =
            viewModelScope.launch {
                try {
                    val fetch: suspend () -> PreparedFeedPage = {
                        prepareFeedPage(index, request, if (append) previous.cards.size else 0, cacheable, client)
                    }
                    val page = if (cacheable) feedPages.load(cacheKey, fetch) else fetch()
                    if (feeds[index].value.generation != generation) return@launch
                    if (epoch != accountEpoch) return@launch
                    if (network != NetworkSettings.revision.get()) {
                        navigate(index, request, append, remember = false, music = client)
                        return@launch
                    }
                    feeds[index].value =
                        pageState(page, loading, previous, categoryNavigation, append)
                            .copy(scrollIndex = feeds[index].value.scrollIndex)
                    if (page.pendingCatalogs.isNotEmpty()) judgePlaylists(index, generation, page.pendingCatalogs)
                    if (autoPlay && tab.value == index)
                        feeds[index].value.cards.firstOrNull { !it.collection && !it.live }?.let { play(it) }
                    if (!append && index == tab.value) preloadCategories(index)
                } catch (cancelled: CancellationException) {
                    // A speculative fetch can be cancelled by a settings change while
                    // this screen is still waiting for it. Retry as a foreground request.
                    if (
                        currentCoroutineContext().isActive &&
                            feeds[index].value.generation == generation &&
                            epoch == accountEpoch &&
                            network == NetworkSettings.revision.get()
                    ) {
                        navigate(
                            index,
                            request,
                            append,
                            remember = false,
                            retry = retry,
                            autoPlay = autoPlay,
                            music = client,
                        )
                    }
                    throw cancelled
                } catch (error: Exception) {
                    if (feeds[index].value.generation != generation) return@launch
                    feeds[index].value =
                        loading.copy(
                            loading = false,
                            error = error.message,
                            errorCode = (error as? RpcError)?.code ?: "",
                            failedRequest = request,
                            failedAppend = append,
                            scrollIndex = feeds[index].value.scrollIndex,
                        )
                    val retryDelay = (error as? RpcError)?.retryDelay(retry)
                    if (retryDelay != null) {
                        delay(retryDelay)
                        if (feeds[index].value.generation == generation)
                            navigate(
                                index,
                                request,
                                append,
                                remember = false,
                                retry = retry + 1,
                                autoPlay = autoPlay,
                                music = client,
                            )
                    }
                }
            }
    }

    /**
     * Asks the engine which of [ids] are YouTube Music playlists (probed once each, then
     * cached) and moves those cards to Music while the same page is still shown. A failed
     * probe leaves them as video playlists.
     */
    private fun judgePlaylists(index: Int, generation: Long, ids: List<String>) {
        viewModelScope.launch {
            val music = runCatching { resolvePlaylistCatalogs(ids) }.getOrDefault(emptySet())
            val feed = feeds[index].value
            if (music.isEmpty() || feed.generation != generation) return@launch
            feeds[index].value = feed.copy(cards = PlaylistCatalogs.withMusicVerdicts(feed.cards, music))
        }
    }

    private fun pageState(
        page: PreparedFeedPage,
        state: FeedState,
        previous: FeedState,
        categoryNavigation: Boolean,
        append: Boolean = false,
    ): FeedState {
        val cards =
            if (append) (previous.cards + page.cards).distinctBy { it.key } else page.cards
        return WatchedRecommendations.filter(
            state.copy(
                request = if (append) previous.request else state.request,
                title = page.title ?: previous.title,
                cards = cards.takeLast(2000),
                categories =
                    if (append) previous.categories
                    else
                        page.categories.ifEmpty {
                            if (categoryNavigation) previous.categories else emptyList()
                        },
                continuation = page.continuation,
                notice = page.notice,
                loading = false,
            ),
            recent.value,
        )
    }

    /** Prepare the category strip with two bounded fetches; taps join the same work. */
    private fun preloadCategories(index: Int) {
        categoryJob?.cancel()
        if (index !in 1..2 || !categoryPreloadAllowed()) return
        val feed = feeds[index].value
        val requests = feed.categories.mapNotNull { it.opt("request") }
        val selected = requests.indexOfFirst { it.toString() == feed.request.toString() }
        val nearby =
            requests.indices
                .sortedBy { kotlin.math.abs(it - selected.coerceAtLeast(0)) }
                .map { requests[it] }
                .filter { it.toString() != feed.request.toString() }
                .take(24)
        val targets =
            buildList<Pair<Int, Any>> {
                    nearby.take(1).forEach { add(index to it) }
                    if (feed.request != "Home") add(index to "Home")
                    if (account.value.optBoolean("connected")) {
                        add(index to "Playlists")
                        add(index to "Liked")
                        if (index == 1) {
                            add(index to "Subscriptions")
                            add(index to "WatchLater")
                        }
                    }
                    nearby.drop(1).forEach { add(index to it) }
                    add((if (index == 1) 2 else 1) to "Home")
                }
                .distinctBy { "${it.first}:${it.second}" }
                .take(30)
        val epoch = accountEpoch
        val network = NetworkSettings.revision.get()
        categoryJob =
            viewModelScope.launch {
                categoryPreloader.prepare(
                    targets,
                    keyOf = { (target, request) -> FeedKey(target, request.toString(), network) },
                    allowed = {
                        categoryPreloadAllowed() &&
                            epoch == accountEpoch &&
                            network == NetworkSettings.revision.get()
                    },
                    fetch = { (target, request) -> prepareFeedPage(target, request, 0, cacheable = true) },
                )
            }
    }

    private fun categoryPreloadAllowed(): Boolean {
        if (
            MediaBridge.offlineUi ||
                !mobile.value.optBoolean("preload_next", true) ||
                playbackJob?.isActive == true ||
                playerOpen.value
        )
            return false
        val connectivity =
            MediaBridge.context.getSystemService(android.content.Context.CONNECTIVITY_SERVICE)
                as? android.net.ConnectivityManager ?: return false
        return mobile.value.optBoolean("preload_mobile", false) ||
            !connectivity.isActiveNetworkMetered
    }

    fun more() {
        feeds[tab.value].value.continuation?.let {
            navigate(request = json("Continue" to it), append = true)
        }
    }

    fun retryFeed() {
        val feed = feeds[tab.value].value
        navigate(
            request = feed.failedRequest ?: feed.request,
            append = feed.failedAppend,
            remember = false,
            music = feed.music,
        )
    }

    /** Whether the current page of [index] was opened from another page (Back returns there). */
    fun canGoBack(index: Int): Boolean = history.getOrNull(index)?.isNotEmpty() == true

    /**
     * The card a collection page was opened from, so its header can show the cover, owner and
     * kind before (and regardless of) what the provider page returns.
     */
    private val openedCollections = HashMap<String, MediaCard>()

    fun collectionCard(id: String): MediaCard? = openedCollections[id]

    fun back(): Boolean {
        if (history[tab.value].isEmpty()) return false
        val index = tab.value
        feedJobs[index]?.cancel()
        categoryJob?.cancel()
        feeds[index].value =
            WatchedRecommendations.filter(
                history[index].removeLast()
                    .copy(generation = feeds[index].value.generation + 1, loading = false),
                recent.value,
            )
        if (index in 1..2) preloadCategories(index)
        return true
    }

    fun search(raw: String) {
        val query = raw.trim()
        if (query.isBlank()) return
        val link =
            if (query.startsWith("https://", true) || query.startsWith("http://", true)) query
            else SharedLinks.mediaLink(query)
        if (link != null) {
            runCatching { linked(link) }
                .onSuccess { play(it) }
                .onFailure {
                    status.value = "That link isn't a video or playlist."
                    actionError.value = status.value
                }
        } else navigate(request = json((if (tab.value == 3) "RadioSearch" else "Search") to query))
    }

    /** The media kind comes from the URL; the tab only decides for non-YouTube links (AR-07). */
    fun linked(raw: String): MediaCard {
        val link = SharedLinks.classify(raw, radioTab = tab.value == 3)
        return MediaCard(
            json(
                "url" to link.url,
                "title" to link.url,
                "id" to link.id,
                "kind" to link.kind,
                "live" to link.live,
            )
        )
    }

    fun tracks(media: MediaCard) {
        media.value
            .optString("tracks_url")
            .takeUnless { it.isBlank() || it == "null" }
            ?.let { navigate(request = json("CliampTracks" to it)) }
    }

    private fun context(media: MediaCard, forceRelated: Boolean = false): JSONObject? =
        PlaybackContexts.create(
            media,
            feeds[tab.value].value,
            tab.value,
            mobile.value.optBoolean("autoplay_related", true),
            forceRelated,
        )

    /** Plays a home shelf from its first playable entry, continuing in shelf order. */
    fun playAll(cards: List<MediaCard>) {
        val (first, shelf) =
            PlaybackContexts.shelf(cards)
                ?: run {
                    actionError.value = "Nothing in this section can be played in order"
                    return
                }
        play(first, playContext = shelf)
    }

    /**
     * Show every upload of a channel: its Videos tab on YouTube, or the artist page on Music.
     * The player shrinks to the mini-player so playback continues, and Back returns to the
     * previous feed.
     */
    fun openChannel(channelId: String, music: Boolean = tab.value == 2) {
        // An `@handle` is a YouTube channel; the engine looks up its ID.
        if (!isChannelId(channelId) && (music || !DescriptionLinks.isHandle(channelId))) return
        val index = if (music) 2 else 1
        playerOpen.value = false
        if (tab.value != index) {
            categoryJob?.cancel()
            tab.value = index
        }
        navigate(index, request = json("Collection" to channelId))
    }

    /**
     * A YouTube video search (a description `#hashtag`), shown on the Videos tab. The player
     * shrinks to the mini-player, and Back returns to the previous feed.
     */
    fun searchVideos(query: String) {
        if (query.isBlank()) return
        playerOpen.value = false
        if (tab.value != 1) {
            categoryJob?.cancel()
            tab.value = 1
        }
        navigate(1, request = json("Search" to query))
    }

    fun playCollection(media: MediaCard) {
        if (media.collection)
            navigate(request = json("Collection" to media.collectionId), autoPlay = true)
    }

    /** Prepare at most one settled row, off the touch path and without history/queue effects. */
    suspend fun prepareVisible(cards: List<MediaCard>) = withContext(Dispatchers.Default) {
        prepareVisibleNow(cards)
    }

    /**
     * Settings, connectivity (a binder call) and JNI checks stay off the main thread.
     *
     * While something plays, the rows are only resolved and their edge nodes connected: picking
     * the next song is then as fast as a prepared one, and the playing item keeps its bandwidth
     * and its own next-item preload.
     */
    private suspend fun prepareVisibleNow(cards: List<MediaCard>) {
        if (playbackJob?.isActive == true || playerOpen.value) return
        val candidates =
            cards.filter { !it.collection && !it.live && PlaybackCache.allowed(it.value) }.take(3)
        val quality = config.value.optJSONObject("download")?.optString("quality", "1080") ?: "1080"
        for ((index, media) in candidates.withIndex()) {
            if (playbackJob?.isActive == true || playerOpen.value) return
            try {
                val account = NativeBridge.accountIntent()
                val network = NetworkSettings.revision.get()
                val resolved =
                    RustRpc.objectCall(
                        "resolve",
                        "media" to media.value,
                        "audio" to media.audio,
                        "quality" to quality,
                        "speculative" to true,
                    )
                if (playbackJob?.isActive == true || playerOpen.value) return
                PlaybackHttp.preconnect(resolved)
                if (index == 0 && !player.value.value.optBoolean("playing"))
                    PlaybackCache.prefetchResolved(
                        media.value,
                        media.audio,
                        quality,
                        resolved,
                        account,
                        network,
                    )
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (_: Exception) {
                return
            } // no background retry storm or error overlay
        }
    }

    /** UI preparation only: no source, queue/history acceptance or timing completion. */
    internal fun prepareVideoSurface(
        media: MediaCard,
        timing: Long,
        restoreOpen: Boolean = playerOpen.value && (player.value.preparing?.restoreOpen ?: true),
    ) {
        val preparation = PreparingVideo(timing, media, restoreOpen)
        latestPlaybackIntent = timing
        lastVideoPreparation = preparation
        player.update { it.copy(preparing = preparation) }
        playerOpen.value = true
    }

    fun play(
        media: MediaCard,
        preview: Boolean = false,
        download: Boolean = false,
        resume: Boolean = false,
        queued: Boolean = false,
        related: Boolean = false,
        continueContext: String? = null,
        playContext: JSONObject? = null,
        recovery: JSONObject? = null,
        /** A parked session to resume where it stopped (see [ParkedSessions]). */
        parked: JSONObject? = null,
    ) {
        val quality =
            recovery?.optString("quality", "1080")
                ?: config.value.optJSONObject("download")?.optString("quality", "1080") ?: "1080"
        val musicCollection = media.collection && (media.musicSource || tab.value == 2)
        val audio =
            if (download)
                PlaybackPolicy.audioForSave(
                    media.kind,
                    media.musicSource || musicCollection,
                    config.value.optJSONObject("download")?.optBoolean("audio") == true,
                )
            else recovery?.let { !it.optBoolean("video") } ?: (media.audio || musicCollection)
        if (download && media.live) {
            status.value = "Live streams can't be downloaded."
            actionError.value = status.value
            return
        }
        if (media.collection) {
            if (download)
                effect(
                    "download_playlist",
                    "request" to json("Collection" to media.collectionId),
                    "music" to (tab.value == 2 || media.musicSource),
                    "audio" to audio,
                    "quality" to quality,
                    "title" to media.title,
                    "create_offline_playlist" to (media.kind == "playlist"),
                )
            else {
                openedCollections[media.collectionId] = media
                // A Music playlist or album opens through YouTube Music on any tab, so its rows
                // are songs that play in the music player.
                navigate(
                    request = json("Collection" to media.collectionId),
                    music = PlaylistCatalogs.musicOverride(tab.value, media),
                )
            }
            return
        }
        if (
            AudioTapPending.repeatTap(
                pendingAudio.value,
                media,
                audio,
                download,
                preview,
                recovery != null,
                playbackJob?.isActive == true,
            )
        )
            return
        val timing =
            if (!download && !preview)
                StartupTimings.begin(android.os.SystemClock.elapsedRealtime(), !audio)
            else 0L
        if (!download) {
            latestPlaybackIntent = timing
            if (audio || preview) lastVideoPreparation = null
        }
        if (timing != 0L) StartupTimings.playerCache(timing, PlaybackService.warmReady())
        if (timing != 0L)
            StartupTimings.byteCache(timing, PlaybackCache.readyFor(media.value, audio, quality))
        val context =
            if (recovery == null && !preview && !download && !queued && continueContext == null)
                playContext ?: context(media, related)
            else null
        // Desktop parity (`resume_on_play`): ordinary video plays continue from the
        // saved position; music, live media, previews and downloads start at 0.
        val autoResume =
            !resume &&
                !preview &&
                !download &&
                !audio &&
                !media.live &&
                mobile.value.optBoolean("resume_on_play", true)
        val epoch = accountEpoch
        val network = NetworkSettings.revision.get()
        val prepareSurface = !download && !preview && !audio
        val restoreOpen = playerOpen.value && (player.value.preparing?.restoreOpen ?: true)
        // Before the video surface replaces the published state: which music to park, if any.
        val park =
            if (download || preview) null
            else
                ParkedSessions.plan(
                    player.value,
                    parked,
                    video = !audio && recovery == null && !queued && continueContext == null,
                )
        if (!download) playbackJob?.cancel()
        if (!download) PlaybackCache.pauseBytes()
        // Wake the speaker path while the stream resolves; it ends itself if nothing starts.
        if (!download && !preview && !player.value.value.optBoolean("playing"))
            AudioOutputWarmth.start(MediaBridge.context, forMs = 15_000)
        if (prepareSurface) prepareVideoSurface(media, timing, restoreOpen)
        val pendingShown = AudioTapPending.shows(audio, download, preview, timing)
        if (!download) pendingAudio.value = if (pendingShown) PendingAudio(timing, media) else null
        val job = task {
            var handedOff = false
            try {
                actionError.value = null
                status.value = if (download) "Preparing download…" else "Resolving playback…"
                val preferOffline = mobile.value.optBoolean("prefer_offline", true)
                val offlineAt = android.os.SystemClock.elapsedRealtime()
                // Resolve immediately after disk lookup on the worker. Returning to the
                // busy UI thread between them adds an avoidable scheduling round trip.
                val (local, stream) = withContext(Dispatchers.IO) {
                    val lookupAt = android.os.SystemClock.elapsedRealtime()
                    val local = try {
                        if (
                            recovery?.optJSONObject("media")?.optString("offline_id")
                                .orEmpty().isNotEmpty()
                        ) OfflineStore.offlineRequest(
                            recovery!!.getJSONObject("media").getString("offline_id")
                        )
                        else if (!download && !preview && preferOffline)
                            OfflineStore.find(media.value, audio, quality)
                        else null
                    } finally {
                        StartupTimings.stage(
                            timing, "offline_lookup",
                            android.os.SystemClock.elapsedRealtime() - lookupAt,
                        )
                    }
                    StartupTimings.stage(
                        timing, "offline",
                        android.os.SystemClock.elapsedRealtime() - offlineAt,
                    )
                    val stream = local?.optJSONObject("stream")
                        ?: RustRpc.objectCall(
                            "resolve",
                            "startup_token" to timing,
                            "media" to media.value,
                            "audio" to audio,
                            "quality" to quality,
                        )
                    local to stream
                }
                if (epoch != accountEpoch || network != NetworkSettings.revision.get()) {
                    StartupTimings.ended(
                        timing,
                        "cancelled",
                        android.os.SystemClock.elapsedRealtime(),
                    )
                    return@task
                }
                StartupTimings.resolved(
                    timing,
                    android.os.SystemClock.elapsedRealtime(),
                    local != null || stream.optBoolean("resolution_cache_hit"),
                )
                if (local == null) MediaBridge.recordResolutionTimings(timing, stream)
                StartupTimings.route(
                    timing,
                    if (local != null) "offline"
                    else stream.optString("resolution_route", "direct-media"),
                )
                val item =
                    if (recovery != null && local != null) local.getJSONObject("media").copyJson()
                    else media.value.copyJson()
                PlaybackService.mergeMetadata(item, stream)
                val request =
                    (local ?: JSONObject())
                        .apply { put("media", item) }
                        .apply {
                            put("stream", stream)
                            put("startup_token", timing)
                            put("audio", audio)
                            put("quality", quality)
                            put("preview", preview)
                            put("resume", resume || autoResume)
                            if (recovery != null)
                                put(
                                    "start_position_ms",
                                    (recovery.optDouble("position") * 1000).toLong(),
                                )
                            if (parked != null && !media.live)
                                put(
                                    "start_position_ms",
                                    (parked.optDouble("position", 0.0) * 1000).toLong(),
                                )
                            put("auto_resume", autoResume)
                            put("queued", queued)
                            put("context_id", continueContext ?: context?.optString("context_id"))
                            put("context", context)
                            if (continueContext != null) {
                                // Stay in the playlist and drop the entries before this one.
                                put("context_entry", true)
                                put("context_skip", true)
                            }
                        }
                if (park != null) ParkedSessions.apply(this@YtuiViewModel, park)
                /* request retains the cache-only source marker when saved offline. */
                effect(if (download) "download" else "play", "request" to request)
                if (prepareSurface) {
                    val accepted =
                        withTimeoutOrNull(5000) {
                            while (
                                PlaybackService.current?.startupToken != timing &&
                                    player.value.preparing?.token == timing
                            ) delay(16)
                            PlaybackService.current?.startupToken == timing ||
                                player.value.value.optLong("startup_token") == timing
                        } == true
                    if (!accepted)
                        throw RpcError(
                            "playback_start",
                            actionError.value ?: "Player could not start. Try again.",
                        )
                }
                handedOff = true
                // Videos open the player; music stays in the mini player (the full-screen music
                // styles are not offered on Android).
                if (!download && !prepareSurface && !audio) playerOpen.value = true
                status.value = if (download) "Download queued" else "Starting playback"
                if (download) confirm("download")
                // Audio keeps its spinner until the player snapshot carries this request.
                if (pendingShown)
                    withTimeoutOrNull(5000) {
                        while (
                            pendingAudio.value?.token == timing &&
                                !AudioTapPending.handedOff(player.value.value, timing)
                        ) delay(16)
                    }
            } finally {
                if (pendingShown) pendingAudio.update { AudioTapPending.cleared(it, timing) }
                if (!handedOff && prepareSurface) {
                    StartupTimings.ended(
                        timing,
                        if (isActive) "failed" else "cancelled",
                        android.os.SystemClock.elapsedRealtime(),
                    )
                    val own = player.value.preparing?.takeIf { it.token == timing }
                    if (own != null) {
                        player.update {
                            if (it.preparing?.token == timing) it.copy(preparing = null) else it
                        }
                        if (playerOpen.value) playerOpen.value = own.restoreOpen
                    }
                }
            }
        }
        if (!download) playbackJob = job
    }

    fun effect(op: String, vararg fields: Pair<String, Any?>) {
        MediaBridge.execute(json("op" to op, *fields).toString())
    }

    fun command(op: String, vararg fields: Pair<String, Any?>) {
        // Optimistic local state below must be reconciled by the next real snapshot,
        // even if the bridge reports the same state as before.
        lastPlayer = ""
        if (op == "stop") {
            playbackJob?.cancel()
            latestPlaybackIntent = -1L
            lastVideoPreparation = null
            pendingAudio.value = null
            player.value = PlayerState()
            playerOpen.value = false
        }
        val recovered = player.value.value.takeIf { it.optBoolean("recovered") }
        if (recovered != null && op == "pause") {
            if (playbackJob?.isActive == true) return
            recovered.optJSONObject("media")?.let { play(MediaCard(it), recovery = recovered) }
            return
        }
        if (recovered != null && op == "seek") {
            val seconds =
                (fields.firstOrNull { it.first == "seconds" }?.second as? Number)?.toDouble()
                    ?: return
            if (!seconds.isFinite()) return
            PlaybackRecovery.seek(
                (seconds.coerceIn(0.0, player.value.duration.toDouble()) * 1000).toLong()
            )
            return
        }
        if (op == "seek") {
            val seconds =
                (fields.firstOrNull { it.first == "seconds" }?.second as? Number)?.toFloat()
            if (seconds == null || !seconds.isFinite() || player.value.duration <= 0) return
            val target = seconds.coerceIn(0f, player.value.duration)
            seekTarget = (player.value.media?.optString("url") ?: "") to target
            seekDeadline = android.os.SystemClock.elapsedRealtime() + 2000
            player.update { current ->
                current.copy(value = current.value.copyJson().put("position", target))
            }
        }
        if (op == "pause")
            player.update { current ->
                current.copy(
                    value =
                        current.value
                            .copyJson()
                            .put("playing", !current.playing)
                            .put("paused", current.playing)
                )
            }
        if (op == "volume" || op == "speed") {
            val value = fields.firstOrNull { it.first == "value" }?.second as? Number
            if (value != null && value.toDouble().isFinite()) {
                player.update { current ->
                    current.copy(value = current.value.copyJson().put(op, value))
                }
            }
        }
        effect(op, *fields)
    }

    fun promotePreview() {
        val media = player.value.media?.let(::MediaCard) ?: return
        val context = context(media)
        effect(
            "preview_play_full",
            "context" to context,
            "context_id" to context?.optString("context_id"),
        )
    }

    fun save(media: MediaCard) = task {
        val result = RustRpc.objectCall("save_media", "media" to media.value)
        status.value =
            if (result.optBoolean("saved")) "Saved to your library" else "Removed from Saved"
        confirm(if (result.optBoolean("saved")) "saved" else "unsaved")
        if (feeds[tab.value].value.request == "Favorites")
            navigate(request = "Favorites", remember = false)
    }

    /** Queue [media] ahead of everything else already queued. */
    fun playNext(media: MediaCard) = task {
        RustRpc.call(
            json(
                "op" to "enqueue",
                "media" to media.value,
                "music" to (tab.value == 2 || media.musicSource),
            )
        )
        val items = RustRpc.arrayCall("queue").objects()
        if (items.size > 1)
            RustRpc.objectCall("queue_move", "from" to items.lastIndex, "to" to 0, "url" to media.url)
        loadQueue()
        effect("queue_changed")
        status.value = "Plays next"
        confirm("next")
    }

    /**
     * Stop from a gesture that is easy to make by accident (the mini player's swipe down). The
     * notice offers Undo, which starts the same item again from where it was.
     */
    fun stopWithUndo() {
        val media = player.value.media?.let(::MediaCard)
        command("stop")
        if (media == null) return
        Notices.show(
            Notice("Playback stopped", Glyph.Stop, "Undo", { play(media, resume = true) })
        )
    }

    fun enqueue(media: MediaCard) = task {
        RustRpc.call(
            json(
                "op" to if (media.collection) "enqueue_collection" else "enqueue",
                "media" to media.value,
                "request" to json("Collection" to media.collectionId),
                "music" to (tab.value == 2 || media.musicSource),
            )
        )
        loadQueue()
        effect("queue_changed")
        status.value = "Added to queue"
        confirm("queue")
    }

    fun loadOfflinePlaylists() = task {
        offlinePlaylists.value = RustRpc.arrayCall("offline_playlists").objects()
    }

    fun createOfflinePlaylist(title: String, items: List<JSONObject> = emptyList()) = task {
        offlinePlaylists.value =
            RustRpc.arrayCall("offline_playlist_create", "title" to title, "items" to JSONArray(items)).objects()
    }

    fun updateOfflinePlaylist(id: String, title: String? = null, items: List<JSONObject>? = null) =
        task {
            val request = json("op" to "offline_playlist_update", "id" to id)
            title?.let { request.put("title", it) }
            items?.let { request.put("items", JSONArray(it)) }
            offlinePlaylists.value = (RustRpc.call(request) as? JSONArray)?.objects() ?: emptyList()
        }

    fun deleteOfflinePlaylist(id: String) = task {
        offlinePlaylists.value = RustRpc.arrayCall("offline_playlist_delete", "id" to id).objects()
    }

    fun playOffline(item: JSONObject) {
        effect("offline", "id" to item.optString("id"))
        if (!item.optBoolean("audio")) playerOpen.value = true
    }

    fun playOfflinePlaylist(playlist: JSONObject, start: Int = 0) {
        val items = playlist.optJSONArray("items")?.objects() ?: return
        val original = items.getOrNull(start) ?: return
        val ids =
            downloads.value
                .filter { it.optString("state") == "Complete" }
                .map { it.optString("id") }
                .toSet()
        val available = items.filter { it.optString("offline_id") in ids }
        val selected =
            if (start == 0) available.firstOrNull()
            else original.takeIf { it.optString("offline_id") in ids }
        if (selected == null) {
            actionError.value =
                "No saved copy is available. Save the media again or reconnect its folder."
            return
        }
        val token = UUID.randomUUID().toString()
        val context =
            json(
                "op" to "offline_context",
                "context_id" to token,
                "source_url" to selected.optString("url"),
                "items" to JSONArray(available),
            )
        effect(
            "offline",
            "id" to selected.optString("offline_id"),
            "context_id" to token,
            "context" to context,
        )
        if (!PlaybackPolicy.audioOnly(selected.optString("kind"))) playerOpen.value = true
    }

    /** Mirrors Next: the manual queue first, then the playlist tail or related videos. */
    fun loadUpNext() {
        upNextJob?.cancel()
        upNextJob =
            viewModelScope.launch {
                val media = player.value.media?.let(::MediaCard)
                val view =
                    runCatching { RustRpc.objectCall("up_next") }.getOrNull() ?: return@launch
                queue.value = view.optJSONArray("queue")?.objects()?.map(::MediaCard) ?: emptyList()
                val context = view.optJSONObject("context")
                val items =
                    context?.optJSONArray("items")?.objects()?.map(::MediaCard) ?: emptyList()
                val id = context?.optString("id").orEmpty()
                upNext.value =
                    if (items.isNotEmpty())
                        UpNextState(
                            items,
                            contextId = id,
                            related = context?.optBoolean("related") == true,
                            more = (context?.optInt("count") ?: 0) > items.size,
                        )
                    else
                        UpNextState(
                            loading = context != null && !context.optBoolean("prepared"),
                        )
                if (items.isNotEmpty() || media == null) return@launch
                // Related autoplay is off (or unavailable here): still show recommendations.
                if (
                    mobile.value.optBoolean("autoplay_related", true) ||
                        media.live ||
                        MediaBridge.offlineUi ||
                        player.value.value.optBoolean("offline")
                )
                    return@launch
                val videoId = PlaybackContexts.videoId(media) ?: return@launch
                val cached = shownRelated?.takeIf { it.first == media.url }?.second
                val related =
                    cached
                        ?: runCatching {
                                RustRpc.objectCall(
                                        "browse",
                                        "tab" to if (media.audio) 2 else 1,
                                        "request" to json("Related" to videoId),
                                    )
                                    .optJSONArray("items")
                                    ?.objects()
                                    ?.map(::MediaCard)
                                    ?.filter { !it.collection && !it.live && it.url != media.url }
                                    ?.take(25)
                            }
                            .getOrNull()
                        ?: return@launch
                shownRelated = media.url to related
                if (player.value.media?.optString("url") == media.url)
                    upNext.value = UpNextState(
                        WatchedRecommendations.filter(related, recent.value),
                        related = true,
                        autoplay = false,
                    )
            }
    }

    /** Plays an Up next row the way Next would have reached it. */
    fun playUpNext(media: MediaCard, fromQueue: Boolean) {
        val state = upNext.value
        when {
            fromQueue -> play(media, queued = true)
            state.related -> play(media, related = true)
            state.contextId.isNotBlank() ->
                play(media, queued = true, continueContext = state.contextId)
            else -> play(media)
        }
    }

    fun loadQueue() = task { queue.value = RustRpc.arrayCall("queue").objects().map(::MediaCard) }

    fun moveQueue(index: Int, to: Int, media: MediaCard) = task {
        val result =
            RustRpc.objectCall("queue_move", "from" to index, "to" to to, "url" to media.url)
        queue.value = result.optJSONArray("items")?.objects()?.map(::MediaCard) ?: emptyList()
        effect("queue_changed")
    }

    fun removeQueue(index: Int, media: MediaCard) = task {
        val result = RustRpc.objectCall("queue_remove", "index" to index, "url" to media.url)
        queue.value = result.optJSONArray("items")?.objects()?.map(::MediaCard) ?: emptyList()
        effect("queue_changed")
    }

    /** Undo a removal: append the item again, then move it back to where it was. */
    fun restoreQueue(index: Int, media: MediaCard) = task {
        RustRpc.call(json("op" to "enqueue", "media" to media.value, "music" to media.musicSource))
        val items = RustRpc.arrayCall("queue").objects()
        val last = items.lastIndex
        if (last >= 0 && index in 0 until last)
            RustRpc.objectCall("queue_move", "from" to last, "to" to index, "url" to media.url)
        loadQueue()
        effect("queue_changed")
    }

    /** Undo a clear: queue the items again in their original order. */
    fun requeue(items: List<MediaCard>) = task {
        for (media in items)
            RustRpc.call(json("op" to "enqueue", "media" to media.value, "music" to media.musicSource))
        loadQueue()
        effect("queue_changed")
    }

    /** Remove every queued item, newest first so indexes stay valid. */
    fun clearQueue(items: List<MediaCard>) = task {
        for (index in items.indices.reversed())
            RustRpc.objectCall("queue_remove", "index" to index, "url" to items[index].url)
        queue.value = emptyList()
        effect("queue_changed")
    }

    private suspend fun refreshWatchHistory() {
        // History lists key their rows by card key; a repeated entry would crash them.
        recent.value = readHistory().distinctBy { it.key }
        // Filter at presentation time, including raw cache hits and restored navigation.
        // Keep cached provider pages intact so clearing history can show them again.
        for (feed in feeds) feed.value = WatchedRecommendations.filter(feed.value, recent.value)
        if (upNext.value.related)
            upNext.value = upNext.value.copy(
                context = WatchedRecommendations.filter(upNext.value.context, recent.value)
            )
    }

    fun loadHistory() = task { refreshWatchHistory() }

    fun updateConfig(dark: Boolean, edit: (JSONObject) -> Unit) = task {
        settingsLock.withLock {
            val draft = config.value.copyJson()
            edit(draft)
            val browseChanged =
                draft.optInt("account_index") != config.value.optInt("account_index") ||
                    draft.optString("proxy") != config.value.optString("proxy")
            RustRpc.objectCall("save_settings", "config" to draft)
            val appliedPalette = RustRpc.objectCall("theme", "dark" to dark)
            palette.value = appliedPalette
            config.value = draft
            effect("settings", "config" to draft)
            if (browseChanged) {
                invalidateAccount()
                if (!MediaBridge.offlineUi && tab.value in 1..2)
                    navigate(request = "Home", remember = false)
            }
            status.value = "Settings applied"
            actionError.value = null
        }
    }

    fun updateMobile(key: String, value: Any) = task {
        settingsLock.withLock {
            mobile.value =
                withContext(Dispatchers.IO) {
                    MobileSettings.save(json(key to value))
                    MobileSettings.snapshot()
                }
        }
    }

    private fun invalidateAccount() {
        PlaybackCache.cancel()
        categoryJob?.cancel()
        feedPages.clear()
        accountEpoch++
        latestPlaybackIntent = -1L
        lastVideoPreparation = null
        pendingAudio.value = null
        playbackJob?.cancel()
        for (index in 1..2) {
            feedJobs[index]?.cancel()
            history[index].clear()
            feeds[index].value = FeedState(generation = feeds[index].value.generation + 1)
        }
    }

    fun changeAccount(op: String, vararg fields: Pair<String, Any?>) {
        acceptAccount(op, NativeBridge.beginAccountChange(), *fields)
    }

    private fun acceptAccount(op: String, intent: Long, vararg fields: Pair<String, Any?>) {
        invalidateAccount()
        val epoch = accountEpoch
        if (op == "disconnect") effect("disconnect")
        task {
            val result = RustRpc.objectCall(op, "account_intent" to intent, *fields)
            if (epoch != accountEpoch) return@task
            account.value = result
            status.value =
                if (account.value.optBoolean("connected")) "Account connected"
                else
                    account.value.optString("notice").takeUnless { it.isBlank() || it == "null" }
                        ?: "Disconnected"
            if (!MediaBridge.offlineUi && tab.value in 1..2)
                navigate(request = "Home", remember = false)
        }
    }

    private fun refreshAccount() {
        invalidateAccount()
        val epoch = accountEpoch
        task {
            val result = RustRpc.objectCall("account")
            if (epoch != accountEpoch) return@task
            account.value = result
            if (!MediaBridge.offlineUi && tab.value in 1..2)
                navigate(request = "Home", remember = false)
        }
    }

    val lyricData = MutableStateFlow(JSONObject())
    val lyricVersions = MutableStateFlow<List<JSONObject>>(emptyList())
    /** True while lyrics are fetched automatically for the open song. */
    val lyricSearching = MutableStateFlow(false)
    val importedLyrics = MutableStateFlow<String?>(null)
    private var lyricToken = ""
    private var lyricRevision = 0L

    fun lyricLoad(media: JSONObject) {
        lyricToken = UUID.randomUUID().toString()
        lyricData.value = JSONObject()
        lyricVersions.value = emptyList()
        importedLyrics.value = null
        val token = lyricToken
        val revision = ++lyricRevision
        task {
            val result = RustRpc.objectCall("lyrics_get", "url" to media.optString("url"))
            if (token != lyricToken || revision != lyricRevision) return@task
            lyricData.value = result
            if (result.optJSONObject("track") != null) return@task
            // Nothing saved: fetch YouTube Music's lyrics for this song (LRCLIB as fallback).
            lyricSearching.value = true
            try {
                val found = RustRpc.arrayCall("lyrics_auto", "media" to media).objects()
                if (token == lyricToken && revision == lyricRevision) lyricVersions.value = found
            } finally {
                if (token == lyricToken) lyricSearching.value = false
            }
        }
    }

    fun lyricImport() {
        effect("pick", "kind" to "lyrics", "request_token" to lyricToken)
    }

    fun lyricClose() {
        lyricSearching.value = false
        lyricToken = ""
        lyricRevision++
        importedLyrics.value = null
    }

    fun lyricLookup(media: JSONObject, title: String, artist: String) = task {
        val token = lyricToken
        val revision = ++lyricRevision
        val result =
            RustRpc.arrayCall("lyrics", "media" to media, "title" to title, "artist" to artist)
                .objects()
        if (token == lyricToken && revision == lyricRevision) lyricVersions.value = result
    }

    fun lyricSave(media: JSONObject, document: JSONObject) = task {
        val token = lyricToken
        val revision = ++lyricRevision
        val result =
            RustRpc.objectCall(
                "lyrics_save",
                "url" to media.optString("url"),
                "document" to document,
            )
        if (token == lyricToken && revision == lyricRevision) lyricData.value = result
        status.value = "Lyrics saved locally"
        confirm("lyrics")
    }

    fun lyricRemove(media: JSONObject) = task {
        val token = lyricToken
        val revision = ++lyricRevision
        RustRpc.objectCall("lyrics_remove", "url" to media.optString("url"))
        if (token == lyricToken && revision == lyricRevision) lyricData.value = JSONObject()
        status.value = "Saved lyrics removed"
    }

    private fun task(block: suspend CoroutineScope.() -> Unit): Job =
        viewModelScope.launch {
            try {
                block()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                status.value = error.message ?: "Operation failed"
                actionError.value = status.value
            }
        }

    override fun onCleared() {
        categoryJob?.cancel()
        feedPages.clear()
        playbackJob?.cancel()
        feedJobs.forEach { it?.cancel() }
        super.onCleared()
    }
}
