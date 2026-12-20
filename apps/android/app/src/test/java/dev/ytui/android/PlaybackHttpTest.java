package dev.ytui.android;

import static org.junit.Assert.*;

import java.net.Proxy;
import java.util.concurrent.TimeUnit;
import okhttp3.*;
import okhttp3.mockwebserver.*;
import org.junit.Test;

public final class PlaybackHttpTest {
  @Test
  public void promotionDoesNotReviveCancelledSocketsOrRetainForegroundCalls() {
    OkHttpClient client = new OkHttpClient();
    PlaybackHttp.Cancellation calls = new PlaybackHttp.Cancellation();
    Call speculative = calls.track(client.newCall(new Request.Builder().url("https://example.invalid/").build()));
    calls.cancel();
    assertTrue(speculative.isCanceled());
    calls.promote();
    assertTrue(calls.isPromoted());
    Call foreground = calls.track(client.newCall(new Request.Builder().url("https://example.invalid/").build()));
    calls.cancel();
    assertTrue(speculative.isCanceled());
    assertFalse(foreground.isCanceled());
  }

  @Test
  public void aClosedPooledConnectionRecoversWithoutRetryingRateLimits() throws Exception {
    OkHttpClient client = PlaybackHttp.newClient(null).proxy(Proxy.NO_PROXY).build();
    try (MockWebServer server = new MockWebServer()) {
      server.enqueue(new MockResponse().setBody("first"));
      server.enqueue(new MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST));
      server.enqueue(new MockResponse().setBody("recovered"));
      server.enqueue(new MockResponse().setResponseCode(429).addHeader("Retry-After", "30"));
      server.start();
      try (Response first =
          client.newCall(new Request.Builder().url(server.url("/first")).build()).execute()) {
        assertEquals("first", first.body().string());
      }
      try (Response next =
          client.newCall(new Request.Builder().url(server.url("/next")).build()).execute()) {
        assertEquals("recovered", next.body().string());
      }
      assertEquals(3, server.getRequestCount());
      assertEquals(0, server.takeRequest(2, TimeUnit.SECONDS).getSequenceNumber());
      assertEquals(
          "Failure must occur on the reused socket",
          1,
          server.takeRequest(2, TimeUnit.SECONDS).getSequenceNumber());
      assertEquals(
          "Recovery must use a fresh connection",
          0,
          server.takeRequest(2, TimeUnit.SECONDS).getSequenceNumber());
      try (Response limited =
          client.newCall(new Request.Builder().url(server.url("/limited")).build()).execute()) {
        assertEquals(429, limited.code());
      }
      assertNotNull(server.takeRequest(2, TimeUnit.SECONDS));
      assertNull(
          "HTTP429 must never trigger another request",
          server.takeRequest(200, TimeUnit.MILLISECONDS));
      assertEquals(4, server.getRequestCount());
    } finally {
      client.connectionPool().evictAll();
      client.dispatcher().executorService().shutdownNow();
    }
  }

  @Test
  public void theStreamUrlsAddressFamilyIsReadFromYouTubeHostsOnly() {
    PlaybackHttp.noteStream(
        HttpUrl.get("https://rr1---sn-a.googlevideo.com/videoplayback?ip=2001%3Adb8%3A%3A1&mn=sn-a"));
    assertEquals(6, PlaybackHttp.streamFamily());
    PlaybackHttp.noteStream(HttpUrl.get("https://example.com/videoplayback?ip=192.0.2.1"));
    assertEquals(6, PlaybackHttp.streamFamily());
    PlaybackHttp.noteStream(
        HttpUrl.get("https://rr1---sn-a.googlevideo.com/videoplayback/id/x/ip/192.0.2.1/sq/0"));
    assertEquals(4, PlaybackHttp.streamFamily());
    PlaybackHttp.noteStream(HttpUrl.get("https://rr1---sn-a.googlevideo.com/videoplayback?ip=x"));
    assertEquals(4, PlaybackHttp.streamFamily());
  }

  @Test
  public void addressesStartWithIpv4AndAlternateFamilies() throws Exception {
    java.net.InetAddress v6a = java.net.InetAddress.getByName("2001:db8::1");
    java.net.InetAddress v6b = java.net.InetAddress.getByName("2001:db8::2");
    java.net.InetAddress v4a = java.net.InetAddress.getByName("192.0.2.1");
    java.net.InetAddress v4b = java.net.InetAddress.getByName("192.0.2.2");
    assertEquals(
        java.util.Arrays.asList(v4a, v6a, v4b, v6b),
        PlaybackHttp.ordered(java.util.Arrays.asList(v6a, v6b, v4a, v4b)));
    // One family only (including IPv6-only DNS64 networks): unchanged.
    java.util.List<java.net.InetAddress> v6only = java.util.Arrays.asList(v6a, v6b);
    assertSame(v6only, PlaybackHttp.ordered(v6only));
    // A media host whose stream was issued for an IPv6 address starts with IPv6.
    assertEquals(
        java.util.Arrays.asList(v6a, v4a, v6b, v4b),
        PlaybackHttp.ordered(java.util.Arrays.asList(v4a, v4b, v6a, v6b), true));
    assertEquals(4000, PlaybackHttp.newClient(null).build().connectTimeoutMillis());
  }
}
