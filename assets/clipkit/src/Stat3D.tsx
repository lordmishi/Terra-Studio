import React, { useEffect, useRef } from "react";
import * as THREE from "three";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, Base, FONT, Headline, Stage, TEXT, W, H, clamp, inOut, textShadow } from "./kit";

export type StatBar3D = { label: string; value: number };
export type Stat3DProps = Base & {
  unit?: string;
  bars?: StatBar3D[];
  highlight?: number;
};

const DEFAULT_BARS: StatBar3D[] = [
  { label: "Gray Wolf", value: 400 },
  { label: "Spotted Hyena", value: 1100 },
  { label: "Pachycrocuta", value: 1900 },
];

export const Stat3D: React.FC<Stat3DProps> = ({
  background,
  kicker,
  title,
  unit = "PSI",
  bars = DEFAULT_BARS,
  highlight = 2,
}) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const threeRef = useRef<{
    renderer: THREE.WebGLRenderer;
    scene: THREE.Scene;
    camera: THREE.PerspectiveCamera;
    group: THREE.Group;
    cols: { mesh: THREE.Mesh; maxH: number }[];
  } | null>(null);

  const list = bars.length ? bars.slice(0, 5) : DEFAULT_BARS;
  const hl = Math.max(0, Math.min(list.length - 1, highlight));
  const maxVal = Math.max(1, ...list.map((b) => Math.max(0, b.value)));
  const grow = interpolate(frame, [8, Math.min(durationInFrames - 10, 58)], [0.02, 1], { ...clamp, easing: inOut });
  const rotY = interpolate(frame, [0, durationInFrames], [-0.26, 0.16], clamp);
  const labelOp = interpolate(frame, [26, 46], [0, 1], clamp);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || threeRef.current) return;
    try {
      const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true, preserveDrawingBuffer: true });
      renderer.setSize(W, H, false);
      renderer.setPixelRatio(1);

      const scene = new THREE.Scene();
      const camera = new THREE.PerspectiveCamera(34, W / H, 0.1, 100);
      camera.position.set(0, 1.6, 6.2);
      camera.lookAt(0, 0.4, 0);

      scene.add(new THREE.AmbientLight(0xf5f0d0, 1.3));
      const key = new THREE.DirectionalLight(0xfff1d6, 2.2);
      key.position.set(4, 6, 4);
      scene.add(key);
      const rim = new THREE.DirectionalLight(0xf3a847, 0.85);
      rim.position.set(-4, 2, -3);
      scene.add(rim);

      const group = new THREE.Group();
      const cols: { mesh: THREE.Mesh; maxH: number }[] = [];
      const n = list.length;
      const span = 1.25;
      list.forEach((b, idx) => {
        const isHl = idx === hl;
        const maxH = 0.4 + (Math.max(0, b.value) / maxVal) * 2.2;
        const geo = new THREE.BoxGeometry(0.68, 1, 0.68);
        const mat = new THREE.MeshStandardMaterial({
          color: isHl ? 0xf3a847 : 0x3b332b,
          roughness: isHl ? 0.38 : 0.82,
          metalness: isHl ? 0.25 : 0.08,
        });
        const mesh = new THREE.Mesh(geo, mat);
        mesh.position.set((idx - (n - 1) / 2) * span, 0, 0);
        mesh.add(
          new THREE.LineSegments(
            new THREE.EdgesGeometry(geo),
            new THREE.LineBasicMaterial({ color: isHl ? 0xf5f0d0 : 0x6b5d4e, transparent: true, opacity: isHl ? 0.85 : 0.35 }),
          ),
        );
        group.add(mesh);
        cols.push({ mesh, maxH });
      });

      scene.add(group);
      threeRef.current = { renderer, scene, camera, group, cols };
    } catch {
      threeRef.current = null;
    }
    return () => {
      if (threeRef.current) {
        threeRef.current.renderer.dispose();
        threeRef.current = null;
      }
    };
  }, [hl, list, maxVal]);

  useEffect(() => {
    const st = threeRef.current;
    if (st) {
      st.group.rotation.y = rotY;
      st.cols.forEach(({ mesh, maxH }) => {
        const h = maxH * grow;
        mesh.scale.y = h;
        mesh.position.y = h / 2 - 0.6;
      });
      st.renderer.render(st.scene, st.camera);
    }
  }, [grow, rotY]);

  return (
    <Stage background={background}>
      <canvas ref={canvasRef} width={W} height={H} style={{ position: "absolute", inset: 0, width: W, height: H }} />
      <Headline kicker={kicker} title={title} align="left" />
      <div
        style={{
          position: "absolute",
          left: 160,
          right: 160,
          bottom: 84,
          display: "flex",
          justifyContent: "space-around",
          gap: 24,
          fontFamily: FONT,
          textShadow,
          opacity: labelOp,
        }}
      >
        {list.map((b, i) => {
          const isHl = i === hl;
          return (
            <div key={i} style={{ textAlign: "center", flex: 1 }}>
              <div style={{ fontWeight: 700, fontSize: 44, color: isHl ? AMBER : "#f5f0d0" }}>
                {b.value.toLocaleString("en-US")}{unit ? ` ${unit}` : ""}
              </div>
              <div style={{ fontWeight: 500, fontSize: 30, color: TEXT, marginTop: 4 }}>
                {b.label}
              </div>
            </div>
          );
        })}
      </div>
    </Stage>
  );
};
