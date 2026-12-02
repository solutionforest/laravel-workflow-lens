// A 3D flowchart: rounded blocks for steps, a diamond for decisions, pills for start and end,
// arrows on the ground between them, and HTML labels that stay crisp. The camera follows the
// active node. Returns null without WebGL, so the page keeps its text walkthrough.
import {
  AmbientLight,
  BufferGeometry,
  CircleGeometry,
  Color,
  ConeGeometry,
  CylinderGeometry,
  DirectionalLight,
  Group,
  Line,
  LineDashedMaterial,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  OrthographicCamera,
  QuadraticBezierCurve3,
  RingGeometry,
  Scene,
  SphereGeometry,
  Vector3,
  WebGLRenderer,
} from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";

const GRID = 4.4; // world units between flowchart columns and rows
const STYLE = {
  start: { color: 0x9cc3ff, height: 0.5 },
  step: { color: 0xa8dba8, height: 0.62 },
  wait: { color: 0xc6b4f2, height: 0.62 },
  sleep: { color: 0xf3d58a, height: 0.62 },
  decision: { color: 0xf6c177, height: 0.7 },
  fail: { color: 0xf4a6b6, height: 0.62 },
  end: { color: 0x8fd9cf, height: 0.5 },
};
const EDGE_IDLE = 0x6f675d;
const EDGE_HOT = 0xff8a5c;

function shapeFor(kind) {
  if (kind === "start" || kind === "end") return new CylinderGeometry(0.95, 0.95, STYLE[kind].height, 40);
  if (kind === "decision") return new RoundedBoxGeometry(1.35, STYLE.decision.height, 1.35, 4, 0.16);
  return new RoundedBoxGeometry(1.7, STYLE[kind].height, 1.7, 4, 0.2);
}

export function createScene(canvas, overlay) {
  let renderer;
  try {
    const context = canvas.getContext("webgl2", { alpha: true, antialias: true });
    if (!context) return null;
    renderer = new WebGLRenderer({ canvas, context });
  } catch {
    return null;
  }
  renderer.setClearColor(0x000000, 0);

  const scene = new Scene();
  scene.add(new AmbientLight(0xffffff, 1.6));
  const sun = new DirectionalLight(0xffffff, 1.4);
  sun.position.set(-6, 14, 8);
  scene.add(sun);

  // Isometric-style view, like a technical drawing.
  const camera = new OrthographicCamera(-10, 10, 6, -6, 0.1, 200);
  // x runs left to right on screen and branches (z) step down, seen from above at an angle.
  const direction = new Vector3(0.16, 1.25, 1).normalize();
  const target = new Vector3();
  const goal = new Vector3();
  const center = new Vector3();
  let zoom = 1;
  let fit = 12;
  let goalZoom = 1;

  const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
  let world = new Group();
  scene.add(world);
  let nodes = new Map();
  let edges = [];
  let labels = [];
  let active = null;
  let hotEdge = null;
  let started = performance.now();
  let frame = 0;

  const pulse = new Mesh(
    new RingGeometry(1.15, 1.32, 64),
    new MeshBasicMaterial({ color: EDGE_HOT, transparent: true, opacity: 0.8 }),
  );
  pulse.rotation.x = -Math.PI / 2;
  pulse.visible = false;
  scene.add(pulse);
  const packet = new Mesh(new SphereGeometry(0.16, 20, 12), new MeshBasicMaterial({ color: EDGE_HOT }));
  packet.visible = false;
  scene.add(packet);

  function place(node) {
    return new Vector3(node.x * GRID, 0, node.z * GRID);
  }

  function label(text, className) {
    const element = document.createElement("span");
    element.className = className;
    element.textContent = text;
    overlay.append(element);
    return element;
  }

  function clear() {
    world.traverse((object) => {
      object.geometry?.dispose();
      object.material?.dispose();
    });
    scene.remove(world);
    world = new Group();
    scene.add(world);
    overlay.replaceChildren();
    nodes = new Map();
    edges = [];
    labels = [];
  }

  function build(flow) {
    clear();
    for (const node of flow.nodes) {
      const style = STYLE[node.kind];
      const group = new Group();
      group.position.copy(place(node));
      const material = new MeshStandardMaterial({
        color: style.color,
        roughness: 0.55,
        metalness: 0.05,
        transparent: true,
      });
      const body = new Mesh(shapeFor(node.kind), material);
      body.position.y = style.height / 2;
      if (node.kind === "decision") body.rotation.y = Math.PI / 4;
      const shadow = new Mesh(
        new CircleGeometry(1.25, 40),
        new MeshBasicMaterial({ color: 0x000000, transparent: true, opacity: 0.22 }),
      );
      shadow.rotation.x = -Math.PI / 2;
      shadow.position.set(0.18, 0.01, 0.18);
      group.add(shadow, body);
      world.add(group);
      const chip = label(`${node.icon} ${node.label}`, `flow-label kind-${node.kind}`);
      labels.push({ element: chip, at: () => group.position.clone().setY(style.height + 0.9) });
      nodes.set(node.id, { node, group, body, material, base: new Color(style.color), chip, height: style.height });
    }

    for (const edge of flow.edges) {
      const from = place(flow.nodes.find((n) => n.id === edge.from));
      const to = place(flow.nodes.find((n) => n.id === edge.to));
      const along = to.clone().sub(from).normalize();
      const start = from.clone().addScaledVector(along, 1.15).setY(0.06);
      const end = to.clone().addScaledVector(along, -1.25).setY(0.06);
      const curve = edge.bend
        ? new QuadraticBezierCurve3(start, start.clone().lerp(end, 0.5).add(new Vector3(0, 0, edge.bend * GRID)), end)
        : null;
      const points = curve ? curve.getPoints(40) : [start, end];
      const material = new LineDashedMaterial({ color: EDGE_IDLE, dashSize: edge.dashed ? 0.25 : 100, gapSize: edge.dashed ? 0.18 : 0 });
      const line = new Line(new BufferGeometry().setFromPoints(points), material);
      line.computeLineDistances();
      const tip = curve ? curve.getTangent(1) : along;
      const head = new Mesh(new ConeGeometry(0.2, 0.45, 16), new MeshBasicMaterial({ color: EDGE_IDLE }));
      head.position.copy(end);
      head.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), tip);
      world.add(line, head);
      // A little before the middle, so a label never sits on the label of the node it points to.
      const at = (curve ? curve.getPoint(0.5) : start.clone().lerp(end, 0.42)).setY(0.3);
      const chip = edge.label ? label(edge.label, `flow-edge-label${edge.tone ? ` tone-${edge.tone}` : ""}`) : null;
      if (chip) labels.push({ element: chip, at: () => at });
      edges.push({ edge, points, line, head, chip });
    }

    // Fit the whole chart, then follow the active node from there.
    const xs = flow.nodes.map((n) => n.x * GRID);
    const zs = flow.nodes.map((n) => n.z * GRID);
    center.set((Math.min(...xs) + Math.max(...xs)) / 2, 0, (Math.min(...zs) + Math.max(...zs)) / 2);
    // Half the view width that shows every node, with room for labels.
    fit = (Math.max(...xs) - Math.min(...xs)) / 2 + GRID * 0.75;
    goal.copy(center);
    target.copy(center);
    goalZoom = zoom = 1;
    active = null;
    hotEdge = null;
    pulse.visible = packet.visible = false;
    resize();
  }

  function project(point, width, height) {
    const v = point.clone().project(camera);
    return [((v.x + 1) / 2) * width, ((1 - v.y) / 2) * height];
  }

  function render(now = performance.now()) {
    const t = (now - started) / 1000;
    target.lerp(goal, motion.matches ? 1 : 0.08);
    zoom += (goalZoom - zoom) * (motion.matches ? 1 : 0.08);
    camera.zoom = zoom;
    camera.position.copy(target).addScaledVector(direction, 60);
    camera.lookAt(target);
    camera.updateProjectionMatrix();

    if (active && !motion.matches) {
      active.body.position.y = active.height / 2 + 0.12 + Math.sin(t * 3) * 0.06;
      const grow = (t * 0.9) % 1;
      pulse.scale.setScalar(1 + grow * 0.6);
      pulse.material.opacity = 0.85 * (1 - grow);
    }
    if (hotEdge && !motion.matches) {
      const points = hotEdge.points;
      const progress = (t * 0.7) % 1;
      const index = Math.min(points.length - 2, Math.floor(progress * (points.length - 1)));
      const local = progress * (points.length - 1) - index;
      packet.position.copy(points[index]).lerp(points[index + 1], local).setY(0.22);
    }

    renderer.render(scene, camera);
    const width = canvas.clientWidth;
    const height = canvas.clientHeight;
    for (const { element, at } of labels) {
      const [x, y] = project(at(), width, height);
      element.style.transform = `translate(-50%, -100%) translate(${x.toFixed(1)}px, ${y.toFixed(1)}px)`;
    }
  }

  function loop(now) {
    render(now);
    frame = window.requestAnimationFrame(loop);
  }

  function resize() {
    const width = canvas.clientWidth;
    const height = canvas.clientHeight;
    if (width === 0 || height === 0) return;
    // Narrow screens show less of the chart at once; the camera follows the active node.
    const half = width < 640 ? Math.min(fit, 9) : fit;
    camera.left = -half;
    camera.right = half;
    camera.top = (half * height) / width;
    camera.bottom = -camera.top;
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setSize(width, height, false);
    render();
  }

  canvas.hidden = false;
  overlay.hidden = false;
  new ResizeObserver(resize).observe(canvas);
  if (!motion.matches) frame = window.requestAnimationFrame(loop);
  motion.addEventListener("change", () => {
    window.cancelAnimationFrame(frame);
    if (!motion.matches) frame = window.requestAnimationFrame(loop);
    else render();
  });

  return {
    build,
    // Highlight `id`, dim what the run hasn't reached, and light the edge it arrived by.
    show(id, { visited = new Set(), via = null, overview = false } = {}) {
      active = nodes.get(id) ?? null;
      for (const entry of nodes.values()) {
        const reached = entry === active || visited.has(entry.node.id);
        entry.material.color.copy(entry.base);
        if (!reached && !overview) entry.material.color.lerp(new Color(0x4a4640), 0.55);
        entry.material.opacity = reached || overview ? 1 : 0.55;
        entry.material.emissive.setHex(entry === active ? 0x3a1a0c : 0x000000);
        entry.body.position.y = entry.height / 2;
        entry.chip.classList.toggle("is-active", entry === active);
        entry.chip.classList.toggle("is-dim", !reached && !overview);
      }
      hotEdge = null;
      for (const item of edges) {
        const hot = via && item.edge.from === via && item.edge.to === id;
        if (hot) hotEdge = item;
        item.line.material.color.setHex(hot ? EDGE_HOT : EDGE_IDLE);
        item.head.material.color.setHex(hot ? EDGE_HOT : EDGE_IDLE);
        item.chip?.classList.toggle("is-active", Boolean(hot));
      }
      pulse.visible = Boolean(active);
      packet.visible = Boolean(hotEdge) && !motion.matches;
      if (active) {
        pulse.position.copy(active.group.position).setY(0.03);
        goal.copy(active.group.position);
        goalZoom = canvas.clientWidth < 640 ? 1 : 1.12;
      } else {
        goal.copy(center);
        goalZoom = 1;
      }
      if (motion.matches) render();
    },
  };
}
