package dev.ytui.android;

import android.content.Context;
import android.net.*;
import androidx.media3.database.StandaloneDatabaseProvider;
import androidx.media3.datasource.*;
import androidx.media3.datasource.cache.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicLong;
import org.json.*;

/**
 * Bounded streaming LRU, separate from durable offline media. Prefetch never commits history/queue.
 */
@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
final class PlaybackCache {
  private static SimpleCache cache;
  private static final ThreadPoolExecutor preloader =
      new ThreadPoolExecutor(1, 1, 0L, TimeUnit.SECONDS, new ArrayBlockingQueue<>(1));
  private static final ThreadPoolExecutor byteWorkers =
      new ThreadPoolExecutor(2, 2, 0L, TimeUnit.SECONDS, new ArrayBlockingQueue<>(2));
  private static final AtomicLong intent = new AtomicLong();
  private static Future<?> current;
  private static final AtomicLong requestIds = new AtomicLong(1_000_000_000L);
  private static volatile long activeRequest;
  private static volatile boolean bytesPaused;
  private static String upcomingScope = "";
  // Guarded by PlaybackCache.class; readiness must survive an actual cache check,
  // rather than relying on a flag after the LRU has evicted a prefix.
  private static final List<DataSpec> readySpans = new ArrayList<>();
  private static final Set<CacheWriter> writers = ConcurrentHashMap.newKeySet();
  private static final ConcurrentHashMap<Long, PlaybackHttp.Cancellation> networkCalls =
      new ConcurrentHashMap<>();
  static volatile String upcomingUrl = "";
  static volatile boolean ready;

  static synchronized SimpleCache cache() {
    if (cache == null)
      cache =
          new SimpleCache(
              new java.io.File(MediaBridge.context.getCacheDir(), "streaming"),
              new LeastRecentlyUsedCacheEvictor(
                  MobileSettings.integer("stream_cache_mb") * 1024L * 1024),
              new StandaloneDatabaseProvider(MediaBridge.context));
    return cache;
  }

  static CacheDataSource.Factory source(JSONObject stream) {
    return source(stream, null);
  }

  static CacheDataSource.Factory source(
      JSONObject stream, PlaybackHttp.Cancellation calls) {
    HttpDataSource.Factory http =
        PlaybackHttp.factory(PlaybackService.headers(stream.optJSONObject("headers")), calls);
    return new CacheDataSource.Factory()
        .setCache(cache())
        .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
        .setUpstreamDataSourceFactory(
            new DefaultDataSource.Factory(
                MediaBridge.context,
                RenewingDataSource.factory(IndexedRangeDataSource.factory(http))));
  }

  static DataSource.Factory preparedSource(JSONObject stream, PlaybackHttp.Cancellation gate) {
    DataSource.Factory cached = new DefaultDataSource.Factory(MediaBridge.context,
        new CacheDataSource.Factory().setCache(cache()).setUpstreamDataSourceFactory(null));
    DataSource.Factory foreground = source(stream);
    return () -> new PreparedPlaybackDataSource(cached, foreground, gate::isPromoted);
  }

  static synchronized void cancel() {
    long cancelledBefore = intent.incrementAndGet();
    PlaybackService service = PlaybackService.current;
    if (service != null) service.cancelPreparedSourceNetwork();
    MediaBridge.main.post(() -> {
      PlaybackService active = PlaybackService.current;
      if (active != null) active.discardPreparedSource(cancelledBefore);
    });
    if (activeRequest != 0) NativeBridge.cancel(activeRequest);
    if (current != null) current.cancel(true);
    for (CacheWriter writer : writers) writer.cancel();
    for (PlaybackHttp.Cancellation calls : networkCalls.values()) calls.cancel();
    networkCalls.clear();
    preloader.purge();
    byteWorkers.purge();
    upcomingUrl = "";
    upcomingScope = "";
    readySpans.clear();
    ready = false;
  }

  // Preserve an extraction that the tapped item can join, but release speculative
  // byte writers immediately, before foreground resolution (not several seconds
  // later at the service handoff). Completed spans remain available.
  static synchronized void pauseBytes() {
    bytesPaused = true;
    PlaybackService service = PlaybackService.current;
    if (service != null) service.cancelPreparedSourceNetwork();
    for (CacheWriter writer : writers) writer.cancel();
    for (PlaybackHttp.Cancellation calls : networkCalls.values()) calls.cancel();
  }

  static boolean sourceIntentCurrent(long token) {
    return token == intent.get() && !bytesPaused;
  }

  static synchronized boolean readyFor(JSONObject media, boolean audio, String quality) {
    String scope =
        audio
            + ":"
            + quality
            + ":"
            + NativeBridge.accountIntent()
            + ":"
            + NetworkSettings.revision.get();
    return ready
        && upcomingUrl.equals(media.optString("url"))
        && upcomingScope.equals(scope)
        && cachedRanges();
  }

  private static boolean cachedRanges() {
    if (readySpans.isEmpty()) return false;
    for (DataSpec spec : readySpans) {
      if (!cache()
          .isCached(CacheKeyFactory.DEFAULT.buildCacheKey(spec), spec.position, spec.length)) {
        ready = false;
        return false;
      }
    }
    return true;
  }

  static synchronized boolean isReady() {
    return ready && cachedRanges();
  }

  static boolean allowed(JSONObject media) {
    return allowed(media, false);
  }

  /**
   * Whether [media] may be prepared ahead. The mobile-data setting is about guesses and videos: a
   * song that plays next is downloaded anyway a moment later, so it is always prepared.
   */
  static boolean allowed(JSONObject media, boolean next) {
    if (!MobileSettings.enabled("preload_next")
        || media.optBoolean("live")
        || "station".equals(media.optString("kind"))
        || !media.isNull("offline_id")) return false;
    Uri uri = Uri.parse(media.optString("url"));
    String host = uri.getHost();
    if (MediaBridge.offlineUi
        && !Arrays.asList("127.0.0.1", "localhost", "::1").contains(host == null ? "" : host))
      return false;
    ConnectivityManager cm =
        (ConnectivityManager) MediaBridge.context.getSystemService(Context.CONNECTIVITY_SERVICE);
    return cm != null
        && (next && "song".equals(media.optString("kind"))
            || MobileSettings.enabled("preload_mobile")
            || !cm.isActiveNetworkMetered());
  }

  /** Prepares the item that plays next. */
  static synchronized void prefetch(JSONObject media, boolean audio, String quality) {
    prefetchInternal(
        media, audio, quality, null, NativeBridge.accountIntent(), NetworkSettings.revision.get(), true);
  }

  static synchronized void prefetchResolved(
      JSONObject media,
      boolean audio,
      String quality,
      JSONObject resolved,
      long account,
      long network) {
    if (account != NativeBridge.accountIntent() || network != NetworkSettings.revision.get())
      return;
    try {
      prefetchInternal(
          media, audio, quality, new JSONObject(resolved.toString()), account, network, false);
    } catch (JSONException invalid) {
      // No mutable descriptor or stale account work crosses into a preload.
    }
  }

  private static void prefetchInternal(
      JSONObject media,
      boolean audio,
      String quality,
      JSONObject resolved,
      long account,
      long network,
      boolean next) {
    // Keep the producer's epochs: a settings change during descriptor copying
    // must never relabel an old descriptor with the new account or route.
    if (account != NativeBridge.accountIntent() || network != NetworkSettings.revision.get())
      return;
    if (!allowed(media, next)) {
      if (BuildConfig.DEBUG) android.util.Log.d("PlaybackCache", "Preload not allowed by settings/network");
      cancel();
      return;
    }
    String url = media.optString("url");
    String scope = audio + ":" + quality + ":" + account + ":" + network;
    if (url.equals(upcomingUrl)
        && scope.equals(upcomingScope)
        && current != null
        && (!current.isDone() || ready && cachedRanges())) return;
    cancel();
    bytesPaused = false;
    long token = intent.get();
    upcomingUrl = url;
    upcomingScope = scope;
    long requestId = requestIds.incrementAndGet();
    activeRequest = resolved == null ? requestId : 0;
    PlaybackHttp.Cancellation calls = new PlaybackHttp.Cancellation();
    networkCalls.put(token, calls);
    try {
      current =
          preloader.submit(
              () -> {
                boolean gone = false;
                try {
                  // The current decoder's initial buffer takes priority over speculation.
                  if (!waitForBuffer(token) || bytesPaused) {
                    if (BuildConfig.DEBUG)
                      android.util.Log.d("PlaybackCache", "Preload abandoned before resolve: superseded=" + (token != intent.get()) + " paused=" + bytesPaused);
                    return;
                  }
                  JSONObject stream =
                      resolved != null
                          ? resolved
                          : PlaybackService.rpc(
                              new JSONObject()
                                  .put("op", "resolve")
                                  .put("request_id", requestId)
                                  .put("speculative", true)
                                  .put("media", media)
                                  .put("audio", audio)
                                  .put("quality", quality));
                  if (token != intent.get()
                      || account != NativeBridge.accountIntent()
                      || network != NetworkSettings.revision.get()) return;
                  boolean warmed = warmTracks(stream, audio, token);
                  if (BuildConfig.DEBUG && !warmed)
                    android.util.Log.d("PlaybackCache", "Preload bytes not warmed: superseded=" + (token != intent.get()) + " paused=" + bytesPaused);
                  boolean publish = false;
                  synchronized (PlaybackCache.class) {
                    if (token == intent.get()
                        && !bytesPaused
                        && warmed
                        && account == NativeBridge.accountIntent()
                        && network == NetworkSettings.revision.get()) {
                      ready = true;
                      publish = true;
                    }
                  }
                  if (publish) {
                    JSONObject request = new JSONObject()
                        .put("media", new JSONObject(media.toString()))
                        .put("stream", new JSONObject(stream.toString()))
                        .put("audio", audio).put("quality", quality).put("next_item", next);
                    PlaybackService.mergeMetadata(request.getJSONObject("media"), stream);
                    MediaBridge.main.post(() -> {
                      PlaybackService service = PlaybackService.current;
                      if (service != null && account == NativeBridge.accountIntent()
                          && network == NetworkSettings.revision.get())
                        service.prepareSource(request, token);
                    });
                    MediaBridge.notifyUi();
                  }
                } catch (Exception ignored) {
                  /* speculative failure never interrupts current playback */
                  gone = ignored instanceof EngineError
                      && "unavailable".equals(((EngineError) ignored).code);
                  if (BuildConfig.DEBUG)
                    android.util.Log.d("PlaybackCache", "Preload failed: " + ignored.getClass().getSimpleName());
                } finally {
                  calls.close();
                  networkCalls.remove(token, calls);
                  if (activeRequest == requestId) activeRequest = 0;
                  boolean unavailable = gone;
                  if (next && token == intent.get() && !ready)
                    MediaBridge.main.post(() -> {
                      PlaybackService service = PlaybackService.current;
                      if (service == null || token != intent.get()) return;
                      if (unavailable) service.nextUnavailable(url);
                      else service.preloadFailed(url);
                    });
                }
              });
    } catch (RejectedExecutionException busy) {
      calls.close();
      networkCalls.remove(token, calls);
      upcomingUrl = "";
    }
  }

  private static boolean waitForBuffer(long token) throws Exception {
    long until = android.os.SystemClock.elapsedRealtime() + 15000;
    while (token == intent.get() && !Thread.currentThread().isInterrupted()) {
      JSONObject status = new JSONObject(MediaBridge.playerSnapshot);
      if (!status.optBoolean("buffering")
          && (!status.optBoolean("playing") || status.optLong("buffered_ms") >= 2000)) return true;
      if (android.os.SystemClock.elapsedRealtime() >= until) return false;
      Thread.sleep(100);
    }
    return false;
  }

  private static boolean warmTracks(JSONObject stream, boolean audio, long token) throws Exception {
    List<Future<Boolean>> tasks = new ArrayList<>();
    try {
      for (StartupPrefetch.Track track : StartupPrefetch.plan(stream, audio)) {
        tasks.add(
            byteWorkers.submit(
                () -> {
                  if (token != intent.get() || bytesPaused) return false;
                  if (androidx.media3.common.util.Util.inferContentTypeForUriAndMimeType(
                          Uri.parse(track.url), null)
                      == androidx.media3.common.C.CONTENT_TYPE_HLS)
                    return warmHls(stream, track.url, track.budget, token);
                  for (DataSpec range : track.ranges)
                    if (!warmSpec(stream, range, token)) return false;
                  return true;
                }));
      }
      for (Future<Boolean> task : tasks) if (!task.get()) return false;
      return token == intent.get() && !bytesPaused;
    } finally {
      for (Future<Boolean> task : tasks) task.cancel(true);
      byteWorkers.purge();
    }
  }

  private static CacheDataSource warmSource(JSONObject stream, long token) {
    PlaybackHttp.Cancellation calls = networkCalls.get(token);
    if (calls == null || token != intent.get() || bytesPaused) throw new CancellationException();
    return source(stream, calls).createDataSource();
  }

  private static boolean warmHls(JSONObject stream, String url, int bytes, long token)
      throws Exception {
    // The extractor returns a selected media playlist. Never traverse a master
    // or prefetch an entire movie. The same cache factory serves Media3 later.
    byte[] playlistBytes;
    DataSource playlistSource = warmSource(stream, token);
    Uri playlistUri = Uri.parse(url);
    try (DataSourceInputStream input =
            new DataSourceInputStream(playlistSource, new DataSpec.Builder().setUri(url).build());
        java.io.ByteArrayOutputStream output = new java.io.ByteArrayOutputStream()) {
      byte[] buffer = new byte[16 * 1024];
      int read;
      while ((read = input.read(buffer)) != -1) {
        if (token != intent.get() || bytesPaused || Thread.currentThread().isInterrupted())
          return false;
        if (output.size() + read > 2 * 1024 * 1024) return false;
        output.write(buffer, 0, read);
      }
      playlistBytes = output.toByteArray();
      if (playlistSource.getUri() != null) playlistUri = playlistSource.getUri();
    }
    if (!recordCached(
        new DataSpec.Builder().setUri(url).setLength(playlistBytes.length).build(), token))
      return false;
    androidx.media3.exoplayer.hls.playlist.HlsPlaylist parsed =
        new androidx.media3.exoplayer.hls.playlist.HlsPlaylistParser()
            .parse(playlistUri, new java.io.ByteArrayInputStream(playlistBytes));
    if (!(parsed instanceof androidx.media3.exoplayer.hls.playlist.HlsMediaPlaylist)) return false;
    androidx.media3.exoplayer.hls.playlist.HlsMediaPlaylist playlist =
        (androidx.media3.exoplayer.hls.playlist.HlsMediaPlaylist) parsed;
    if (!playlist.hasEndTag || playlist.segments.isEmpty()) return false;
    androidx.media3.exoplayer.hls.playlist.HlsMediaPlaylist.Segment first =
        playlist.segments.get(0);
    if (first.initializationSegment != null
        && !warmSegment(stream, playlist.baseUri, first.initializationSegment, 256 * 1024, token))
      return false;
    return warmSegment(stream, playlist.baseUri, first, bytes, token);
  }

  private static boolean warmSegment(
      JSONObject stream,
      String base,
      androidx.media3.exoplayer.hls.playlist.HlsMediaPlaylist.Segment segment,
      int budget,
      long token)
      throws Exception {
    if (token != intent.get() || bytesPaused) return false;
    long length =
        segment.byteRangeLength == androidx.media3.common.C.LENGTH_UNSET
            ? budget
            : Math.min(budget, segment.byteRangeLength);
    if (length <= 0) return false;
    Uri uri = androidx.media3.common.util.UriUtil.resolveToUri(base, segment.url);
    if (!"https".equals(uri.getScheme()) && !"http".equals(uri.getScheme())) return false;
    return warmSpec(
        stream,
        new DataSpec.Builder()
            .setUri(uri)
            .setPosition(segment.byteRangeOffset)
            .setLength(length)
            .build(),
        token);
  }

  private static boolean warmSpec(JSONObject stream, DataSpec spec, long token) throws Exception {
    if (token != intent.get() || bytesPaused) return false;
    CacheWriter writer =
        new CacheWriter(
            warmSource(stream, token),
            spec,
            new byte[32 * 1024],
            (length, cached, added) -> {
              if (token != intent.get() || bytesPaused || Thread.currentThread().isInterrupted())
                throw new CancellationException();
            });
    writers.add(writer);
    try {
      if (token != intent.get() || bytesPaused) {
        writer.cancel();
        return false;
      }
      writer.cache();
    } catch (java.io.EOFException shortMedia) {
      /* complete small media is already warm */
    } finally {
      writers.remove(writer);
    }
    return recordCached(spec, token);
  }

  private static boolean recordCached(DataSpec spec, long token) {
    String key = CacheKeyFactory.DEFAULT.buildCacheKey(spec);
    long length = spec.length;
    long total = ContentMetadata.getContentLength(cache().getContentMetadata(key));
    if (total >= 0) length = Math.min(length, Math.max(0, total - spec.position));
    if (length <= 0 || !cache().isCached(key, spec.position, length)) return false;
    synchronized (PlaybackCache.class) {
      if (token != intent.get() || bytesPaused) return false;
      readySpans.add(spec.buildUpon().setLength(length).build());
      return true;
    }
  }

  private PlaybackCache() {}
}
