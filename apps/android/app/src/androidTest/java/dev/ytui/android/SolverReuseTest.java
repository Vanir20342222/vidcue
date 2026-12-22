package dev.ytui.android;

import static org.junit.Assert.*;

import android.os.SystemClock;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import java.io.*;
import java.nio.charset.StandardCharsets;
import org.json.*;
import org.junit.Test;
import org.junit.runner.RunWith;

/**
 * The isolated Android sandbox returns a reduced player once and solves later songs with it. The
 * saved player from the repository is used, or a current one pushed to the device and named with
 * {@code -e vidcue_player /data/local/tmp/player.js}; times go to {@code solver-times.txt}.
 */
@RunWith(AndroidJUnit4.class)
public final class SolverReuseTest {
  private static String read(InputStream source) throws Exception {
    try (InputStream input = source; ByteArrayOutputStream out = new ByteArrayOutputStream()) {
      byte[] buffer = new byte[65536];
      int count;
      while ((count = input.read(buffer)) != -1) out.write(buffer, 0, count);
      return out.toString("UTF-8");
    }
  }

  private static String asset(String name) throws Exception {
    return read(InstrumentationRegistry.getInstrumentation().getContext().getAssets().open(name));
  }

  private static JSONObject solve(JSONObject payload) throws Exception {
    return new JSONObject(ScriptRuntime.evaluate(script(payload)));
  }

  /**
   * The script the engine runs (Batch::script in challenge.rs). Android's isolate has no
   * structuredClone, so its stand-in belongs to what is tested here.
   */
  static String script(JSONObject payload) throws Exception {
    return "if (typeof globalThis.structuredClone !== \"function\")\n"
        + "  globalThis.structuredClone = (value) => JSON.parse(JSON.stringify(value));\n"
        + asset("yt.solver.lib.js")
        + "\nfunction require(name) {\n  const result = (lib?.lib ?? lib)[name];\n"
        + "  if (!result) throw `Missing library: ${name}`;\n  return result;\n}\n"
        + asset("yt.solver.core.js")
        + "\nconsole.log(JSON.stringify(jsc.default(" + payload + ")));\n";
  }

  /** Which cap a player needs in Android's V8, and that running into one is survived. */
  @Test
  public void runningOutOfMemoryIsRetriedWithMore() throws Exception {
    String pushed = InstrumentationRegistry.getArguments().getString("vidcue_player", "");
    String player = pushed.isEmpty()
        ? asset(new JSONObject(asset("expected.json")).getString("player_file"))
        : read(new FileInputStream(pushed));
    JSONObject payload = new JSONObject().put("type", "player").put("player", player)
        .put("requests", new JSONArray().put(new JSONObject().put("type", "n")
            .put("challenges", new JSONArray().put("ZdZIqFPQK-Ty8wId"))));
    long usual = ScriptRuntime.HEAP_BYTES[0], larger = ScriptRuntime.HEAP_BYTES[1];
    StringBuilder caps = new StringBuilder("heap_cap");
    try {
      for (int mb : new int[] {64, 96, 128, 192}) {
        ScriptRuntime.HEAP_BYTES[0] = ScriptRuntime.HEAP_BYTES[1] = mb * 1024L * 1024;
        String outcome;
        try {
          solve(payload);
          outcome = "ok";
        } catch (IllegalStateException failed) {
          outcome = failed.getMessage();
        }
        caps.append(" ").append(mb).append("mb=\"").append(outcome).append("\"");
      }
      ScriptRuntime.HEAP_BYTES[0] = 32L * 1024 * 1024;
      ScriptRuntime.HEAP_BYTES[1] = larger;
      assertEquals("result", solve(payload).getString("type"));
    } finally {
      ScriptRuntime.HEAP_BYTES[0] = usual;
      ScriptRuntime.HEAP_BYTES[1] = larger;
      android.util.Log.i("SolverReuse", caps.toString());
      try (FileWriter out = new FileWriter(
          new File(MediaBridge.context.getExternalFilesDir(null), "solver-times.txt"), true)) {
        out.write(caps + "\n");
      }
    }
  }

  @Test
  public void aPlayerIsReducedOnceAndLaterSongsSolveWithTheResult() throws Exception {
    String pushed = InstrumentationRegistry.getArguments().getString("vidcue_player", "");
    String player = pushed.isEmpty()
        ? asset(new JSONObject(asset("expected.json")).getString("player_file"))
        : read(new FileInputStream(pushed));
    StringBuilder signature = new StringBuilder();
    for (char c = 0; c < 108; c++) signature.append(c);
    JSONArray requests = new JSONArray()
        .put(new JSONObject().put("type", "n").put("challenges", new JSONArray().put("ZdZIqFPQK-Ty8wId")))
        .put(new JSONObject().put("type", "sig").put("challenges", new JSONArray().put(signature.toString())));
    long start = SystemClock.elapsedRealtime();
    JSONObject first = solve(new JSONObject().put("type", "player").put("player", player)
        .put("output_preprocessed", true).put("requests", requests));
    long reduce = SystemClock.elapsedRealtime() - start;
    String reduced = first.getString("preprocessed_player");
    long best = Long.MAX_VALUE;
    for (int i = 0; i < 3; i++) {
      start = SystemClock.elapsedRealtime();
      JSONObject later = solve(new JSONObject().put("type", "preprocessed")
          .put("preprocessed_player", reduced).put("requests", requests));
      best = Math.min(best, SystemClock.elapsedRealtime() - start);
      assertEquals("Both ways must give the same answers",
          first.getJSONArray("responses").toString(), later.getJSONArray("responses").toString());
    }
    String line = "player_kb=" + player.length() / 1024 + " reduced_kb=" + reduced.length() / 1024
        + " reduce_ms=" + reduce + " reuse_ms=" + best;
    android.util.Log.i("SolverReuse", line);
    try (FileWriter out = new FileWriter(
        new File(MediaBridge.context.getExternalFilesDir(null), "solver-times.txt"), true)) {
      out.write(line + "\n");
    }
    assertTrue("Reusing the reduced player must be faster: " + line, best < reduce);
  }
}
