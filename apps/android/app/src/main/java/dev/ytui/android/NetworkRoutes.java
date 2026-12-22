package dev.ytui.android;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.Network;
import android.util.Log;

/**
 * Follows the default network. When it really changes (a VPN connects or disconnects, Wi-Fi hands
 * over to mobile data), stream leases bound to the old exit address and pooled connections on the
 * old route are dropped, so the next tap resolves fresh instead of waiting for stale sockets to
 * time out or for a 403 refresh.
 */
final class NetworkRoutes {
  static final long NONE = Long.MIN_VALUE;
  private static long current = NONE;

  /**
   * Whether moving from [previous] to [next] is a route change. The first callback after
   * registration only records the network; the same network coming back after a loss is not a
   * change.
   */
  static boolean changed(long previous, long next) {
    return previous != NONE && next != NONE && previous != next;
  }

  /** Records [handle]; returns true when it replaced a different default network. */
  static synchronized boolean update(long handle) {
    boolean changed = changed(current, handle);
    current = handle;
    return changed;
  }

  static void register(Context context) {
    ConnectivityManager connectivity = context.getSystemService(ConnectivityManager.class);
    if (connectivity == null) return;
    try {
      connectivity.registerDefaultNetworkCallback(
          new ConnectivityManager.NetworkCallback() {
            @Override
            public void onAvailable(Network network) {
              if (update(network.getNetworkHandle())) routeChanged();
              // DNS and a VPN's routes settle a moment after the network is announced.
              MediaBridge.main.postDelayed(PlaybackService::networkAvailable, 1000);
            }
          });
    } catch (RuntimeException unavailable) {
      // Too many callbacks or a restricted profile: playback still works, only slower to recover.
      Log.w("Vidcue", "Default network callback unavailable");
    }
  }

  private static void routeChanged() {
    NetworkSettings.routeChanged();
    if (!EngineStartup.current.isReady()) return;
    OfflineStore.IO.execute(
        () -> {
          try {
            NativeBridge.request("{\"op\":\"network_changed\"}");
          } catch (RuntimeException | LinkageError ignored) {
            // Leases also expire on their own; this is only a faster recovery.
          }
        });
  }

  private NetworkRoutes() {}
}
