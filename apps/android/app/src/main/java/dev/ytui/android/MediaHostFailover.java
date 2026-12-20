package dev.ytui.android;

import java.io.IOException;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.function.Function;
import java.util.function.LongSupplier;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import okhttp3.Call;
import okhttp3.HttpUrl;
import okhttp3.Interceptor;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;

/**
 * Sends a stream request to its backup edge node when the primary node does not answer.
 *
 * <p>A YouTube stream URL names its edge node in the host ({@code rr3---sn-abc.googlevideo.com})
 * and a backup in its own parameters: {@code mn=sn-abc,sn-def} lists the primary and secondary
 * node, and {@code fvip=5} the backup's virtual IP, so the backup is {@code
 * rr5---sn-def.googlevideo.com}. The signed URL is accepted there unchanged. Some networks cannot
 * reach a whole edge site. On the development machine 7 of 36 songs had such a primary (IPv4 and
 * IPv6 alike), and its backup answered in 45-80 ms every time. Without this class every request
 * waits out the connect timeout once per address and per Media3 retry, so the song stays silent
 * for 7-28 s.
 *
 * <p>The first request to a host that has not answered yet starts on the primary. If no response
 * has arrived after {@link #HEDGE_MS}, or the primary fails, the same request also starts on the
 * backup, and the first response wins. A host that lost is skipped for {@link #DEAD_MS}; a host
 * that answered is used directly and falls back to the backup only on a failure. The memory
 * belongs to one client, which {@link PlaybackHttp} rebuilds on every route or account change.
 */
final class MediaHostFailover implements Interceptor {
  static final long HEDGE_MS = 600;
  static final long DEAD_MS = 10 * 60_000L;
  static final long ALIVE_MS = 2 * 60_000L;
  /** Connect budget of a primary that has a backup: a dead route is left after this. */
  static final int PRIMARY_CONNECT_MS = 1500;
  /** Marks the responses the backup node served, for the startup timings. */
  static final String EDGE_HEADER = "X-Vidcue-Edge";

  private static final Pattern HOST =
      Pattern.compile("r{1,2}([0-9]{1,2})---(sn-[a-z0-9-]{1,40})\\.googlevideo\\.com");
  private static final Pattern NODE = Pattern.compile("sn-[a-z0-9-]{1,40}");
  private static final Pattern VIP = Pattern.compile("[0-9]{1,2}");
  private static final ExecutorService RACERS =
      Executors.newCachedThreadPool(
          task -> {
            Thread thread = new Thread(task, "vidcue-media-edge");
            thread.setDaemon(true);
            return thread;
          });

  /** Marks the calls this class makes itself, which pass straight through. */
  private static final class Raced {
    static final Raced MARK = new Raced();
  }

  /** A connection probe for a stream URL; the backup is derived from that URL. */
  static final class Probe {
    final HttpUrl stream;

    Probe(HttpUrl stream) {
      this.stream = stream;
    }
  }

  private final long hedgeMs;
  private final Function<Request, HttpUrl> backups;
  private final LongSupplier clock;
  private final ConcurrentHashMap<String, Long> dead = new ConcurrentHashMap<>();
  private final ConcurrentHashMap<String, Long> alive = new ConcurrentHashMap<>();
  private volatile OkHttpClient client;

  MediaHostFailover() {
    this(HEDGE_MS, MediaHostFailover::backup, () -> System.nanoTime() / 1_000_000L);
  }

  MediaHostFailover(long hedgeMs, Function<Request, HttpUrl> backups, LongSupplier clock) {
    this.hedgeMs = hedgeMs;
    this.backups = backups;
    this.clock = clock;
  }

  /** Lets the failover of {@code client} race requests on that client's own connection pool. */
  static OkHttpClient attach(OkHttpClient client) {
    MediaHostFailover failover = of(client);
    if (failover != null) failover.client = client;
    return client;
  }

  static MediaHostFailover of(OkHttpClient client) {
    for (Interceptor interceptor : client.interceptors())
      if (interceptor instanceof MediaHostFailover) return (MediaHostFailover) interceptor;
    return null;
  }

  /** The same request on the backup edge node, or null when the URL names none. */
  static HttpUrl backup(Request request) {
    Probe probe = request.tag(Probe.class);
    String host = backupHost(probe == null ? request.url() : probe.stream);
    return host == null ? null : request.url().newBuilder().host(host).build();
  }

  static String backupHost(HttpUrl url) {
    Matcher name = HOST.matcher(url.host().toLowerCase(Locale.ROOT));
    List<String> path = url.pathSegments();
    if (!name.matches() || path.isEmpty() || !"videoplayback".equals(path.get(0))) return null;
    String nodes = url.queryParameter("mn"), vip = url.queryParameter("fvip");
    if (nodes == null) nodes = pathValue(path, "mn");
    if (vip == null) vip = pathValue(path, "fvip");
    if (nodes == null) return null;
    for (String node : nodes.split(",")) {
      node = node.trim().toLowerCase(Locale.ROOT);
      if (!node.equals(name.group(2)) && NODE.matcher(node).matches())
        return "rr"
            + (vip != null && VIP.matcher(vip).matches() ? vip : name.group(1))
            + "---"
            + node
            + ".googlevideo.com";
    }
    return null;
  }

  /** HLS segment URLs carry their parameters as path pairs: {@code /mn/sn-a,sn-b/fvip/5/}. */
  private static String pathValue(List<String> path, String key) {
    for (int i = 1; i + 1 < path.size(); i++) if (key.equals(path.get(i))) return path.get(i + 1);
    return null;
  }

  /**
   * Opens a connection to the node that serves {@code streamUrl}, off the caller's thread. A
   * later request to that node reuses it, and a dead primary is found before anyone taps.
   */
  static void preconnect(OkHttpClient client, String streamUrl) {
    HttpUrl stream = streamUrl == null ? null : HttpUrl.parse(streamUrl);
    if (stream == null || backupHost(stream) == null) return;
    Request probe =
        new Request.Builder()
            .url(stream.newBuilder().encodedPath("/generate_204").query(null).build())
            .tag(Probe.class, new Probe(stream))
            .build();
    client
        .newCall(probe)
        .enqueue(
            new okhttp3.Callback() {
              @Override
              public void onFailure(Call call, IOException unreachable) {
                // Recorded by the failover; the next real request skips a dead node.
              }

              @Override
              public void onResponse(Call call, Response response) {
                response.close();
              }
            });
  }

  /** Whether response headers (in any letter case, as Media3 lowercases them) mark the backup. */
  static boolean servedByBackup(java.util.Map<String, List<String>> headers) {
    for (java.util.Map.Entry<String, List<String>> header : headers.entrySet())
      if (EDGE_HEADER.equalsIgnoreCase(header.getKey())
          && header.getValue() != null
          && header.getValue().contains("backup")) return true;
    return false;
  }

  @Override
  public Response intercept(Chain chain) throws IOException {
    Request request = chain.request();
    Probe probe = request.tag(Probe.class);
    PlaybackHttp.noteStream(probe == null ? request.url() : probe.stream);
    if (request.tag(Raced.class) != null
        || !("GET".equals(request.method()) || "HEAD".equals(request.method())))
      return chain.proceed(request);
    HttpUrl backup = backups.apply(request);
    if (backup == null) return chain.proceed(request);
    String host = node(request.url());
    if (marked(dead, host))
      return proceed(chain, request.newBuilder().url(backup).build(), request.url(), true);
    OkHttpClient racing = client;
    if (marked(alive, host) || racing == null) return proceed(chain, request, backup, false);
    return race(chain, request, backup, racing);
  }

  /**
   * One node, then the other on any failure. Used once a node's state is known. {@code onBackup}
   * says whether {@code request} itself goes to the backup node.
   */
  private Response proceed(Chain chain, Request request, HttpUrl other, boolean onBackup)
      throws IOException {
    try {
      Response response =
          chain.withConnectTimeout(PRIMARY_CONNECT_MS, TimeUnit.MILLISECONDS).proceed(request);
      mark(alive, node(request.url()));
      return served(response, onBackup);
    } catch (IOException failed) {
      if (chain.call().isCanceled()) throw failed;
      mark(dead, node(request.url()));
      Response response = chain.proceed(request.newBuilder().url(other).build());
      mark(alive, node(other));
      return served(response, !onBackup);
    }
  }

  private Response race(Chain chain, Request request, HttpUrl backup, OkHttpClient racing)
      throws IOException {
    Race race = new Race();
    String host = node(request.url());
    Call primary = racing.newCall(request.newBuilder().tag(Raced.class, Raced.MARK).build());
    Call secondary = null;
    race.start(primary, true);
    long hedgeAt = clock.getAsLong() + hedgeMs;
    IOException failure = null;
    Boolean primaryWon = null;
    try {
      while (true) {
        if (chain.call().isCanceled()) throw new IOException("Canceled");
        if (secondary == null && (failure != null || clock.getAsLong() >= hedgeAt)) {
          secondary =
              racing.newCall(
                  request.newBuilder().url(backup).tag(Raced.class, Raced.MARK).build());
          race.start(secondary, false);
        }
        long wait = secondary == null ? Math.max(1, Math.min(25, hedgeAt - clock.getAsLong())) : 25;
        Race.Outcome outcome = race.outcomes.poll(wait, TimeUnit.MILLISECONDS);
        if (outcome == null) continue;
        if (outcome.response != null) {
          race.settle();
          primaryWon = outcome.primary;
          if (outcome.primary) {
            mark(alive, host);
            return outcome.response;
          }
          // The backup answered first: the primary is skipped while it stays dead.
          mark(dead, host);
          mark(alive, node(backup));
          return served(outcome.response, true);
        }
        if (outcome.primary) mark(dead, host);
        if (failure == null || outcome.primary) failure = outcome.failure;
        if (secondary != null && race.finished(2)) throw failure;
      }
    } catch (InterruptedException interrupted) {
      Thread.currentThread().interrupt();
      throw new java.io.InterruptedIOException("Interrupted");
    } finally {
      race.settle();
      // The winner's body is still being read by the caller; only the loser is cancelled.
      if (primaryWon == null || !primaryWon) primary.cancel();
      if (secondary != null && (primaryWon == null || primaryWon)) secondary.cancel();
    }
  }

  /** Nodes are remembered by host and port. */
  private static String node(HttpUrl url) {
    return url.host() + ":" + url.port();
  }

  private static Response served(Response response, boolean backup) {
    return backup ? response.newBuilder().header(EDGE_HEADER, "backup").build() : response;
  }

  private boolean marked(ConcurrentHashMap<String, Long> hosts, String host) {
    Long until = hosts.get(host);
    if (until == null) return false;
    if (until > clock.getAsLong()) return true;
    hosts.remove(host, until);
    return false;
  }

  private void mark(ConcurrentHashMap<String, Long> hosts, String host) {
    long now = clock.getAsLong();
    if (hosts == dead) {
      alive.remove(host);
      dead.put(host, now + DEAD_MS);
    } else {
      dead.remove(host);
      alive.put(host, now + ALIVE_MS);
    }
  }

  /** The two calls of one request; a response that arrives after the winner is closed. */
  private static final class Race {
    static final class Outcome {
      final boolean primary;
      final Response response;
      final IOException failure;

      Outcome(boolean primary, Response response, IOException failure) {
        this.primary = primary;
        this.response = response;
        this.failure = failure;
      }
    }

    final LinkedBlockingQueue<Outcome> outcomes = new LinkedBlockingQueue<>();
    private boolean settled;
    private int finished;

    void start(Call call, boolean primary) {
      RACERS.execute(
          () -> {
            Outcome outcome;
            try {
              outcome = new Outcome(primary, call.execute(), null);
            } catch (IOException failed) {
              outcome = new Outcome(primary, null, failed);
            }
            if (!offer(outcome) && outcome.response != null) outcome.response.close();
          });
    }

    synchronized boolean offer(Outcome outcome) {
      finished++;
      if (settled) return false;
      outcomes.add(outcome);
      return true;
    }

    synchronized boolean finished(int calls) {
      return finished >= calls && outcomes.isEmpty();
    }

    /** No later outcome is accepted; any queued response that lost is closed. */
    synchronized void settle() {
      settled = true;
      for (Outcome late; (late = outcomes.poll()) != null; )
        if (late.response != null) late.response.close();
    }
  }
}
