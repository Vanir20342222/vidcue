package dev.ytui.android;

import java.io.InterruptedIOException;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.function.LongSupplier;

/**
 * YouTube refuses some brand-new stream links for a moment and then serves the very same link
 * (seen on 2026-12-22: HTTP 403, working after 1.8 and 2.8 s; upstream yt-dlp waits as well). A
 * replacement link is held back in the same way, so asking for one only starts the wait again:
 * such songs took 12 s and longer to start. A new link is therefore asked again for a few seconds.
 * A link that has served, or that is not new, is replaced at once (see {@link StreamRenewal}).
 */
final class LinkEmbargo {
  static final long WINDOW_MS = 8_000;
  static final long STEP_MS = 400;
  private static final int LINKS = 64;
  private static final long SERVED = Long.MIN_VALUE;

  interface Sleeper {
    void sleep(long milliseconds) throws InterruptedException;
  }

  static final LinkEmbargo SHARED =
      new LinkEmbargo(() -> System.nanoTime() / 1_000_000, Thread::sleep);

  private final LongSupplier clock;
  private final Sleeper sleeper;

  /** When each link was first asked for, or {@link #SERVED}. */
  private final Map<String, Long> links =
      new LinkedHashMap<String, Long>(16, 0.75f, true) {
        @Override
        protected boolean removeEldestEntry(Map.Entry<String, Long> eldest) {
          return size() > LINKS;
        }
      };

  LinkEmbargo(LongSupplier clock, Sleeper sleeper) {
    this.clock = clock;
    this.sleeper = sleeper;
  }

  synchronized void asked(String url) {
    links.putIfAbsent(url, clock.getAsLong());
  }

  synchronized void served(String url) {
    links.put(url, SERVED);
  }

  private synchronized boolean held(String url) {
    Long since = links.get(url);
    return since != null && since != SERVED && clock.getAsLong() - since < WINDOW_MS;
  }

  /** After a refusal: waits a moment and returns true when the same link is worth asking again. */
  boolean waitFor(String url) throws InterruptedIOException {
    if (!held(url)) return false;
    try {
      sleeper.sleep(STEP_MS);
    } catch (InterruptedException cancelled) {
      // The loader was cancelled by a seek, a skip or a release.
      Thread.currentThread().interrupt();
      throw new InterruptedIOException("Waiting for a stream link was cancelled");
    }
    return true;
  }
}
