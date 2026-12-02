import { geoEquirectangular, geoGraticule10, geoOrthographic, geoPath } from "d3-geo";
import React, { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import { feature } from "topojson-client";
import landTopo from "world-atlas/land-50m.json";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, Base, FONT, Headline, Stage, TEXT, W, H, clamp, inOut, textShadow } from "./kit";

export type Route3DProps = Base & {
  fromPlace: string;
  fromLat: number;
  fromLon: number;
  toPlace: string;
  toLat: number;
  toLon: number;
  caption?: string;
};

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const land = feature(landTopo as any, (landTopo as any).objects.land) as unknown as GeoJSON.FeatureCollection;

function buildEarthTexture(): HTMLCanvasElement {
  const texW = 1024;
  const texH = 512;
  const canvas = document.createElement("canvas");
  canvas.width = texW;
  canvas.height = texH;
  const ctx = canvas.getContext("2d");
  if (!ctx) return canvas;

  ctx.fillStyle = "#171411";
  ctx.fillRect(0, 0, texW, texH);

  const proj = geoEquirectangular().fitSize([texW, texH], { type: "Sphere" });
  const path = geoPath(proj, ctx);

  ctx.beginPath();
  path(geoGraticule10());
  ctx.strokeStyle = "rgba(243, 168, 71, 0.14)";
  ctx.lineWidth = 1;
  ctx.stroke();

  ctx.beginPath();
  path(land);
  ctx.fillStyle = "#3a332b";
  ctx.fill();
  ctx.strokeStyle = "rgba(245, 240, 208, 0.22)";
  ctx.lineWidth = 1.1;
  ctx.stroke();

  return canvas;
}

function latLonToVec3(latDeg: number, lonDeg: number, radius: number): THREE.Vector3 {
  const phi = (90 - latDeg) * (Math.PI / 180);
  const theta = (lonDeg + 180) * (Math.PI / 180);
  return new THREE.Vector3(
    -radius * Math.sin(phi) * Math.cos(theta),
    radius * Math.cos(phi),
    radius * Math.sin(phi) * Math.sin(theta),
  );
}

function buildArcPoints(fromLat: number, fromLon: number, toLat: number, toLon: number, radius: number): THREE.Vector3[] {
  const a = latLonToVec3(fromLat, fromLon, 1).normalize();
  const b = latLonToVec3(toLat, toLon, 1).normalize();
  const dot = Math.min(1, Math.max(-1, a.dot(b)));
  const omega = Math.acos(dot);
  const steps = 64;
  const pts: THREE.Vector3[] = [];
  for (let i = 0; i <= steps; i++) {
    const u = i / steps;
    let p: THREE.Vector3;
    if (omega < 0.001) {
      p = a.clone();
    } else {
      const sinO = Math.sin(omega);
      p = a.clone().multiplyScalar(Math.sin((1 - u) * omega) / sinO).add(b.clone().multiplyScalar(Math.sin(u * omega) / sinO));
    }
    const lift = Math.sin(u * Math.PI) * Math.min(0.45, Math.max(0.14, omega * 0.28));
    pts.push(p.normalize().multiplyScalar(radius + lift));
  }
  return pts;
}

export const Route3D: React.FC<Route3DProps> = ({
  background,
  kicker,
  title,
  fromPlace = "Ethiopia",
  fromLat = 5.0,
  fromLon = 36.0,
  toPlace = "Eurasia",
  toLat = 40.0,
  toLon = 116.0,
  caption,
}) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const threeRef = useRef<{
    renderer: THREE.WebGLRenderer;
    scene: THREE.Scene;
    camera: THREE.PerspectiveCamera;
    globe: THREE.Group;
    tubeGeom: THREE.TubeGeometry;
    totalIndices: number;
    toPin: THREE.Mesh;
  } | null>(null);

  const t = interpolate(frame, [6, Math.min(durationInFrames - 12, 105)], [0, 1], { ...clamp, easing: inOut });
  const curLon = interpolate(t, [0, 1], [fromLon, toLon], clamp);
  const curLat = interpolate(t, [0, 1], [fromLat, toLat], clamp);
  const toScale = interpolate(t, [0.75, 1], [0.001, 1], clamp);
  const earthCanvas = useMemo(() => (typeof document !== "undefined" ? buildEarthTexture() : null), []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || threeRef.current || !earthCanvas) return;
    try {
      const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true, preserveDrawingBuffer: true });
      renderer.setSize(W, H, false);
      renderer.setPixelRatio(1);

      const scene = new THREE.Scene();
      const camera = new THREE.PerspectiveCamera(34, W / H, 0.1, 100);
      camera.position.set(0, 0.12, 4.9);
      camera.lookAt(0, 0, 0);

      scene.add(new THREE.AmbientLight(0xfff4dc, 1.35));
      const key = new THREE.DirectionalLight(0xffe1b0, 1.8);
      key.position.set(4, 3, 5);
      scene.add(key);

      const globe = new THREE.Group();
      scene.add(globe);

      const tex = new THREE.CanvasTexture(earthCanvas);
      tex.colorSpace = THREE.SRGBColorSpace;
      const sphere = new THREE.Mesh(
        new THREE.SphereGeometry(1.38, 64, 48),
        new THREE.MeshStandardMaterial({ map: tex, roughness: 0.78, metalness: 0.08 }),
      );
      globe.add(sphere);

      const atmo = new THREE.Mesh(
        new THREE.SphereGeometry(1.425, 48, 32),
        new THREE.MeshBasicMaterial({ color: 0xf3a847, transparent: true, opacity: 0.14, wireframe: true }),
      );
      globe.add(atmo);

      const arcPts = buildArcPoints(fromLat, fromLon, toLat, toLon, 1.39);
      const curve = new THREE.CatmullRomCurve3(arcPts);
      const tubeGeom = new THREE.TubeGeometry(curve, 72, 0.024, 8, false);
      const totalIndices = tubeGeom.index ? tubeGeom.index.count : tubeGeom.attributes.position.count;
      const arcMesh = new THREE.Mesh(
        tubeGeom,
        new THREE.MeshBasicMaterial({ color: 0xf3a847 }),
      );
      globe.add(arcMesh);

      const fromPin = new THREE.Mesh(
        new THREE.SphereGeometry(0.052, 20, 20),
        new THREE.MeshBasicMaterial({ color: 0xf5f0d0 }),
      );
      fromPin.position.copy(latLonToVec3(fromLat, fromLon, 1.41));
      globe.add(fromPin);

      const toPin = new THREE.Mesh(
        new THREE.SphereGeometry(0.06, 20, 20),
        new THREE.MeshBasicMaterial({ color: 0xf3a847 }),
      );
      toPin.position.copy(latLonToVec3(toLat, toLon, 1.41));
      globe.add(toPin);

      threeRef.current = { renderer, scene, camera, globe, tubeGeom, totalIndices, toPin };
      return () => {
        renderer.dispose();
        threeRef.current = null;
      };
    } catch {
      threeRef.current = null;
    }
  }, [earthCanvas, fromLat, fromLon, toLat, toLon]);

  useEffect(() => {
    const st = threeRef.current;
    if (!st) return;
    st.globe.rotation.y = (-curLon - 90) * (Math.PI / 180);
    st.globe.rotation.x = curLat * (Math.PI / 180);
    const drawCount = Math.max(0, Math.floor(st.totalIndices * t));
    st.tubeGeom.setDrawRange(0, drawCount);
    st.toPin.scale.setScalar(toScale);
    st.renderer.render(st.scene, st.camera);
  }, [curLon, curLat, t, toScale]);

  const proj = geoOrthographic().scale(440).translate([W / 2, H / 2 + 20]).clipAngle(90).rotate([-curLon, -curLat, 0]);
  const pathFn = geoPath(proj);
  const p1 = proj([fromLon, fromLat]);
  const p2 = proj([toLon, toLat]);
  const arcD = pathFn({ type: "LineString", coordinates: [[fromLon, fromLat], [toLon, toLat]] }) || "";

  return (
    <Stage background={background}>
      <svg viewBox={`0 0 ${W} ${H}`} width={W} height={H} style={{ position: "absolute", inset: 0, opacity: 0.16 }}>
        <path d={pathFn(land) || ""} fill="#3a332b" stroke="rgba(245,240,208,0.22)" strokeWidth={1.2} />
        {arcD && <path d={arcD} fill="none" stroke={AMBER} strokeWidth={4} strokeDasharray="10 8" />}
        {p1 && <circle cx={p1[0]} cy={p1[1]} r={8} fill={TEXT} />}
        {p2 && <circle cx={p2[0]} cy={p2[1]} r={9} fill={AMBER} />}
      </svg>

      <canvas ref={canvasRef} width={W} height={H} style={{ position: "absolute", inset: 0, width: W, height: H }} />

      <Headline kicker={kicker} title={title} />

      <div
        style={{
          position: "absolute",
          left: 112,
          right: 112,
          bottom: 72,
          display: "flex",
          justifyContent: "space-between",
          alignItems: "flex-end",
          fontFamily: FONT,
          textShadow,
        }}
      >
        <div>
          <div style={{ fontSize: 18, letterSpacing: 2.5, textTransform: "uppercase", color: AMBER, fontWeight: 700, marginBottom: 6 }}>
            DISPERSAL / ROUTE
          </div>
          <div style={{ fontSize: 44, fontWeight: 700, color: TEXT, letterSpacing: -0.5 }}>
            {fromPlace} <span style={{ color: AMBER }}>→</span> {toPlace}
          </div>
        </div>
        {caption && (
          <div style={{ fontSize: 28, color: "rgba(245, 240, 208, 0.85)", maxWidth: 640, textAlign: "right" }}>{caption}</div>
        )}
      </div>
    </Stage>
  );
};
