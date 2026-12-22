package dev.ytui.android;

/**
 * What happens when playback moves on by itself and the next item cannot play. Nobody is looking
 * at the screen then, so stopping with "tap Next" ends the music. A lost network is waited for, a
 * passing failure is tried again, and an item that cannot play is skipped, a bounded number of
 * times in a row. A deliberate Next is not covered: it shows its error and keeps the queue entry.
 */
final class AdvancePolicy {
  enum Action {
    RETRY,
    SKIP,
    WAIT_FOR_NETWORK,
    STOP
  }

  /** In a row, without anything having played in between. */
  static final int MAX_SKIPS = 5;

  /** Also how long Media3 keeps a stopped playback service in the foreground. */
  static final long RETRY_WINDOW_MS = 10 * 60_000;

  private static final long[] DELAYS_MS = {1_000, 2_000, 4_000, 8_000, 15_000, 30_000};
  /** Tries of one item that failed for a passing reason other than the network. */
  static final int MAX_ITEM_RETRIES = 2;

  private int skips, itemRetries, attempts;
  private long firstFailureAt = -1;

  /** Something played: later failures get the full number of tries again. */
  void played() {
    skips = itemRetries = attempts = 0;
    firstFailureAt = -1;
  }

  /** The next item could not be prepared. */
  Action failed(Throwable failure, boolean online, long now) {
    if (PreparationPolicy.rateLimited(String.valueOf(failure.getMessage()))) return Action.STOP;
    if (network(failure)) {
      if (!online) return Action.WAIT_FOR_NETWORK;
      return retry(now) ? Action.RETRY : Action.WAIT_FOR_NETWORK;
    }
    if (failure instanceof EngineError
        && ((EngineError) failure).retryable
        && itemRetries < MAX_ITEM_RETRIES
        && retry(now)) {
      itemRetries++;
      return Action.RETRY;
    }
    return skip() ? Action.SKIP : Action.STOP;
  }

  /** Whether another item may be skipped; counts it. */
  boolean skip() {
    if (skips >= MAX_SKIPS) return false;
    skips++;
    itemRetries = 0;
    return true;
  }

  /** Whether a passing failure may be tried again; {@link #delayMs} says when. */
  boolean retry(long now) {
    if (firstFailureAt < 0) firstFailureAt = now;
    if (now - firstFailureAt > RETRY_WINDOW_MS) return false;
    attempts++;
    return true;
  }

  long delayMs() {
    return DELAYS_MS[Math.max(0, Math.min(attempts, DELAYS_MS.length) - 1)];
  }

  static boolean network(Throwable failure) {
    return failure instanceof EngineError && "network".equals(((EngineError) failure).code);
  }
}
