package dev.ytui.android;

import static org.junit.Assert.*;

import android.app.Application;
import android.net.ConnectivityManager;
import android.net.NetworkInfo;
import org.json.JSONObject;
import org.junit.*;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.Shadows;
import org.robolectric.shadows.ShadowNetworkInfo;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class NextSongPreloadTest {
  private Application previous;
  private boolean offline;

  private static JSONObject media(String kind) throws Exception {
    return new JSONObject().put("url", "https://music.youtube.com/watch?v=abcdefghijk").put("kind", kind);
  }

  @Before
  public void setup() {
    previous = MediaBridge.context;
    offline = MediaBridge.offlineUi;
    MediaBridge.context = RuntimeEnvironment.getApplication();
    MediaBridge.offlineUi = false;
    MobileSettings.prefs().edit().clear().commit();
  }

  @After
  public void restore() {
    MediaBridge.context = previous;
    MediaBridge.offlineUi = offline;
  }

  /** Robolectric counts mobile data as metered and Wi-Fi as not. */
  private void metered(boolean value) {
    ConnectivityManager connectivity = MediaBridge.context.getSystemService(ConnectivityManager.class);
    Shadows.shadowOf(connectivity)
        .setActiveNetworkInfo(
            ShadowNetworkInfo.newInstance(
                NetworkInfo.DetailedState.CONNECTED,
                value ? ConnectivityManager.TYPE_MOBILE : ConnectivityManager.TYPE_WIFI,
                0,
                true,
                NetworkInfo.State.CONNECTED));
    assertEquals(value, connectivity.isActiveNetworkMetered());
  }

  @Test
  public void theNextSongIsPreparedOnMobileDataButGuessesAndVideosAreNot() throws Exception {
    metered(true);
    assertTrue(PlaybackCache.allowed(media("song"), true));
    assertFalse("A song that is only on screen", PlaybackCache.allowed(media("song")));
    assertFalse("The next video", PlaybackCache.allowed(media("video"), true));
    metered(false);
    assertTrue(PlaybackCache.allowed(media("song")));
    assertTrue(PlaybackCache.allowed(media("video"), true));
  }

  @Test
  public void turningPreloadOffCoversTheNextSongToo() throws Exception {
    metered(true);
    MobileSettings.prefs().edit().putBoolean("preload_next", false).commit();
    assertFalse(PlaybackCache.allowed(media("song"), true));
  }
}
