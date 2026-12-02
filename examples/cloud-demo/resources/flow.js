// "Follow a workflow": each demo workflow drawn as a 3D flowchart (see scene.js), with a
// step-by-step explanation beside it. Walk it with Back / Next / Play, or start a scenario and
// the chart follows that real run as the worker advances it.
import { createScene } from "./scene.js";

// Mirrors src/workflows.rs: node names match the step names the workflows record, so a live run
// lights up the node it is on. `x` runs along the flow, `z` steps out for branches.
const flows = {
  approval: {
    title: "Expense approval",
    summary: "A person must approve before money moves. The run waits as long as it takes, without holding a worker.",
    nodes: [
      { id: "start", kind: "start", icon: "📥", label: "Expense submitted", x: 0, z: 0, text: "Starting the workflow saves a run and puts its first job on the queue." },
      { id: "validate receipt", kind: "step", icon: "🧾", label: "Validate receipt", x: 1, z: 0, text: "A worker runs the step and saves its result. If the worker crashes later, this step is not run again." },
      { id: "wait", kind: "wait", icon: "✋", label: "Wait for approval", x: 2, z: 0, match: "wait", text: "The run stops on a wait token and the worker moves on. Progress is in the database, so this can last hours or weeks." },
      { id: "post reimbursement", kind: "step", icon: "💸", label: "Post reimbursement", x: 3, z: 0, text: "Approving resumes the token. A worker picks the run up from the wait and only runs what is left." },
      { id: "end", kind: "end", icon: "✅", label: "Reimbursed", x: 4, z: 0, text: "The workflow finished. Its timeline stays in Workflow Lens." },
    ],
    edges: [
      { from: "start", to: "validate receipt", label: "queued" },
      { from: "validate receipt", to: "wait", label: "receipt OK" },
      { from: "wait", to: "post reimbursement", label: "approved", tone: "yes" },
      { from: "post reimbursement", to: "end" },
    ],
  },
  onboard: {
    title: "Onboarding",
    summary: "Four steps and a timer. Each finished step is saved, so a crash or deploy resumes from the next one.",
    nodes: [
      { id: "start", kind: "start", icon: "👤", label: "User signs up", x: 0, z: 0, text: "Starting the workflow saves a run and queues its first job." },
      { id: "create account", kind: "step", icon: "🗂️", label: "Create account", x: 1, z: 0, text: "Each step's result is saved before the next one starts." },
      { id: "provision workspace", kind: "step", icon: "🏗️", label: "Provision workspace", x: 2, z: 0, text: "The slowest step. If a deploy restarts the worker here, the account is not created twice." },
      { id: "send welcome email", kind: "step", icon: "✉️", label: "Send welcome email", x: 3, z: 0, text: "Sent once, even if the run is retried later." },
      { id: "sleep", kind: "sleep", icon: "⏳", label: "Wait a moment", x: 3, z: 1, match: "sleep", text: "A durable timer. The run sleeps in the database and a worker wakes it when it is due." },
      { id: "send getting-started tips", kind: "step", icon: "💡", label: "Send tips", x: 2, z: 1, text: "After the timer, the run continues from here, not from the beginning." },
      { id: "end", kind: "end", icon: "✅", label: "Onboarded", x: 1, z: 1, text: "Done. Open the run to see each step on the timeline." },
    ],
    edges: [
      { from: "start", to: "create account", label: "queued" },
      { from: "create account", to: "provision workspace" },
      { from: "provision workspace", to: "send welcome email" },
      { from: "send welcome email", to: "sleep", label: "sleep" },
      { from: "sleep", to: "send getting-started tips", label: "timer due" },
      { from: "send getting-started tips", to: "end" },
    ],
  },
  failure: {
    title: "Payment recovery",
    summary: "The payment step fails. The run stops with its progress saved, and a retry continues from the failed step.",
    nodes: [
      { id: "start", kind: "start", icon: "🛒", label: "Order placed", x: 0, z: 0, text: "Starting the workflow saves a run and queues its first job." },
      { id: "reserve inventory", kind: "step", icon: "📦", label: "Reserve stock", x: 1, z: 0, text: "Saved as done. A retry later does not reserve the stock twice." },
      { id: "charge card", kind: "step", icon: "💳", label: "Charge card", x: 2, z: 0, text: "The demo gateway times out, so this step fails after its one try." },
      { id: "charged", kind: "decision", icon: "❓", label: "Charged?", x: 3, z: 0, text: "Did the step succeed? Workflow Lens groups failures by step and error." },
      { id: "failed", kind: "fail", icon: "⚠️", label: "Run failed", x: 3, z: 1, match: "failed", text: "The run failed, with every completed step still saved. Retry it from Workflow Lens or with the button above." },
      { id: "dispatch shipment", kind: "step", icon: "🚚", label: "Dispatch shipment", x: 4, z: 0, text: "After a retry, the run continues here. Stock was reserved once." },
      { id: "end", kind: "end", icon: "✅", label: "Order shipped", x: 5, z: 0, text: "Recovered. Open the run to inspect its timeline and recovery audit log." },
    ],
    edges: [
      { from: "start", to: "reserve inventory", label: "queued" },
      { from: "reserve inventory", to: "charge card" },
      { from: "charge card", to: "charged" },
      { from: "charged", to: "failed", label: "no", tone: "no" },
      { from: "failed", to: "charge card", label: "retry", tone: "retry", dashed: true, bend: 0.35 },
      { from: "charged", to: "dispatch shipment", label: "yes", tone: "yes" },
      { from: "dispatch shipment", to: "end" },
    ],
  },
  sleep: {
    title: "Scheduled email",
    summary: "A two-day pause costs nothing: the timer is a row in the database, not a sleeping process.",
    nodes: [
      { id: "start", kind: "start", icon: "📣", label: "Campaign starts", x: 0, z: 0, text: "Starting the workflow saves a run and queues its first job." },
      { id: "send day-1 welcome", kind: "step", icon: "✉️", label: "Day 1 email", x: 1, z: 0, text: "Sent and saved." },
      { id: "sleep", kind: "sleep", icon: "🌙", label: "Sleep 2 days", x: 2, z: 0, match: "sleep", text: "The run sleeps in the database. Deploys and restarts in the meantime don't matter." },
      { id: "send day-3 follow-up", kind: "step", icon: "📬", label: "Day 3 email", x: 3, z: 0, text: "When the timer is due, a worker continues from here." },
      { id: "end", kind: "end", icon: "✅", label: "Campaign done", x: 4, z: 0, text: "Done. The Paused page counts down sleeping runs like this one." },
    ],
    edges: [
      { from: "start", to: "send day-1 welcome", label: "queued" },
      { from: "send day-1 welcome", to: "sleep" },
      { from: "sleep", to: "send day-3 follow-up", label: "2 days later" },
      { from: "send day-3 follow-up", to: "end" },
    ],
  },
};

const panel = document.getElementById("flow-explainer");
const choice = document.getElementById("flow-scenario");
const description = document.getElementById("flow-description");
const eyebrow = document.getElementById("flow-eyebrow");
const heading = document.getElementById("flow-step-title");
const explain = document.getElementById("flow-step-text");
const list = document.getElementById("flow-steps");
const back = document.getElementById("flow-back");
const next = document.getElementById("flow-next");
const play = document.getElementById("flow-play");
const status = document.getElementById("flow-status");
const link = document.getElementById("flow-run-link");
const scene = createScene(document.getElementById("flow-canvas"), document.getElementById("flow-overlay"));
panel.classList.toggle("has-3d", Boolean(scene));

let flow = flows[choice.value] ?? flows.approval;
let index = -1; // -1: the overview
let activeRun = null;
let pollTimer;
let playTimer;

function incoming(id) {
  return flow.edges.find((edge) => edge.to === id && !edge.dashed)?.from ?? null;
}

function render({ visited, via } = {}) {
  const node = flow.nodes[index];
  eyebrow.textContent = node ? `Step ${index + 1} of ${flow.nodes.length}` : "Overview";
  heading.textContent = node ? `${node.icon} ${node.label}` : flow.title;
  explain.textContent = node ? node.text : flow.summary;
  back.disabled = index < 0;
  next.textContent = index < 0 ? "Start →" : "Next →";
  next.disabled = index >= flow.nodes.length - 1;
  Array.from(list.children).forEach((item, position) => {
    if (position === index) item.setAttribute("aria-current", "step");
    else item.removeAttribute("aria-current");
    item.classList.toggle("is-done", position < index || Boolean(visited?.has(flow.nodes[position].id)));
  });
  const seen = visited ?? new Set(flow.nodes.slice(0, Math.max(index, 0)).map((n) => n.id));
  scene?.show(node?.id ?? null, { visited: seen, via: via ?? (node ? incoming(node.id) : null), overview: index < 0 });
}

function load(key) {
  flow = flows[key];
  choice.value = key;
  description.textContent = flow.summary;
  list.replaceChildren(
    ...flow.nodes.map((node, position) => {
      const item = document.createElement("li");
      const button = document.createElement("button");
      button.type = "button";
      button.innerHTML = `<span class="n">${position + 1}</span><span></span>`;
      button.lastChild.textContent = `${node.icon} ${node.label}`;
      button.addEventListener("click", () => go(position));
      item.append(button);
      return item;
    }),
  );
  scene?.build(flow);
  index = -1;
  render();
}

function stopPlaying() {
  window.clearInterval(playTimer);
  playTimer = undefined;
  play.textContent = "▶ Play";
}

function go(position) {
  if (activeRun) followNothing();
  index = Math.max(-1, Math.min(position, flow.nodes.length - 1));
  render();
}

function followNothing() {
  activeRun = null;
  window.clearTimeout(pollTimer);
  link.hidden = true;
  status.textContent = "";
}

// Which node a live run is on: its last recorded entry, or the start, failure or end node.
function locate(run) {
  const visited = new Set(["start"]);
  let current = "start";
  let previous = null;
  for (const entry of run.entries ?? []) {
    const node = flow.nodes.find((n) => (n.match ? n.match === entry.kind : n.id === entry.name));
    if (!node) continue;
    previous = current;
    current = node.id;
    visited.add(node.id);
    if (entry.status === "failed" && flow.nodes.some((n) => n.id === "charged")) visited.add("charged");
  }
  if (run.status === "failed" && flow.nodes.some((n) => n.match === "failed")) {
    previous = flow.nodes.some((n) => n.id === "charged") ? "charged" : current;
    current = "failed";
  } else if (run.status === "completed" || run.status === "cancelled") {
    previous = current;
    current = "end";
  }
  visited.delete(current);
  return { current, previous, visited };
}

const messages = {
  pending: "Queued: waiting for a worker to pick the run up.",
  running: "A worker is running this step now.",
  waiting: "Paused: progress is saved and no worker is tied up waiting.",
  failed: "Failed: every finished step is saved. Retry continues from the failed step.",
  completed: "Completed.",
  cancelled: "Cancelled.",
};

async function poll(runId) {
  try {
    const response = await fetch(`/api/runs/${encodeURIComponent(runId)}`, { cache: "no-store" });
    if (activeRun !== runId) return;
    if (response.status === 404) {
      status.textContent = "This run is no longer live. Open it to see its archived summary.";
      return;
    }
    if (!response.ok) throw new Error("Status request failed");
    const run = await response.json();
    if (activeRun !== runId) return;
    const { current, previous, visited } = locate(run);
    index = flow.nodes.findIndex((n) => n.id === current);
    render({ visited, via: previous });
    status.textContent = `Live run · ${messages[run.status] ?? run.status}`;
    if (run.status === "completed" || run.status === "cancelled") return;
  } catch {
    if (activeRun !== runId) return;
    status.textContent = "Live status is temporarily unavailable. Reconnecting…";
  }
  pollTimer = window.setTimeout(() => poll(runId), 1500);
}

choice.addEventListener("change", () => {
  stopPlaying();
  followNothing();
  load(choice.value);
});
back.addEventListener("click", () => {
  stopPlaying();
  go(index - 1);
});
next.addEventListener("click", () => {
  stopPlaying();
  go(index + 1);
});
play.addEventListener("click", () => {
  if (playTimer) return stopPlaying();
  followNothing();
  if (index >= flow.nodes.length - 1) index = -1;
  play.textContent = "❚❚ Pause";
  go(index + 1);
  playTimer = window.setInterval(() => {
    if (index >= flow.nodes.length - 1) return stopPlaying();
    go(index + 1);
  }, 2600);
});

document.addEventListener("demo:run-started", ({ detail: { scenario, runId } }) => {
  if (!Object.hasOwn(flows, scenario)) return;
  stopPlaying();
  window.clearTimeout(pollTimer);
  if (flow !== flows[scenario]) load(scenario);
  activeRun = runId;
  link.href = `/workflows/runs/${encodeURIComponent(runId)}`;
  link.hidden = false;
  status.textContent = "Live run · looking it up…";
  void poll(runId);
});

load(choice.value);
