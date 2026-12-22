package dev.ytui.android;

import static org.junit.Assert.*;
import static org.junit.Assume.assumeTrue;

import android.content.Intent;
import android.os.SystemClock;
import androidx.lifecycle.Lifecycle;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.test.core.app.ActivityScenario;
import androidx.test.platform.app.InstrumentationRegistry;
import java.io.File;
import java.io.FileWriter;
import java.util.*;
import java.util.concurrent.TimeUnit;
import org.json.*;
import org.junit.*;

/**
 * A real listening session over the network: public songs one after another in the background, and
 * a public video that is watched and sought. Every silence, stall and failure is recorded.
 *
 * <p>Opt-in only ({@code -e vidcue_live measure|enforce}); {@code enforce} fails on any audible
 * break. Public page URLs only, overridable with {@code vidcue_live_songs}/{@code
 * vidcue_live_videos} (comma separated); the report never contains a stream URL.
 */
@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
public final class LiveSessionTest {
  @Rule
  public androidx.test.rule.GrantPermissionRule notifications =
      androidx.test.rule.GrantPermissionRule.grant(
          android.os.Build.VERSION.SDK_INT >= 33
              ? new String[] {"android.permission.POST_NOTIFICATIONS"}
              : new String[] {});

  private static final String[] SONGS = {
    // The all-A id does not exist: an unavailable song in the middle of the queue.
    "dQw4w9WgXcQ", "kJQP7kiw5Fk", "5Ti0YTES5uM", "AAAAAAAAAAA", "fJ9rUzIMcZQ", "hTWKbfoikeg"
  };
  private static final String[] VIDEOS = {"aqz-KE-bpKQ", "eRsGyueVLvQ"};

  private final String mode =
      InstrumentationRegistry.getArguments().getString("vidcue_live", "off");
  private final StringBuilder report = new StringBuilder();
  private JSONObject mobile;
  private boolean broken;

  private static final class Watch implements Player.Listener {
    long since = -1, silence, longest;
    int stalls;
    final List<String> errors = new ArrayList<>();

    @Override
    public void onIsPlayingChanged(boolean playing) {
      long now = SystemClock.elapsedRealtime();
      if (!playing) {
        since = now;
        stalls++;
      } else if (since >= 0) {
        silence += now - since;
        longest = Math.max(longest, now - since);
        since = -1;
      }
    }

    @Override
    public void onPlayerError(PlaybackException error) {
      errors.add(error.getErrorCodeName());
    }

    void reset() {
      silence = longest = 0;
      stalls = 0;
      errors.clear();
      if (since >= 0) since = SystemClock.elapsedRealtime();
    }
  }

  private final Watch watch = new Watch();

  @Before
  public void setup() throws Exception {
    assumeTrue("Opt-in: -e vidcue_live measure|enforce", mode.equals("measure") || mode.equals("enforce"));
    mobile = MobileSettings.snapshot();
    MobileSettings.save(new JSONObject().put("preload_next", true).put("background_playback", true)
        .put("autoplay_related", false).put("resume_on_play", false));
  }

  @After
  public void cleanup() throws Exception {
    if (mobile == null) return;
    MediaRuntimeTest.command("stop");
    MediaBridge.playbackStore.submit(() -> null).get(10, TimeUnit.SECONDS);
    PlaybackNavigationTest.clearQueue();
    MobileSettings.save(mobile);
    android.util.Log.i("LiveSession", report.toString());
    try (FileWriter out = new FileWriter(
        new File(MediaBridge.context.getExternalFilesDir(null), "live-session.txt"), true)) {
      out.write(report + "\n");
    }
  }

  private static List<String> ids(String argument, String[] defaults) {
    String given = InstrumentationRegistry.getArguments().getString(argument, "");
    return given.isEmpty() ? Arrays.asList(defaults) : Arrays.asList(given.split(","));
  }

  private static JSONObject media(String id, String kind) throws Exception {
    return new JSONObject().put("id", id).put("title", id).put("kind", kind)
        .put("url", "https://" + (kind.equals("song") ? "music" : "www") + ".youtube.com/watch?v=" + id);
  }

  private static void main(Runnable action) {
    InstrumentationRegistry.getInstrumentation().runOnMainSync(action);
  }

  private static String playingId() throws Exception {
    JSONObject media = MediaRuntimeTest.status().optJSONObject("media");
    return media == null ? "" : media.optString("id");
  }

  /** Waits until {@code id} plays past {@code seconds}; the wait in ms, or -1. */
  private static long reach(String id, double seconds, long limitMs) throws Exception {
    long start = SystemClock.elapsedRealtime();
    while (SystemClock.elapsedRealtime() - start < limitMs) {
      JSONObject status = MediaRuntimeTest.status();
      if (playingId().equals(id) && status.optBoolean("playing") && status.optDouble("position") >= seconds)
        return SystemClock.elapsedRealtime() - start;
      Thread.sleep(20);
    }
    return -1;
  }

  private void line(String text) {
    report.append(text).append('\n');
  }

  /** Resolves like a tap; false when YouTube refuses this network the item. */
  private boolean play(JSONObject media, boolean audio) throws Exception {
    long start = SystemClock.elapsedRealtime();
    JSONObject reply = new JSONObject(NativeBridge.request(new JSONObject().put("op", "resolve")
        .put("media", media).put("audio", audio).put("quality", "720").toString()));
    if (!reply.optBoolean("ok")) {
      line(media.optString("id") + " refused: " + reply.optString("code") + " " + reply.optString("error"));
      return false;
    }
    line(media.optString("id") + " resolved_ms=" + (SystemClock.elapsedRealtime() - start));
    MediaBridge.execute(new JSONObject().put("op", "play").put("request",
        new JSONObject().put("media", media).put("audio", audio).put("quality", "720")
            .put("stream", reply.getJSONObject("data"))).toString());
    return true;
  }

  @Test
  public void songsKeepPlayingInTheBackground() throws Exception {
    try (ActivityScenario<RustActivity> scene = ActivityScenario.launch(
        new Intent(MediaBridge.context, RustActivity.class))) {
      PlaybackNavigationTest.clearQueue();
      List<String> songs = new ArrayList<>(ids("vidcue_live_songs", SONGS));
      while (!songs.isEmpty() && !play(media(songs.get(0), "song"), true)) songs.remove(0);
      assumeTrue("YouTube refuses this network every song", songs.size() > 1);
      for (String id : songs.subList(1, songs.size()))
        PlaybackService.rpc(new JSONObject().put("op", "enqueue").put("media", media(id, "song")));
      MediaRuntimeTest.command("queue_changed");
      line("first start_ms=" + reach(songs.get(0), 0.3, 30_000));
      main(() -> PlaybackService.current.player.addListener(watch));
      scene.moveToState(Lifecycle.State.CREATED);
      String current = songs.get(0);
      for (int played = 1; played < songs.size(); played++) {
        // Listen for a while, then jump to the last seconds: the change of song is the subject.
        long heard = SystemClock.elapsedRealtime();
        while (!MediaRuntimeTest.status().optBoolean("next_preloaded")
            && SystemClock.elapsedRealtime() - heard < 15_000) Thread.sleep(50);
        long preload = SystemClock.elapsedRealtime() - heard;
        boolean lined = MediaRuntimeTest.status().optBoolean("next_lined_up");
        double duration = MediaRuntimeTest.status().optDouble("duration");
        main(() -> PlaybackService.current.player.seekTo((long) (duration * 1000) - 5000));
        if (reach(current, duration - 4.5, 15_000) < 0) line(current + " did not continue after the seek");
        watch.reset();
        String previous = current, status = "";
        long start = SystemClock.elapsedRealtime();
        while (SystemClock.elapsedRealtime() - start < 45_000) {
          JSONObject now = MediaRuntimeTest.status();
          status = now.optString("error");
          if (!playingId().equals(previous) && now.optBoolean("playing") && now.optDouble("position") > 1) break;
          if (!now.isNull("error") && MediaRuntimeTest.status().optBoolean("navigation_pending") == false
              && SystemClock.elapsedRealtime() - start > 20_000) break;
          Thread.sleep(20);
        }
        current = playingId();
        boolean moved = !current.equals(previous) && MediaRuntimeTest.status().optBoolean("playing");
        line("change " + previous + " -> " + current + " moved=" + moved + " silence_ms=" + watch.silence
            + " breaks=" + watch.stalls + " preload_ms=" + preload + " lined_up=" + lined
            + " player_errors=" + watch.errors + (moved ? "" : " error=\"" + status + "\""));
        if (!moved || watch.silence > 0) broken = true;
        if (!moved) break;
        if (songs.indexOf(current) >= songs.size() - 1) break;
      }
      scene.moveToState(Lifecycle.State.RESUMED);
    }
    if (mode.equals("enforce")) assertFalse("The music stopped or paused:\n" + report, broken);
  }

  private static void network(boolean on) throws Exception {
    for (String radio : new String[] {"wifi", "data"}) {
      android.os.ParcelFileDescriptor done = InstrumentationRegistry.getInstrumentation().getUiAutomation()
          .executeShellCommand("svc " + radio + (on ? " enable" : " disable"));
      try (java.io.InputStream output = new android.os.ParcelFileDescriptor.AutoCloseInputStream(done)) {
        while (output.read() != -1) { }
      }
    }
    android.net.ConnectivityManager connectivity =
        MediaBridge.context.getSystemService(android.net.ConnectivityManager.class);
    long limit = SystemClock.elapsedRealtime() + 30_000;
    while ((connectivity.getActiveNetwork() != null) != on) {
      assertTrue("The emulator's network did not switch", SystemClock.elapsedRealtime() < limit);
      Thread.sleep(100);
    }
  }

  /**
   * The route that needs the isolated JavaScript solver: songs the quick route is refused, and
   * every link that is renewed after YouTube cut a stream off ({@code fresh}).
   */
  @Test
  public void songsUnlockThroughTheSolver() throws Exception {
    try (ActivityScenario<RustActivity> scene = ActivityScenario.launch(
        new Intent(MediaBridge.context, RustActivity.class))) {
      int unlocked = 0;
      for (String id : ids("vidcue_live_songs", new String[] {"dQw4w9WgXcQ", "kJQP7kiw5Fk", "9bZkp7q19f0"})) {
        long start = SystemClock.elapsedRealtime();
        JSONObject reply = new JSONObject(NativeBridge.request(new JSONObject().put("op", "resolve")
            .put("media", media(id, "song")).put("audio", true).put("quality", "720").put("fresh", true).toString()));
        long took = SystemClock.elapsedRealtime() - start;
        if (!reply.optBoolean("ok")) {
          line("solver " + id + " ms=" + took + " code=" + reply.optString("code") + " \"" + reply.optString("error")
              + "\" detail=\"" + reply.optString("detail") + "\"");
          continue;
        }
        JSONObject stream = reply.getJSONObject("data");
        unlocked++;
        MediaBridge.execute(new JSONObject().put("op", "play").put("request", new JSONObject()
            .put("media", media(id, "song")).put("audio", true).put("stream", stream)).toString());
        line("solver " + id + " ms=" + took + " route=" + stream.optString("resolution_route")
            + " " + accepted(stream.optString("url"))
            + " js_ms=" + stream.optLong("resolution_js_ms", -1) + " playing_after_ms=" + reach(id, 1, 20_000));
      }
      if (unlocked == 0) broken = true;
    }
    if (mode.equals("enforce")) assertFalse("Nothing could be unlocked:\n" + report, broken);
  }

  /**
   * The kind of link, whether YouTube serves its first bytes, and if it refuses them, when the same
   * link starts to work. Never the link itself.
   */
  private static String accepted(String url) throws Exception {
    android.net.Uri link = android.net.Uri.parse(url);
    String kind = "client=" + link.getQueryParameter("c") + " itag=" + link.getQueryParameter("itag");
    okhttp3.Request request = new okhttp3.Request.Builder().url(url + "&range=0-999").build();
    long start = SystemClock.elapsedRealtime();
    String first = "";
    while (true) {
      String answer;
      try (okhttp3.Response response = PlaybackHttp.client().newCall(request).execute()) {
        answer = Integer.toString(response.code());
      } catch (java.io.IOException unreachable) {
        answer = unreachable.getClass().getSimpleName();
      }
      long after = SystemClock.elapsedRealtime() - start;
      if (first.isEmpty()) first = answer;
      if (!answer.equals("403"))
        return kind + " http=" + first + (first.equals("403") ? " works_after_ms=" + after : "");
      if (after > 20_000) return kind + " http=403 still_refused_after_ms=" + after;
      Thread.sleep(1000);
    }
  }

  /** The jump past the buffered part makes the loss heard at once, like a long tunnel does. */
  @Test
  public void aLostNetworkStopsTheMusicOnlyUntilItIsBack() throws Exception {
    try (ActivityScenario<RustActivity> scene = ActivityScenario.launch(
        new Intent(MediaBridge.context, RustActivity.class))) {
      PlaybackNavigationTest.clearQueue();
      String song = null;
      for (String id : ids("vidcue_live_songs", SONGS)) if (play(media(id, "song"), true)) { song = id; break; }
      assumeTrue("YouTube refuses this network every song", song != null);
      assertTrue(reach(song, 2, 30_000) >= 0);
      scene.moveToState(Lifecycle.State.CREATED);
      long back;
      String shown;
      network(false);
      try {
        main(() -> PlaybackService.current.player.seekTo(150_000));
        Thread.sleep(20_000);
        assertFalse("The loss was not exercised", MediaRuntimeTest.status().optBoolean("playing"));
        shown = MediaRuntimeTest.status().optString("error");
      } finally {
        network(true);
      }
      back = reach(song, 150.3, 40_000);
      line("network back: playing_after_ms=" + back + " message_while_away=\"" + shown + "\"");
      if (back < 0) broken = true;
      scene.moveToState(Lifecycle.State.RESUMED);
    }
    if (mode.equals("enforce")) assertFalse("Playback stayed stopped:\n" + report, broken);
  }

  /** Nothing is touched for {@code vidcue_live_minutes}: what breaks after minutes shows here. */
  @Test
  public void undisturbedListening() throws Exception {
    int minutes = Integer.parseInt(InstrumentationRegistry.getArguments().getString("vidcue_live_minutes", "0"));
    assumeTrue("Give -e vidcue_live_minutes N", minutes > 0);
    boolean audio = !InstrumentationRegistry.getArguments().getString("vidcue_live_kind", "song").equals("video");
    String kind = audio ? "song" : "video";
    try (ActivityScenario<RustActivity> scene = ActivityScenario.launch(
        new Intent(MediaBridge.context, RustActivity.class))) {
      PlaybackNavigationTest.clearQueue();
      List<String> items = new ArrayList<>(ids(audio ? "vidcue_live_songs" : "vidcue_live_videos", audio ? SONGS : VIDEOS));
      while (!items.isEmpty() && !play(media(items.get(0), kind), audio)) items.remove(0);
      assumeTrue("YouTube refuses this network everything", !items.isEmpty());
      for (String id : items.subList(1, items.size()))
        PlaybackService.rpc(new JSONObject().put("op", "enqueue").put("media", media(id, kind)));
      MediaRuntimeTest.command("queue_changed");
      assertTrue(reach(items.get(0), 0.3, 30_000) >= 0);
      main(() -> PlaybackService.current.player.addListener(watch));
      if (audio) scene.moveToState(Lifecycle.State.CREATED);
      long start = SystemClock.elapsedRealtime(), end = start + minutes * 60_000L;
      String current = items.get(0);
      long low = Long.MAX_VALUE;
      while (SystemClock.elapsedRealtime() < end) {
        Thread.sleep(250);
        JSONObject now = MediaRuntimeTest.status();
        double left = now.optDouble("duration") - now.optDouble("position");
        if (left > 65 && now.optDouble("position") > 20) low = Math.min(low, now.optLong("buffered_ms"));
        if (!playingId().equals(current)) {
          line("at_s=" + (SystemClock.elapsedRealtime() - start) / 1000 + " change " + current + " -> " + playingId()
              + " silence_ms=" + watch.silence);
          current = playingId();
        }
        if (!now.isNull("error")) {
          line("at_s=" + (SystemClock.elapsedRealtime() - start) / 1000 + " error=\"" + now.optString("error") + "\"");
          broken = true;
          break;
        }
      }
      line("listened_s=" + (SystemClock.elapsedRealtime() - start) / 1000 + " kind=" + kind + " breaks=" + watch.stalls
          + " silence_ms=" + watch.silence + " longest_ms=" + watch.longest + " lowest_buffer_ms="
          + (low == Long.MAX_VALUE ? -1 : low) + " player_errors=" + watch.errors);
      if (watch.silence > 0 || watch.since >= 0) broken = true;
      scene.moveToState(Lifecycle.State.RESUMED);
    }
    if (mode.equals("enforce")) assertFalse("Listening was interrupted:\n" + report, broken);
  }

  @Test
  public void aVideoPlaysAndSeeksWithoutLastingStalls() throws Exception {
    try (ActivityScenario<RustActivity> scene = ActivityScenario.launch(
        new Intent(MediaBridge.context, RustActivity.class))) {
      PlaybackNavigationTest.clearQueue();
      boolean any = false;
      for (String id : ids("vidcue_live_videos", VIDEOS)) {
        JSONObject video = media(id, "video");
        if (!play(video, false)) continue;
        any = true;
        long start = reach(id, 0.3, 30_000);
        main(() -> PlaybackService.current.player.addListener(watch));
        watch.reset();
        long steady = reach(id, 10, 30_000);
        line("video " + id + " start_ms=" + start + " ten_seconds_ms=" + steady + " stalls=" + watch.stalls
            + " stall_ms=" + watch.silence + " buffered_ms=" + MediaRuntimeTest.status().optLong("buffered_ms"));
        if (start < 0 || steady < 0) broken = true;
        // Around the 60 s mark is where the CDN was seen to refuse a stream URL mid-play.
        for (int target : new int[] {55, 200, 120}) {
          watch.reset();
          main(() -> PlaybackService.current.player.seekTo(target * 1000L));
          long back = reach(id, target + 0.2, 30_000);
          long on = back < 0 ? -1 : reach(id, target + 6, 30_000);
          line("seek " + id + " to=" + target + " playing_after_ms=" + back + " six_more_ms=" + on
              + " longest_stall_ms=" + watch.longest + " player_errors=" + watch.errors);
          if (on < 0) broken = true;
        }
        main(() -> PlaybackService.current.player.removeListener(watch));
        MediaRuntimeTest.command("stop");
      }
      assumeTrue("YouTube refuses this network every video", any);
    }
    if (mode.equals("enforce")) assertFalse("A video did not play on:\n" + report, broken);
  }
}
