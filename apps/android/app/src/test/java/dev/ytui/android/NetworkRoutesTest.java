package dev.ytui.android;

import static org.junit.Assert.*;

import org.junit.Test;

public final class NetworkRoutesTest {
  @Test
  public void onlyARealDefaultNetworkSwitchIsARouteChange() {
    // The first callback after registration records the network.
    assertFalse(NetworkRoutes.changed(NetworkRoutes.NONE, 100));
    // The same network returning (for example after a short loss) keeps leases.
    assertFalse(NetworkRoutes.changed(100, 100));
    // A VPN connecting or disconnecting gives the app a different default network.
    assertTrue(NetworkRoutes.changed(100, 200));
    assertFalse(NetworkRoutes.changed(100, NetworkRoutes.NONE));
  }
}
