import React, { useEffect, useRef } from "react";
import * as THREE from "three";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, Base, FONT, Headline, Stage, TEXT, W, H, clamp, inOut, textShadow } from "./kit";

export type StrataLayer = { name: string; age: string };
export type Strata3DProps = Base & {
  layers?: StrataLayer[];
  highlight?: number;
  caption?: string;
};

const DEFAULT_LAYERS: StrataLayer[] = [
  { name: "Holocene", age: "11,700 yrs – present" },
  { name: "Late Pleistocene", age: "129,000 – 11,700 yrs" },
  { name: "Middle Pleistocene", age: "774,000 – 129,000 yrs" },
  { name: "Early Pleistocene", age: "2.58M – 774,000 yrs" },
];

const SLAB_COLORS = [0x4b4238, 0x3b332b, 0x2c2620, 0x1f1b17];

export const Strata3D: React.FC<Strata3DProps> = ({
  background,
  kicker,
  title,
  layers = DEFAULT_LAYERS,
  highlight = 2,
  caption,
}) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const threeRef = useRef<{
    renderer: THREE.WebGLRenderer;
    scene: THREE.Scene;
    camera: THREE.PerspectiveCamera;
    group: THREE.Group;
    slabs: THREE.Mesh[];
  } | null>(null);

  const list = layers.length ? layers.slice(0, 5) : DEFAULT_LAYERS;
  const hl = Math.max(0, Math.min(list.length - 1, highlight));
  const intro = interpolate(frame, [0, Math.min(durationInFrames - 10, 55)], [0, 1], { ...clamp, easing: inOut });
  const rotY = interpolate(frame, [0, durationInFrames], [-0.46, -0.22], clamp);
  const labelOp = interpolate(frame, [22, 42], [0, 1], clamp);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || threeRef.current) return;
    try {
      const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true, preserveDrawingBuffer: true });
      renderer.setSize(W, H, false);
      renderer.setPixelRatio(1);

      const scene = new THREE.Scene();
      const camera = new THREE.PerspectiveCamera(34, W / H, 0.1, 100);
      camera.position.set(0.4, 1.35, 5.1);
      camera.lookAt(0, -0.1, 0);

      scene.add(new THREE.AmbientLight(0xf5f0d0, 1.25));
      const key = new THREE.DirectionalLight(0xfff1d6, 2.1);
      key.position.set(4, 6, 4);
      scene.add(key);
      const rim = new THREE.DirectionalLight(0xf3a847, 0.9);
      rim.position.set(-4, 1, -3);
      scene.add(rim);

      const group = new THREE.Group();
      const slabs: THREE.Mesh[] = [];
      const n = list.length;
      list.forEach((_, idx) => {
        const isHl = idx === hl;
        const geo = new THREE.BoxGeometry(2.3, 0.36, 1.5);
        const mat = new THREE.MeshStandardMaterial({
          color: isHl ? 0xd98a2b : SLAB_COLORS[idx % SLAB_COLORS.length],
          roughness: isHl ? 0.48 : 0.86,
          metalness: isHl ? 0.2 : 0.05,
        });
        const mesh = new THREE.Mesh(geo, mat);
        const y = ((n - 1) / 2 - idx) * 0.44;
        mesh.position.set(isHl ? 0.14 : 0, y, 0);
        const edges = new THREE.LineSegments(
          new THREE.EdgesGeometry(geo),
          new THREE.LineBasicMaterial({ color: isHl ? 0xf5f0d0 : 0x6b5d4e, transparent: true, opacity: isHl ? 0.85 : 0.35 }),
        );
        mesh.add(edges);
        group.add(mesh);
        slabs.push(mesh);
      });

      scene.add(group);
      threeRef.current = { renderer, scene, camera, group, slabs };
    } catch {
      threeRef.current = null;
    }
    return () => {
      if (threeRef.current) {
        threeRef.current.renderer.dispose();
        threeRef.current = null;
      }
    };
  }, [hl, list]);

  useEffect(() => {
    const st = threeRef.current;
    if (st) {
      st.group.rotation.y = rotY;
      st.slabs.forEach((m, idx) => {
        const isHl = idx === hl;
        m.position.x = isHl ? 0.18 * intro : 0;
        const targetY = ((list.length - 1) / 2 - idx) * 0.44;
        m.position.y = targetY + (1 - intro) * 0.35 * (idx + 1);
      });
      st.renderer.render(st.scene, st.camera);
    }
  }, [hl, intro, list.length, rotY]);

  return (
    <Stage background={background}>
      <canvas ref={canvasRef} width={W} height={H} style={{ position: "absolute", inset: 0, width: W, height: H }} />
      <Headline kicker={kicker} title={title} align="left" />
      <div
        style={{
          position: "absolute",
          right: 120,
          top: 300,
          width: 560,
          display: "flex",
          flexDirection: "column",
          gap: 24,
          fontFamily: FONT,
          textShadow,
          opacity: labelOp,
        }}
      >
        {list.map((ly, i) => {
          const isHl = i === hl;
          return (
            <div
              key={i}
              style={{
                borderLeft: `4px solid ${isHl ? AMBER : "rgba(245,240,208,0.22)"}`,
                paddingLeft: 20,
              }}
            >
              <div style={{ fontWeight: 700, fontSize: isHl ? 40 : 32, color: isHl ? AMBER : "#f5f0d0" }}>
                {ly.name}
              </div>
              {ly.age ? (
                <div style={{ fontWeight: 500, fontSize: 24, color: TEXT, opacity: isHl ? 0.95 : 0.7 }}>
                  {ly.age}
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
      {caption ? (
        <div style={{ position: "absolute", left: 120, bottom: 72, fontFamily: FONT, fontWeight: 500, fontSize: 34, color: TEXT, opacity: labelOp, textShadow }}>
          {caption}
        </div>
      ) : null}
    </Stage>
  );
};
