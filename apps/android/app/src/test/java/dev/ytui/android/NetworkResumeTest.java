package dev.ytui.android;

import static org.junit.Assert.*;

import androidx.media3.common.PlaybackException;
import org.junit.Test;

public final class NetworkResumeTest {
  private static final int LOST = PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED;
  private static final int TIMEOUT = PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT;

  @Test
  public void aLostNetworkContinuesOnceWhenItReturns() {
    NetworkResume resume = new NetworkResume();
    assertFalse(resume.failed(LOST, true, 1_000));
    assertTrue(resume.online(60_000));
    assertFalse("only once per failure", resume.online(61_000));
    assertFalse(resume.failed(TIMEOUT, true, 100_000));
    assertTrue(resume.online(100_000 + NetworkResume.WINDOW_MS));
  }

  @Test
  public void anOldFailureAnotherItemOrAPauseStaysStopped() {
    NetworkResume resume = new NetworkResume();
    resume.failed(LOST, true, 0);
    assertFalse("forgotten", resume.online(NetworkResume.WINDOW_MS + 1));
    resume.failed(LOST, true, 0);
    resume.cancel();
    assertFalse(resume.online(1_000));
    resume.failed(LOST, false, 0);
    assertFalse("the listener had paused", resume.online(1_000));
  }

  @Test
  public void otherErrorsNeverContinue() {
    NetworkResume resume = new NetworkResume();
    for (int code :
        new int[] {
          PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS,
          PlaybackException.ERROR_CODE_DECODING_FAILED,
          PlaybackException.ERROR_CODE_UNSPECIFIED
        }) {
      assertFalse(resume.failed(code, true, 0));
      assertFalse(resume.online(1_000));
    }
  }

  /** Wi-Fi to mobile: the new network is announced before the old sockets fail. */
  @Test
  public void aFailureRightAfterAHandoverIsTriedAgainOnce() {
    NetworkResume resume = new NetworkResume();
    assertFalse(resume.online(1_000));
    assertTrue(resume.failed(LOST, true, 6_000));
    assertFalse("a second failure waits", resume.failed(LOST, true, 7_000));
    assertTrue(resume.online(30_000));
    assertFalse("the retry failed on this network too", resume.failed(LOST, true, 31_000));
    resume.online(100_000);
    assertFalse(resume.failed(LOST, true, 100_001 + NetworkResume.HANDOVER_MS));
  }
}
