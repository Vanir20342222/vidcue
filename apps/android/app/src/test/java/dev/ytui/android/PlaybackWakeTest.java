package dev.ytui.android;

import static org.junit.Assert.*;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class PlaybackWakeTest {
  @Test
  public void theLockIsHeldExactlyWhileThereIsWork() {
    PlaybackWake wake = new PlaybackWake(RuntimeEnvironment.getApplication());
    assertFalse(wake.held());
    wake.update(false);
    assertFalse(wake.held());
    wake.update(true);
    wake.update(true);
    assertTrue(wake.held());
    wake.update(false);
    assertFalse("Repeated updates must not leave a reference behind", wake.held());
    wake.update(true);
    assertTrue("The next lookup holds it again", wake.held());
    wake.renew();
    wake.update(false);
    assertFalse("Renewing must not need a second release", wake.held());
    wake.renew();
    assertFalse("Nothing to keep awake for", wake.held());
  }
}
