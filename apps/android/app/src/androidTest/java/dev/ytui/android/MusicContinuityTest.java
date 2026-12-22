package dev.ytui.android;

import static org.junit.Assert.*;

import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import androidx.lifecycle.Lifecycle;
import androidx.media3.common.Player;
import androidx.test.core.app.ActivityScenario;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import java.io.*;
import java.net.*;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;
import org.junit.*;
import org.junit.runner.RunWith;

/**
 * Music that nobody watches: songs follow each other without silence, one bad song or a short
 * outage does not end the session, and the queue still decides what plays. Generated local audio
 * only. Uses members that older builds have too, so the same test can measure a published build.
 */
@RunWith(AndroidJUnit4.class)
@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
public final class MusicContinuityTest {
  @Rule
  public androidx.test.rule.GrantPermissionRule notifications =
      androidx.test.rule.GrantPermissionRule.grant(
          android.os.Build.VERSION.SDK_INT >= 33
              ? new String[] {"android.permission.POST_NOTIFICATIONS"}
              : new String[] {});

  private JSONObject settings, mobile;
  private byte[] audio;
  private ActivityScenario<RustActivity> scene;
  private PlaybackNavigationTest.CollectionServer server;
  private Silence silence;

  /** Time without sound between the first song's start and now. */
  private static final class Silence implements Player.Listener {
    long since = -1, totalMs, longestMs;
    int ended, breaks;

    @Override
    public void onIsPlayingChanged(boolean playing) {
      long now = SystemClock.elapsedRealtime();
      if (!playing) {
        since = now;
        breaks++;
      } else if (since >= 0) {
        totalMs += now - since;
        longestMs = Math.max(longestMs, now - since);
        since = -1;
      }
    }

    @Override
    public void onPlaybackStateChanged(int state) {
      if (state == Player.STATE_ENDED) ended++;
    }

    @Override
    public String toString() {
      return "breaks=" + breaks + " silence_ms=" + totalMs + " longest_ms=" + longestMs
          + " ended_states=" + ended;
    }
  }

  @Before
  public void setup() throws Exception {
    settings = PlaybackService.rpc(new JSONObject().put("op", "settings"));
    mobile = MobileSettings.snapshot();
    try (InputStream input =
        InstrumentationRegistry.getInstrumentation().getContext().getAssets().open("fixture-audio.m4a")) {
      ByteArrayOutputStream bytes = new ByteArrayOutputStream();
      byte[] buffer = new byte[8192];
      int count;
      while ((count = input.read(buffer)) != -1) bytes.write(buffer, 0, count);
      audio = bytes.toByteArray();
    }
    scene = RuntimeTest.launchOffline();
    server = new PlaybackNavigationTest.CollectionServer(audio);
    MobileSettings.save(
        new JSONObject().put("preload_next", true).put("background_playback", true)
            .put("autoplay_related", false).put("prefer_offline", false));
    PlaybackNavigationTest.clearQueue();
    PlaybackService.rpc(
        new JSONObject().put("op", "save_settings").put("config",
            new JSONObject(settings.toString()).put("proxy", JSONObject.NULL).put("playback_history", true)));
    MediaBridge.playbackStore.submit(() -> {
      PlaybackService.rpcArray(new JSONObject().put("op", "history_clear"));
      return null;
    }).get(5, TimeUnit.SECONDS);
  }

  @After
  public void cleanup() throws Exception {
    if (PlaybackService.current != null && MediaRuntimeTest.status().optBoolean("shuffle"))
      MediaRuntimeTest.command("shuffle");
    MediaRuntimeTest.command("stop");
    MediaBridge.playbackStore.submit(() -> null).get(5, TimeUnit.SECONDS);
    PlaybackNavigationTest.clearQueue();
    MobileSettings.save(mobile);
    PlaybackService.rpc(new JSONObject().put("op", "save_settings").put("config", settings));
    server.close();
    scene.close();
  }

  /** Shorter than the shared one-minute limit: a healthy build needs a few seconds. */
  private static void await(String message, boolean failOnError, long limitMs, MediaRuntimeTest.Check check)
      throws Exception {
    long deadline = SystemClock.elapsedRealtime() + limitMs;
    while (!check.ready()) {
      JSONObject status = MediaRuntimeTest.status();
      if (failOnError && !status.isNull("error") || SystemClock.elapsedRealtime() > deadline)
        throw new AssertionError(message + ": error=" + status.opt("error") + " title="
            + status.optString("title") + " playing=" + status.optBoolean("playing")
            + " state=" + status.optInt("playback_state") + " position=" + status.optDouble("position"));
      Thread.sleep(50);
    }
  }

  private static void await(String message, boolean failOnError, MediaRuntimeTest.Check check) throws Exception {
    await(message, failOnError, 25_000, check);
  }

  private static void await(String message, MediaRuntimeTest.Check check) throws Exception {
    await(message, true, check);
  }

  private static void playing(String title) throws Exception {
    await("Did not play " + title, () -> {
      JSONObject status = MediaRuntimeTest.status();
      return status.optString("title").equals(title) && status.optBoolean("playing")
          && status.optDouble("position") > 0.1;
    });
  }

  private void main(Runnable action) {
    InstrumentationRegistry.getInstrumentation().runOnMainSync(action);
  }

  private void enqueue(String... titles) throws Exception {
    for (String title : titles)
      PlaybackService.rpc(
          new JSONObject().put("op", "enqueue").put("media", PlaybackNavigationTest.media(server, title)));
  }

  /** Plays First from {@code startMs} of its eight seconds and starts counting silence. */
  private void playFirst(long startMs) throws Exception {
    JSONObject first = PlaybackNavigationTest.media(server, "First");
    MediaBridge.execute(new JSONObject().put("op", "play").put("request",
        new JSONObject().put("media", first).put("audio", true).put("start_position_ms", startMs)
            .put("stream", new JSONObject().put("url", first.getString("url")))).toString());
    playing("First");
    silence = new Silence();
    main(() -> PlaybackService.current.player.addListener(silence));
  }

  private void preloaded() throws Exception {
    await("The next song was not prepared",
        () -> MediaRuntimeTest.status().optBoolean("next_preloaded"));
    // Older builds report readiness only; newer ones also line the song up in the player.
    if (MediaRuntimeTest.status().has("next_lined_up"))
      await("The next song was not lined up",
          () -> MediaRuntimeTest.status().optBoolean("next_lined_up"));
  }

  private static List<String> history() throws Exception {
    MediaBridge.playbackStore.submit(() -> null).get(5, TimeUnit.SECONDS);
    JSONArray list = PlaybackService.rpcArray(new JSONObject().put("op", "history_list"));
    List<String> titles = new ArrayList<>();
    for (int i = 0; i < list.length(); i++) titles.add(list.getJSONObject(i).getString("title"));
    return titles;
  }

  private static int queueLength() throws Exception {
    return PlaybackService.rpcArray(new JSONObject().put("op", "queue")).length();
  }

  private void report(String label) throws Exception {
    String line = label + " " + silence;
    android.util.Log.i("MusicContinuity", line);
    try (FileWriter out = new FileWriter(
        new File(MediaBridge.context.getExternalFilesDir(null), "music-continuity.txt"), true)) {
      out.write(line + "\n");
    }
  }

  @Test
  public void songsFollowEachOtherWithoutSilence() throws Exception {
    enqueue("Second", "Third");
    playFirst(2000);
    playing("Second");
    playing("Third");
    report("three_songs");
    assertEquals(new HashSet<>(Arrays.asList("First", "Second", "Third")), new HashSet<>(history()));
    assertEquals(0, queueLength());
    assertEquals("Silence between songs: " + silence, 0, silence.totalMs);
  }

  @Test
  public void downloadedSongsFollowEachOtherWithoutSilence() throws Exception {
    List<String> ids = new ArrayList<>();
    android.content.Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
    try (LoopbackDownloads loopback = LoopbackDownloads.open()) {
      for (String title : new String[] {"Saved1", "Saved2", "Saved3"}) {
        JSONObject song = PlaybackNavigationTest.media(server, title);
        String id = OfflineStore.hashId(song.getString("url"));
        JSONObject request = new JSONObject().put("media", song).put("audio", true)
            .put("stream", new JSONObject().put("url", song.getString("url")).put("format_id", "fixture"));
        androidx.media3.exoplayer.offline.DownloadService.sendAddDownload(context, OfflineService.class,
            new androidx.media3.exoplayer.offline.DownloadRequest.Builder(
                    id, android.net.Uri.parse(song.getString("url")))
                .setData(request.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8)).build(),
            true);
        ids.add(id);
      }
      for (String id : ids)
        await("A song was not downloaded", () -> {
          androidx.media3.exoplayer.offline.Download saved =
              OfflineStore.manager().getDownloadIndex().getDownload(id);
          return saved != null && saved.state == androidx.media3.exoplayer.offline.Download.STATE_COMPLETED;
        });
      for (int i = 1; i < 3; i++)
        PlaybackService.rpc(new JSONObject().put("op", "enqueue").put("media",
            PlaybackNavigationTest.media(server, "Saved" + (i + 1)).put("offline_id", ids.get(i))));
      MediaBridge.execute(new JSONObject().put("op", "offline").put("id", ids.get(0)).toString());
      playing("Saved1");
      silence = new Silence();
      main(() -> PlaybackService.current.player.addListener(silence));
      playing("Saved2");
      playing("Saved3");
      report("downloads");
      assertTrue(MediaRuntimeTest.status().optBoolean("offline"));
      assertEquals("Silence between downloaded songs: " + silence, 0, silence.totalMs);
    } finally {
      for (String id : ids) OfflineStore.remove(id);
    }
  }

  @Test
  public void songsKeepComingWithTheAppInTheBackground() throws Exception {
    enqueue("Second", "Third");
    playFirst(2000);
    scene.moveToState(Lifecycle.State.CREATED);
    playing("Third");
    report("background");
    assertEquals("Silence between songs: " + silence, 0, silence.totalMs);
    scene.moveToState(Lifecycle.State.RESUMED);
  }

  @Test
  public void nextIsImmediateOnceTheSongIsReady() throws Exception {
    String[] songs = {"N1", "N2", "N3", "N4", "N5", "N6"};
    enqueue(songs);
    playFirst(0);
    List<Long> taps = new ArrayList<>();
    for (String song : songs) {
      preloaded();
      long tap = SystemClock.elapsedRealtime();
      main(() -> PlaybackService.current.next());
      while (!(MediaRuntimeTest.status().optString("title").equals(song)
          && MediaRuntimeTest.status().optBoolean("playing"))) {
        assertTrue("Next did not play " + song, SystemClock.elapsedRealtime() - tap < 10_000);
        Thread.sleep(2);
      }
      taps.add(SystemClock.elapsedRealtime() - tap);
      playing(song);
    }
    List<Long> sorted = new ArrayList<>(taps);
    Collections.sort(sorted);
    report("next_tap_ms=" + taps + " median=" + sorted.get(sorted.size() / 2));
    assertEquals(0, queueLength());
    assertTrue("Prepared Next took " + taps + " ms", sorted.get(sorted.size() / 2) < 500);
  }

  @Test
  public void changingTheQueueReplacesThePreparedSong() throws Exception {
    enqueue("Second", "Third");
    playFirst(0);
    preloaded();
    PlaybackService.rpc(new JSONObject().put("op", "queue_remove").put("index", 0));
    MediaRuntimeTest.command("queue_changed");
    main(() -> PlaybackService.current.player.seekTo(4000));
    playing("Third");
    assertFalse("A removed song must not play", history().contains("Second"));
    assertEquals(0, queueLength());
  }

  @Test
  public void nextPlaysASongThatWasQueuedAMomentAgo() throws Exception {
    playFirst(0);
    enqueue("Second");
    MediaRuntimeTest.command("queue_changed");
    preloaded();
    // The queue's new head, and Next before anything tells the player about it.
    PlaybackService.rpc(new JSONObject().put("op", "queue_remove").put("index", 0));
    enqueue("Third", "Second");
    main(() -> PlaybackService.current.next());
    playing("Third");
    playing("Second");
    assertEquals(0, queueLength());
  }

  @Test
  public void pressingNextTwiceSkipsTwoSongs() throws Exception {
    enqueue("Second", "Third");
    playFirst(0);
    preloaded();
    main(() -> {
      PlaybackService.current.next();
      PlaybackService.current.next();
    });
    playing("Third");
    await("Both entries must leave the queue", () -> queueLength() == 0);
  }

  @Test
  public void shuffleStillMovesOnToTheChosenSong() throws Exception {
    enqueue("Second", "Third");
    playFirst(0);
    MediaRuntimeTest.command("shuffle");
    await("Shuffle did not turn on", () -> MediaRuntimeTest.status().optBoolean("shuffle"));
    main(() -> PlaybackService.current.player.seekTo(4000));
    await("Both queued songs must play", () -> history().size() == 3 && queueLength() == 0);
    report("shuffle");
  }

  @Test
  public void anUnplayableSongIsSkippedWhenPlaybackMovesOnByItself() throws Exception {
    enqueue("Missing", "Recovery");
    playFirst(3000);
    await("Playback stopped at a song that cannot play", false,
        () -> MediaRuntimeTest.status().optString("title").equals("Recovery")
            && MediaRuntimeTest.status().optBoolean("playing"));
    // The queue entry is committed when the song starts, which this snapshot can precede.
    await("The song that plays must leave the queue", () -> queueLength() == 0);
    report("one_unplayable");
    assertFalse("A skipped song is not history", history().contains("Missing"));
  }

  @Test
  public void aQueueOfUnplayableSongsStopsInsteadOfRunningForever() throws Exception {
    for (int i = 0; i < 8; i++) enqueue("Missing.m4a?n=" + i);
    playFirst(5000);
    await("Endless skipping", false, () -> !MediaRuntimeTest.status().isNull("error"));
    int left = queueLength();
    assertTrue("Skipping must be bounded, left " + left, left >= 1 && left < 8);
  }

  @Test
  public void endOfTrackTimerStopsEvenWithTheNextSongPrepared() throws Exception {
    enqueue("Second");
    playFirst(0);
    preloaded();
    MediaBridge.execute(new JSONObject().put("op", "sleep").put("end_of_track", true).toString());
    main(() -> PlaybackService.current.player.seekTo(6000));
    await("The timer did not stop the music", () -> MediaRuntimeTest.status().optBoolean("paused"));
    Thread.sleep(500);
    assertEquals("First", MediaRuntimeTest.status().optString("title"));
    assertFalse(history().contains("Second"));
    assertEquals(1, queueLength());
  }

  @Test
  public void aServerThatIsAwayForAWhileDoesNotEndTheMusic() throws Exception {
    try (Outage outage = new Outage(audio, 12_000)) {
      JSONObject song = new JSONObject().put("id", "Away").put("title", "Away").put("kind", "song")
          .put("url", outage.url());
      MediaBridge.execute(new JSONObject().put("op", "play").put("request",
          new JSONObject().put("media", song).put("audio", true)
              .put("stream", new JSONObject().put("url", outage.url()))).toString());
      await("Playback did not come back after the outage", false, 45_000,
          () -> MediaRuntimeTest.status().optString("title").equals("Away")
              && MediaRuntimeTest.status().optDouble("position") > 0.5
              && MediaRuntimeTest.status().optBoolean("playing"));
      assertTrue("The outage was not exercised", outage.refused > 4);
    }
  }

  @Test
  public void thePhoneStaysAwakeWhileTheNextSongIsLookedUp() throws Exception {
    MobileSettings.save(new JSONObject().put("preload_next", false));
    enqueue("Second");
    playFirst(3000);
    scene.moveToState(Lifecycle.State.CREATED);
    // Hold the lane every lookup waits for, as a slow connection would.
    CountDownLatch release = new CountDownLatch(1);
    MediaBridge.playbackStore.execute(() -> {
      try { release.await(20, TimeUnit.SECONDS); }
      catch (InterruptedException e) { Thread.currentThread().interrupt(); }
    });
    try {
      await("First did not end", () -> silence.ended == 1);
      Thread.sleep(300);
      String locks = heldLocks();
      assertTrue("No wake lock while the next song is looked up:\n" + locks, locks.contains("Vidcue:advance"));
    } finally {
      release.countDown();
    }
    playing("Second");
    await("The lock outlived the lookup", () -> !heldLocks().contains("Vidcue:advance"));
    scene.moveToState(Lifecycle.State.RESUMED);
  }

  /** The locks held now; the same dump also lists released ones further down, in its log. */
  private static String heldLocks() throws Exception {
    String dump = shell("dumpsys power");
    int from = dump.indexOf("Wake Locks: size="), to = dump.indexOf("Suspend Blockers: size=");
    assertTrue("Unexpected dumpsys power format", from >= 0 && to > from);
    return dump.substring(from, to);
  }

  private interface Step { void run() throws Exception; }

  /** First ends while the lookup of Second is held back; {@code meanwhile} happens in between. */
  private void duringTheLookup(Step meanwhile) throws Exception {
    MobileSettings.save(new JSONObject().put("preload_next", false));
    enqueue("Second");
    playFirst(4000);
    CountDownLatch release = new CountDownLatch(1);
    MediaBridge.playbackStore.execute(() -> {
      try { release.await(20, TimeUnit.SECONDS); }
      catch (InterruptedException e) { Thread.currentThread().interrupt(); }
    });
    try {
      await("First did not end", () -> silence.ended == 1);
      meanwhile.run();
    } finally {
      release.countDown();
    }
    await("Second was not loaded", () -> MediaRuntimeTest.status().optString("title").equals("Second"));
    Thread.sleep(1500);
    assertFalse("Music started although it was stopped", MediaRuntimeTest.status().optBoolean("playing"));
    assertTrue(MediaRuntimeTest.status().optBoolean("paused"));
    MediaRuntimeTest.command("pause");
    playing("Second");
  }

  @Test
  public void aPauseBetweenTwoSongsIsKept() throws Exception {
    duringTheLookup(() -> main(() -> PlaybackService.current.controlsPlayer.pause()));
  }

  @Test
  public void theSleepTimerBetweenTwoSongsIsKept() throws Exception {
    duringTheLookup(() -> {
      MediaBridge.execute(new JSONObject().put("op", "sleep").put("seconds", 1).toString());
      await("The timer did not fire", () -> MediaRuntimeTest.status().optBoolean("paused"));
    });
  }

  @Test
  public void anotherAppsSoundBetweenTwoSongsIsNotTalkedOver() throws Exception {
    android.media.AudioManager audio = MediaBridge.context.getSystemService(android.media.AudioManager.class);
    android.media.AudioFocusRequest other =
        new android.media.AudioFocusRequest.Builder(android.media.AudioManager.AUDIOFOCUS_GAIN)
            .setOnAudioFocusChangeListener(change -> { }, new android.os.Handler(android.os.Looper.getMainLooper()))
            .build();
    try {
      duringTheLookup(() -> {
        assertEquals(android.media.AudioManager.AUDIOFOCUS_REQUEST_GRANTED, audio.requestAudioFocus(other));
        await("The lost focus was not noticed", () -> MediaRuntimeTest.status().optBoolean("paused"));
        audio.abandonAudioFocusRequest(other);
      });
    } finally {
      audio.abandonAudioFocusRequest(other);
    }
  }

  @Test
  public void nextLeavesASongThatOnlyWaitsForAnotherTry() throws Exception {
    ServerSocket closed = new ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"));
    String nobody = "http://127.0.0.1:" + closed.getLocalPort() + "/Nobody.m3u";
    closed.close();
    PlaybackService.rpc(new JSONObject().put("op", "enqueue").put("media",
        new JSONObject().put("id", "Nobody").put("title", "Nobody").put("kind", "song").put("url", nobody)));
    enqueue("Second");
    playFirst(5000);
    await("First did not end", () -> silence.ended == 1);
    // Several tries in, the pause between them is long enough to notice.
    Thread.sleep(6000);
    assertTrue("A network error must be tried again, not skipped",
        MediaRuntimeTest.status().optBoolean("navigation_pending"));
    long tap = SystemClock.elapsedRealtime();
    main(() -> PlaybackService.current.next());
    playing("Second");
    assertTrue("Next waited for the other song", SystemClock.elapsedRealtime() - tap < 4000);
    await("Both entries must leave the queue", () -> queueLength() == 0);
  }

  private static String shell(String command) throws Exception {
    ParcelFileDescriptor output =
        InstrumentationRegistry.getInstrumentation().getUiAutomation().executeShellCommand(command);
    try (InputStream input = new ParcelFileDescriptor.AutoCloseInputStream(output)) {
      ByteArrayOutputStream bytes = new ByteArrayOutputStream();
      byte[] buffer = new byte[16384];
      int count;
      while ((count = input.read(buffer)) != -1) bytes.write(buffer, 0, count);
      return bytes.toString("UTF-8");
    }
  }

  /** Drops every connection for a while, then serves the song. */
  private static final class Outage implements AutoCloseable {
    final ServerSocket socket = new ServerSocket(0, 10, InetAddress.getByName("127.0.0.1"));
    final long backAt;
    volatile int refused;

    Outage(byte[] audio, long forMs) throws Exception {
      backAt = SystemClock.elapsedRealtime() + forMs;
      PlaybackNavigationTest.CollectionServer responder = new PlaybackNavigationTest.CollectionServer(audio);
      Thread acceptor = new Thread(() -> {
        while (!socket.isClosed()) {
          try {
            Socket client = socket.accept();
            if (SystemClock.elapsedRealtime() < backAt) {
              refused++;
              client.close();
            } else responder.clients.execute(() -> responder.serve(client));
          } catch (IOException closed) {
            break;
          }
        }
        try { responder.close(); } catch (Exception ignored) { }
      }, "outage-fixture");
      acceptor.start();
    }

    String url() {
      return "http://127.0.0.1:" + socket.getLocalPort() + "/Away.m4a";
    }

    @Override
    public void close() throws IOException {
      socket.close();
    }
  }
}
