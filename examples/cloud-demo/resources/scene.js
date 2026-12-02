import {
  BoxGeometry,
  Group,
  IcosahedronGeometry,
  Mesh,
  MeshBasicMaterial,
  OctahedronGeometry,
  OrthographicCamera,
  RingGeometry,
  Scene,
  WebGLRenderer,
} from "three";

export function createScene(canvas) {
  let renderer;
  try {
    const context = canvas.getContext("webgl2", { alpha: true, antialias: true });
    if (!context) return null;
    renderer = new WebGLRenderer({ canvas, context });
  } catch {
    return null;
  }

  const scene = new Scene();
  const camera = new OrthographicCamera(-8, 8, 2, -2, 0.1, 50);
  camera.position.set(0, 7, 12);
  camera.lookAt(0, 0, 0);
  const positions = [-6, -2, 2, 6];
  const colors = [0x88b4ff, 0xff956b, 0xf1c477, 0x6ee7b7];
  const geometries = [
    new BoxGeometry(1.02, 0.95, 1.02),
    new IcosahedronGeometry(0.82),
    new OctahedronGeometry(0.85),
    new BoxGeometry(1, 1, 1),
  ];

  const nodes = positions.map((x, index) => {
    const group = new Group();
    group.position.x = x;
    const ring = new Mesh(
      new RingGeometry(0.93, 1.03, 48),
      new MeshBasicMaterial({ color: colors[index], opacity: 0.45, transparent: true }),
    );
    ring.rotation.x = -Math.PI / 2;
    const body = new Mesh(geometries[index], new MeshBasicMaterial({ color: colors[index], wireframe: true }));
    body.position.y = 0.75;
    body.rotation.y = Math.PI / 5;
    group.add(ring, body);
    scene.add(group);
    return { ring, body };
  });

  for (let index = 0; index < positions.length - 1; index += 1) {
    for (let dot = 0; dot < 7; dot += 1) {
      const connector = new Mesh(
        new BoxGeometry(0.12, 0.04, 0.04),
        new MeshBasicMaterial({ color: 0x766e65 }),
      );
      connector.position.x = positions[index] + 1.16 + dot * 0.28;
      scene.add(connector);
    }
  }

  const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
  let selected = -1;
  let frame;

  function render() {
    renderer.render(scene, camera);
  }

  function resize() {
    const width = canvas.clientWidth;
    const height = canvas.clientHeight;
    if (width === 0 || height === 0) return;
    const halfHeight = (height / width) * 8;
    camera.top = halfHeight;
    camera.bottom = -halfHeight;
    camera.updateProjectionMatrix();
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setSize(width, height, false);
    render();
  }

  canvas.hidden = false;
  new ResizeObserver(resize).observe(canvas);
  resize();

  return {
    focus(stage) {
      if (selected === stage) return;
      selected = stage;
      window.cancelAnimationFrame(frame);
      nodes.forEach(({ ring, body }, index) => {
        ring.material.opacity = index === stage ? 1 : 0.35;
        body.scale.setScalar(index === stage ? 1.18 : 1);
      });

      if (stage < 0 || motion.matches) {
        render();
        return;
      }
      const node = nodes[stage].body;
      const start = node.rotation.y;
      const started = performance.now();
      function animate(now) {
        const progress = Math.min((now - started) / 550, 1);
        node.rotation.y = start + (1 - (1 - progress) ** 3) * Math.PI / 3;
        render();
        if (progress < 1) frame = window.requestAnimationFrame(animate);
      }
      frame = window.requestAnimationFrame(animate);
    },
  };
}
