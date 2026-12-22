package dev.ytui.android;

import org.json.JSONObject;

/** A failed engine request: the short message for the listener plus the stable error code. */
final class EngineError extends Exception {
  final String code;
  final boolean retryable;

  EngineError(JSONObject response) {
    super(response.optString("error"));
    code = response.optString("code");
    retryable = response.optBoolean("retryable");
  }
}
