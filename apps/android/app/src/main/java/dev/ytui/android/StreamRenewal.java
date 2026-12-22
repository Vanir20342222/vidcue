package dev.ytui.android;

import android.net.Uri;
import java.io.IOException;
import java.io.InterruptedIOException;
import java.util.*;
import java.util.concurrent.*;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONObject;

/**
 * Replaces a YouTube stream URL that the CDN started refusing, without stopping the player.
 *
 * <p>googlevideo.com can answer 403 for a signed URL that served the first minute of a video
 * (reproduced on 2026-12-21 with a public video at the 60 s byte offset of both tracks). Before
 * this class the player retried the dead URL with backoff, failed, re-resolved the whole item,
 * rebuilt its source and sought back: a 10-15 s pause with the buffer thrown away. Now the data
 * source asks for a fresh resolution of the same item once, maps every URL of the item to the
 * fresh URL of the same format ({@code itag} and {@code xtags}), and repeats the same byte range.
 * Buffered media keeps playing meanwhile, so a renewal within the buffer is not visible.
 *
 * <p>An item is renewed at most {@link #MAX_RENEWALS} times within {@link #RENEWAL_WINDOW_MS}, so a
 * refusal that renewing cannot fix ends quickly while an hours-long video keeps going. Concurrent
 * loaders (video and audio) share one resolution. When nothing matches, the original failure surfaces and the service's
 * full refresh still applies.
 */
final class StreamRenewal {
  interface Resolver {
    JSONObject resolve() throws Exception;
  }

  static final int MAX_RENEWALS = 3;
  static final long RENEWAL_WINDOW_MS = 10 * 60_000;
  static final long RESOLVE_TIMEOUT_MS = 20_000;
  private static final int REGISTRY_URLS = 64;
  private static final Pattern BASE_URL = Pattern.compile("<BaseURL>([^<]{1,8192})</BaseURL>");
  private static final ExecutorService RESOLVERS =
      Executors.newCachedThreadPool(
          task -> {
            Thread thread = new Thread(task, "vidcue-stream-renewal");
            thread.setDaemon(true);
            return thread;
          });

  /** URL to the item that owns it; bounded, so abandoned items fall out. */
  private static final Map<String, StreamRenewal> registry =
      Collections.synchronizedMap(
          new LinkedHashMap<String, StreamRenewal>(16, 0.75f, true) {
            @Override
            protected boolean removeEldestEntry(Map.Entry<String, StreamRenewal> eldest) {
              return size() > REGISTRY_URLS;
            }
          });

  private final Resolver resolver;
  private final ExecutorService executor;
  private final Map<String, String> replacements = new HashMap<>();
  private final Set<String> known = new LinkedHashSet<>();
  private final java.util.function.LongSupplier clock;

  /** When this item was renewed, oldest first; only the last {@link #RENEWAL_WINDOW_MS} count. */
  private final Deque<Long> renewals = new ArrayDeque<>();
  private Future<JSONObject> inFlight;

  StreamRenewal(
      Resolver resolver, ExecutorService executor, java.util.function.LongSupplier clock) {
    this.resolver = resolver;
    this.executor = executor;
    this.clock = clock;
  }

  /** Makes every CDN URL of {@code stream} renewable through {@code resolver}. */
  static StreamRenewal register(JSONObject stream, Resolver resolver) {
    return register(stream, resolver, () -> System.nanoTime() / 1_000_000);
  }

  static StreamRenewal register(
      JSONObject stream, Resolver resolver, java.util.function.LongSupplier clock) {
    StreamRenewal renewal = new StreamRenewal(resolver, RESOLVERS, clock);
    renewal.adopt(urls(stream));
    return renewal;
  }

  /** The URL to request instead of {@code url}: itself unless it was renewed. */
  static String current(String url) {
    StreamRenewal renewal = registry.get(url);
    return renewal == null ? url : renewal.latest(url);
  }

  /** A fresh URL for the same format as the refused {@code url}, or null. */
  static String renew(String url) throws InterruptedIOException {
    StreamRenewal renewal = registry.get(url);
    return renewal == null ? null : renewal.renewFrom(url);
  }

  static void clearForTest() {
    registry.clear();
  }

  private synchronized void adopt(Collection<String> urls) {
    for (String url : urls) {
      known.add(url);
      registry.put(url, this);
    }
  }

  synchronized String latest(String url) {
    String at = url;
    for (int hops = 0; hops <= replacements.size(); hops++) {
      String next = replacements.get(at);
      if (next == null) return at;
      at = next;
    }
    return at;
  }

  /**
   * Waits outside the lock, so a loader that is cancelled while another loader's resolution runs
   * is interrupted at once instead of blocking on the monitor.
   */
  String renewFrom(String refused) throws InterruptedIOException {
    Future<JSONObject> pending;
    synchronized (this) {
      String now = latest(refused);
      // Another loader of this item already renewed past the refused URL.
      if (!now.equals(refused)) return now;
      if (inFlight == null) {
        long at = clock.getAsLong();
        while (!renewals.isEmpty() && at - renewals.peekFirst() >= RENEWAL_WINDOW_MS)
          renewals.removeFirst();
        if (renewals.size() >= MAX_RENEWALS) return null;
        renewals.addLast(at);
        inFlight = executor.submit(resolver::resolve);
      }
      pending = inFlight;
    }
    JSONObject stream = null;
    try {
      stream = pending.get(RESOLVE_TIMEOUT_MS, TimeUnit.MILLISECONDS);
    } catch (InterruptedException interrupted) {
      // The loader was cancelled (seek, skip or release). The shared resolution continues; a
      // later refusal of this item uses its result.
      Thread.currentThread().interrupt();
      throw new InterruptedIOException("Stream renewal cancelled");
    } catch (ExecutionException | TimeoutException unavailable) {
      pending.cancel(true);
    }
    synchronized (this) {
      if (inFlight == pending) {
        inFlight = null;
        if (stream != null) apply(stream);
      }
      String renewed = latest(refused);
      return renewed.equals(refused) ? null : renewed;
    }
  }

  private void apply(JSONObject stream) {
    List<String> fresh = urls(stream);
    Map<String, String> byFormat = new HashMap<>();
    for (String url : fresh) {
      String format = format(url);
      if (format != null && !known.contains(url)) byFormat.putIfAbsent(format, url);
    }
    for (String old : new ArrayList<>(known)) {
      if (replacements.containsKey(old)) continue;
      String format = format(old);
      String next = format == null ? null : byFormat.get(format);
      if (next != null) replacements.put(old, next);
    }
    adopt(fresh);
  }

  /** The format a CDN URL serves, so a fresh URL can stand in for it. Null if not a stream. */
  static String format(String url) {
    Uri uri = Uri.parse(url);
    if (!IndexedRangeDataSource.youtubeCdn(uri)) return null;
    String itag = uri.getQueryParameter("itag");
    if (itag == null || itag.isEmpty()) return null;
    String xtags = uri.getQueryParameter("xtags");
    return itag + "|" + (xtags == null ? "" : xtags);
  }

  /** The direct and manifest-embedded CDN URLs of a resolved stream. */
  static List<String> urls(JSONObject stream) {
    List<String> urls = new ArrayList<>();
    if (stream == null) return urls;
    for (String key : new String[] {"url", "audio_url"}) {
      String url = stream.optString(key, "");
      if (!stream.isNull(key) && format(url) != null && !urls.contains(url)) urls.add(url);
    }
    for (String key : new String[] {"dash_manifest", "audio_dash_manifest"}) {
      if (stream.isNull(key)) continue;
      Matcher base = BASE_URL.matcher(stream.optString(key, ""));
      while (base.find()) {
        String url = unescape(base.group(1).trim());
        if (format(url) != null && !urls.contains(url)) urls.add(url);
      }
    }
    return urls;
  }

  private static String unescape(String xml) {
    return xml.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
  }

  /** Whether {@code failure} is a CDN refusal that a fresh URL can fix. */
  static boolean refused(Throwable failure) {
    for (int depth = 0; failure != null && depth < 4; depth++, failure = failure.getCause())
      if (failure instanceof androidx.media3.datasource.HttpDataSource.InvalidResponseCodeException)
        return PlaybackPolicy.refreshableStatus(
            ((androidx.media3.datasource.HttpDataSource.InvalidResponseCodeException) failure)
                .responseCode);
    return false;
  }
}
