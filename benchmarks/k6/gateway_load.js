// NEUROUTE Gateway HTTP Load Test (k6) — AC-038, NFR-PERF-001, NFR-PERF-002
//
// Example execution via Docker (grafana/k6) against a live NEUROUTE server + fast mock upstream:
//   docker run --rm --add-host=host.docker.internal:host-gateway \
//     -v "$PWD/benchmarks/k6:/scripts:ro" \
//     -e BASE_URL=http://host.docker.internal:8080 \
//     -e API_KEY=nrk_your_benchmark_key \
//     -e MODEL=gpt-4o-mini \
//     grafana/k6:0.54.0 run /scripts/gateway_load.js

import http from "k6/http";
import { check, sleep } from "k6";
import { Trend, Rate } from "k6/metrics";

const BASE_URL = __ENV.BASE_URL || "http://127.0.0.1:8080";
const API_KEY = __ENV.API_KEY || "";
const MODEL = __ENV.MODEL || "gpt-4o-mini";
const TARGET_VUS = Number(__ENV.VUS || "25");
const DURATION = __ENV.DURATION || "20s";

const chatLatency = new Trend("neuroute_chat_duration_ms", true);
const modelsLatency = new Trend("neuroute_models_duration_ms", true);
const healthLatency = new Trend("neuroute_health_duration_ms", true);
const errorRate = new Rate("neuroute_error_rate");

export const options = {
  scenarios: {
    sustained_gateway_load: {
      executor: "ramping-vus",
      startVUs: Math.max(1, Math.floor(TARGET_VUS / 5)),
      stages: [
        { duration: "5s", target: TARGET_VUS },
        { duration: DURATION, target: TARGET_VUS },
        { duration: "5s", target: 0 },
      ],
      gracefulRampDown: "3s",
    },
  },
  thresholds: {
    http_req_failed: ["rate<0.01"],
    neuroute_error_rate: ["rate<0.01"],
    neuroute_health_duration_ms: ["p(95)<20"],
  },
};

function authHeaders() {
  const headers = { "Content-Type": "application/json" };
  if (API_KEY) {
    headers["Authorization"] = `Bearer ${API_KEY}`;
  }
  return headers;
}

export default function () {
  // 1. Lightweight health probe (pure gateway liveness overhead)
  const healthRes = http.get(`${BASE_URL}/health`, {
    tags: { endpoint: "health" },
  });
  healthLatency.add(healthRes.timings.duration);
  const healthOk = check(healthRes, {
    "health status 200": (r) => r.status === 200,
    "health has x-request-id": (r) => Boolean(r.headers["X-Request-Id"]),
  });
  errorRate.add(!healthOk);

  // 2. OpenAI-compatible GET /v1/models
  const modelsRes = http.get(`${BASE_URL}/v1/models`, {
    headers: authHeaders(),
    tags: { endpoint: "v1_models" },
  });
  modelsLatency.add(modelsRes.timings.duration);
  const modelsOk = check(modelsRes, {
    "models status 200": (r) => r.status === 200,
    "models returns list": (r) => r.body && r.body.includes('"object":"list"'),
  });
  errorRate.add(!modelsOk);

  // 3. Routed POST /v1/chat/completions (non-streaming)
  const payload = JSON.stringify({
    model: MODEL,
    messages: [{ role: "user", content: "benchmark ping" }],
    max_tokens: 16,
    stream: false,
  });

  const chatRes = http.post(`${BASE_URL}/v1/chat/completions`, payload, {
    headers: authHeaders(),
    tags: { endpoint: "v1_chat_completions" },
  });
  chatLatency.add(chatRes.timings.duration);
  const chatOk = check(chatRes, {
    "chat status 200": (r) => r.status === 200,
    "chat returns completion": (r) =>
      r.body && r.body.includes('"chat.completion"'),
    "chat has routing header": (r) => Boolean(r.headers["X-Neuroute-Provider"]),
  });
  errorRate.add(!chatOk);

  sleep(0.05);
}
