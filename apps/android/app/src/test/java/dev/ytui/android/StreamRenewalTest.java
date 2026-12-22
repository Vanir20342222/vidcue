package dev.ytui.android;

import static org.junit.Assert.*;

import android.net.Uri;
import androidx.media3.datasource.*;
import java.io.IOException;
import java.util.*;
import java.util.concurrent.atomic.AtomicInteger;
import org.json.JSONObject;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(manifest = Config.NONE, sdk = 35)
@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
public final class StreamRenewalTest {
  private static String cdn(String node, int itag, String extra) {
    return "https://rr1---" + node + ".googlevideo.com/videoplayback?expire=1&itag=" + itag + extra;
  }

  private static JSONObject stream(String node) throws Exception {
    return new JSONObject()
        .put("url", cdn(node, 298, "&sig=a"))
        .put("audio_url", cdn(node, 140, "&xtags=lang%3Den&sig=b"));
  }

  private static IOException http(int code, String url) {
    return new HttpDataSource.InvalidResponseCodeException(
        code, "status", null, Collections.emptyMap(), new DataSpec(Uri.parse(url)), new byte[0]);
  }

  /** ByteArrayDataSource is final; this delegates so a test can fail chosen opens. */
  private static class Fake implements DataSource {
    private final ByteArrayDataSource bytes;

    Fake(byte[] data) {
      bytes = new ByteArrayDataSource(data);
    }

    @Override public long open(DataSpec spec) throws IOException { return bytes.open(spec); }
    @Override public int read(byte[] b, int o, int l) throws IOException { return bytes.read(b, o, l); }
    @Override public Uri getUri() { return bytes.getUri(); }
    @Override public void addTransferListener(TransferListener l) {}
    @Override public void close() throws IOException { bytes.close(); }
  }

  @Before
  public void clear() {
    StreamRenewal.clearForTest();
  }

  @Test
  public void oneResolutionRenewsEveryTrackByFormat() throws Exception {
    JSONObject old = stream("sn-old"), fresh = stream("sn-new");
    AtomicInteger resolves = new AtomicInteger();
    StreamRenewal.register(old, () -> { resolves.incrementAndGet(); return fresh; });
    assertEquals(old.getString("url"), StreamRenewal.current(old.getString("url")));

    assertEquals(fresh.getString("url"), StreamRenewal.renew(old.getString("url")));
    // The audio loader then meets its own 403: no second resolution.
    assertEquals(fresh.getString("audio_url"), StreamRenewal.renew(old.getString("audio_url")));
    assertEquals(1, resolves.get());
    // New loads go straight to the fresh URLs.
    assertEquals(fresh.getString("audio_url"), StreamRenewal.current(old.getString("audio_url")));
  }

  @Test
  public void aCancelledLoaderLeavesAtOnceWhileTheSharedResolutionContinues() throws Exception {
    JSONObject old = stream("sn-old"), fresh = stream("sn-new");
    java.util.concurrent.CountDownLatch release = new java.util.concurrent.CountDownLatch(1);
    AtomicInteger resolves = new AtomicInteger();
    StreamRenewal.register(old, () -> { resolves.incrementAndGet(); release.await(); return fresh; });
    java.util.concurrent.atomic.AtomicReference<Object> video = new java.util.concurrent.atomic.AtomicReference<>();
    java.util.concurrent.atomic.AtomicReference<Object> audio = new java.util.concurrent.atomic.AtomicReference<>();
    Thread first = new Thread(() -> {
      try { video.set(StreamRenewal.renew(old.getString("url"))); } catch (Exception e) { video.set(e); }
    });
    Thread second = new Thread(() -> {
      try { audio.set(StreamRenewal.renew(old.getString("audio_url"))); } catch (Exception e) { audio.set(e); }
    });
    first.start();
    second.start();
    long until = System.currentTimeMillis() + 5_000;
    while (resolves.get() == 0 && System.currentTimeMillis() < until) Thread.sleep(5);
    Thread.sleep(50);
    second.interrupt();
    second.join(1_000);
    assertFalse("an interrupted loader must not wait for the resolution", second.isAlive());
    assertTrue(audio.get() instanceof java.io.InterruptedIOException);
    release.countDown();
    first.join(5_000);
    assertEquals(fresh.getString("url"), video.get());
    assertEquals(1, resolves.get());
    assertEquals(fresh.getString("audio_url"), StreamRenewal.current(old.getString("audio_url")));
  }

  @Test
  public void aDifferentFormatOrLanguageIsNeverSubstituted() throws Exception {
    JSONObject old = stream("sn-old");
    JSONObject fresh =
        new JSONObject()
            .put("url", cdn("sn-new", 299, "&sig=a"))
            .put("audio_url", cdn("sn-new", 140, "&xtags=lang%3Dde&sig=b"));
    StreamRenewal.register(old, () -> fresh);
    assertNull(StreamRenewal.renew(old.getString("url")));
    assertNull(StreamRenewal.renew(old.getString("audio_url")));
  }

  @Test
  public void renewalsAreBoundedAndFailuresFallBack() throws Exception {
    AtomicInteger resolves = new AtomicInteger();
    JSONObject old = stream("sn-0");
    StreamRenewal.register(old, () -> stream("sn-" + resolves.incrementAndGet()));
    String url = old.getString("url");
    for (int i = 0; i < StreamRenewal.MAX_RENEWALS; i++) {
      url = StreamRenewal.renew(url);
      assertNotNull(url);
    }
    assertNull(StreamRenewal.renew(url));
    assertEquals(StreamRenewal.MAX_RENEWALS, resolves.get());

    JSONObject other = stream("sn-x");
    StreamRenewal.register(other, () -> { throw new Exception("offline"); });
    assertNull(StreamRenewal.renew(other.getString("url")));
    // Unknown URLs (other hosts, unregistered items) are left alone.
    assertNull(StreamRenewal.renew("https://example.com/a.mp4"));
    assertEquals("https://example.com/a.mp4", StreamRenewal.current("https://example.com/a.mp4"));
  }

  @Test
  public void manifestBaseUrlsAreRenewableToo() throws Exception {
    String video = cdn("sn-old", 137, "&sig=a"), audio = cdn("sn-old", 251, "&sig=b");
    String xml = "<MPD><BaseURL>" + video.replace("&", "&amp;") + "</BaseURL>"
        + "<BaseURL>" + audio.replace("&", "&amp;") + "</BaseURL></MPD>";
    JSONObject old = new JSONObject().put("url", video).put("dash_manifest", xml);
    assertEquals(Arrays.asList(video, audio), StreamRenewal.urls(old));
    String freshAudio = cdn("sn-new", 251, "&sig=c");
    JSONObject fresh = new JSONObject()
        .put("url", cdn("sn-new", 137, "&sig=d"))
        .put("dash_manifest", "<BaseURL>" + freshAudio.replace("&", "&amp;") + "</BaseURL>");
    StreamRenewal.register(old, () -> fresh);
    assertEquals(freshAudio, StreamRenewal.renew(audio));
  }

  @Test
  public void dataSourceRepeatsTheSameRangeOnTheRenewedUrl() throws Exception {
    String old = cdn("sn-old", 140, ""), fresh = cdn("sn-new", 140, "");
    List<DataSpec> opened = new ArrayList<>();
    DataSource upstream =
        new Fake(new byte[] {0, 1, 2, 3, 4, 5, 6, 7}) {
          @Override
          public long open(DataSpec spec) throws IOException {
            opened.add(spec);
            if (spec.uri.toString().equals(old)) throw http(403, old);
            return super.open(spec);
          }
        };
    RenewingDataSource source =
        new RenewingDataSource(upstream, url -> url, refused -> refused.equals(old) ? fresh : null);
    DataSpec spec =
        new DataSpec.Builder().setUri(old).setPosition(4).setLength(2).build();
    assertEquals(2, source.open(spec));
    byte[] bytes = new byte[2];
    assertEquals(2, source.read(bytes, 0, 2));
    assertArrayEquals(new byte[] {4, 5}, bytes);
    assertEquals(Uri.parse(old), source.getUri());
    assertEquals(2, opened.size());
    assertEquals(fresh, opened.get(1).uri.toString());
    assertEquals(4, opened.get(1).position);
    assertEquals(2, opened.get(1).length);
    source.close();
  }

  @Test
  public void otherFailuresAreNotRenewed() throws Exception {
    String url = cdn("sn-old", 140, "");
    AtomicInteger renewals = new AtomicInteger();
    for (IOException failure : new IOException[] {http(404, url), http(429, url), new IOException("reset")}) {
      DataSource upstream =
          new Fake(new byte[1]) {
            @Override
            public long open(DataSpec spec) throws IOException {
              throw failure;
            }
          };
      RenewingDataSource source =
          new RenewingDataSource(upstream, u -> u, refused -> { renewals.incrementAndGet(); return url; });
      try {
        source.open(new DataSpec(Uri.parse(url)));
        fail();
      } catch (IOException expected) {
        assertSame(failure, expected);
      }
    }
    assertEquals(0, renewals.get());
    assertTrue(StreamRenewal.refused(new IOException(http(410, url))));
  }

  /** Opens {@code url} through an upstream that refuses it until {@code servedAtMs}. */
  private static String openHeldBack(LinkEmbargo embargo, java.util.concurrent.atomic.AtomicLong now,
      long servedAtMs, String url, AtomicInteger renewals) throws Exception {
    List<String> asked = new ArrayList<>();
    DataSource upstream =
        new Fake(new byte[4]) {
          @Override
          public long open(DataSpec spec) throws IOException {
            asked.add(spec.uri.toString());
            if (now.get() < servedAtMs && spec.uri.toString().equals(url)) throw http(403, url);
            return super.open(spec);
          }
        };
    new RenewingDataSource(upstream, u -> u,
            refused -> { renewals.incrementAndGet(); return cdn("sn-fresh", 140, ""); }, embargo)
        .open(new DataSpec(Uri.parse(url)));
    return asked.get(asked.size() - 1);
  }

  @Test
  public void aBrandNewLinkIsAskedAgainInsteadOfReplaced() throws Exception {
    java.util.concurrent.atomic.AtomicLong now = new java.util.concurrent.atomic.AtomicLong(1000);
    LinkEmbargo embargo = new LinkEmbargo(now::get, now::addAndGet);
    AtomicInteger renewals = new AtomicInteger();
    String url = cdn("sn-new", 140, "");
    assertEquals(url, openHeldBack(embargo, now, 1000 + 2800, url, renewals));
    assertEquals("The same link worked after 2.8 s", 0, renewals.get());
    assertTrue(now.get() >= 3800 && now.get() < 3800 + 2 * LinkEmbargo.STEP_MS);
    // It has served now: a refusal midway means it is used up.
    long later = now.get();
    assertEquals(cdn("sn-fresh", 140, ""), openHeldBack(embargo, now, Long.MAX_VALUE, url, renewals));
    assertEquals(1, renewals.get());
    assertEquals("No waiting for a link that worked before", later, now.get());
  }

  @Test
  public void aLinkThatStaysRefusedIsReplacedAfterAFewSeconds() throws Exception {
    java.util.concurrent.atomic.AtomicLong now = new java.util.concurrent.atomic.AtomicLong();
    LinkEmbargo embargo = new LinkEmbargo(now::get, now::addAndGet);
    AtomicInteger renewals = new AtomicInteger();
    openHeldBack(embargo, now, Long.MAX_VALUE, cdn("sn-dead", 140, ""), renewals);
    assertEquals(1, renewals.get());
    assertTrue("waited " + now.get(), now.get() <= LinkEmbargo.WINDOW_MS + LinkEmbargo.STEP_MS);
  }

  @Test
  public void aCancelledLoaderStopsWaitingAtOnce() throws Exception {
    LinkEmbargo embargo = new LinkEmbargo(() -> 0, milliseconds -> { throw new InterruptedException(); });
    embargo.asked("link");
    try {
      embargo.waitFor("link");
      fail();
    } catch (java.io.InterruptedIOException expected) {
      assertTrue("The interruption must stay visible", Thread.interrupted());
    }
  }

  @Test
  public void startupGateStaysSmallWhileTheBufferGrows() {
    assertEquals(100, PlaybackPolicy.START_BUFFER_MS);
    assertTrue(PlaybackPolicy.MIN_BUFFER_MS >= 30_000);
    assertTrue(PlaybackPolicy.MAX_BUFFER_MS >= PlaybackPolicy.MIN_BUFFER_MS);
    assertTrue(PlaybackPolicy.REBUFFER_MS > PlaybackPolicy.START_BUFFER_MS);
  }

  /** Hours of playback can meet more refusals than one bad minute may. */
  @Test
  public void oldRenewalsDoNotCountForever() throws Exception {
    AtomicInteger resolves = new AtomicInteger();
    java.util.concurrent.atomic.AtomicLong now = new java.util.concurrent.atomic.AtomicLong();
    JSONObject old = stream("sn-0");
    StreamRenewal.register(old, () -> stream("sn-" + resolves.incrementAndGet()), now::get);
    String first = old.getString("url"), url = first;
    for (int i = 0; i < 4 * StreamRenewal.MAX_RENEWALS; i++) {
      now.addAndGet(StreamRenewal.RENEWAL_WINDOW_MS);
      url = StreamRenewal.renew(url);
      assertNotNull("renewal " + i, url);
    }
    // The player keeps asking for the URL it started with.
    assertEquals(url, StreamRenewal.current(first));
    for (int i = 1; i < StreamRenewal.MAX_RENEWALS; i++) url = StreamRenewal.renew(url);
    assertNull("still bounded within the window", StreamRenewal.renew(url));
  }
}
