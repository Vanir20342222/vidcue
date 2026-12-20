package dev.ytui.android;

import androidx.media3.datasource.HttpDataSource;
import androidx.media3.datasource.okhttp.OkHttpDataSource;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.ProxySelector;
import java.net.UnknownHostException;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.TimeUnit;
import okhttp3.Call;
import okhttp3.ConnectionPool;
import okhttp3.CookieJar;
import okhttp3.Dns;
import okhttp3.OkHttpClient;

/** One connection pool per routing/account epoch; headers always belong to the request factory. */
@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
final class PlaybackHttp {
  private static OkHttpClient shared;
  private static long network = -1, account = -1;

  static synchronized OkHttpClient client() {
    long nextNetwork = NetworkSettings.revision.get();
    long nextAccount = NativeBridge.accountIntent();
    if (shared == null || network != nextNetwork || account != nextAccount) {
      if (shared != null) shared.connectionPool().evictAll();
      streamFamily = 0;
      shared = MediaHostFailover.attach(newClient(ProxySelector.getDefault()).build());
      network = nextNetwork;
      account = nextAccount;
    }
    return shared;
  }

  static OkHttpClient.Builder newClient(ProxySelector proxy) {
    OkHttpClient.Builder builder =
        new OkHttpClient.Builder()
            .connectionPool(new ConnectionPool(8, 5, TimeUnit.MINUTES))
            // A dead route (common for one address family on a VPN) fails fast and the
            // next address is tried; slow but live reads keep the read timeout.
            .connectTimeout(CONNECT_TIMEOUT_SECONDS, TimeUnit.SECONDS)
            .dns(PlaybackHttp::lookup)
            .readTimeout(12, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(false)
            .retryOnConnectionFailure(true)
            .cookieJar(CookieJar.NO_COOKIES)
            // An unreachable YouTube edge node moves to the backup its URL names.
            .addInterceptor(new MediaHostFailover());
    if (proxy != null) builder.proxySelector(proxy);
    return builder;
  }

  static final int CONNECT_TIMEOUT_SECONDS = 4;

  /**
   * Address family of the stream URLs' {@code ip} parameter on this route: 4, 6, or 0 when none
   * was seen. A YouTube stream URL is issued for the address the extractor reached YouTube from.
   * A backup edge node serves it only over that family and redirects the other one back to the
   * primary, which may be the very node that does not answer.
   */
  private static volatile int streamFamily;

  static void noteStream(okhttp3.HttpUrl url) {
    if (!isMediaHost(url.host())) return;
    String ip = url.queryParameter("ip");
    if (ip == null) {
      List<String> path = url.pathSegments();
      for (int i = 1; i + 1 < path.size() && ip == null; i++)
        if ("ip".equals(path.get(i))) ip = path.get(i + 1);
    }
    if (ip != null && ip.indexOf(':') >= 0) streamFamily = 6;
    else if (ip != null && ip.matches("[0-9]{1,3}(\\.[0-9]{1,3}){3}")) streamFamily = 4;
  }

  static int streamFamily() {
    return streamFamily;
  }

  static boolean isMediaHost(String host) {
    host = host.toLowerCase(java.util.Locale.ROOT);
    return host.equals("googlevideo.com") || host.endsWith(".googlevideo.com");
  }

  private static List<InetAddress> lookup(String host) throws UnknownHostException {
    return ordered(Dns.SYSTEM.lookup(host), isMediaHost(host) && streamFamily == 6);
  }

  static List<InetAddress> ordered(List<InetAddress> addresses) {
    return ordered(addresses, false);
  }

  /**
   * IPv4 first, then alternating families. OkHttp 4 tries addresses one after another, so a VPN
   * that publishes AAAA records but drops IPv6 would otherwise cost a connect timeout per IPv6
   * address. IPv6-only networks (DNS64) return no IPv4 address and are unaffected. Media hosts
   * start with IPv6 when the stream was issued for an IPv6 address: the extractor reached
   * YouTube over it on this route, so it works here.
   */
  static List<InetAddress> ordered(List<InetAddress> addresses, boolean ipv6First) {
    List<InetAddress> v4 = new ArrayList<>(), v6 = new ArrayList<>();
    for (InetAddress address : addresses) (address instanceof Inet4Address ? v4 : v6).add(address);
    if (v4.isEmpty() || v6.isEmpty()) return addresses;
    List<InetAddress> first = ipv6First ? v6 : v4, second = ipv6First ? v4 : v6;
    List<InetAddress> out = new ArrayList<>(addresses.size());
    for (int i = 0; i < Math.max(v4.size(), v6.size()); i++) {
      if (i < first.size()) out.add(first.get(i));
      if (i < second.size()) out.add(second.get(i));
    }
    return out;
  }

  static HttpDataSource.Factory factory(Map<String, String> headers) {
    return factory(headers, null);
  }

  static HttpDataSource.Factory factory(Map<String, String> headers, Cancellation cancellation) {
    // A MediaSource may outlive a settings change. Select the current route on
    // every new request, not just when its factory was first constructed.
    Call.Factory calls =
        request -> {
          Call call = client().newCall(request);
          return cancellation == null ? call : cancellation.track(call);
        };
    return new OkHttpDataSource.Factory(calls).setDefaultRequestProperties(headers);
  }

  /**
   * Connects to the edge nodes of a resolved stream ahead of a tap. The tap then skips connection
   * setup, and a node that does not answer is known before anyone waits on it.
   */
  static void preconnect(org.json.JSONObject stream) {
    if (stream == null || stream.optBoolean("live")) return;
    try {
      OkHttpClient current = client();
      java.util.Set<String> hosts = new java.util.HashSet<>();
      for (String key : new String[] {"url", "audio_url"}) {
        String url = stream.isNull(key) ? "" : stream.optString(key);
        okhttp3.HttpUrl parsed = okhttp3.HttpUrl.parse(url);
        if (parsed != null && hosts.add(parsed.host())) MediaHostFailover.preconnect(current, url);
      }
    } catch (RuntimeException unavailable) {
      // Only an optimisation; the request itself still connects and fails over.
    }
  }

  static void warm() {
    java.util.concurrent.ForkJoinPool.commonPool()
        .execute(
            () -> {
              try {
                client();
              } catch (RuntimeException unavailable) {
                // Optional class/TLS initialization; foreground playback still reports errors.
              }
            });
  }

  /** Cancel sockets as well as CacheWriter flags, so a tap immediately releases preload I/O. */
  static final class Cancellation {
    private final Set<Call> calls = ConcurrentHashMap.newKeySet();
    private volatile boolean cancelled;
    private boolean promoted;

    synchronized Call track(Call call) {
      if (promoted) return call;
      calls.add(call);
      if (cancelled) call.cancel();
      return call;
    }

    synchronized void cancel() {
      if (promoted) return;
      cancelled = true;
      for (Call call : calls) call.cancel();
    }

    synchronized void close() {
      cancel();
      calls.clear();
    }

    synchronized boolean isPromoted() { return promoted; }

    /** New foreground reads are ordinary calls; previously cancelled sockets stay cancelled. */
    synchronized void promote() {
      promoted = true;
      cancelled = false;
      calls.clear();
    }
  }

  private PlaybackHttp() {}
}
