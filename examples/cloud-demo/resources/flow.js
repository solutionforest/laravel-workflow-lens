import { createScene } from "./scene.js";

const scenarios = {
  onboard: ["Onboarding", "Create the account and workspace, send a welcome email, then save progress until it’s time to send the next tips."],
  approval: ["Expense approval", "Validate the receipt, then persist an approval wait. Approving the request wakes the workflow so it can reimburse the expense."],
  failure: ["Payment recovery", "Reserve inventory, then simulate a payment failure. Retry queues another attempt so processing can continue from the failed step."],
  sleep: ["Scheduled email", "Send the welcome email, then persist a two-day timer. The worker is free to handle other jobs until the follow-up is due."],
};

const stages = {
  pending: [0, "Queued for a worker."],
  running: [1, "A worker is advancing this run."],
  waiting: [2, "Progress is saved while the run waits."],
  failed: [2, "The run failed. A retry can queue another attempt."],
  completed: [3, "The workflow completed."],
  cancelled: [3, "The workflow was cancelled."],
};

const waiting = {
  sleep: "Progress is saved until the sleep timer is due.",
  wait: "Progress is saved until an approval signal arrives.",
  inbox: "Progress is saved until the next message arrives.",
  step: "Progress is saved while the step waits to retry.",
};

const panel = document.getElementById("flow-explainer");
const choice = document.getElementById("flow-scenario");
const description = document.getElementById("flow-description");
const status = document.getElementById("flow-status");
const link = document.getElementById("flow-run-link");
const items = Array.from(panel.querySelectorAll("ol li"));
const canvas = document.getElementById("flow-canvas");
const scene = createScene(canvas);
let activeRun = null;
let pollTimer;

function showStatus(message, stage = -1) {
  if (status.textContent !== message) status.textContent = message;
  items.forEach((item, index) => {
    if (index === stage) item.setAttribute("aria-current", "step");
    else item.removeAttribute("aria-current");
  });
  scene?.focus(stage);
}

function showScenario(key) {
  const [title, detail] = scenarios[key];
  choice.value = key;
  description.textContent = detail;
  showStatus(`${title} preview. Start a scenario above to follow its live status.`);
}

async function poll(runId) {
  try {
    const response = await fetch(`/api/runs/${encodeURIComponent(runId)}`, { cache: "no-store" });
    if (activeRun !== runId) return;
    if (response.status === 404) {
      showStatus("The live run is unavailable. Open its detail page to check for an archived summary.");
      return;
    }
    if (!response.ok) throw new Error("Status request failed");
    const run = await response.json();
    if (activeRun !== runId) return;
    const state = stages[run.status];
    if (state) {
      const [stage, message] = state;
      showStatus(run.status === "waiting" ? (waiting[run.kind] ?? message) : message, stage);
      if (run.status === "completed" || run.status === "cancelled") return;
    }
  } catch {
    if (activeRun !== runId) return;
    showStatus("Live status is temporarily unavailable. Reconnecting…");
  }
  pollTimer = window.setTimeout(() => poll(runId), 1500);
}

choice.addEventListener("change", () => {
  activeRun = null;
  window.clearTimeout(pollTimer);
  link.hidden = true;
  showScenario(choice.value);
});

document.addEventListener("demo:run-started", ({ detail: { scenario, runId } }) => {
  if (!Object.hasOwn(scenarios, scenario)) return;
  window.clearTimeout(pollTimer);
  activeRun = runId;
  choice.value = scenario;
  description.textContent = scenarios[scenario][1];
  link.href = `/workflows/runs/${encodeURIComponent(runId)}`;
  link.hidden = false;
  showStatus("Looking up the live run…");
  void poll(runId);
});
