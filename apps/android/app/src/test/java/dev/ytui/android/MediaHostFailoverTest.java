package dev.ytui.android;

import static org.junit.Assert.*;

import java.io.IOException;
import java.net.Proxy;
import java.net.ServerSocket;
import java.util.concurrent.TimeUnit;
import java.util.function.Function;
import okhttp3.*;
import okhttp3.mockwebserver.*;
import org.junit.Test;

public final class MediaHostFailoverTest {
  private static final String PRIMARY =
      "https://rr4---sn-2oh0j5-5c.googlevideo.com/videoplayback?expire=1&ei=x"
          + "&mn=sn-2oh0j5-5c%2Csn-4g5ednsd&fvip=2&itag=251&sig=abc";

  @Test
  public void theBackupIsTheSecondNodeAtTheFallbackAddressWithTheSameSignedUrl() {
    HttpUrl primary = HttpUrl.get(PRIMARY);
    assertEquals("rr2---sn-4g5ednsd.googlevideo.com", MediaHostFailover.backupHost(primary));
    HttpUrl backup = MediaHostFailover.backup(new Request.Builder().url(primary).build());
    assertEquals(primary.newBuilder().host("rr2---sn-4g5ednsd.googlevideo.com").build(), backup);
    // Without fvip the virtual IP number stays.
    assertEquals(
        "rr4---sn-4g5ednsd.googlevideo.com",
        MediaHostFailover.backupHost(
            HttpUrl.get(
                "https://rr4---sn-2oh0j5-5c.googlevideo.com/videoplayback?mn=sn-2oh0j5-5c,sn-4g5ednsd")));
    // From the backup, the other node is the primary.
    assertEquals(
        "rr2---sn-2oh0j5-5c.googlevideo.com",
        MediaHostFailover.backupHost(
            HttpUrl.get(PRIMARY).newBuilder().host("rr2---sn-4g5ednsd.googlevideo.com").build()));
  }

  @Test
  public void hlsSegmentsCarryTheNodesInTheirPath() {
    assertEquals(
        "rr3---sn-b2.googlevideo.com",
        MediaHostFailover.backupHost(
            HttpUrl.get(
                "https://r5---sn-a1.googlevideo.com/videoplayback/id/abc.1/itag/140"
                    + "/mn/sn-a1%2Csn-b2/fvip/3/sq/0/file/seg.ts")));
  }

  @Test
  public void onlyYouTubeStreamUrlsWithAValidBackupMove() {
    for (String url :
        new String[] {
          "https://example.com/videoplayback?mn=sn-a,sn-b&fvip=1",
          "https://manifest.googlevideo.com/api/manifest/hls_variant?mn=sn-a,sn-b",
          "https://rr4---sn-a.googlevideo.com/videoplayback?fvip=1",
          "https://rr4---sn-a.googlevideo.com/videoplayback?mn=sn-a",
          "https://rr4---sn-a.googlevideo.com/videoplayback?mn=sn-a,evil.com%2Fx&fvip=1",
          "https://rr4---sn-a.googlevideo.com/videoplayback?mn=sn-a,sn-b.evil.com&fvip=1",
          "https://rr4---sn-a.googlevideo.com/other?mn=sn-a,sn-b&fvip=1",
        })
      assertNull(url, MediaHostFailover.backupHost(HttpUrl.get(url)));
    // An injected fvip keeps the host's own number.
    assertEquals(
        "rr4---sn-b.googlevideo.com",
        MediaHostFailover.backupHost(
            HttpUrl.get("https://rr4---sn-a.googlevideo.com/videoplayback?mn=sn-a,sn-b&fvip=1.x")));
  }

  @Test
  public void aConnectionProbeIsMovedLikeItsStream() {
    HttpUrl stream = HttpUrl.get(PRIMARY);
    Request probe =
        new Request.Builder()
            .url("https://rr4---sn-2oh0j5-5c.googlevideo.com/generate_204")
            .tag(MediaHostFailover.Probe.class, new MediaHostFailover.Probe(stream))
            .build();
    assertEquals(
        HttpUrl.get("https://rr2---sn-4g5ednsd.googlevideo.com/generate_204"),
        MediaHostFailover.backup(probe));
  }

  @Test
  public void aSilentPrimaryLosesToTheBackupAndIsThenSkipped() throws Exception {
    try (MockWebServer primary = new MockWebServer(); MockWebServer backup = new MockWebServer()) {
      primary.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE));
      backup.enqueue(new MockResponse().setBody("backup"));
      backup.enqueue(new MockResponse().setBody("again"));
      primary.start();
      backup.start();
      OkHttpClient client = client(100, to(primary, backup));
      long at = System.nanoTime();
      try (Response response = get(client, primary.url("/videoplayback"))) {
        assertEquals("backup", response.body().string());
        assertEquals("backup", response.header(MediaHostFailover.EDGE_HEADER));
      }
      assertTrue(
          "The backup must not wait out the primary's connect or read timeout",
          System.nanoTime() - at < TimeUnit.SECONDS.toNanos(3));
      try (Response response = get(client, primary.url("/videoplayback"))) {
        assertEquals("again", response.body().string());
      }
      assertEquals("A dead primary is not asked again", 1, primary.getRequestCount());
      shutdown(client);
    }
  }

  @Test
  public void aPrimaryThatAnswersIsUsedAndTheBackupIsNeverAsked() throws Exception {
    try (MockWebServer primary = new MockWebServer(); MockWebServer backup = new MockWebServer()) {
      primary.enqueue(new MockResponse().setBody("primary"));
      primary.enqueue(new MockResponse().setResponseCode(403));
      primary.start();
      backup.start();
      OkHttpClient client = client(5000, to(primary, backup));
      try (Response response = get(client, primary.url("/videoplayback"))) {
        assertEquals("primary", response.body().string());
        assertNull(response.header(MediaHostFailover.EDGE_HEADER));
      }
      // An HTTP answer, even a refusal, is the node's answer: no second node is tried.
      try (Response response = get(client, primary.url("/videoplayback"))) {
        assertEquals(403, response.code());
      }
      assertEquals(0, backup.getRequestCount());
      shutdown(client);
    }
  }

  @Test
  public void aRefusedPrimaryMovesWithoutWaitingForTheHedge() throws Exception {
    int closed;
    try (ServerSocket socket = new ServerSocket(0)) {
      closed = socket.getLocalPort();
    }
    try (MockWebServer backup = new MockWebServer()) {
      backup.enqueue(new MockResponse().setBody("backup"));
      backup.start();
      HttpUrl dead = backup.url("/videoplayback").newBuilder().port(closed).build();
      OkHttpClient client =
          client(20_000, request -> request.url().port() == closed
              ? request.url().newBuilder().port(backup.getPort()).build() : null);
      long at = System.nanoTime();
      try (Response response = get(client, dead)) {
        assertEquals("backup", response.body().string());
      }
      assertTrue(System.nanoTime() - at < TimeUnit.SECONDS.toNanos(5));
      shutdown(client);
    }
  }

  @Test
  public void cancellingTheRequestStopsBothNodes() throws Exception {
    try (MockWebServer primary = new MockWebServer(); MockWebServer backup = new MockWebServer()) {
      primary.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE));
      backup.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE));
      primary.start();
      backup.start();
      OkHttpClient client = client(50, to(primary, backup));
      Call call = client.newCall(new Request.Builder().url(primary.url("/videoplayback")).build());
      java.util.concurrent.CompletableFuture<Throwable> failed =
          java.util.concurrent.CompletableFuture.supplyAsync(
              () -> {
                try (Response ignored = call.execute()) {
                  return null;
                } catch (IOException expected) {
                  return expected;
                }
              });
      assertNotNull(backup.takeRequest(3, TimeUnit.SECONDS));
      call.cancel();
      assertNotNull(failed.get(3, TimeUnit.SECONDS));
      shutdown(client);
    }
  }

  @Test
  public void theBackupMarkIsFoundInMedia3sLowercasedHeaders() throws Exception {
    try (MockWebServer primary = new MockWebServer(); MockWebServer backup = new MockWebServer()) {
      primary.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE));
      backup.enqueue(new MockResponse().setBody("backup"));
      primary.start();
      backup.start();
      OkHttpClient client = client(50, to(primary, backup));
      try (Response response = get(client, primary.url("/videoplayback"))) {
        assertTrue(MediaHostFailover.servedByBackup(response.headers().toMultimap()));
      }
      assertFalse(
          MediaHostFailover.servedByBackup(
              java.util.Collections.singletonMap("content-type", java.util.List.of("audio/webm"))));
      shutdown(client);
    }
  }

  @Test
  public void theMediaClientCarriesTheFailover() {
    assertNotNull(MediaHostFailover.of(PlaybackHttp.newClient(null).build()));
  }

  private static Function<Request, HttpUrl> to(MockWebServer primary, MockWebServer backup) {
    return request ->
        request.url().port() == primary.getPort()
            ? request.url().newBuilder().port(backup.getPort()).build()
            : null;
  }

  private static OkHttpClient client(long hedgeMs, Function<Request, HttpUrl> backups) {
    return MediaHostFailover.attach(
        new OkHttpClient.Builder()
            .proxy(Proxy.NO_PROXY)
            .connectTimeout(4, TimeUnit.SECONDS)
            .readTimeout(10, TimeUnit.SECONDS)
            .addInterceptor(
                new MediaHostFailover(hedgeMs, backups, () -> System.nanoTime() / 1_000_000L))
            .build());
  }

  private static Response get(OkHttpClient client, HttpUrl url) throws IOException {
    return client.newCall(new Request.Builder().url(url).build()).execute();
  }

  private static void shutdown(OkHttpClient client) {
    client.dispatcher().cancelAll();
    client.connectionPool().evictAll();
    client.dispatcher().executorService().shutdownNow();
  }
}
