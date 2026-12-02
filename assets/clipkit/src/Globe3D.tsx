import { geoEquirectangular, geoGraticule10, geoOrthographic, geoPath } from "d3-geo";
import React, { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import { feature } from "topojson-client";
import landTopo from "world-atlas/land-50m.json";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, Base, FONT, Headline, Stage, TEXT, W, H, clamp, inOut, textShadow } from "./kit";

export type Globe3DProps = Base & {
  place: string;
  lat: number;
  lon: number;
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

export const Globe3D: React.FC<Globe3DProps> = ({
  background,
  kicker,
  title,
  place,
  lat = 39.69,
  lon = 115.93,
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
    ring: THREE.Mesh;
    pin: THREE.Mesh;
  } | null>(null);

  const t = interpolate(frame, [0, Math.min(durationInFrames - 10, 85)], [0, 1], { ...clamp, easing: inOut });
  const curLon = interpolate(t, [0, 1], [lon - 55, lon], clamp);
  const curLat = interpolate(t, [0, 1], [lat * 0.4, lat], clamp);
  const pulse = interpolate(frame % 45, [0, 44], [1, 2.3], clamp);
  const pulseOp = interpolate(frame % 45, [0, 44], [0.85, 0], clamp);
  const pinShow = interpolate(frame, [28, 46], [0, 1], clamp);
  const earthCanvas = useMemo(() => (typeof document !== "undefined" ? buildEarthTexture() : null), []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || threeRef.current || !earthCanvas) return;
    try {
      const renderer = new THREE.WebGLRenderer({
        canvas,
        alpha: true,
        antialias: true,
        preserveDrawingBuffer: true,
      });
      renderer.setSize(W, H, false);
      renderer.setPixelRatio(1);

      const scene = new THREE.Scene();
      const camera = new THREE.PerspectiveCamera(34, W / H, 0.1, 100);
      camera.position.set(0, 0.18, 4.1);

      const ambient = new THREE.AmbientLight(0xf5f0d0, 1.35);
      scene.add(ambient);
      const sun = new THREE.DirectionalLight(0xfff1d6, 2.0);
      sun.position.set(3.5, 2.2, 4.0);
      scene.add(sun);
      const rim = new THREE.DirectionalLight(0xf3a847, 0.75);
      rim.position.set(-4.0, -1.5, -2.5);
      scene.add(rim);

      const globe = new THREE.Group();
      const tex = new THREE.CanvasTexture(earthCanvas);
      tex.colorSpace = THREE.SRGBColorSpace;
      const sphere = new THREE.Mesh(
        new THREE.SphereGeometry(1, 64, 48),
        new THREE.MeshStandardMaterial({
          map: tex,
          roughness: 0.85,
          metalness: 0.08,
        }),
      );
      globe.add(sphere);

      const pinPos = latLonToVec3(lat, lon, 1.018);
      const pin = new THREE.Mesh(
        new THREE.SphereGeometry(0.028, 20, 20),
        new THREE.MeshBasicMaterial({ color: 0xf3a847 }),
      );
      pin.position.copy(pinPos);
      globe.add(pin);

      const ring = new THREE.Mesh(
        new THREE.RingGeometry(0.036, 0.056, 36),
        new THREE.MeshBasicMaterial({ color: 0xf3a847, side: THREE.DoubleSide, transparent: true, opacity: 0.8 }),
      );
      ring.position.copy(latLonToVec3(lat, lon, 1.022));
      ring.lookAt(latLonToVec3(lat, lon, 2.0));
      globe.add(ring);

      scene.add(globe);
      threeRef.current = { renderer, scene, camera, globe, ring, pin };
    } catch {
      threeRef.current = null;
    }

    return () => {
      if (threeRef.current) {
        threeRef.current.renderer.dispose();
        threeRef.current = null;
      }
    };
  }, [earthCanvas, lat, lon]);

  useEffect(() => {
    const st = threeRef.current;
    if (st) {
      st.globe.rotation.y = -(curLon + 90) * (Math.PI / 180);
      st.globe.rotation.x = curLat * (Math.PI / 180);
      st.pin.scale.setScalar(Math.max(0.001, pinShow));
      st.ring.scale.setScalar(Math.max(0.001, pinShow * pulse));
      (st.ring.material as THREE.MeshBasicMaterial).opacity = pinShow * pulseOp;
      st.renderer.render(st.scene, st.camera);
      return;
    }

    // Software 2D orthographic fallback if WebGL is unavailable.
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, W, H);
    const proj = geoOrthographic()
      .scale(390)
      .translate([W / 2, H / 2 + 40])
      .rotate([-curLon, -curLat]);
    const path = geoPath(proj, ctx);

    ctx.beginPath();
    path({ type: "Sphere" });
    ctx.fillStyle = "#171411";
    ctx.fill();
    ctx.strokeStyle = "rgba(243, 168, 71, 0.35)";
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.beginPath();
    path(land);
    ctx.fillStyle = "#3a332b";
    ctx.fill();

    const xy = proj([lon, lat]);
    if (xy && pinShow > 0.05) {
      ctx.beginPath();
      ctx.arc(xy[0], xy[1], 10 * pinShow, 0, Math.PI * 2);
      ctx.fillStyle = AMBER;
      ctx.fill();
    }
  }, [curLat, curLon, lat, lon, pinShow, pulse, pulseOp]);

  return (
    <Stage background={background}>
      <canvas ref={canvasRef} width={W} height={H} style={{ position: "absolute", inset: 0, width: W, height: H }} />
      <Headline kicker={kicker} title={title} align="left" />
      <div
        style={{
          position: "absolute",
          left: 120,
          bottom: 110,
          borderLeft: `4px solid ${AMBER}`,
          paddingLeft: 24,
          fontFamily: FONT,
          textShadow,
          opacity: pinShow,
        }}
      >
        <div style={{ fontWeight: 700, fontSize: 44, color: "#f5f0d0", letterSpacing: 1 }}>
          {place}
        </div>
        <div style={{ fontWeight: 500, fontSize: 28, color: AMBER, marginTop: 4 }}>
          {`${lat.toFixed(2)}°, ${lon.toFixed(2)}°`}{caption ? ` · ${caption}` : ""}
        </div>
      </div>
    </Stage>
  );
};
