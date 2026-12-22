package dev.ytui.android;

import android.content.Context;
import android.os.PowerManager;

/**
 * Keeps the CPU awake while the next item loads or a failed one recovers. Media3 holds its own
 * wake lock only while buffering or ready, and drops it when an item ends or fails. With the
 * screen off the phone could then sleep before the next song was resolved, so the music stopped
 * until the phone was picked up.
 */
final class PlaybackWake {
  /** Upper bound for one stretch of work, so a stuck request cannot drain the battery. */
  static final long MAX_MS = 2 * 60_000;

  private final PowerManager.WakeLock lock;
  private boolean working;

  PlaybackWake(Context context) {
    PowerManager power = context.getSystemService(PowerManager.class);
    lock = power == null ? null : power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Vidcue:advance");
    if (lock != null) lock.setReferenceCounted(false);
  }

  void update(boolean now) {
    if (now == working || lock == null) return;
    working = now;
    if (now) lock.acquire(MAX_MS);
    else if (lock.isHeld()) lock.release();
  }

  /** Starts the limit again for another try of the same work. */
  void renew() {
    if (working && lock != null) lock.acquire(MAX_MS);
  }

  boolean held() {
    return lock != null && lock.isHeld();
  }
}
