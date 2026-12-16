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
      shared = newClient(ProxySelector.getDefault()).build();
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
            .cookieJar(CookieJar.NO_COOKIES);
    if (proxy != null) builder.proxySelector(proxy);
    return builder;
  }

  static final int CONNECT_TIMEOUT_SECONDS = 4;

  private static List<InetAddress> lookup(String host) throws UnknownHostException {
    return ordered(Dns.SYSTEM.lookup(host));
  }

  /**
   * IPv4 first, then alternating families. OkHttp 4 tries addresses one after another, so a VPN
   * that publishes AAAA records but drops IPv6 would otherwise cost a connect timeout per IPv6
   * address. IPv6-only networks (DNS64) return no IPv4 address and are unaffected.
   */
  static List<InetAddress> ordered(List<InetAddress> addresses) {
    List<InetAddress> v4 = new ArrayList<>(), v6 = new ArrayList<>();
    for (InetAddress address : addresses) (address instanceof Inet4Address ? v4 : v6).add(address);
    if (v4.isEmpty() || v6.isEmpty()) return addresses;
    List<InetAddress> out = new ArrayList<>(addresses.size());
    for (int i = 0; i < Math.max(v4.size(), v6.size()); i++) {
      if (i < v4.size()) out.add(v4.get(i));
      if (i < v6.size()) out.add(v6.get(i));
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
