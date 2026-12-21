// NEUROUTE SSE Streaming Concurrency Load Test (k6) — AC-038, NFR-PERF-003
//
// Validates concurrent incremental SSE pass-through on POST /v1/chat/completions (stream: true)
// without forced buffering, tracking TTFB (waiting) and total completion duration.

import http from "k6/http";
import { check, sleep } from "k6";
import { Trend, Rate } from "k6/metrics";

const BASE_URL = __ENV.BASE_URL || "http://127.0.0.1:8080";
const API_KEY = __ENV.API_KEY || "";
const MODEL = __ENV.MODEL || "gpt-4o-mini";
const STREAM_VUS = Number(__ENV.VUS || "15");
const DURATION = __ENV.DURATION || "15s";

const streamTtfb = new Trend("neuroute_stream_ttfb_ms", true);
const streamDuration = new Trend("neuroute_stream_total_ms", true);
const streamErrors = new Rate("neuroute_stream_error_rate");

export const options = {
  scenarios: {
    concurrent_sse_streams: {
      executor: "constant-vus",
      vus: STREAM_VUS,
      duration: DURATION,
    },
  },
  thresholds: {
    http_req_failed: ["rate<0.01"],
    neuroute_stream_error_rate: ["rate<0.01"],
  },
};

export default function () {
  const headers = {
    "Content-Type": "application/json",
    Accept: "text/event-stream",
  };
  if (API_KEY) {
    headers["Authorization"] = `Bearer ${API_KEY}`;
  }

  const payload = JSON.stringify({
    model: MODEL,
    messages: [{ role: "user", content: "stream benchmark" }],
    max_tokens: 32,
    stream: true,
  });

  const res = http.post(`${BASE_URL}/v1/chat/completions`, payload, {
    headers,
    tags: { endpoint: "v1_chat_completions_stream" },
  });

  streamTtfb.add(res.timings.waiting);
  streamDuration.add(res.timings.duration);

  const ok = check(res, {
    "stream status 200": (r) => r.status === 200,
    "stream content-type event-stream": (r) =>
      String(r.headers["Content-Type"] || "").includes("text/event-stream"),
    "stream no-buffering header": (r) =>
      String(r.headers["X-Accel-Buffering"] || "").toLowerCase() === "no",
    "stream ends with [DONE]": (r) => r.body && r.body.includes("data: [DONE]"),
  });

  streamErrors.add(!ok);
  sleep(0.05);
}
