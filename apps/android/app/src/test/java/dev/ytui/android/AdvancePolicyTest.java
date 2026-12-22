package dev.ytui.android;

import static dev.ytui.android.AdvancePolicy.Action.*;
import static org.junit.Assert.*;

import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

@RunWith(RobolectricTestRunner.class)
public final class AdvancePolicyTest {
  private static EngineError error(String code, String message, boolean retryable) throws Exception {
    return new EngineError(
        new JSONObject().put("code", code).put("error", message).put("retryable", retryable));
  }

  @Test
  public void anUnavailableSongIsSkippedAFewTimesInARow() throws Exception {
    AdvancePolicy policy = new AdvancePolicy();
    EngineError gone = error("unavailable", "This video isn't available.", false);
    for (int i = 0; i < AdvancePolicy.MAX_SKIPS; i++) assertEquals(SKIP, policy.failed(gone, true, i));
    assertEquals(STOP, policy.failed(gone, true, 10));
    policy.played();
    assertEquals("Something played: the limit starts again", SKIP, policy.failed(gone, true, 11));
  }

  @Test
  public void aNetworkProblemNeverSkipsASong() throws Exception {
    AdvancePolicy policy = new AdvancePolicy();
    EngineError network = error("network", "Network problem.", true);
    assertEquals(WAIT_FOR_NETWORK, policy.failed(network, false, 0));
    long now = 1000, previous = 0;
    for (int i = 0; i < 12; i++) {
      assertEquals(RETRY, policy.failed(network, true, now));
      assertTrue("Delays never shrink", policy.delayMs() >= previous);
      previous = policy.delayMs();
      now += previous;
    }
    assertEquals(30_000, previous);
    assertEquals(
        WAIT_FOR_NETWORK, policy.failed(network, true, 1000 + AdvancePolicy.RETRY_WINDOW_MS + 1));
  }

  @Test
  public void aPassingFailureIsTriedAgainBeforeTheSongIsSkipped() throws Exception {
    AdvancePolicy policy = new AdvancePolicy();
    EngineError formats = error("extraction_formats", "YouTube didn't offer a playable stream.", true);
    for (int i = 0; i < AdvancePolicy.MAX_ITEM_RETRIES; i++)
      assertEquals(RETRY, policy.failed(formats, true, i));
    assertEquals(SKIP, policy.failed(formats, true, 5));
    assertEquals("The next song gets its own tries", RETRY, policy.failed(formats, true, 6));
  }

  @Test
  public void aRateLimitStopsInsteadOfAskingForMore() throws Exception {
    assertEquals(
        STOP,
        new AdvancePolicy()
            .failed(error("provider_rejected", "YouTube rate limit. Wait a few minutes.", false), true, 0));
  }
}
