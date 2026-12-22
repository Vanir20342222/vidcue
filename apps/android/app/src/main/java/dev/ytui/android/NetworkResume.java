package dev.ytui.android;

import androidx.media3.common.PlaybackException;

/**
 * Decides when playback that a lost network stopped continues by itself. The player gives up a few
 * seconds after a connection fails, so a tunnel, a lift or a slow Wi-Fi handover used to end the
 * music until someone tapped Play. Only a network failure of something the listener was playing
 * qualifies, each failure continues at most once, and only for {@link #WINDOW_MS}: music must not
 * start again long after it was forgotten.
 */
final class NetworkResume {
  /** Also how long Media3 keeps a stopped playback service in the foreground. */
  static final long WINDOW_MS = 10 * 60_000;

  /** Old sockets fail this long after the new network is already there. */
  static final long HANDOVER_MS = 20_000;

  private static final long NEVER = -1;
  private long failedAt = NEVER;
  private long onlineAt = NEVER;

  static boolean networkFailure(int errorCode) {
    return errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED
        || errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT;
  }

  /**
   * Playback stopped with {@code errorCode}. True when it should be tried again right away because
   * the network changed a moment ago; otherwise the failure waits for {@link #online}.
   */
  boolean failed(int errorCode, boolean wanted, long now) {
    failedAt = NEVER;
    if (!wanted || !networkFailure(errorCode)) return false;
    if (onlineAt != NEVER && now - onlineAt <= HANDOVER_MS) {
      onlineAt = NEVER;
      return true;
    }
    failedAt = now;
    return false;
  }

  /** A default network became available. True when the stopped playback should continue. */
  boolean online(long now) {
    boolean resume = failedAt != NEVER && now - failedAt <= WINDOW_MS;
    failedAt = NEVER;
    // The retry itself may still fail on this network; it must not count as a handover.
    onlineAt = resume ? NEVER : now;
    return resume;
  }

  /** Something else was started, or the listener stopped: nothing to continue. */
  void cancel() {
    failedAt = NEVER;
  }
}
