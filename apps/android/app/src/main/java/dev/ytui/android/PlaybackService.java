package dev.ytui.android;

import android.app.PendingIntent;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.*;
import androidx.media3.common.*;
import androidx.media3.datasource.*;
import androidx.media3.exoplayer.*;
import androidx.media3.exoplayer.source.*;
import androidx.media3.session.*;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
public final class PlaybackService extends MediaSessionService {
  private static boolean emulatorFixture() {
    return BuildConfig.DEBUG
        && MediaBridge.offlineUi
        && (android.os.Build.HARDWARE.equals("ranchu")
            || android.os.Build.HARDWARE.equals("goldfish"));
  }

  static volatile PlaybackService current;
  /** Matches desktop resume: positions under 5 s start from the beginning. */
  static final long AUTO_RESUME_MIN_MS = 5000;
  ExoPlayer player;
  android.media.AudioManager audio;
  /** Output the listener picked in the app; null follows the system route. */
  android.media.AudioDeviceInfo preferredOutput;
  android.media.AudioDeviceCallback outputCallback;
  private volatile boolean initialized;
  private int lastStartId;
  private long serviceSetupMs;

  private androidx.media3.exoplayer.source.preload.DefaultPreloadManager.Builder preloadBuilder;
  private androidx.media3.exoplayer.source.preload.DefaultPreloadManager sourcePreloader;

  boolean sourcePreloaderCreated() { return sourcePreloader != null; }
  private volatile PreparedSource preparedSource;
  long preparedSourcesUsed;

  boolean sourcePreparedFor(JSONObject request) {
    PreparedSource candidate = preparedSource;
    try {
      return candidate != null && candidate.ready
          && candidate.expires >= SystemClock.elapsedRealtime()
          && candidate.key.equals(SourcePreparationKey.of(
              request, NativeBridge.accountIntent(), NetworkSettings.revision.get()));
    } catch (Exception invalid) { return false; }
  }


  private static final class PreparedSource {
    String key;
    long byteToken, expires;
    boolean ready;
    MediaSource source;
    JSONObject request;
    final PlaybackHttp.Cancellation network = new PlaybackHttp.Cancellation();
    Map<String, String> captions = new HashMap<>();
  }

  /** Main thread only. One speculative source, released on cancellation or replacement. */
  void prepareSource(JSONObject request, long byteToken) {
    if (!initialized || !PlaybackCache.sourceIntentCurrent(byteToken)
        || request.optJSONObject("media") == null
        || request.optJSONObject("stream") == null
        || request.optJSONObject("stream").optBoolean("live")
        || !PlaybackCache.allowed(request.optJSONObject("media"), request.optBoolean("next_item"))) return;
    try {
      if (sourcePreloader == null) sourcePreloader = preloadBuilder.build();
      PreparedSource candidate = new PreparedSource();
      candidate.key = SourcePreparationKey.of(
          request, NativeBridge.accountIntent(), NetworkSettings.revision.get());
      candidate.byteToken = byteToken;
      candidate.request = request;
      candidate.expires = SystemClock.elapsedRealtime() + 30_000;
      MediaSource source = buildMediaSource(request, 0, 0, candidate.captions, candidate.network);
      cancelPreparedSourceNetwork();
      sourcePreloader.reset();
      sourcePreloader.clearListeners();
      sourcePreloader.addListener(
          new androidx.media3.exoplayer.source.preload.PreloadManagerListener() {
            @Override public void onCompleted(MediaItem item) {
              if (preparedSource != candidate) return;
              candidate.ready = true;
              appendPrepared();
            }
            @Override public void onError(
                androidx.media3.exoplayer.source.preload.PreloadException error) {
              if (preparedSource == candidate) {
                candidate.network.close();
                preparedSource = null;
                sourcePreloader.reset();
              }
            }
          });
      sourcePreloader.add(source, 0);
      candidate.source = sourcePreloader.getMediaSource(source.getMediaItem());
      preparedSource = candidate;
      sourcePreloader.invalidate();
    } catch (Exception unavailable) {
      preparedSource = null;
      if (sourcePreloader != null) sourcePreloader.reset();
      // Speculation cannot report an error or change current playback/history.
    }
  }

  void cancelPreparedSourceNetwork() {
    PreparedSource candidate = preparedSource;
    if (candidate != null) candidate.network.cancel();
  }

  void discardPreparedSource(long cancelledBefore) {
    if (preparedSource != null && preparedSource.byteToken < cancelledBefore) {
      preparedSource.network.close();
      preparedSource = null;
      sourcePreloader.reset();
    }
  }

  private PreparedSource takePreparedSource(JSONObject request) {
    PreparedSource candidate = preparedSource;
    if (candidate == null) return null;
    try {
      if (!candidate.ready || request.optBoolean("offline") || request.optBoolean("local")
          || request.optBoolean("preview")
          || !PlaybackCache.allowed(request.getJSONObject("media"), candidate.request.optBoolean("next_item"))
          || candidate.expires < SystemClock.elapsedRealtime()
          || !candidate.key.equals(SourcePreparationKey.of(
              request, NativeBridge.accountIntent(), NetworkSettings.revision.get()))) return null;
      candidate.network.promote();
      preparedSourcesUsed++;
      preparedSource = null;
      // Keep the manager's reference until replacement/release; playback acquires
      // this same wrapper on its shared playback looper without dropping samples.
      return candidate;
    } catch (Exception invalid) {
      return null;
    }
  }

  static boolean warmReady() {
    PlaybackService service = current;
    return service != null && service.initialized;
  }

  static void warmForeground() {
    if (!MediaBridge.uiVisible || current != null) return;
    try {
      MediaBridge.context.startService(
          new Intent(MediaBridge.context, PlaybackService.class).setAction("warm"));
    } catch (IllegalStateException unavailable) {
      // Optional foreground infrastructure preparation; an actual play request
      // retains the normal foreground-service path if the OS denies this start.
    }
  }

  void releaseIdle() {
    if (currentRequest.optJSONObject("media") == null && lastStartId != 0)
      stopSelfResult(lastStartId);
  }

  /** Speed to restore after a press-and-hold gesture; null when none is held. */
  private Float heldSpeedRestore;

  Player controlsPlayer;
  MediaSession session;
  /** Loads the current cover for the notification and system media controls. */
  SessionArtwork artwork;
  LiveMetadataPlayer sessionPlayer;
  final ExecutorService worker = Executors.newFixedThreadPool(3);
  final Handler handler = new Handler(Looper.getMainLooper());
  final Set<Long> contextJobs = ConcurrentHashMap.newKeySet();
  volatile long generation = 0;
  long qualityIntent = 0;
  long skipUntil = 0, lastSkipped = -1, lastPositionSave = 0;
  final SleepTimer sleep = new SleepTimer();
  /** Resume saves run in order and finish even after the service is destroyed. */
  final ExecutorService positions = Executors.newSingleThreadExecutor();
  /** A saved-position lookup is in flight; the item's start must not overwrite it. */
  boolean resumePending;
  /** Uptime of the scheduled ticker run, 0 when none is scheduled. */
  long tickerDueAt;
  int audioContentType = C.AUDIO_CONTENT_TYPE_MUSIC;
  boolean pendingStart, navigationPending, contextReady, contextPreparing, waitingForContext;
  int queuedNext;
  JSONObject failedNavigation;
  String activeContext = "", playbackQuality = "1080", relatedForUrl = "";
  long startupAt, firstFrameMs, startMs, startupToken;

  void visibleFrame() {
    // A TextureView can still deliver the previous item's queued buffer after
    // handoff. Only count visibility once this item's renderer produced a frame.
    if (firstFrameMs == 0) return;
    StartupTimings.output(startupToken, SystemClock.elapsedRealtime(), true);
    publish();
  }

  long lastRecoverySave;
  long streamMetadataUpdates;
  String sponsorMode = "skip";
  String error = "", streamTitle = "", captionText = "", pendingQueueUrl = "", errorTrace = "";
  /** Kind (uploaded, generated, translated) of each attached caption label; see Captions. */
  final Map<String, String> captionKinds = new HashMap<>();
  JSONObject previewRestore;
  long previewPosition;
  boolean previewPlaying, previewPendingStart, previewRecorded;
  JSONObject currentRequest = new JSONObject();
  JSONArray sponsors = new JSONArray();
  boolean skipSponsors = true, historyEnabled = true, pausedByUser = false, playbackRecorded;
  int reconnectCount = 0;
  private final NetworkResume networkResume = new NetworkResume();
  /** Failures while playback moves on or recovers by itself. */
  private final AdvancePolicy advance = new AdvancePolicy();
  private PlaybackWake wake;
  /** A failed item is tried again shortly; shown as buffering, not as an error. */
  private boolean recovering;
  /** What plays next according to the queue: its media plus how the queue names it. */
  private JSONObject nextChoice;
  /**
   * The request whose source follows the current one in the player's playlist, or null. The player
   * moves on to it without a gap, and without an ended state in which Android could suspend the
   * app. See {@link #adoptNext}.
   */
  JSONObject upNext;
  /** The lined-up item's URL for worker threads: shuffle must not choose again while it waits. */
  private volatile String upNextUrl = "";
  private Map<String, String> upNextCaptions = new HashMap<>();
  /** Where the item before an automatic transition ended. */
  private long transitionedAtMs = -1;
  private int preloadRetries;
  /** The pending delayed try, and the song it is about when that is the next one. */
  private Runnable waitingRetry;
  private JSONObject retriedItem;
  /** Whether the navigation in progress happens by itself or was asked for. */
  private boolean navigationAutomatic;
  /** Orders queue lookups: they run on several threads and only the latest one counts. */
  private long prefetchTurn;
  // Rejoins of the live edge after falling behind the window; reset once playback is ready.
  int liveBehindRecoveries = 0;
  int streamRefreshCount = 0;
  /** The current source has played; cleared whenever a source is handed to the player. */
  private boolean sourcePlayed;
  boolean streamRefreshing;
  SharedPreferences prefs;

  @Override
  public void onCreate() {
    long setupAt = SystemClock.elapsedRealtime();
    super.onCreate();
    current = this;
    android.app.NotificationManager notifications =
        getSystemService(android.app.NotificationManager.class);
    notifications.createNotificationChannel(
        new android.app.NotificationChannel(
            "ytui-playback", "Vidcue playback", android.app.NotificationManager.IMPORTANCE_LOW));
    setMediaNotificationProvider(
        new DefaultMediaNotificationProvider.Builder(this)
            .setNotificationId(NotificationIds.PLAYBACK)
            .setChannelId("ytui-playback")
            .build());
    prefs = getSharedPreferences("player", MODE_PRIVATE);
    DefaultRenderersFactory renderers =
        new DefaultRenderersFactory(this) {
                  @Override
                  protected void buildVideoRenderers(
                      android.content.Context ctx,
                      int extensionMode,
                      androidx.media3.exoplayer.mediacodec.MediaCodecSelector selector,
                      boolean fallback,
                      Handler events,
                      androidx.media3.exoplayer.video.VideoRendererEventListener listener,
                      long joiningMs,
                      java.util.ArrayList<Renderer> renderers) {
                    if (!emulatorFixture()) {
                      super.buildVideoRenderers(
                          ctx,
                          extensionMode,
                          selector,
                          fallback,
                          events,
                          listener,
                          joiningMs,
                          renderers);
                      return;
                    }
                    // Goldfish can migrate zero host color-buffer IDs from a
                    // placeholder to a TextureView even with the C2 software
                    // codec. Its offline fixture must initialize against the
                    // actual surface and recreate on surface changes. Physical
                    // devices/release builds keep Media3's standard renderer.
                    renderers.add(
                        new androidx.media3.exoplayer.video.MediaCodecVideoRenderer(
                            ctx, selector, joiningMs, fallback, events, listener, 50) {
                          @Override
                          protected boolean shouldUsePlaceholderSurface(
                              androidx.media3.exoplayer.mediacodec.MediaCodecInfo codec) {
                            return false;
                          }

                          @Override
                          protected boolean shouldUseDetachedSurface(
                              androidx.media3.exoplayer.mediacodec.MediaCodecInfo codec) {
                            return false;
                          }

                          @Override
                          protected boolean codecNeedsSetOutputSurfaceWorkaround(String name) {
                            return true;
                          }
                        });
                  }

                  @Override
                  protected androidx.media3.exoplayer.audio.AudioSink buildAudioSink(
                      android.content.Context ctx, boolean floating, boolean playbackParams) {
                    return new androidx.media3.exoplayer.audio.DefaultAudioSink.Builder(ctx)
                        .setAudioProcessors(
                            new androidx.media3.common.audio.AudioProcessor[] {
                              new EqualizerProcessor(), new AudioTap()
                            })
                        .setEnableFloatOutput(false)
                        .setEnableAudioTrackPlaybackParams(playbackParams)
                        // Report when output really starts advancing; without it media3 1.8
                        // can signal late, after the AudioTrack has already been playing.
                        .setEnableOnAudioPositionAdvancingFix(true)
                        .setAudioTrackProvider(new QuickStartAudioTrackProvider())
                        .build();
                  }
                }.setEnableDecoderFallback(true)
                    .setMediaCodecSelector(
                        (mime, secure, tunneling) -> {
                          java.util.List<androidx.media3.exoplayer.mediacodec.MediaCodecInfo>
                              decoders =
                                  androidx.media3.exoplayer.mediacodec.MediaCodecSelector.DEFAULT
                                      .getDecoderInfos(mime, secure, tunneling);
                          // Goldfish's host-FFmpeg AVC bridge can report decoded frames
                          // backed by invalid color-buffer IDs under software GPUs.
                          // Offline fixtures use Android's real software codec instead;
                          // normal apps/devices keep the default hardware selection.
                          if (emulatorFixture() && mime.startsWith("video/")) {
                            java.util.List<androidx.media3.exoplayer.mediacodec.MediaCodecInfo>
                                software = new java.util.ArrayList<>();
                            for (androidx.media3.exoplayer.mediacodec.MediaCodecInfo decoder :
                                decoders)
                              if (decoder.name.startsWith("c2.android.")
                                  || decoder.name.startsWith("OMX.google.")) software.add(decoder);
                            if (!software.isEmpty()) return software;
                          }
                          return decoders;
                        });
    preloadBuilder =
        new androidx.media3.exoplayer.source.preload.DefaultPreloadManager.Builder(
                this,
                rank -> androidx.media3.exoplayer.source.preload.DefaultPreloadManager
                    .PreloadStatus.specifiedRangeLoaded(250))
            .setRenderersFactory(renderers)
            .setLoadControl(new DefaultLoadControl.Builder()
                .setBufferDurationsMs(
                    PlaybackPolicy.MIN_BUFFER_MS,
                    PlaybackPolicy.MAX_BUFFER_MS,
                    PlaybackPolicy.START_BUFFER_MS,
                    PlaybackPolicy.REBUFFER_MS)
                .build());
    player = preloadBuilder.buildExoPlayer();
    wake = new PlaybackWake(this);
    // Shuffle is the queue's choice of the next item. The player only ever holds the current item
    // and that choice, which must follow in this order even while shuffle is on.
    player.setShuffleOrder(new ShuffleOrder.UnshuffledShuffleOrder(0));
    // Build the preload manager only for an eligible, byte-warmed candidate.
    player.setAudioAttributes(
        new AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build(),
        true);
    player.setHandleAudioBecomingNoisy(true);
    player.setWakeMode(C.WAKE_MODE_NETWORK);
    player.setVideoFrameMetadataListener(
        (presentationTimeUs, releaseTimeNs, format, mediaFormat) ->
            MediaBridge.videoFrames.incrementAndGet());
    player.setVolume(PlaybackLifecycle.savedVolume(prefs));
    player.setPlaybackSpeed(prefs.getFloat("speed", 1f));
    player.addAnalyticsListener(
        new androidx.media3.exoplayer.analytics.AnalyticsListener() {
          @Override
          public void onRenderedFirstFrame(EventTime time, Object output, long at) {
            JSONObject media = currentRequest.optJSONObject("media");
            if (firstFrameMs == 0
                && at >= startupAt
                && media != null
                && time.windowIndex >= 0
                && time.windowIndex < time.timeline.getWindowCount()
                && time.timeline
                    .getWindow(time.windowIndex, new Timeline.Window())
                    .mediaItem
                    .mediaId
                    .equals(media.optString("url"))) {
              firstFrameMs = Math.max(1, at - startupAt);
              StartupTimings.stage(startupToken, "decoder", firstFrameMs);
              if (!currentRequest.optBoolean("preview")) {
                try {
                  recordHealth(
                      new JSONObject()
                          .put("kind", "start")
                          .put("category", "ok")
                          .put("duration_ms", Math.min(firstFrameMs, 600_000L)));
                } catch (JSONException ignored) {
                }
              }
              publish();
            }
          }

          @Override
          public void onVideoDecoderInitialized(
              EventTime time, String name, long at, long duration) {
            if (at >= startupAt && StartupTimings.total(startupToken) < 0) {
              StartupTimings.stage(startupToken, "codec", at - startupAt);
              StartupTimings.stage(startupToken, "codec_init", duration);
            }
          }

          @Override
          public void onAudioDecoderInitialized(
              EventTime time, String name, long at, long duration) {
            if (at >= startupAt && StartupTimings.total(startupToken) < 0) {
              StartupTimings.stage(startupToken, "audio_codec", at - startupAt);
              StartupTimings.stage(startupToken, "audio_codec_init", duration);
            }
          }

          @Override
          public void onAudioPositionAdvancing(EventTime time, long playoutStartSystemTimeMs) {
            // Reject delayed events from a timeline replaced by a newer selection.
            if (currentRequest.optBoolean("audio") && time.realtimeMs >= startupAt
                && time.windowIndex == player.getCurrentMediaItemIndex()
                && time.timeline.equals(player.getCurrentTimeline())) {
              // The callback reaches this (main) thread after the output began; the supplied
              // playout start is wall time, so map it onto the monotonic clock. Media3 raises
              // the event only once the device's AudioTrack timestamp advances, or after it
              // stopped waiting for one (500 ms), and derives the playout start back from the
              // played position. The raise time is that detection delay, not the output, so
              // only the handoff bounds the start from below.
              long now = SystemClock.elapsedRealtime();
              long playout = now - Math.max(0, System.currentTimeMillis() - playoutStartSystemTimeMs);
              StartupTimings.audioOutput(startupToken, Math.min(now, Math.max(playout, startupAt)));
              if (BuildConfig.DEBUG)
                android.util.Log.d("AudioStart", "raised_ms=" + (time.realtimeMs - startupAt)
                    + " playout_ms=" + (playout - startupAt) + " delivered_ms=" + (now - startupAt));
            }
          }
        });
    controlsPlayer = new ControlsPlayer(player);
    session =
        new MediaSession.Builder(
                this,
                sessionPlayer =
                    new LiveMetadataPlayer(player) {
                      @Override
                      protected com.google.common.util.concurrent.ListenableFuture<?>
                          handleSetPlayWhenReady(boolean ready) {
                        pausedByUser = !ready;
                        if (ready && player.getPlaybackState() == Player.STATE_ENDED)
                          player.seekTo(0);
                        return super.handleSetPlayWhenReady(ready);
                      }

                      @Override
                      protected com.google.common.util.concurrent.ListenableFuture<?> handleStop() {
                        stopAndClear();
                        return com.google.common.util.concurrent.Futures.immediateVoidFuture();
                      }

                      @Override
                      protected State getState() {
                        State state = super.getState();
                        return state
                            .buildUpon()
                            .setAvailableCommands(
                                state
                                    .availableCommands
                                    .buildUpon()
                                    .add(Player.COMMAND_SEEK_TO_NEXT)
                                    .add(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
                                    .add(Player.COMMAND_SEEK_TO_PREVIOUS)
                                    .add(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
                                    .build())
                            .build();
                      }

                      @Override
                      protected com.google.common.util.concurrent.ListenableFuture<?> handleSeek(
                          int index, long position, int command) {
                        switch (command) {
                          case Player.COMMAND_SEEK_TO_NEXT:
                          case Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM:
                            PlaybackService.this.next();
                            break;
                          case Player.COMMAND_SEEK_TO_PREVIOUS:
                            PlaybackService.this.previous();
                            break;
                          case Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM:
                            PlaybackService.this.navigate(true);
                            break;
                          default:
                            return super.handleSeek(index, position, command);
                        }
                        return com.google.common.util.concurrent.Futures.immediateVoidFuture();
                      }
                    })
            .setBitmapLoader(new CacheBitmapLoader(artwork = new SessionArtwork(this)))
            .setSessionActivity(
                PendingIntent.getActivity(
                    this,
                    0,
                    new Intent(this, RustActivity.class).setAction("dev.ytui.OPEN_PLAYER"),
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
            .build();
    audio = getSystemService(android.media.AudioManager.class);
    outputCallback =
        new android.media.AudioDeviceCallback() {
          @Override
          public void onAudioDevicesAdded(android.media.AudioDeviceInfo[] added) {
            publish();
          }

          @Override
          public void onAudioDevicesRemoved(android.media.AudioDeviceInfo[] removed) {
            // A chosen device that disconnects returns playback to the system route.
            if (preferredOutput != null)
              for (android.media.AudioDeviceInfo device : removed)
                if (device.getId() == preferredOutput.getId()) {
                  preferredOutput = null;
                  player.setPreferredAudioDevice(null);
                }
            publish();
          }
        };
    audio.registerAudioDeviceCallback(outputCallback, handler);
    player.addListener(
        new Player.Listener() {
          @Override
          public void onMediaMetadataChanged(MediaMetadata metadata) {
            if (!isLive()) return;
            JSONObject media = currentRequest.optJSONObject("media");
            String title = PlaybackPolicy.liveTitle(metadata.title);
            if (!title.isEmpty() && media != null && !title.equals(media.optString("title").trim()))
              setLiveTitle(title);
          }

          @Override
          public void onMetadata(Metadata metadata) {
            for (int i = 0; i < metadata.length(); i++) {
              if (metadata.get(i) instanceof androidx.media3.extractor.metadata.icy.IcyInfo icy
                  && icy.title != null) setLiveTitle(icy.title);
            }
          }

          @Override
          public void onTimelineChanged(Timeline timeline, int reason) {
            markLiveFromTimeline();
          }

          @Override
          public void onVideoSizeChanged(VideoSize size) {
            if (size.width < 1 || size.height < 1) return;
            MediaBridge.videoWidth = Math.max(1, size.width);
            MediaBridge.videoHeight = Math.max(1, size.height);
            synchronized (MediaBridge.class) {
              if (MediaBridge.texture != null)
                MediaBridge.texture.setDefaultBufferSize(
                    MediaBridge.videoWidth, MediaBridge.videoHeight);
            }
            publish();
          }

          @Override
          public void onPositionDiscontinuity(
              Player.PositionInfo oldPosition, Player.PositionInfo newPosition, int reason) {
            if (reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION
                && newPosition.mediaItemIndex != oldPosition.mediaItemIndex)
              transitionedAtMs = oldPosition.positionMs;
            // Repeat-one restarts the item without ENDED: an end-of-track timer pauses here.
            if (reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION
                && !currentRequest.optBoolean("preview")
                && sleep.itemEnded()) {
              pausedByUser = true;
              player.pause();
            }
            if (reason == Player.DISCONTINUITY_REASON_SEEK) checkpoint(true);
            publish();
          }

          @Override
          public void onMediaItemTransition(MediaItem item, int reason) {
            if (upNext == null || player.getCurrentMediaItemIndex() != 1) return;
            adoptNext(reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO);
          }

          @Override
          public void onCues(androidx.media3.common.text.CueGroup cues) {
            StringBuilder text = new StringBuilder();
            for (androidx.media3.common.text.Cue cue : cues.cues) {
              if (cue.text != null) {
                if (text.length() > 0) text.append("\n");
                text.append(cue.text);
              }
            }
            captionText = text.toString();
            publish();
          }

          @Override
          public void onPlayerError(PlaybackException e) {
            // Errors from the item being left must not cancel a newer Next/Previous intent.
            if (navigationPending || streamRefreshing) return;
            renewRetryBudgets();
            StringBuilder trace = new StringBuilder(e.getErrorCodeName()).append("\n");
            Throwable cause = e;
            for (int i = 0; cause != null && i < 4; i++, cause = cause.getCause()) {
              trace.append(cause.getClass().getName()).append("\n");
              StackTraceElement[] stack = cause.getStackTrace();
              for (int j = 0; j < Math.min(stack.length, 8); j++)
                trace.append(stack[j]).append("\n");
            }
            errorTrace = trace.toString();
            // Paused too long on a live stream: its window moved past the position. Rejoin at
            // the live edge with the same stream instead of reporting a failure.
            if (e.errorCode == PlaybackException.ERROR_CODE_BEHIND_LIVE_WINDOW
                && liveBehindRecoveries < 3) {
              liveBehindRecoveries++;
              player.seekToDefaultPosition();
              player.prepare();
              return;
            }
            // The following item failed to load while this one played out: this one is done.
            if (upNext != null && !isLive() && nearEnd()) {
              dropNext();
              finished(currentRequest.optJSONObject("media"), player.getDuration());
              advance();
              return;
            }
            if (!isLive()
                && youtubeStream()
                && PlaybackPolicy.refreshableStatus(httpStatus(e))
                && streamRefreshCount == 0) {
              refreshStream();
              return;
            }
            if (recoverItem(e)) return;
            if (!rateLimited(e) && skipBrokenItem()) return;
            pendingStart = navigationPending = waitingForContext = false;
            queuedNext = 0;
            if (isLive() && !rateLimited(e) && reconnectCount < 3) {
              reconnect();
            } else {
              StartupTimings.ended(startupToken, "failed", SystemClock.elapsedRealtime());
              // The engine classifies this text into a category and discards it.
              try {
                recordHealth(
                    new JSONObject()
                        .put("kind", "error")
                        .put(
                            "error_text",
                            e.getErrorCodeName()
                                + (httpStatus(e) == 0 ? "" : " HTTP " + httpStatus(e))
                                + (e.getMessage() == null ? "" : " " + e.getMessage())));
              } catch (JSONException ignored) {
              }
              error =
                  rateLimited(e)
                      ? "Service rate limit; wait before retrying"
                      : waitsForNetwork(e) ? NO_CONNECTION
                      : "Playback failed ("
                          + (httpStatus(e) == 0 ? e.getErrorCodeName() : "HTTP " + httpStatus(e))
                          + "). Tap Play to retry or Next to skip.";
              publish();
              if (networkResume.failed(e.errorCode, !pausedByUser, SystemClock.elapsedRealtime()))
                handler.post(PlaybackService.this::continueAfterNetworkLoss);
            }
          }

          @Override
          public void onPlaybackStateChanged(int state) {
            if (state == Player.STATE_READY) {
              liveBehindRecoveries = 0;
              recovering = false;
            }
            if (state == Player.STATE_READY)
              StartupTimings.stage(
                  startupToken, "ready", SystemClock.elapsedRealtime() - startupAt);
            if (state == Player.STATE_ENDED) {
              if (navigationPending || streamRefreshing) return;
              if (currentRequest.optBoolean("preview")) {
                finishPreview();
              } else if (isLive()) {
                renewRetryBudgets();
                if (reconnectCount < 3) reconnect();
                else {
                  error = "Live stream disconnected; reconnect limit reached";
                  publish();
                }
              } else if (player.getCurrentPosition() > 0
                  && (player.getDuration() <= 0
                      || player.getCurrentPosition() >= player.getDuration() - 2000)) {
                finished(currentRequest.optJSONObject("media"), player.getDuration());
                // "End of this track" stops here instead of advancing.
                if (sleep.itemEnded()) {
                  pausedByUser = true;
                  player.pause();
                } else advance();
              } else {
                error = "Stream ended before completion; retry the connection";
                publish();
              }
            }
            scheduleTicker();
            publish();
          }

          @Override
          public void onIsPlayingChanged(boolean playing) {
            if (playing) {
              sourcePlayed = true;
              recovering = false;
              // Data arrived again: a later outage gets the full time to recover.
              if (!currentRequest.optBoolean("preview")) advance.played();
              // A stream refresh or a quality change replaced the playlist: prepare the next
              // item again, or this item would end in a gap.
              if (!pendingStart && playbackRecorded && upNext == null && nextChoice == null)
                refreshPrefetch();
            }
            if (playing
                && player.isPlaying()
                && player.getPlaybackState() == Player.STATE_READY
                && pendingStart) {
              recordStarted();
            }
            scheduleTicker();
            if (!playing) checkpoint(true);
            // While the UI is hidden only this listener sees play-state changes.
            if (!MediaBridge.uiVisible) SyncLifecycle.playing(playing);
            publish();
          }

          @Override
          public void onPlayWhenReadyChanged(boolean playWhenReady, int reason) {
            scheduleTicker();
            if (playWhenReady) return;
            // Headphones unplugged, or another app took the sound: nothing may start by itself.
            if (reason == Player.PLAY_WHEN_READY_CHANGE_REASON_AUDIO_BECOMING_NOISY
                || reason == Player.PLAY_WHEN_READY_CHANGE_REASON_AUDIO_FOCUS_LOSS
                || reason == Player.PLAY_WHEN_READY_CHANGE_REASON_SUPPRESSED_TOO_LONG) {
              pausedByUser = true;
              publish();
            }
            // Store where the pause happened. Posted, so a seek that belongs to the same
            // handoff (preview restore, quality change) is applied first.
            long version = generation;
            handler.post(
                () -> {
                  if (version == generation && !player.getPlayWhenReady()) savePosition();
                });
          }
        });
    worker.execute(
        () -> {
          try {
            JSONObject config = rpc(new JSONObject().put("op", "settings"));
            handler.post(
                () -> {
                  try {
                    command(new JSONObject().put("op", "settings").put("config", config));
                  } catch (Exception ignored) {
                  }
                });
          } catch (Exception ignored) {
          }
        });
    serviceSetupMs = SystemClock.elapsedRealtime() - setupAt;
    initialized = true;
  }

  private void setLiveTitle(CharSequence raw) {
    if (!isLive()) return;
    String title = PlaybackPolicy.liveTitle(raw);
    if (title.equals(streamTitle)) return;
    streamTitle = title;
    streamMetadataUpdates++;
    sessionPlayer.metadataChanged();
    publish();
  }

  /**
   * Keep per-surface frame events synchronous for PlayerView's shutter/texture lifecycle. The
   * session's snapshot adapter remains responsible for external metadata/controllers.
   */
  private final class ControlsPlayer extends ForwardingPlayer {
    ControlsPlayer(Player delegate) {
      super(delegate);
    }

    @Override
    public Player.Commands getAvailableCommands() {
      return super.getAvailableCommands()
          .buildUpon()
          .add(Player.COMMAND_SEEK_TO_NEXT)
          .add(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
          .add(Player.COMMAND_SEEK_TO_PREVIOUS)
          .add(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
          .build();
    }

    @Override
    public boolean isCommandAvailable(int command) {
      return getAvailableCommands().contains(command);
    }

    // A live window's position can pass its duration between playlist refreshes; the
    // controller would print it as "1:00:28 / 1:00:00".
    @Override
    public long getCurrentPosition() {
      long position = super.getCurrentPosition();
      return LivePosition.live(this) ? LivePosition.clamp(position, getDuration()) : position;
    }

    @Override
    public long getContentPosition() {
      long position = super.getContentPosition();
      return LivePosition.live(this) ? LivePosition.clamp(position, getContentDuration()) : position;
    }

    @Override
    public void play() {
      setPlayWhenReady(true);
    }

    @Override
    public void pause() {
      setPlayWhenReady(false);
    }

    @Override
    public void setPlayWhenReady(boolean ready) {
      pausedByUser = !ready;
      if (ready && player.getPlaybackState() == Player.STATE_ENDED) player.seekTo(0);
      super.setPlayWhenReady(ready);
    }

    @Override
    public void stop() {
      stopAndClear();
    }

    @Override
    public void seekToNext() {
      PlaybackService.this.next();
    }

    @Override
    public void seekToNextMediaItem() {
      PlaybackService.this.next();
    }

    @Override
    public void seekToPrevious() {
      PlaybackService.this.previous();
    }

    @Override
    public void seekToPreviousMediaItem() {
      navigate(true);
    }
  }

  // MediaItem's fixed station title takes precedence in ExoPlayer metadata.
  // Overlay timed ICY information for session consumers without replacing the
  // source, restarting audio, or changing the station's durable media identity.
  private class LiveMetadataPlayer extends ForwardingSimpleBasePlayer {
    LiveMetadataPlayer(Player delegate) {
      super(delegate);
    }

    void metadataChanged() {
      invalidateState();
    }

    @Override
    protected State getState() {
      State state = super.getState();
      if (isLive() && !streamTitle.isEmpty() && !state.timeline.isEmpty()) {
        return state
            .buildUpon()
            .setPlaylist(
                state.timeline,
                state.currentTracks,
                state.currentMetadata.buildUpon().setTitle(streamTitle).build())
            .build();
      }
      return state;
    }
  }

  @Override
  public MediaSession onGetSession(MediaSession.ControllerInfo controller) {
    return session;
  }

  private final java.util.ArrayDeque<Runnable> startupCommands = new java.util.ArrayDeque<>();
  private boolean startupWaiting;

  @Override
  public int onStartCommand(Intent intent, int flags, int id) {
    if (intent == null) {
      stopSelf(id);
      return START_NOT_STICKY;
    }
    if (!EngineStartup.current.isReady() || startupWaiting) {
      // A process-cold startForegroundService still has its OS deadline while
      // initialization runs. Retain the same session token through handoff.
      if ("play".equals(intent.getAction()))
        startForeground(NotificationIds.PLAYBACK,
            new android.app.Notification.Builder(this, "ytui-playback")
                .setSmallIcon(R.drawable.ic_vidcue_notification)
                .setContentTitle("Preparing playback")
                .setStyle(new android.app.Notification.MediaStyle().setMediaSession(session.getPlatformToken()))
                .setOnlyAlertOnce(true).build());
      startupCommands.addLast(() -> {
        if (EngineStartup.current.isReady()) onStartCommand(intent, flags, id);
        else {
          stopForeground(STOP_FOREGROUND_REMOVE);
          stopSelf(id);
        }
      });
      if (!startupWaiting) {
        startupWaiting = true;
        EngineStartup.current.whenFinished(() -> MediaBridge.main.post(() -> {
          if (current != this) { startupCommands.clear(); return; }
          startupWaiting = false;
          while (!startupCommands.isEmpty()) startupCommands.removeFirst().run();
        }));
      }
      return START_NOT_STICKY;
    }
    lastStartId = id;
    if ("warm".equals(intent.getAction())) {
      if (currentRequest.optJSONObject("media") == null) {
        if (!MediaBridge.uiVisible) releaseIdle();
      }
      // Do not register a session/notification or start a ticker for idle prep.
      return START_NOT_STICKY;
    }
    boolean startsPlayback = "play".equals(intent.getAction());
    if (startsPlayback) {
      JSONObject request = null;
      try {
        // The external session must leave EMPTY before notification updates run.
        // Otherwise System UI can remove the preparation notification and send
        // a delayed Stop to the newly playing session.
        request = new JSONObject(intent.getStringExtra("request"));
        play(request);
        sessionPlayer.metadataChanged();
        // Direct app playback has no controller bind to register the session.
        // Register only now, so its first notification update sees BUFFERING
        // rather than the empty onCreate state.
        if (!getSessions().contains(session)) addSession(session);
        // Media3 only goes foreground for a playing/buffering player. If the UI left
        // between the bridge's policy check and here (Home, screen off), play() kept the
        // item paused and startForegroundService's promise would never be kept: Android
        // then kills the app (ForegroundServiceDidNotStartInTimeException). Settle it.
        if (pausedByUser) {
          startForeground(
              NotificationIds.PLAYBACK,
              new android.app.Notification.Builder(this, "ytui-playback")
                  .setSmallIcon(R.drawable.ic_vidcue_notification)
                  .setContentTitle("Playback paused")
                  .setOnlyAlertOnce(true)
                  .build());
          stopForeground(STOP_FOREGROUND_REMOVE);
        }
      } catch (Exception e) {
        error = "Invalid playback request";
        long rejectedToken = request == null ? 0 : request.optLong("startup_token");
        StartupTimings.ended(rejectedToken, "failed", SystemClock.elapsedRealtime());
        MediaBridge.event("playback_start_failed", error, Long.toString(rejectedToken), 0);
        publish();
        // stopSelf alone does not discharge startForegroundService's promise:
        // Android can crash the process immediately when it tears this service
        // down. Settle that obligation only on this exceptional path, then
        // remove the notification. Successful playback stays owned by Media3.
        startForeground(
            NotificationIds.PLAYBACK,
            new android.app.Notification.Builder(this, "ytui-playback")
                .setSmallIcon(R.drawable.ic_vidcue_notification)
                .setContentTitle("Playback could not start")
                .setOnlyAlertOnce(true)
                .build());
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelfResult(id);
        return START_NOT_STICKY;
      }
    }
    // Media3 owns the notification and foreground lifecycle. A hand-built
    // notification can be posted before its asynchronous controller connects;
    // an early default refresh then removes it and System UI sends Stop to
    // the new session. Let the connected controller publish the first one.
    return super.onStartCommand(intent, flags, id);
  }

  static void validateRequest(JSONObject request) throws JSONException {
    JSONObject media = request.getJSONObject("media"), stream = request.getJSONObject("stream");
    if (media.isNull("url")
        || media.getString("url").trim().isEmpty()
        || stream.isNull("url")
        || stream.getString("url").trim().isEmpty())
      throw new JSONException("Missing playback URL");
  }

  void play(JSONObject request) throws JSONException {
    validateRequest(request);
    // Resolution is finished: hand cached bytes to the foreground reader and
    // stop speculative prefix I/O competing with initial audio/video buffering.
    // Cancellation retains completed cache spans and Rust stream leases.
    PreparedSource prepared = takePreparedSource(request);
    PlaybackCache.cancel();
    if (request.optBoolean("preview")
        && previewRestore == null
        && currentRequest.optJSONObject("media") != null) {
      previewRestore = currentRequest;
      previewPosition = player.getCurrentPosition();
      previewPlaying = player.getPlayWhenReady();
      previewPendingStart = pendingStart;
      previewRecorded = playbackRecorded;
    } else if (!request.optBoolean("preview")) {
      previewRestore = null;
    }
    if (!request.optBoolean("reconnect")) {
      // The item being left keeps where it was for a later resume.
      savePosition();
      reconnectCount = 0;
      liveBehindRecoveries = 0;
      streamRefreshCount = 0;
      playbackRecorded = false;
      // A pause, an unplugged headphone or the sleep timer during an automatic lookup counts.
      pausedByUser =
          request.optBoolean("automatic") && (pausedByUser || !player.getPlayWhenReady());
      if (!request.optBoolean("automatic")) advance.played();
    }
    if (!PlaybackPolicy.mayAutoPlay(
        MediaBridge.uiVisible,
        MobileSettings.enabled("background_playback"),
        request.optBoolean("preview"))) pausedByUser = true;
    String nextContext = request.isNull("context_id") ? "" : request.optString("context_id");
    boolean sameContext = nextContext.equals(activeContext);
    if (!sameContext && !request.optBoolean("preview")) {
      cancelContextJobs();
      activeContext = nextContext;
      contextReady = contextPreparing = waitingForContext = false;
      queuedNext = 0;
    }
    // A preview must not invalidate the interrupted collection.
    if (!request.optBoolean("preview")) NativeBridge.activateContext(nextContext);
    // setMediaSource below replaces the whole playlist.
    upNext = null;
    upNextUrl = "";
    acceptItem(request);
    JSONObject stream = request.getJSONObject("stream"), media = request.getJSONObject("media");
    StartupTimings.sourceCache(startupToken, prepared != null);
    if (prepared != null)
      StartupTimings.presentation(startupToken, playbackQuality, sourceTransport(request));
    MediaSource source;
    if (prepared != null) {
      source = prepared.source;
      captionKinds.clear();
      captionKinds.putAll(prepared.captions);
    } else source = buildMediaSource(request, startupToken, startupAt, captionKinds, null);
    int audioContent = PlaybackLifecycle.contentType(request.optBoolean("audio", true));
    if (audioContent != audioContentType) {
      audioContentType = audioContent;
      player.setAudioAttributes(
          new AudioAttributes.Builder()
              .setUsage(C.USAGE_MEDIA)
              .setContentType(audioContent)
              .build(),
          true);
    }
    player.setMediaSource(source);
    if (request.has("start_position_ms") && !isLive())
      player.seekTo(Math.max(0, request.optLong("start_position_ms")));
    // Next must remain usable even if this item never reaches READY/playing.
    if (!request.optBoolean("preview")) prepareContext(request.optJSONObject("context"));
    player.prepare();
    restartTicker();
    if (pausedByUser) player.pause();
    else player.play();
    if (request.optBoolean("preview")) {
      long version = generation;
      player.setVolume(0f);
      handler.postDelayed(
          () -> {
            if (version == generation) finishPreview();
          },
          10000);
    } else player.setVolume(PlaybackLifecycle.savedVolume(prefs));
    long version = generation;
    worker.execute(
        () -> {
          try {
            if (request.optBoolean("resume") && !request.has("start_position_ms")) {
              long ms = -1;
              try {
                ms =
                    rpc(new JSONObject().put("op", "position").put("url", media.optString("url")))
                        .optLong("milliseconds");
              } catch (Exception unavailable) {
                // Start from the beginning; the item can still store new positions.
              }
              // Automatic resume (desktop parity) ignores positions near the start;
              // finished items were reset to 0 at their end.
              long target = PlaybackLifecycle.resumeTarget(ms, request.optBoolean("auto_resume"));
              handler.post(
                  () -> {
                    if (version != generation) return;
                    resumePending = false;
                    if (target >= 0) player.seekTo(target);
                  });
            }
            if (!PlaybackLifecycle.fetchesSponsorMarks(
                request.optBoolean("offline"), request.optBoolean("local"), media.optString("url")))
              return;
            fetchMarks(media, version);
          } catch (Exception ignored) {
          }
        });
    publish();
  }

  private void fetchMarks(JSONObject media, long version) throws Exception {
    JSONArray marks = rpcArray(new JSONObject().put("op", "sponsor").put("media", media));
    handler.post(
        () -> {
          if (version == generation && !"off".equals(sponsorMode)) sponsors = marks;
        });
  }

  /** Bookkeeping for an item that becomes the current one, however the player got to it. */
  private void acceptItem(JSONObject request) throws JSONException {
    generation++;
    networkResume.cancel();
    startupAt = SystemClock.elapsedRealtime();
    firstFrameMs = startMs = 0;
    sourcePlayed = false;
    if (startupToken != request.optLong("startup_token"))
      StartupTimings.ended(startupToken, "cancelled", startupAt);
    currentRequest = request;
    failedNavigation = null;
    streamRefreshing = false;
    startupToken = request.optLong("startup_token");
    StartupTimings.handoff(startupToken, startupAt);
    StartupTimings.stage(startupToken, "service_setup", serviceSetupMs);
    pendingStart = !request.optBoolean("preview");
    resumePending = request.optBoolean("resume") && !request.has("start_position_ms");
    navigationPending = false;
    playbackQuality = request.optString("quality", playbackQuality);
    error = "";
    errorTrace = "";
    streamTitle = "";
    streamMetadataUpdates = 0;
    captionText = "";
    skipUntil = 0;
    lastSkipped = -1;
    sponsors = new JSONArray();
    JSONObject stream = request.getJSONObject("stream"), media = request.getJSONObject("media");
    if (stream.optBoolean("live")) media.put("live", true);
    pendingQueueUrl = request.optBoolean("queued") ? media.optString("url") : "";
    nextChoice = null;
    recovering = false;
    preloadRetries = 0;
    cancelRetry();
  }

  private static String sourceTransport(JSONObject request) {
    JSONObject stream = request.optJSONObject("stream");
    if (request.optBoolean("offline")) return "offline";
    if (stream == null) return "unknown";
    String dash = stream.optString("dash_manifest"), hls = stream.optString("hls_master");
    if (!dash.isEmpty() && dash.length() <= 65536) return "dash-indexed";
    if (!hls.isEmpty() && hls.length() <= 65536) return "hls-chunkless";
    int type = androidx.media3.common.util.Util.inferContentTypeForUriAndMimeType(
        android.net.Uri.parse(stream.optString("url")), null);
    return type == C.CONTENT_TYPE_HLS ? "hls" : type == C.CONTENT_TYPE_DASH ? "dash" : "progressive";
  }

  private MediaSource buildMediaSource(
      JSONObject request, long token, long startedAt, Map<String, String> sourceCaptions,
      PlaybackHttp.Cancellation sourceNetwork)
      throws JSONException {
    JSONObject stream = request.getJSONObject("stream"), media = request.getJSONObject("media");
    HttpDataSource.Factory http = PlaybackHttp.factory(headers(stream.optJSONObject("headers")), sourceNetwork);
    DataSource.Factory upstream =
        request.optBoolean("offline")
            ? OfflineStore.offlineFactory()
            : request.optBoolean("local") || media.optBoolean("live") || stream.optBoolean("live")
                ? new androidx.media3.datasource.DefaultDataSource.Factory(this, http)
                : sourceNetwork == null ? PlaybackCache.source(stream)
                    : PlaybackCache.preparedSource(stream, sourceNetwork);
    if (!request.optBoolean("offline")
        && !request.optBoolean("local")
        && !media.optBoolean("live")
        && !stream.optBoolean("live")
        && !request.optBoolean("preview")) registerRenewal(request);
    boolean liveSource = media.optBoolean("live") || stream.optBoolean("live");
    long networkToken = token, networkStart = startedAt;
    java.util.concurrent.atomic.AtomicBoolean responseSeen =
        new java.util.concurrent.atomic.AtomicBoolean();
    java.util.concurrent.atomic.AtomicBoolean byteSeen =
        new java.util.concurrent.atomic.AtomicBoolean();
    DataSource.Factory traced =
        () -> {
          DataSource dataSource = upstream.createDataSource();
          dataSource.addTransferListener(
              new TransferListener() {
                @Override
                public void onTransferInitializing(
                    DataSource source, DataSpec spec, boolean network) {}

                @Override
                public void onTransferStart(DataSource source, DataSpec spec, boolean network) {
                  if (network && responseSeen.compareAndSet(false, true))
                    StartupTimings.stage(
                        networkToken, "net_response", SystemClock.elapsedRealtime() - networkStart);
                  if (network && source instanceof HttpDataSource && MediaHostFailover.servedByBackup(
                      ((HttpDataSource) source).getResponseHeaders()))
                    StartupTimings.edgeBackup(networkToken);
                }

                @Override
                public void onBytesTransferred(
                    DataSource source, DataSpec spec, boolean network, int bytes) {
                  if (network && bytes > 0 && byteSeen.compareAndSet(false, true))
                    StartupTimings.stage(
                        networkToken, "net_byte", SystemClock.elapsedRealtime() - networkStart);
                }

                @Override
                public void onTransferEnd(DataSource source, DataSpec spec, boolean network) {}
              });
          return dataSource;
        };
    DefaultMediaSourceFactory sources =
        new DefaultMediaSourceFactory(
                PlaybackManifestDataSource.factory(
                    traced,
                    request.optBoolean("offline") ? "" : stream.optString("dash_manifest"),
                    request.optBoolean("offline") ? "" : stream.optString("audio_dash_manifest")))
            .setLoadErrorHandlingPolicy(
                new androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy() {
                  @Override
                  public long getRetryDelayMsFor(
                      androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy.LoadErrorInfo
                          info) {
                    // A refused CDN URL was already renewed once by RenewingDataSource;
                    // retrying it with backoff only delays the service's full refresh.
                    // A file that is not there does not appear within seconds either; a live
                    // playlist can.
                    return rateLimited(info.exception)
                            || !liveSource && PlaybackPolicy.goneStatus(httpStatus(info.exception))
                            || StreamRenewal.refused(info.exception)
                                && IndexedRangeDataSource.youtubeCdn(info.loadEventInfo.uri)
                        ? C.TIME_UNSET
                        : super.getRetryDelayMsFor(info);
                  }
                });
    MediaMetadata metadata =
        new MediaMetadata.Builder()
            .setTitle(media.optString("title"))
            .setArtist(media.optString("creator"))
            .setArtworkUri(artwork.register(media))
            .build();
    JSONObject catalog = stream.optJSONObject("catalog");
    JSONArray choices = catalog == null ? null : catalog.optJSONArray("captions");
    // Ordered by use (uploader, spoken-language automatic, translations the user reads)
    // and named readably; see Captions.
    java.util.List<MediaItem.SubtitleConfiguration> captions =
        Captions.configurations(request.optBoolean("offline") ? null : choices, sourceCaptions);
    String hlsMaster = request.optBoolean("offline") ? "" : stream.optString("hls_master");
    String dash = request.optBoolean("offline") ? "" : stream.optString("dash_manifest");
    boolean indexed = !dash.isEmpty() && dash.length() <= 65536;
    // Rust preserves the chosen muxed HLS variant's CODECS in a small in-memory
    // master. Media3 can prepare tracks without first sniffing a media segment.
    // Downloads/offline reads retain their original URIs and cache identities.
    boolean chunkless = !indexed && !hlsMaster.isEmpty() && hlsMaster.length() <= 65536;
    int contentType =
        androidx.media3.common.util.Util.inferContentTypeForUriAndMimeType(
            android.net.Uri.parse(stream.getString("url")), null);
    StartupTimings.presentation(
        token,
        request.optString("quality", "best"),
        request.optBoolean("offline")
            ? "offline"
            : indexed
                ? "dash-indexed"
                : chunkless
                    ? "hls-chunkless"
                    : contentType == C.CONTENT_TYPE_HLS
                        ? "hls"
                        : contentType == C.CONTENT_TYPE_DASH ? "dash" : "progressive");
    String sourceUri =
        indexed
            ? PlaybackManifestDataSource.VIDEO
            : chunkless
                ? "data:application/vnd.apple.mpegurl;base64,"
                    + android.util.Base64.encodeToString(
                        hlsMaster.getBytes(java.nio.charset.StandardCharsets.UTF_8),
                        android.util.Base64.NO_WRAP)
                : stream.getString("url");
    MediaItem main =
        new MediaItem.Builder()
            .setUri(sourceUri)
            .setMimeType(
                indexed ? MimeTypes.APPLICATION_MPD : chunkless ? MimeTypes.APPLICATION_M3U8 : null)
            .setCustomCacheKey(
                indexed || chunkless || stream.isNull("cache_key")
                    ? null
                    : stream.optString("cache_key"))
            .setMediaId(media.optString("url"))
            .setSubtitleConfigurations(captions)
            .setMediaMetadata(metadata)
            .build();
    MediaSource source = sources.createMediaSource(main);
    String audio = stream.optString("audio_url", "");
    String audioDash = request.optBoolean("offline") ? "" : stream.optString("audio_dash_manifest");
    boolean indexedAudio = !audioDash.isEmpty() && audioDash.length() <= 65536;
    if (!indexed && !audio.isEmpty() && !audio.equals("null"))
      source =
          new MergingMediaSource(
              true,
              source,
              sources.createMediaSource(
                  new MediaItem.Builder()
                      .setUri(indexedAudio ? PlaybackManifestDataSource.AUDIO : audio)
                      .setMimeType(indexedAudio ? MimeTypes.APPLICATION_MPD : null)
                      .setCustomCacheKey(
                          indexedAudio || stream.isNull("audio_cache_key")
                              ? null
                              : stream.optString("audio_cache_key"))
                      .build()));
    return source;
  }

  void recordStarted() {
    if (!pendingStart || !player.isPlaying() || currentRequest.optBoolean("preview")) return;
    pendingStart = false;
    playbackRecorded = true;
    checkpoint(true);
    startMs = SystemClock.elapsedRealtime() - startupAt;
    StartupTimings.started(startupToken, SystemClock.elapsedRealtime());
    if (currentRequest.optBoolean("audio")) {
      StartupTimings.output(startupToken, SystemClock.elapsedRealtime(), false);
      try {
        recordHealth(
            new JSONObject()
                .put("kind", "start")
                .put("category", "ok")
                .put("duration_ms", Math.min(Math.max(1, startMs), 600_000L)));
      } catch (JSONException ignored) {
      }
    }
    try {
      JSONObject started = new JSONObject(currentRequest.toString());
      JSONObject acceptedRequest = currentRequest;
      String contextId = contextId();
      if (EngineStartup.current.isReady()) NativeBridge.activateContext(contextId);
      String queuedUrl = pendingQueueUrl;
      pendingQueueUrl = "";
      currentRequest.remove("queued");
      MediaBridge.playbackStore.execute(
          () -> {
            try {
              if (!queuedUrl.isEmpty())
                rpc(
                    new JSONObject()
                        .put("op", "queue_commit")
                        .put("url", queuedUrl)
                        .put("context_id", contextId)
                        .put("context_entry", started.optBoolean("context_entry"))
                        .put("skip_before", started.optBoolean("context_skip")));
              rpc(
                  new JSONObject()
                      .put("op", "history_record")
                      .put("media", started.getJSONObject("media"))
                      .put("index", started.optInt("history_index", -1)));
              MediaBridge.event("history_updated", "");
            } catch (Exception error) {
              MediaBridge.event("error", "Could not save the playback queue/history");
            }
            handler.post(
                () -> {
                  if (current != this || currentRequest != acceptedRequest) return;
                  prepareContext(started.optJSONObject("context"));
                  refreshPrefetch();
                });
          });
    } catch (JSONException error) {
      MediaBridge.event("error", "Could not record the started media");
    }
  }

  String contextId() {
    return currentRequest.isNull("context_id") ? "" : currentRequest.optString("context_id");
  }

  void prepareContext(JSONObject descriptor) {
    if (descriptor == null || contextPreparing || contextReady || contextId().isEmpty()) return;
    String contextId = contextId();
    if (!contextId.equals(descriptor.optString("context_id"))) return;
    contextPreparing = true;
    worker.execute(
        () -> {
          long requestId = java.util.UUID.randomUUID().getMostSignificantBits() & Long.MAX_VALUE;
          contextJobs.add(requestId);
          try {
            JSONObject collection = new JSONObject(descriptor.toString());
            if ("offline_context".equals(collection.optString("op"))
                || "radio_context".equals(collection.optString("op"))) {
              collection.put("request_id", requestId);
              JSONObject response = rpc(collection);
              if (response.optBoolean("prepared"))
                handler.post(() -> contextAvailable(contextId, true));
              return;
            }
            JSONArray seed = collection.optJSONArray("items");
            collection.remove("items");
            if (seed != null) {
              JSONObject response =
                  rpc(
                      new JSONObject()
                          .put("op", "seed_context")
                          .put("context_id", contextId)
                          .put("source_url", collection.optString("source_url"))
                          .put("items", seed));
              if (response.optInt("count") > 0)
                handler.post(() -> contextAvailable(contextId, false));
            }
            collection.put("request_id", requestId);
            JSONObject response = rpc(collection);
            if (response.optBoolean("prepared"))
              handler.post(() -> contextAvailable(contextId, true));
          } catch (Exception error) {
            if (contextJobs.contains(requestId))
              handler.post(
                  () -> {
                    if (current != this || !contextId.equals(contextId())) return;
                    contextPreparing = false;
                    if (!waitingForContext) return;
                    if (navigationAutomatic && !pausedByUser) {
                      switch (advance.failed(error, online(), SystemClock.elapsedRealtime())) {
                        case RETRY:
                          retryLater(
                              () -> {
                                if (!waitingForContext) return;
                                waitingForContext = navigationPending = false;
                                navigate(false, true);
                              });
                          return;
                        case WAIT_FOR_NETWORK:
                          waitForNetwork();
                          return;
                        default:
                          break;
                      }
                    }
                    waitingForContext = false;
                    navigationPending = false;
                    queuedNext = 0;
                    this.error =
                        "Could not load the next items. Retry Next or choose another track.";
                    publish();
                  });
          } finally {
            contextJobs.remove(requestId);
          }
        });
  }

  void contextAvailable(String id, boolean complete) {
    if (current != this || !id.equals(activeContext)) return;
    MediaBridge.event("up_next_changed", "");
    if (complete) {
      contextReady = true;
      contextPreparing = false;
    }
    if (!id.equals(contextId()) || currentRequest.optBoolean("preview")) return;
    refreshPrefetch();
    if (waitingForContext
        || (!navigationPending
            && !isLive()
            && player.getPlaybackState() == Player.STATE_ENDED
            && !pausedByUser)) {
      boolean automatic = !waitingForContext || navigationAutomatic;
      waitingForContext = false;
      navigationPending = false;
      navigate(false, automatic);
    }
  }

  void refreshPrefetch() {
    if (currentRequest.optJSONObject("media") == null
        || currentRequest.optBoolean("preview")
        || isLive()) {
      dropNext();
      PlaybackCache.cancel();
      return;
    }
    String id = contextId(), quality = playbackQuality;
    boolean shuffle = player.getShuffleModeEnabled();
    long version = generation, turn = ++prefetchTurn;
    afterPlaybackStored(
        () -> {
          try {
            JSONObject choice = candidate(false, shuffle, id).put("context_id", id);
            JSONObject media = choice.optJSONObject("media");
            JSONObject saved = media == null ? null
                : savedRequest(media, PlaybackPolicy.audioOnly(media.optString("kind")), quality);
            handler.post(
                () -> {
                  if (current == this && version == generation && turn == prefetchTurn)
                    prepareNext(choice, saved, quality);
                });
          } catch (Exception ignored) {
            /* warming is optional */
          }
        });
  }

  /** Main thread: warm [choice] and line it up behind the current item when that is possible. */
  private void prepareNext(JSONObject choice, JSONObject saved, String quality) {
    JSONObject media = choice.optJSONObject("media");
    if (media == null) {
      nextChoice = null;
      dropNext();
      PlaybackCache.cancel();
      // The last known item is playing. Find what follows now, not after it has gone silent: the
      // rest of the playlist if that failed to load, otherwise related music.
      if (playbackRecorded && !contextPreparing && !waitingForContext && !navigationPending) {
        JSONObject unfinished = contextReady ? null : currentRequest.optJSONObject("context");
        if (unfinished != null) prepareContext(unfinished);
        else prepareRelated();
      }
      return;
    }
    String url = media.optString("url");
    if (upNext != null && !url.equals(upNextUrl)) dropNext();
    nextChoice = choice;
    if (upNext != null) {
      // The same song can now come from another place, such as the playlist instead of the queue.
      try {
        queueFacts(upNext, choice);
      } catch (JSONException impossible) {
        dropNext();
      }
      return;
    }
    if (saved != null) {
      PlaybackCache.cancel();
      appendSaved(saved, quality);
      return;
    }
    if (preparedSource != null
        && preparedSource.ready
        && preparedSource.expires < SystemClock.elapsedRealtime()) PlaybackCache.cancel();
    if (!appendPrepared())
      PlaybackCache.prefetch(media, PlaybackPolicy.audioOnly(media.optString("kind")), quality);
  }

  /** The downloaded copy that plays instead of the stream, or null. Worker thread. */
  private static JSONObject savedRequest(JSONObject media, boolean audio, String quality)
      throws Exception {
    String savedId = media.optString("offline_id");
    if (!savedId.isEmpty() && !savedId.equals("null")) return OfflineStore.offlineRequest(savedId);
    return MobileSettings.enabled("prefer_offline") ? OfflineStore.find(media, audio, quality) : null;
  }

  /**
   * Whether the next item may follow the current one inside the player. Only songs: a video needs
   * its saved position and other audio attributes, and the current item must have been recorded,
   * because its queue entry is committed then.
   */
  private boolean mayAppend(JSONObject next) {
    return upNext == null
        && nextChoice != null
        && nextChoice.optJSONObject("media") != null
        && next.optJSONObject("media") != null
        // A saved copy was looked up for this very choice and may name its file instead.
        && (next.optBoolean("offline")
            || next.optBoolean("local")
            || nextChoice.optJSONObject("media").optString("url")
                .equals(next.optJSONObject("media").optString("url")))
        && next.optBoolean("audio")
        && currentRequest.optBoolean("audio")
        && !currentRequest.optBoolean("preview")
        && !next.optJSONObject("media").optBoolean("live")
        && !isLive()
        && playbackRecorded
        && !pendingStart
        && !navigationPending
        && !streamRefreshing
        && !sleep.pausesAtEndOfTrack()
        && player.getPlayerError() == null
        && player.getMediaItemCount() == 1
        && player.getPlaybackState() != Player.STATE_ENDED;
  }

  /** Puts the prepared source behind the current item. False when it is not ready or not next. */
  private boolean appendPrepared() {
    PreparedSource candidate = preparedSource;
    if (candidate == null || !candidate.ready || !mayAppend(candidate.request)) return false;
    JSONObject request = candidate.request;
    PreparedSource taken = takePreparedSource(request);
    return taken != null && append(request, taken.source, taken.captions);
  }

  private void appendSaved(JSONObject request, String quality) {
    try {
      request.put("audio", request.optBoolean("audio", true)).put("quality", quality);
      if (!mayAppend(request)) return;
      Map<String, String> captions = new HashMap<>();
      append(request, buildMediaSource(request, 0, 0, captions, null), captions);
    } catch (JSONException unusable) {
      // The ordinary path looks the file up again when the current item ends.
    }
  }

  private boolean append(JSONObject request, MediaSource source, Map<String, String> captions) {
    try {
      upNext =
          queueFacts(new JSONObject(request.toString()), nextChoice)
              // Kept until the whole playlist has loaded, so a failed load can be repeated.
              .put("context", contextReady ? null : currentRequest.opt("context"))
              .put("automatic", true);
      upNext.remove("next_item");
      upNextCaptions = captions;
      upNextUrl = nextChoice.getJSONObject("media").optString("url");
      player.addMediaSource(source);
      return true;
    } catch (JSONException impossible) {
      upNext = null;
      return false;
    }
  }

  /** Where the queue has this item from; decides what is committed when it plays. */
  private static JSONObject queueFacts(JSONObject request, JSONObject choice) throws JSONException {
    return request
        .put("queued", choice.optBoolean("queued"))
        .put("history_index", choice.optInt("history_index", -1))
        .put("context_id", choice.optString("context_id"))
        .put("context_entry", choice.optBoolean("context_entry"));
  }

  /** The queue changed its mind: the current item is the only one again. */
  private void dropNext() {
    if (upNext == null) return;
    upNext = null;
    upNextUrl = "";
    if (player.getMediaItemCount() > 1) player.removeMediaItems(1, player.getMediaItemCount());
    PlaybackCache.cancel();
  }

  /** The player moved on to the appended item, by itself or for Next. */
  private void adoptNext(boolean automatic) {
    JSONObject previous = currentRequest, request = upNext;
    upNext = null;
    upNextUrl = "";
    long now = SystemClock.elapsedRealtime();
    try {
      if (automatic) {
        finished(previous.optJSONObject("media"), transitionedAtMs);
        // Next was pressed as the song ended by itself: that is what it asked for.
        queuedNext = 0;
        long timing = StartupTimings.begin(now, false);
        StartupTimings.playerCache(timing, true);
        StartupTimings.byteCache(timing, true);
        request.put("startup_token", timing);
      }
      transitionedAtMs = -1;
      long timing = request.optLong("startup_token");
      StartupTimings.resolved(timing, now, true);
      StartupTimings.route(timing, request.optBoolean("offline") ? "offline"
          : request.getJSONObject("stream").optString("resolution_route", "direct-media"));
      reconnectCount = liveBehindRecoveries = streamRefreshCount = 0;
      playbackRecorded = false;
      acceptItem(request);
      StartupTimings.sourceCache(timing, true);
      StartupTimings.presentation(timing, playbackQuality, sourceTransport(request));
      captionKinds.clear();
      captionKinds.putAll(upNextCaptions);
      player.removeMediaItem(0);
      JSONObject media = request.getJSONObject("media");
      long version = generation;
      if (PlaybackLifecycle.fetchesSponsorMarks(
          request.optBoolean("offline"), request.optBoolean("local"), media.optString("url")))
        worker.execute(
            () -> {
              try {
                fetchMarks(media, version);
              } catch (Exception ignored) {
              }
            });
      gaplessTransitions++;
      restartTicker();
      if (player.isPlaying()) {
        sourcePlayed = true;
        recordStarted();
        // The output never stopped, so no new "position advancing" event follows.
        if (automatic) StartupTimings.audioOutput(timing, now);
      }
      publish();
    } catch (JSONException invalid) {
      navigate(false, true);
    }
  }

  /** Songs that followed the previous one inside the player. */
  long gaplessTransitions;

  /** Next while the following song is already lined up: the player has it, no lookup needed. */
  private boolean skipToAppended() {
    if (upNext == null
        || failedNavigation != null
        || waitingForContext
        || player.getPlayerError() != null
        || player.getMediaItemCount() < 2) return false;
    long timing = StartupTimings.begin(SystemClock.elapsedRealtime(), false);
    StartupTimings.playerCache(timing, true);
    StartupTimings.byteCache(timing, true);
    try {
      // Asked for: if it fails, its error is shown and its queue entry stays.
      upNext.put("startup_token", timing).put("automatic", false);
    } catch (JSONException impossible) {
      return false;
    }
    advance.played();
    savePosition();
    pausedByUser =
        !PlaybackPolicy.mayAutoPlay(
            MediaBridge.uiVisible, MobileSettings.enabled("background_playback"), false);
    player.seekTo(1, 0);
    if (pausedByUser) player.pause();
    else player.play();
    return true;
  }

  /** The item played to its end: it starts from the beginning next time. */
  private void finished(JSONObject media, long duration) {
    PlaybackRecovery.clear();
    if (!historyEnabled || media == null) return;
    positions.execute(
        () -> {
          try {
            JSONObject ended =
                new JSONObject()
                    .put("op", "position")
                    .put("url", media.optString("url"))
                    .put("milliseconds", 0);
            if (duration > 0) ended.put("duration_ms", duration);
            rpc(ended);
          } catch (Exception ignored) {
          }
        });
  }

  private boolean nearEnd() {
    long duration = player.getDuration();
    return duration > 0 && player.getCurrentPosition() >= duration - 3000;
  }

  /** The next item could not be prepared ahead. Try again while the current one still plays. */
  void preloadFailed(String url) {
    JSONObject media = nextChoice == null ? null : nextChoice.optJSONObject("media");
    if (upNext != null || media == null || !url.equals(media.optString("url")) || preloadRetries >= 4)
      return;
    long version = generation, delay = 5_000L << preloadRetries++;
    handler.postDelayed(
        () -> {
          if (current == this && version == generation && upNext == null) refreshPrefetch();
        },
        delay);
  }

  /**
   * The provider says the next item does not exist (any more). It would be skipped when its turn
   * comes; leaving it out now gives the one after it time to prepare, so nothing is heard of it.
   */
  void nextUnavailable(String url) {
    JSONObject choice = nextChoice;
    if (upNext != null
        || choice == null
        || !choice.optBoolean("queued")
        || !url.equals(choice.optJSONObject("media").optString("url"))
        || !advance.skip()) return;
    long version = generation;
    afterPlaybackStored(
        () -> {
          try {
            rpc(
                new JSONObject()
                    .put("op", "queue_commit")
                    .put("url", url)
                    .put("context_id", choice.optString("context_id"))
                    .put("context_entry", choice.optBoolean("context_entry")));
          } catch (Exception kept) {
            return;
          }
          handler.post(
              () -> {
                if (current != this || version != generation) return;
                MediaBridge.event("up_next_changed", "");
                refreshPrefetch();
              });
        });
  }

  static boolean online() {
    android.net.ConnectivityManager connectivity =
        MediaBridge.context.getSystemService(android.net.ConnectivityManager.class);
    return connectivity == null || connectivity.getActiveNetwork() != null;
  }

  JSONObject candidate(boolean previous, boolean shuffle, String id) throws Exception {
    return candidate(previous, shuffle, id, -1);
  }

  JSONObject candidate(boolean previous, boolean shuffle, String id, int fromHistory) throws Exception {
    JSONObject media =
        previous
            ? new JSONObject()
            : rpc(
                new JSONObject()
                    .put("op", "queue_peek")
                    .put("shuffle", shuffle)
                    .put("preferred_url", upNextUrl.isEmpty() ? PlaybackCache.upcomingUrl : upNextUrl));
    boolean queued = media.length() > 0;
    int historyIndex = -1;
    if (media.length() == 0) {
      JSONObject history =
          rpc(
              new JSONObject()
                  .put("op", "history_peek")
                  .put("from_index", fromHistory)
                  .put("direction", previous ? "previous" : "next"));
      if (history.has("media")) {
        media = history.getJSONObject("media");
        historyIndex = history.getInt("index");
      } else if (!previous) {
        media =
            rpc(
                new JSONObject()
                    .put("op", "queue_peek")
                    .put("shuffle", shuffle)
                    .put("context_id", id)
                    .put("preferred_url", upNextUrl.isEmpty() ? PlaybackCache.upcomingUrl : upNextUrl));
        queued = media.length() > 0;
      }
    }
    JSONObject value = new JSONObject().put("queued", queued).put("history_index", historyIndex)
        .put("context_entry", media.optBoolean("context_entry"));
    if (media.length() > 0) value.put("media", media);
    return value;
  }

  void finishPreview() {
    JSONObject restore = previewRestore;
    long position = previewPosition;
    boolean wasPlaying = previewPlaying;
    boolean restorePending = previewPendingStart, restoreRecorded = previewRecorded;
    previewRestore = null;
    try {
      if (restore != null) {
        // Continue the interrupted item as it was: paused stays silent, its start is not
        // recorded again, and no saved-position lookup moves it away from this position.
        pausedByUser =
            !wasPlaying
                || !PlaybackPolicy.mayAutoPlay(
                    MediaBridge.uiVisible, MobileSettings.enabled("background_playback"), false);
        play(PlaybackLifecycle.previewRestoreRequest(restore));
        pendingStart = restorePending;
        playbackRecorded = restoreRecorded;
        player.seekTo(position);
      } else {
        generation++;
        currentRequest.remove("preview");
        pausedByUser = true;
        player.pause();
        player.setVolume(PlaybackLifecycle.savedVolume(prefs));
      }
    } catch (Exception error) {
      player.pause();
      this.error = "Could not restore playback after preview";
    }
    publish();
  }

  static void mergeMetadata(JSONObject media, JSONObject stream) throws JSONException {
    for (String key : new String[] {"title", "creator", "upload_date", "description"}) {
      String value = stream.optString(key);
      if (!value.isEmpty() && !value.equals("null")) media.put(key, value);
    }
    // The stream's cover only fills a gap. Replacing a working cover changed its source after
    // every Next, reset the artwork, and the stream's URL (often a max-resolution image that
    // many uploads lack) could then fail.
    String thumbnail = stream.optString("thumbnail");
    String current = media.optString("thumbnail");
    JSONArray variants = media.optJSONArray("thumbnails");
    if (!thumbnail.isEmpty()
        && !thumbnail.equals("null")
        && (current.isEmpty() || current.equals("null"))
        && (variants == null || variants.length() == 0)) media.put("thumbnail", thumbnail);
    for (String key :
        new String[] {"duration", "view_count", "like_count", "channel_follower_count"}) {
      double value = stream.optDouble(key, -1);
      if (Double.isFinite(value) && value >= 0 && value <= Long.MAX_VALUE)
        media.put(key, (long) value);
    }
  }

  static Map<String, String> headers(JSONObject values) {
    Map<String, String> out = new HashMap<>();
    if (values != null) {
      Iterator<String> names = values.keys();
      while (names.hasNext()) {
        String name = names.next();
        if (Arrays.asList("user-agent", "referer", "origin", "accept", "accept-language")
            .contains(name.toLowerCase(Locale.ROOT))) out.put(name, values.optString(name));
      }
    }
    return out;
  }

  /** Playback health (docs/backend/PROTOCOL.md §7.7): buffered by the engine only when enabled. */
  void recordHealth(JSONObject report) {
    try {
      report.put("op", "health_record");
      positions.execute(
          () -> {
            try {
              rpc(report);
            } catch (Exception ignored) {
            }
          });
    } catch (JSONException | RejectedExecutionException ignored) {
    }
  }

  static JSONObject rpc(JSONObject data) throws Exception {
    EngineStartup.current.await();
    JSONObject response = new JSONObject(NativeBridge.request(data.toString()));
    if (!response.optBoolean("ok")) throw new EngineError(response);
    return response.optJSONObject("data") == null
        ? new JSONObject()
        : response.getJSONObject("data");
  }

  static JSONArray rpcArray(JSONObject data) throws Exception {
    EngineStartup.current.await();
    JSONObject response = new JSONObject(NativeBridge.request(data.toString()));
    if (!response.optBoolean("ok")) throw new EngineError(response);
    return response.getJSONArray("data");
  }

  void command(JSONObject command) throws JSONException {
    switch (command.optString("op")) {
      case "pause":
        if (streamRefreshing) {
          // The fresh stream starts, or stays quiet, as chosen here.
          pausedByUser = !pausedByUser;
          if (pausedByUser) player.pause();
          else player.play();
          break;
        }
        if (recovering) {
          // Shown as playing: this tap means pause. The next one tries again.
          recovering = false;
          cancelRetry();
          generation++;
          pausedByUser = true;
          player.pause();
          break;
        }
        if (player.getPlayerError() != null) {
          pausedByUser = false;
          advance.played();
          if (youtubeStream()) refreshStream();
          else {
            error = "";
            pendingStart = !playbackRecorded;
            player.prepare();
            player.play();
          }
          break;
        }
        pausedByUser = player.getPlayWhenReady();
        if (pausedByUser) player.pause();
        else {
          if (player.getPlaybackState() == Player.STATE_ENDED) player.seekTo(0);
          player.play();
        }
        break;
      case "stop":
        stopAndClear();
        break;
      case "forward":
        player.seekTo(
            liveSeekLimit(
                player.getCurrentPosition() + MobileSettings.integer("seek_seconds") * 1000L));
        break;
      case "back":
        player.seekTo(
            Math.max(
                0, player.getCurrentPosition() - MobileSettings.integer("seek_seconds") * 1000L));
        break;
      case "seek":
        player.seekTo(liveSeekLimit((long) (command.optDouble("seconds") * 1000)));
        break;
      case "go_live":
        if (LivePosition.live(player)) {
          pausedByUser = false;
          LivePosition.goLive(player);
        }
        break;
      case "preview_end":
        finishPreview();
        break;
      case "preview_play_full":
        generation++;
        previewRestore = null;
        currentRequest.remove("preview");
        currentRequest.put("context_id", command.opt("context_id"));
        currentRequest.put("context", command.opt("context"));
        pendingStart = true;
        pausedByUser = false;
        player.setVolume(PlaybackLifecycle.savedVolume(prefs));
        player.seekTo(0);
        player.play();
        if (player.isPlaying()) recordStarted();
        break;
      case "volume":
        if (currentRequest.optBoolean("preview")) break;
        float volume =
            (float)
                Math.max(
                    0, Math.min(1, command.optDouble("value", PlaybackLifecycle.DEFAULT_VOLUME)));
        player.setVolume(volume);
        prefs.edit().putFloat("volume", volume).apply();
        break;
      case "speed":
        if (currentRequest.optBoolean("preview")) break;
        float speed = (float) Math.max(0.25, Math.min(4, command.optDouble("value", 1)));
        heldSpeedRestore = null;
        player.setPlaybackSpeed(speed);
        // A Jam room's rate applies while in the room and is never saved as the user's speed.
        if (!command.optBoolean("transient")) prefs.edit().putFloat("speed", speed).apply();
        break;
      case "speed_restore":
        if (currentRequest.optBoolean("preview")) break;
        heldSpeedRestore = null;
        player.setPlaybackSpeed(prefs.getFloat("speed", 1f));
        break;
      case "speed_hold":
        // Press-and-hold fast playback: temporary, never saved as the user's speed.
        if (command.optBoolean("active")) {
          if (currentRequest.optBoolean("preview") || heldSpeedRestore != null) break;
          heldSpeedRestore = player.getPlaybackParameters().speed;
          player.setPlaybackSpeed(
              Math.max(heldSpeedRestore, MobileSettings.integer("hold_speed") / 100f));
        } else if (heldSpeedRestore != null) {
          player.setPlaybackSpeed(heldSpeedRestore);
          heldSpeedRestore = null;
        }
        break;
      case "quality":
        changeQuality(command.optString("value"));
        break;
      case "audio_language":
        changeAudioLanguage(command.optString("value"));
        break;
      case "next":
        next();
        break;
      case "previous":
        previous();
        break;
      case "repeat":
        player.setRepeatMode(
            player.getRepeatMode() == Player.REPEAT_MODE_OFF
                ? Player.REPEAT_MODE_ONE
                : Player.REPEAT_MODE_OFF);
        break;
      case "shuffle":
        player.setShuffleModeEnabled(!player.getShuffleModeEnabled());
        dropNext();
        PlaybackCache.cancel();
        refreshPrefetch();
        break;
      case "queue_changed":
        refreshPrefetch();
        break;
      case "sponsor_watch":
        skipUntil = (long) (command.optDouble("end") * 1000) + 1;
        player.seekTo((long) (command.optDouble("start") * 1000));
        break;
      case "sleep_cancel":
        sleep.cancel();
        refreshPrefetch();
        break;
      case "sponsor_replay":
        if (lastSkipped >= 0) {
          skipUntil = player.getCurrentPosition() + 1000;
          player.seekTo(lastSkipped);
        }
        break;
      case "settings":
        JSONObject config = command.optJSONObject("config");
        if (config != null) {
          String previousMode = sponsorMode;
          sponsorMode = config.optString("playback_sponsorblock", "skip");
          skipSponsors = "skip".equals(sponsorMode);
          if ("off".equals(sponsorMode)) sponsors = new JSONArray();
          else if (!previousMode.equals(sponsorMode)) {
            JSONObject media = currentRequest.optJSONObject("media");
            long version = generation;
            if (media != null)
              worker.execute(
                  () -> {
                    try {
                      JSONArray marks =
                          rpcArray(new JSONObject().put("op", "sponsor").put("media", media));
                      handler.post(
                          () -> {
                            if (version == generation && !"off".equals(sponsorMode))
                              sponsors = marks;
                          });
                    } catch (Exception ignored) {
                    }
                  });
          }
          historyEnabled = config.optBoolean("playback_history", true);
          if (!historyEnabled) PlaybackRecovery.clear();
        }
        break;
      case "track":
        int group = command.optInt("group", -1), index = command.optInt("index", -1);
        java.util.List<Tracks.Group> groups = player.getCurrentTracks().getGroups();
        if (group >= 0 && group < groups.size() && index >= 0 && index < groups.get(group).length) {
          Tracks.Group selected = groups.get(group);
          player.setTrackSelectionParameters(
              player
                  .getTrackSelectionParameters()
                  .buildUpon()
                  .setTrackTypeDisabled(selected.getType(), false)
                  .setOverrideForType(
                      new TrackSelectionOverride(selected.getMediaTrackGroup(), index))
                  .build());
        }
        break;
      case "captions_toggle":
        if (captionsShowing()) captionsOff();
        else captionsOn();
        break;
      case "captions_on":
        captionsOn();
        break;
      case "captions_off":
        captionsOff();
        break;
      case "output_device":
        // id 0 (or a device that has gone) clears the choice and follows the system route.
        preferredOutput = AudioOutputs.find(audio, command.optInt("id"));
        player.setPreferredAudioDevice(preferredOutput);
        break;
      case "sleep":
        if (command.optBoolean("end_of_track")) {
          sleep.endOfTrack();
          dropNext();
        }
        else sleep.countdown(SystemClock.elapsedRealtime(), command.optLong("seconds", 1800));
        break;
    }
    scheduleTicker();
    publish();
  }

  /** Whether a caption track is enabled and selected right now. */
  boolean captionsShowing() {
    if (player.getTrackSelectionParameters().disabledTrackTypes.contains(C.TRACK_TYPE_TEXT))
      return false;
    for (Tracks.Group group : player.getCurrentTracks().getGroups())
      if (group.getType() == C.TRACK_TYPE_TEXT && group.isSelected()) return true;
    return false;
  }

  /** Show captions, choosing the most useful track when none was chosen (Captions.best). */
  private void captionsOn() {
    TrackSelectionParameters.Builder next =
        player.getTrackSelectionParameters().buildUpon().setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false);
    int[] best = Captions.best(player.getCurrentTracks(), captionKinds);
    if (best != null) {
      Tracks.Group group = player.getCurrentTracks().getGroups().get(best[0]);
      next.setOverrideForType(new TrackSelectionOverride(group.getMediaTrackGroup(), best[1]));
    }
    player.setTrackSelectionParameters(next.build());
  }

  private void captionsOff() {
    player.setTrackSelectionParameters(
        player
            .getTrackSelectionParameters()
            .buildUpon()
            .clearOverridesOfType(C.TRACK_TYPE_TEXT)
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
            .build());
  }

  private void changeQuality(String quality) throws JSONException {
    changeSelection(quality, currentRequest.optString("audio_language", ""));
  }

  private void changeAudioLanguage(String language) throws JSONException {
    JSONObject stream = currentRequest.optJSONObject("stream");
    JSONArray tracks = stream == null ? null : stream.optJSONArray("audio_tracks");
    boolean offered = language.isEmpty();
    for (int i = 0; tracks != null && i < tracks.length(); i++)
      if (language.equals(tracks.getJSONObject(i).optString("language"))) offered = true;
    if (offered) changeSelection(currentRequest.optString("quality", "1080"), language);
  }

  private void changeSelection(String quality, String language) throws JSONException {
    if (!"best".equals(quality) && !"auto".equals(quality)) {
      try {
        if (!quality.matches("[0-9]+") || Integer.parseInt(quality) <= 0
            || Integer.parseInt(quality) > 65535) return;
      } catch (NumberFormatException invalid) {
        return;
      }
    }
    if (currentRequest.optJSONObject("media") == null
        || currentRequest.optBoolean("offline")
        || currentRequest.optBoolean("local")
        || currentRequest.optBoolean("preview")
        || isLive()) {
      MediaBridge.event("notice", "Track and quality selection is available for online media");
      return;
    }
    long intent = ++qualityIntent, version = generation;
    JSONObject original = currentRequest;
    JSONObject resolve =
        new JSONObject()
            .put("op", "resolve")
            .put("media", original.getJSONObject("media"))
            .put("audio", original.optBoolean("audio"))
            .put("audio_language", language)
            .put("quality", quality);
    MediaBridge.event("notice", "Loading playback selection…");
    worker.execute(
        () -> {
          try {
            JSONObject stream = rpc(resolve);
            handler.post(
                () -> {
                  if (current != this
                      || version != generation
                      || intent != qualityIntent
                      || currentRequest != original) return;
                  try {
                    replaceQuality(
                        new JSONObject(original.toString()).put("audio_language", language),
                        stream, quality);
                  } catch (JSONException invalid) {
                    MediaBridge.event("error", "Could not change playback selection");
                  }
                });
          } catch (Exception unavailable) {
            handler.post(
                () -> {
                  if (current == this && version == generation && intent == qualityIntent)
                    MediaBridge.event(
                        "error", "Could not load this selection. Current playback was kept.");
                });
          }
        });
  }

  // Invoked on the player thread only; preserve user intent and finite collection state.
  void replaceQuality(JSONObject original, JSONObject stream, String quality) throws JSONException {
    long position = player.getCurrentPosition();
    boolean started = pendingStart, preparedContext = contextReady;
    JSONObject replacement =
        new JSONObject(original.toString())
            .put("stream", stream)
            .put("quality", quality)
            .put("reconnect", true)
            .put("resume", false)
            .put("queued", started && original.optBoolean("queued"));
    play(replacement);
    pendingStart = started;
    contextReady = preparedContext;
    player.seekTo(position);
    MediaBridge.event("notice", "Playback selection updated");
  }

  boolean isLive() {
    JSONObject media = currentRequest.optJSONObject("media");
    return media != null && media.optBoolean("live") && !currentRequest.optBoolean("preview");
  }

  /**
   * The loaded timeline is the authority on live: a stream the catalogue or resolver did not
   * flag (a card from before it went live, a shared link) is marked live here, so reconnects,
   * history and every player surface treat it as one.
   */
  void markLiveFromTimeline() {
    if (currentRequest.optBoolean("preview") || !LivePosition.live(player)) return;
    JSONObject media = currentRequest.optJSONObject("media");
    if (media == null || media.optBoolean("live")) return;
    try {
      media.put("live", true);
    } catch (JSONException ignored) {
      return;
    }
    publish();
  }

  /** Seeking forward in a live stream stops at the live edge instead of past the window. */
  long liveSeekLimit(long targetMs) {
    if (!LivePosition.live(player)) return targetMs;
    long edge = LivePosition.edgeMs(player);
    return edge == C.TIME_UNSET ? targetMs : Math.max(0, Math.min(targetMs, edge));
  }

  long publishedPositionMs() {
    long position = player.getCurrentPosition();
    return LivePosition.live(player) ? LivePosition.clamp(position, player.getDuration()) : position;
  }

  static boolean rateLimited(Throwable error) {
    return httpStatus(error) == 429;
  }

  static int httpStatus(Throwable error) {
    for (Throwable cause = error; cause != null; cause = cause.getCause()) {
      if (cause instanceof HttpDataSource.InvalidResponseCodeException)
        return ((HttpDataSource.InvalidResponseCodeException) cause).responseCode;
    }
    return 0;
  }

  boolean youtubeStream() {
    JSONObject media = currentRequest.optJSONObject("media");
    if (media == null
        || currentRequest.optBoolean("offline")
        || currentRequest.optBoolean("local")
        || currentRequest.optBoolean("preview")) return false;
    String host = android.net.Uri.parse(media.optString("url")).getHost();
    return Arrays.asList("youtube.com", "www.youtube.com", "music.youtube.com", "youtu.be")
        .contains(host);
  }

  /**
   * Lets the data source swap a refused CDN URL of this item for a fresh one without stopping
   * playback (see StreamRenewal). The resolution matches refreshStream's.
   */
  private void registerRenewal(JSONObject request) throws JSONException {
    JSONObject resolve =
        new JSONObject()
            .put("op", "resolve")
            .put("media", request.getJSONObject("media"))
            .put("audio", request.optBoolean("audio"))
            .put("quality", request.optString("quality", playbackQuality))
            .put("audio_language", request.optString("audio_language", ""))
            .put("fresh", true);
    StreamRenewal.register(request.getJSONObject("stream"), () -> rpc(resolve));
  }

  void refreshStream() {
    recovering = false;
    streamRefreshCount++;
    long version = ++generation, position = player.getCurrentPosition();
    JSONObject original = currentRequest;
    boolean recordOnStart = !playbackRecorded;
    streamRefreshing = true;
    error = "";
    publish();
    worker.execute(
        () -> {
          try {
            JSONObject stream =
                rpc(
                    new JSONObject()
                        .put("op", "resolve")
                        .put("media", original.getJSONObject("media"))
                        .put("audio", original.optBoolean("audio"))
                        .put("quality", original.optString("quality", playbackQuality))
                        .put("audio_language", original.optString("audio_language", ""))
                        .put("fresh", true));
            JSONObject replacement =
                new JSONObject(original.toString())
                    .put("stream", stream)
                    .put("reconnect", true)
                    .put("resume", false);
            handler.post(
                () -> {
                  if (current != this || version != generation || currentRequest != original) return;
                  try {
                    play(replacement);
                    pendingStart = recordOnStart;
                    if (position > 0) player.seekTo(position);
                  } catch (Exception invalid) {
                    streamRefreshFailed(invalid);
                  }
                });
          } catch (Exception unavailable) {
            handler.post(
                () -> {
                  if (current == this && version == generation && currentRequest == original)
                    streamRefreshFailed(unavailable);
                });
          }
        });
  }

  void streamRefreshFailed(Exception reason) {
    streamRefreshing = false;
    if (!pausedByUser && AdvancePolicy.network(reason) && online()
        && advance.retry(SystemClock.elapsedRealtime())) {
      recovering = true;
      retryLater(
          () -> {
            if (recovering && !pausedByUser) refreshStream();
          });
      return;
    }
    recovering = false;
    boolean limited = PreparationPolicy.rateLimited(String.valueOf(reason.getMessage()));
    if (!limited && !AdvancePolicy.network(reason) && skipBrokenItem()) return;
    pendingStart = navigationPending = waitingForContext = false;
    queuedNext = 0;
    StartupTimings.ended(startupToken, "failed", SystemClock.elapsedRealtime());
    error =
        limited
            ? "Service rate limit; wait before retrying"
            : "Could not refresh playback. Tap Play to retry or Next to skip.";
    publish();
    if (!limited) awaitNetwork();
  }

  /** Failures after a long healthy run start counting again (see PlaybackPolicy). */
  private void renewRetryBudgets() {
    if (!PlaybackPolicy.healthyRun(sourcePlayed ? startupAt : 0, SystemClock.elapsedRealtime()))
      return;
    reconnectCount = 0;
    streamRefreshCount = 0;
  }

  void reconnect() {
    int attempt = ++reconnectCount;
    long version = ++generation;
    recovering = true;
    error = "Live stream disconnected; reconnecting (" + attempt + "/3)";
    publish();
    wake.renew();
    handler.postDelayed(
        () -> {
          if (version != generation || current != this) return;
          worker.execute(
              () -> {
                try {
                  JSONObject media = currentRequest.getJSONObject("media");
                  JSONObject stream =
                      rpc(
                          new JSONObject()
                              .put("op", "resolve")
                              .put("media", media)
                              .put("audio", currentRequest.optBoolean("audio"))
                              .put("quality", currentRequest.optString("quality", playbackQuality))
                              .put(
                                  "audio_language",
                                  currentRequest.optString("audio_language", "")));
                  JSONObject request =
                      new JSONObject(currentRequest.toString())
                          .put("stream", stream)
                          .put("reconnect", true);
                  handler.post(
                      () -> {
                        if (version == generation && current == this)
                          try {
                            play(request);
                          } catch (Exception e) {
                            recovering = false;
                            error = "Reconnect could not start";
                            publish();
                          }
                      });
                } catch (Exception e) {
                  handler.post(
                      () -> {
                        if (version == generation && current == this) {
                          if (PreparationPolicy.rateLimited(String.valueOf(e.getMessage()))) {
                            recovering = false;
                            error = "Service rate limit; wait before reconnecting";
                            publish();
                          } else if (reconnectCount < 3) reconnect();
                          else {
                            recovering = false;
                            error = "Live stream reconnect limit reached";
                            publish();
                            awaitNetwork();
                          }
                        }
                      });
                }
              });
        },
        (1L << attempt) * 1000);
  }

  /** The engine could not reach the service either: continue when a network arrives. */
  private void awaitNetwork() {
    // True: the network came back a moment ago, so this failure is about the old one.
    if (networkResume.failed(
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
        !pausedByUser,
        SystemClock.elapsedRealtime())) handler.post(this::continueAfterNetworkLoss);
  }

  private static final String NO_CONNECTION = "No connection. Playback continues when it returns.";

  private boolean waitsForNetwork(PlaybackException failure) {
    return !pausedByUser && NetworkResume.networkFailure(failure.errorCode) && !online();
  }

  private void waitForNetwork() {
    failedNavigation = null;
    waitingForContext = navigationPending = false;
    queuedNext = 0;
    error = NO_CONNECTION;
    publish();
    awaitNetwork();
  }

  /** A default network is up (main thread). */
  static void networkAvailable() {
    PlaybackService service = current;
    if (service != null && service.networkResume.online(SystemClock.elapsedRealtime()))
      service.continueAfterNetworkLoss();
  }

  /** What tapping Play does after an error, unless something else happened meanwhile. */
  private void continueAfterNetworkLoss() {
    if (current != this
        || pausedByUser
        || navigationPending
        || streamRefreshing
        || player.getMediaItemCount() == 0
        || !PlaybackPolicy.mayAutoPlay(
            MediaBridge.uiVisible,
            MobileSettings.enabled("background_playback"),
            currentRequest.optBoolean("preview"))) return;
    // A returning network is a new start, whenever the first failure was.
    advance.played();
    if (player.getPlaybackState() == Player.STATE_ENDED) {
      if (isLive()) {
        reconnectCount = 0;
        reconnect();
      } else advance(); // The network was missing when the next item was looked up.
      return;
    }
    if (player.getPlaybackState() != Player.STATE_IDLE) return;
    error = "";
    reconnectCount = 0;
    if (isLive()) player.seekToDefaultPosition();
    player.prepare();
    publish();
  }

  void next() {
    if (navigationPending && waitingRetry != null) {
      // Nothing is loading, a failed song only waits for another try: leave it now.
      failedNavigation = retriedItem;
      waitingForContext = navigationPending = false;
      navigate(false);
      return;
    }
    if (navigationPending) {
      queuedNext = Math.min(queuedNext + 1, 20);
      return;
    }
    if (upNext != null && failedNavigation == null) skipIfStillNext();
    else navigate(false);
  }

  /**
   * The lined-up song is used only while the queue still names it: something may have been queued a
   * moment ago. That is a local lookup, unlike resolving a song.
   */
  private void skipIfStillNext() {
    boolean shuffle = player.getShuffleModeEnabled();
    String id = contextId();
    long version = generation;
    navigationPending = true;
    afterPlaybackStored(
        () -> {
          JSONObject media = null;
          try {
            media = candidate(false, shuffle, id).optJSONObject("media");
          } catch (Exception unknown) {
            // The ordinary path asks again and reports what is wrong.
          }
          String url = media == null ? "" : media.optString("url");
          handler.post(
              () -> {
                // The song may have ended meanwhile, which already moved playback on.
                if (current != this || version != generation) return;
                navigationPending = false;
                boolean skipped = !url.isEmpty() && url.equals(upNextUrl) && skipToAppended();
                if (skipped && queuedNext == 0) return;
                if (skipped) queuedNext--;
                navigate(false);
              });
        });
  }

  /** Playback moves on by itself; see {@link AdvancePolicy} for what happens when that fails. */
  private void advance() {
    if (navigationPending) return;
    navigate(false, true);
  }

  void previous() {
    queuedNext = 0;
    if (!navigationPending && failedNavigation == null
        && !isLive() && player.getCurrentPosition() > 3000) player.seekTo(0);
    else navigate(true);
  }

  void afterPlaybackStored(Runnable action) {
    MediaBridge.playbackStore.execute(
        () -> {
          if (current != this) return;
          try {
            worker.execute(action);
          } catch (RejectedExecutionException ignored) {
          }
        });
  }

  void navigate(boolean previous) {
    navigate(previous, false);
  }

  private void navigate(boolean previous, boolean automatic) {
    long timing =
        StartupTimings.begin(SystemClock.elapsedRealtime(), !currentRequest.optBoolean("audio"));
    StartupTimings.playerCache(timing, warmReady());
    boolean shuffle = player.getShuffleModeEnabled();
    String contextId = contextId(), quality = playbackQuality;
    Object context = contextReady ? null : currentRequest.opt("context");
    JSONObject interrupted = failedNavigation == null ? currentRequest : failedNavigation;
    failedNavigation = null;
    boolean skipUnstarted = !previous && interrupted.optBoolean("queued");
    boolean wasPending = pendingStart;
    // The player must not move on to the lined-up song while another one is being looked up.
    dropNext();
    cancelRetry();
    pendingStart = false;
    streamRefreshing = false;
    long version = ++generation;
    navigationPending = true;
    navigationAutomatic = automatic;
    recovering = false;
    error = "";
    errorTrace = "";
    publish();
    afterPlaybackStored(
        () -> {
          JSONObject selected = null;
          try {
            if (version != generation || current != this) return;
            // A deliberate Next skips a failed/buffering queue entry without
            // recording it as played. Merely failing still retains the entry.
            if (skipUnstarted) {
              rpc(
                  new JSONObject()
                      .put("op", "queue_commit")
                      .put("url", interrupted.getJSONObject("media").optString("url"))
                      .put("context_id", contextId)
                      .put("context_entry", interrupted.optBoolean("context_entry"))
                      .put("skip_before", interrupted.optBoolean("context_skip")));
            }
            JSONObject chosen = candidate(previous, shuffle, contextId, interrupted.optInt("history_index", -1));
            selected = chosen;
            JSONObject media = chosen.optJSONObject("media");
            boolean queued = chosen.optBoolean("queued");
            int historyIndex = chosen.optInt("history_index", -1);
            if (media == null) {
              handler.post(
                  () -> {
                    if (version != generation || current != this) return;
                    // A failed context fetch leaves its descriptor available for
                    // an explicit Next retry, including Music song-radio queues.
                    if (!previous && !contextReady && !contextPreparing)
                      prepareContext(currentRequest.optJSONObject("context"));
                    if (!previous && contextPreparing) {
                      waitingForContext = true;
                      publish();
                      return;
                    }
                    if (!previous && prepareRelated()) {
                      waitingForContext = true;
                      publish();
                      return;
                    }
                    navigationPending = false;
                    queuedNext = 0;
                    if (!skipUnstarted) {
                      pendingStart = wasPending;
                      if (player.isPlaying()) recordStarted();
                    }
                    if (player.getPlayerError() != null && error.isEmpty())
                      error = "No next track available. Tap Play to retry.";
                    if (previous && !isLive()) player.seekTo(0);
                    publish();
                    refreshPrefetch();
                  });
              return;
            }
            // Next/Previous are foreground intent too: release speculative byte
            // sockets before resolving, while retaining a joinable Rust flight.
            PlaybackCache.pauseBytes();
            boolean audio = PlaybackPolicy.audioOnly(media.optString("kind"));
            StartupTimings.mediaType(timing, !audio);
            StartupTimings.stage(
                timing, "selection", StartupTimings.elapsed(timing, SystemClock.elapsedRealtime()));
            long offlineAt = SystemClock.elapsedRealtime();
            JSONObject request = savedRequest(media, audio, quality);
            StartupTimings.stage(timing, "offline", SystemClock.elapsedRealtime() - offlineAt);
            if (request == null) {
              JSONObject stream =
                  rpc(
                      new JSONObject()
                          .put("op", "resolve")
                          .put("media", media)
                          .put("audio", audio)
                          .put("quality", quality));
              mergeMetadata(media, stream);
              request =
                  new JSONObject().put("media", media).put("stream", stream).put("audio", audio);
            }
            StartupTimings.resolved(
                timing,
                SystemClock.elapsedRealtime(),
                request.optBoolean("offline")
                    || request.getJSONObject("stream").optBoolean("resolution_cache_hit"));
            if (!request.optBoolean("offline"))
              MediaBridge.recordResolutionTimings(timing, request.getJSONObject("stream"));
            StartupTimings.route(
                timing,
                request.optBoolean("offline")
                    ? "offline"
                    : request
                        .getJSONObject("stream")
                        .optString("resolution_route", "direct-media"));
            boolean autoResume =
                !audio && !media.optBoolean("live") && MobileSettings.enabled("resume_on_play");
            request
                .put("startup_token", timing)
                .put("resume", autoResume)
                .put("auto_resume", autoResume)
                .put("quality", quality)
                .put("queued", queued)
                .put("history_index", historyIndex)
                .put("context_id", contextId)
                .put("context_entry", media.optBoolean("context_entry"))
                .put("context", context)
                .put("automatic", automatic);
            JSONObject ready = request;
            handler.post(
                () -> {
                  if (version != generation || current != this) return;
                  try {
                    play(ready);
                    // Drain deliberate skips after handoff, without waiting for
                    // an intermediate decoder to play (it may buffer forever).
                    if (queuedNext > 0) {
                      queuedNext--;
                      navigate(false);
                    }
                  } catch (Exception error) {
                    navigationFailed(ready, error, automatic);
                  }
                });
          } catch (Exception error) {
            JSONObject failed = selected;
            handler.post(
                () -> {
                  if (version == generation && current == this) {
                    navigationFailed(failed, error, automatic);
                  }
                });
          }
        });
  }

  private void navigationFailed(JSONObject failed, Exception reason, boolean automatic) {
    failedNavigation = failed;
    if (failed != null && queuedNext > 0) {
      navigationPending = false;
      queuedNext--;
      navigate(false);
      return;
    }
    queuedNext = 0;
    if (automatic && !pausedByUser) {
      switch (advance.failed(reason, online(), SystemClock.elapsedRealtime())) {
        case RETRY:
          // Still moving on: the same item is looked up again.
          failedNavigation = null;
          retryLater(
              () -> {
                navigationPending = false;
                navigate(false, true);
              });
          retriedItem = failed;
          return;
        case SKIP:
          if (failed != null) {
            navigationPending = false;
            navigate(false, true);
            return;
          }
          break;
        case WAIT_FOR_NETWORK:
          waitForNetwork();
          return;
        default:
          break;
      }
    }
    navigationPending = false;
    error = "Could not play the next item. Tap Next to skip or choose another item.";
    publish();
    // The current song may still be playing, and what follows it was dropped above.
    if (player.isPlaying()) refreshPrefetch();
  }

  /**
   * A stream failed while it played. The player already retried the request a few times, so it is
   * prepared again after a pause, at the same position, for as long as playback is wanted.
   */
  private boolean recoverItem(PlaybackException failure) {
    if (pausedByUser || currentRequest.optBoolean("preview") || isLive() || rateLimited(failure))
      return false;
    if (NetworkResume.networkFailure(failure.errorCode)) return online() && prepareLater();
    // A damaged response or a decoder that gave up: a fresh stream usually plays.
    if (youtubeStream() && streamRefreshCount == 0) {
      refreshStream();
      return true;
    }
    return false;
  }

  private boolean prepareLater() {
    if (!advance.retry(SystemClock.elapsedRealtime())) return false;
    recovering = true;
    error = "";
    retryLater(
        () -> {
          if (!recovering) return;
          if (pausedByUser || player.getPlaybackState() != Player.STATE_IDLE) {
            recovering = false;
            publish();
          } else player.prepare();
        });
    return true;
  }

  /** Tries again after the policy's delay, unless playback goes somewhere else first. */
  private void retryLater(Runnable action) {
    cancelRetry();
    long version = generation;
    waitingRetry =
        () -> {
          waitingRetry = null;
          if (current == this && version == generation) action.run();
        };
    handler.postDelayed(waitingRetry, advance.delayMs());
    publish();
    // The phone must not fall asleep before the next try, however many there were.
    wake.renew();
  }

  private void cancelRetry() {
    if (waitingRetry != null) handler.removeCallbacks(waitingRetry);
    waitingRetry = null;
    retriedItem = null;
  }

  /** Playback reached this item by itself, or it broke midway: go on to the next one. */
  private boolean skipBrokenItem() {
    if (pausedByUser
        || currentRequest.optBoolean("preview")
        || isLive()
        || !online()
        || !(playbackRecorded || currentRequest.optBoolean("automatic"))
        || nextChoice == null && upNext == null && !currentRequest.optBoolean("automatic")
        || !advance.skip()) return false;
    dropNext();
    navigate(false, true);
    return true;
  }

  boolean prepareRelated() {
    JSONObject media = currentRequest.optJSONObject("media");
    if (media == null
        || isLive()
        || currentRequest.optBoolean("offline")
        || currentRequest.optBoolean("local")
        || !media.isNull("offline_id")
        || currentRequest.optBoolean("preview")
        || MediaBridge.offlineUi
        || !MobileSettings.enabled("autoplay_related")) return false;
    String url = media.optString("url"), id = media.optString("id");
    if (url.equals(relatedForUrl)) return false;
    android.net.Uri uri = android.net.Uri.parse(url);
    String host = uri.getHost();
    if (!Arrays.asList("youtube.com", "www.youtube.com", "music.youtube.com", "youtu.be")
        .contains(host)) return false;
    if (!id.matches("[A-Za-z0-9_-]{11}")) {
      id = "youtu.be".equals(host) ? uri.getLastPathSegment() : uri.getQueryParameter("v");
      if (id == null || !id.matches("[A-Za-z0-9_-]{11}")) return false;
    }
    try {
      relatedForUrl = url;
      String token = UUID.randomUUID().toString();
      JSONObject descriptor =
          new JSONObject()
              .put("op", "prepare_context")
              .put("context_id", token)
              .put("source_url", url)
              .put("source_id", id)
              .put("music", currentRequest.optBoolean("audio"))
              .put("request", new JSONObject().put("Related", id));
      currentRequest.put("context_id", token).put("context", descriptor);
      activeContext = token;
      contextReady = false;
      if (EngineStartup.current.isReady()) NativeBridge.activateContext(token);
      prepareContext(descriptor);
      return true;
    } catch (JSONException impossible) {
      return false;
    }
  }

  void pauseForBackground() {
    if ((!MobileSettings.enabled("background_playback") || currentRequest.optBoolean("preview"))
        && player.getPlayWhenReady()) {
      pausedByUser = true;
      player.pause();
      publish();
    }
    checkpoint(true);
  }

  /** Ordered SharedPreferences writes run off-thread; no stream URLs/headers are saved. */
  void checkpoint(boolean force) {
    if (!historyEnabled
        || !playbackRecorded
        || resumePending
        || currentRequest.optBoolean("preview")
        || player.getPlaybackState() == Player.STATE_ENDED) return;
    long now = SystemClock.elapsedRealtime();
    if (!force && (!player.isPlaying() || now - lastRecoverySave < 5000)) return;
    lastRecoverySave = now;
    PlaybackRecovery.save(currentRequest, player.getCurrentPosition(), player.getDuration());
  }

  void stopAndClear() {
    savePosition();
    handler.removeCallbacks(ticker);
    tickerDueAt = 0;
    resumePending = false;
    playbackRecorded = false;
    PlaybackRecovery.clear();
    generation++;
    streamRefreshing = false;
    if (EngineStartup.current.isReady()) NativeBridge.activateContext("");
    cancelContextJobs();
    PlaybackCache.cancel();
    activeContext = "";
    contextPreparing = contextReady = waitingForContext = false;
    queuedNext = 0;
    failedNavigation = null;
    pendingStart = false;
    navigationPending = false;
    streamTitle = "";
    streamMetadataUpdates = 0;
    StartupTimings.ended(startupToken, "cancelled", SystemClock.elapsedRealtime());
    recovering = false;
    cancelRetry();
    upNext = nextChoice = null;
    upNextUrl = "";
    advance.played();
    player.stop();
    player.clearMediaItems();
    currentRequest = new JSONObject();
    publish();
    stopSelf();
  }

  void cancelContextJobs() {
    Long[] jobs = contextJobs.toArray(new Long[0]);
    contextJobs.removeAll(Arrays.asList(jobs));
    for (long id : jobs) if (EngineStartup.current.isReady()) NativeBridge.cancel(id);
  }

  /** Store the current item's resume position (history on, not a preview or live stream). */
  void savePosition() {
    JSONObject media = currentRequest.optJSONObject("media");
    long position = player.getCurrentPosition();
    if (media == null
        || !PlaybackLifecycle.savesPosition(
            historyEnabled,
            currentRequest.optBoolean("preview"),
            isLive(),
            resumePending,
            player.getPlaybackState(),
            position)) return;
    lastPositionSave = SystemClock.elapsedRealtime();
    String url = media.optString("url");
    long duration = player.getDuration();
    try {
      positions.execute(
          () -> {
            try {
              JSONObject saved =
                  new JSONObject()
                      .put("op", "position")
                      .put("url", url)
                      .put("milliseconds", position);
              if (duration > 0) saved.put("duration_ms", duration);
              rpc(saved);
            } catch (Exception ignored) {
            }
          });
    } catch (RejectedExecutionException destroyed) {
      // The service is gone; the last periodic save stands.
    }
  }

  /** Run the ticker immediately, for a new item. */
  void restartTicker() {
    handler.removeCallbacks(ticker);
    tickerDueAt = SystemClock.uptimeMillis();
    handler.post(ticker);
  }

  /**
   * Keep the ticker running only while it has work (see PlaybackLifecycle.tickDelay). A paused
   * or stopped player is published by the listeners; the ticker then lapses after one more run.
   */
  void scheduleTicker() {
    if (current != this) return;
    long delay =
        PlaybackLifecycle.tickDelay(
            PlaybackLifecycle.tickActive(player.getPlayWhenReady(), player.getPlaybackState()),
            sleep.deadline(),
            SystemClock.elapsedRealtime());
    if (delay < 0) return;
    long due = SystemClock.uptimeMillis() + delay;
    if (tickerDueAt != 0 && tickerDueAt <= due) return;
    handler.removeCallbacks(ticker);
    tickerDueAt = due;
    handler.postAtTime(ticker, due);
  }

  final Runnable ticker =
      new Runnable() {
        @Override
        public void run() {
          tickerDueAt = 0;
          if (current != PlaybackService.this) return;
          long pos = player.getCurrentPosition();
          if (player.isPlaying() && skipSponsors && pos >= skipUntil) {
            for (int i = 0; i < sponsors.length(); i++) {
              JSONObject segment = sponsors.optJSONObject(i);
              if (segment == null) continue;
              long start = (long) (segment.optDouble("start") * 1000),
                  end = (long) (segment.optDouble("end") * 1000);
              if (pos >= start && pos < end) {
                lastSkipped = start;
                skipUntil = end;
                player.seekTo(end);
                break;
              }
            }
          }
          if (sleep.expire(SystemClock.elapsedRealtime())) {
            player.pause();
            pausedByUser = true;
          }
          if (player.isPlaying()
              && SystemClock.elapsedRealtime() - lastPositionSave
                  > PlaybackLifecycle.POSITION_SAVE_MS) savePosition();
          checkpoint(false);
          publish();
          scheduleTicker();
        }
      };

  /** The next item is being looked up, or a failed one recovers, and playback is wanted. */
  private boolean working() {
    return !pausedByUser
        && !currentRequest.optBoolean("preview")
        && (navigationPending || waitingForContext || streamRefreshing || recovering);
  }

  void publish() {
    wake.update(working());
    try {
      JSONObject media = currentRequest.optJSONObject("media");
      JSONObject status =
          new JSONObject()
              .put(
                  "title",
                  !streamTitle.isEmpty()
                      ? streamTitle
                      : media == null ? "" : media.optString("title"))
              .put("stream_title", streamTitle)
              .put("stream_metadata_updates", streamMetadataUpdates)
              .put(
                  "station",
                  isLive() && !streamTitle.isEmpty() && media != null
                      ? media.optString("title")
                      : "")
              .put("startup_token", startupToken)
              .put("playing", player.isPlaying())
              // Presentation snapshot only; commands and queue policy are unchanged.
              .put("shuffle", player.getShuffleModeEnabled())
              .put("repeat_one", player.getRepeatMode() == Player.REPEAT_MODE_ONE)
              .put("playback_state", player.getPlaybackState())
              .put("play_when_ready", player.getPlayWhenReady())
              .put("suppression", player.getPlaybackSuppressionReason())
              .put("paused", pausedByUser)
              // Elapsed-realtime deadline (0 = off); the UI counts down from it locally.
              .put("sleep_deadline", sleep.deadline())
              // Length of the running timer in ms, so the UI can draw how much of it is left.
              .put("sleep_total", sleep.total())
              // Pauses when the current item ends; the UI shows the item's remaining time.
              .put("sleep_end_of_track", sleep.pausesAtEndOfTrack())
              .put("output", AudioOutputs.describe(audio, preferredOutput))
              .put("navigation_pending", navigationPending || queuedNext > 0)
              .put("next_preloaded", upNext != null || PlaybackCache.isReady())
              .put("next_lined_up", upNext != null)
              .put("gapless_transitions", gaplessTransitions)
              .put("start_ms", startMs)
              .put("first_frame_ms", firstFrameMs)
              .put("tap_to_output_ms", StartupTimings.total(startupToken))
              .put(
                  "buffering",
                  streamRefreshing
                      || recovering
                      || player.getPlaybackState() == Player.STATE_BUFFERING)
              .put("buffered_ms", player.getTotalBufferedDuration())
              .put("position", publishedPositionMs() / 1000.0)
              .put("duration", Math.max(0, player.getDuration()) / 1000.0)
              // Detected from the loaded stream; media.live is the catalogue's claim.
              .put("live_stream", LivePosition.live(player))
              .put("live_seekable", LivePosition.live(player) && player.isCurrentMediaItemSeekable())
              .put("live_behind", LivePosition.behindMs(player) / 1000.0)
              .put("video", !currentRequest.optBoolean("audio", true))
              .put(
                  "offline",
                  currentRequest.optBoolean("offline") || currentRequest.optBoolean("local"))
              .put("video_qualities", currentRequest.optJSONObject("stream") == null
                  ? new JSONArray() : currentRequest.getJSONObject("stream").optJSONArray("video_qualities"))
              .put("quality", currentRequest.optString("quality", "1080"))
              .put("audio_language", currentRequest.optString("audio_language", ""))
              .put("selected_audio_language", currentRequest.optJSONObject("stream") == null
                  ? "" : currentRequest.getJSONObject("stream").optString("audio_language", ""))
              .put("audio_tracks", currentRequest.optJSONObject("stream") == null
                  ? new JSONArray() : currentRequest.getJSONObject("stream").optJSONArray("audio_tracks"))
              .put("video_width", player.getVideoSize().width)
              .put("video_height", player.getVideoSize().height)
              .put("captions", captionText)
              .put("segments", sponsors)
              .put("volume", PlaybackLifecycle.savedVolume(prefs))
              .put("actual_volume", player.getVolume())
              .put("preview", currentRequest.optBoolean("preview"))
              .put("speed", player.getPlaybackParameters().speed)
              .put("error", error.isEmpty() ? JSONObject.NULL : error)
              .put("error_trace", errorTrace);
      if (AudioTap.enabled) {
        long packed = AudioTap.levels;
        status
            .put("left", (packed & 65535) / 65535.0)
            .put("right", ((packed >>> 16) & 65535) / 65535.0)
            .put("peak", ((packed >>> 32) & 65535) / 65535.0);
      }
      status.put("media", media);
      JSONArray tracks = new JSONArray();
      java.util.List<Tracks.Group> groups = player.getCurrentTracks().getGroups();
      for (int g = 0; g < groups.size(); g++) {
        Tracks.Group group = groups.get(g);
        if (group.getType() != C.TRACK_TYPE_AUDIO
            && group.getType() != C.TRACK_TYPE_VIDEO
            && group.getType() != C.TRACK_TYPE_TEXT) continue;
        for (int i = 0; i < group.length; i++) {
          Format format = group.getTrackFormat(i);
          String type =
              group.getType() == C.TRACK_TYPE_AUDIO
                  ? "audio"
                  : group.getType() == C.TRACK_TYPE_TEXT ? "text" : "video";
          JSONObject track =
              new JSONObject()
                  .put("group", g)
                  .put("index", i)
                  .put("type", type)
                  .put("language", format.language == null ? "" : Captions.base(format.language))
                  .put("name", format.label == null ? "" : format.label)
                  .put("height", Math.max(0, format.height))
                  .put("selected", group.isTrackSelected(i));
          if ("text".equals(type)) track.put("kind", Captions.kind(format, captionKinds));
          tracks.put(
              track
                  .put(
                      "label",
                      (group.getType() == C.TRACK_TYPE_AUDIO
                              ? "Audio "
                              : group.getType() == C.TRACK_TYPE_TEXT ? "Caption " : "Video ")
                          + (format.language == null ? "" : format.language)
                          + " "
                          + (format.label == null ? "" : format.label)
                          + " "
                          + (format.height > 0 ? format.height + "p" : "")));
        }
      }
      status.put("tracks", tracks);
      status.put("captions_on", captionsShowing());
      MediaBridge.playerSnapshot = status.toString();
      MediaBridge.notifyUi();
    } catch (JSONException ignored) {
    }
  }

  @Override
  public void onDestroy() {
    savePosition();
    positions.shutdown();
    checkpoint(true);
    initialized = false;
    if (EngineStartup.current.isReady()) NativeBridge.activateContext("");
    cancelContextJobs();
    PlaybackCache.cancel();
    current = null;
    if (audio != null && outputCallback != null) audio.unregisterAudioDeviceCallback(outputCallback);
    handler.removeCallbacksAndMessages(null);
    wake.update(false);
    worker.shutdownNow();
    session.release();
    artwork.release();
    player.release();
    if (sourcePreloader != null) sourcePreloader.release();
    MediaBridge.playerSnapshot = "{}";
    super.onDestroy();
  }
}
