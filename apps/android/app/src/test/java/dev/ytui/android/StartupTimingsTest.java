package dev.ytui.android;

import static org.junit.Assert.*;

import org.junit.Test;

public final class StartupTimingsTest {
  @Test
  public void activePlaybackAloneCannotQualifyAudioOutput() {
    long token = StartupTimings.begin(1000, false);
    StartupTimings.audioOutput(token, 1005); // no handoff yet
    StartupTimings.handoff(token, 1010);
    StartupTimings.output(token, 1040, false);
    assertEquals(40, StartupTimings.usable(token));
    assertEquals(-1, StartupTimings.audioUsable(token));
    StartupTimings.audioOutput(token, 1120);
    assertEquals(120, StartupTimings.audioUsable(token));
    assertTrue(StartupTimings.report().contains("audio_usable_ms=120 AUDIO OUTPUT OVER TARGET"));
    StartupTimings.audioOutput(token, 1300);
    assertEquals(120, StartupTimings.audioUsable(token));
    long video = StartupTimings.begin(2000, true);
    StartupTimings.handoff(video, 2010);
    StartupTimings.audioOutput(video, 2020);
    assertEquals(-1, StartupTimings.audioUsable(video));
  }

  @Test
  public void theBackupEdgeNodeAndTheExtractorStepsAreReported() {
    long token = StartupTimings.begin(5000, false);
    StartupTimings.stage(token, "js", 640);
    StartupTimings.stage(token, "clients", 210);
    StartupTimings.presentation(token, "1080", "dash-indexed");
    StartupTimings.edgeBackup(token);
    String line = "";
    for (String text : StartupTimings.report().split("\n")) if (text.contains("js_ms=640")) line = text;
    assertTrue(line, line.contains("clients_ms=210 js_ms=640"));
    assertTrue(line, line.contains("transport=dash-indexed edge=backup"));
  }

  @Test
  public void subsecondGoalIncludesPlayingAndKeepsByteReadinessSeparateFromResolution() {
    long token = StartupTimings.begin(1000, true);
    StartupTimings.resolved(token, 1002, true);
    StartupTimings.byteCache(token, false);
    StartupTimings.playerCache(token, true);
    StartupTimings.handoff(token, 1010);
    StartupTimings.output(token, 1300, true);
    StartupTimings.started(token, 2000);
    assertEquals(1000, StartupTimings.usable(token));
    String report = StartupTimings.report();
    assertTrue(report.contains("< 500 ms"));
    assertTrue(report.contains("warmup_bytes_at_tap=not_ready"));
    assertTrue(report.contains("player_at_tap=ready"));
    assertTrue(report.contains("USABLE OVER TARGET"));
  }

  @Test
  public void audioTargetReportsTheHundredMillisecondBoundaryWithoutClaimingAcousticOutput() {
    long token = StartupTimings.begin(1000, false);
    StartupTimings.handoff(token, 1010);
    StartupTimings.output(token, 1100, false);
    assertEquals(100, StartupTimings.usable(token));
    String report = StartupTimings.report();
    assertTrue(report.contains("< 100 ms (not acoustic output)"));
    assertTrue(report.contains("playing=100 OVER TARGET"));
  }

  @Test
  public void aVisibleFrameCannotHideBufferingBeforeActualPlayback() {
    long token = StartupTimings.begin(1000, true);
    StartupTimings.handoff(token, 1100);
    StartupTimings.output(token, 1200, true);
    assertEquals(200, StartupTimings.total(token));
    assertEquals(-1, StartupTimings.usable(token));
    assertTrue(StartupTimings.report().contains("waiting_for_playback"));
    StartupTimings.started(token, 4000);
    assertEquals(3000, StartupTimings.usable(token));
    assertTrue(StartupTimings.report().contains("USABLE OVER TARGET"));
    StartupTimings.started(token, 5000);
    assertEquals(3000, StartupTimings.usable(token));
    long failed = StartupTimings.begin(5000, true);
    StartupTimings.handoff(failed, 5010);
    StartupTimings.output(failed, 5020, true);
    StartupTimings.ended(failed, "failed", 5100);
    StartupTimings.started(failed, 5200);
    assertEquals(-1, StartupTimings.usable(failed));
  }

  @Test
  public void totalIncludesExtractionAndCannotCountAudioAsVideo() {
    long token = StartupTimings.begin(1000, true);
    StartupTimings.resolved(token, 2400, false);
    StartupTimings.route(token, "https://should-not-be-reported.invalid");
    assertFalse(StartupTimings.report().contains("should-not-be-reported"));
    StartupTimings.route(token, "direct");
    assertTrue(StartupTimings.report().contains("route=direct"));
    StartupTimings.output(token, 2450, true);
    assertEquals(-1, StartupTimings.total(token)); // no player handoff yet
    StartupTimings.handoff(token, 2500);
    assertEquals(1700, StartupTimings.elapsed(token, 2700));
    StartupTimings.output(token, 2600, false);
    assertEquals(-1, StartupTimings.total(token));
    StartupTimings.output(token, 3200, true);
    assertEquals(2200, StartupTimings.total(token));
    StartupTimings.output(token, 9000, true); // fullscreen doesn't replace the first result
    assertEquals(2200, StartupTimings.total(token));
    assertTrue(StartupTimings.report().contains("OVER TARGET"));
  }

  @Test
  public void replacedRequestsRemainIndependentAndReportsAreBounded() {
    long old = StartupTimings.begin(1000, true);
    long next = StartupTimings.begin(2000, false);
    StartupTimings.resolved(next, 2010, true);
    StartupTimings.handoff(next, 2020);
    StartupTimings.output(next, 2200, false);
    assertEquals(200, StartupTimings.total(next));
    assertEquals(-1, StartupTimings.total(old));
    for (int i = 0; i < 30; i++) StartupTimings.begin(3000 + i, true);
    assertEquals(-1, StartupTimings.total(next));
    assertEquals(20, StartupTimings.report().split("pending/cancelled", -1).length - 1);
    assertFalse(StartupTimings.report().contains("http"));
  }

  @Test
  public void joinedPreloadIsNotReportedAsReadyAndDiagnosticsAreAllowlisted() {
    long token = StartupTimings.begin(1000, true);
    StartupTimings.resolved(token, 11000, true);
    StartupTimings.cacheState(token, "joined");
    StartupTimings.stage(token, "flight_wait", 9900);
    StartupTimings.stage(token, "https://private.invalid", 1);
    StartupTimings.stage(token, "extract", -10);
    StartupTimings.stage(token, "manifest", 120);
    StartupTimings.presentation(token, "best", "hls-chunkless");
    String report = StartupTimings.report();
    assertTrue(report.contains("Video cold route=unknown: resolve=10000"));
    assertTrue(report.contains("cache=joined flight_wait_ms=9900"));
    assertFalse(report.contains("private.invalid"));
    assertFalse(report.contains("extract_ms=-10"));
    assertTrue(report.contains("manifest_ms=120"));
    assertTrue(report.contains("quality=best transport=hls-chunkless"));
    StartupTimings.presentation(token, "https://private.invalid", "secret-token");
    assertFalse(StartupTimings.report().contains("private.invalid"));
    assertFalse(StartupTimings.report().contains("secret-token"));
  }

  @Test
  public void failuresAndCancellationRemainVisibleWithoutReplacingCompletedOutput() {
    long failed = StartupTimings.begin(1000, true);
    StartupTimings.ended(failed, "failed", 1300);
    long cancelled = StartupTimings.begin(2000, false);
    StartupTimings.ended(cancelled, "cancelled", 2400);
    String report = StartupTimings.report();
    assertTrue(report.contains("failed cache=unknown ended_ms=300"));
    assertTrue(report.contains("cancelled cache=unknown ended_ms=400"));
    StartupTimings.handoff(cancelled, 2500);
    StartupTimings.output(cancelled, 2600, false);
    assertEquals(-1, StartupTimings.total(cancelled));
    long completed = StartupTimings.begin(3000, false);
    StartupTimings.handoff(completed, 3100);
    StartupTimings.output(completed, 3200, false);
    StartupTimings.ended(completed, "failed", 4000);
    assertEquals(200, StartupTimings.total(completed));
  }
}
