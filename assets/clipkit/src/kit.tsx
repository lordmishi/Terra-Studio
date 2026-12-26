import { loadFont } from "@remotion/fonts";
import React from "react";
import { AbsoluteFill, Easing, Img, interpolate, staticFile, useCurrentFrame, useVideoConfig } from "remotion";
import { SHAPES, ShapeKey, manArm, manBody } from "./shapes";

export const AMBER = "#F2A230";
export const TEXT = "#EDE6DA";
export const STONE = "#1B1916";
export const MUTED = "#9A9187";
export const LAND = "#2B2722";
export const FONT = "Oswald";
export const W = 1920;
export const H = 1080;

loadFont({ family: FONT, url: staticFile("oswald-latin-700-normal.woff2"), weight: "700" });
loadFont({ family: FONT, url: staticFile("oswald-latin-500-normal.woff2"), weight: "500" });

export const clamp = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;
export const out = Easing.bezier(0.16, 1, 0.3, 1);
export const inOut = Easing.bezier(0.45, 0, 0.2, 1);
export const shadow = "drop-shadow(0 4px 14px rgba(0,0,0,0.55))";
export const textShadow = "0 2px 10px rgba(0,0,0,0.7)";

export type Base = { seconds: number; background?: boolean; title?: string; kicker?: string };

// Transparent by default; background only for the preview picture.
export const Stage: React.FC<{ background?: boolean; children: React.ReactNode }> = ({ background, children }) => (
  <AbsoluteFill style={{ backgroundColor: background ? STONE : "transparent" }}>
    {background ? (
      <AbsoluteFill
        style={{
          background:
            "radial-gradient(ellipse at 50% 45%, rgba(242,162,48,0.07), transparent 60%), radial-gradient(ellipse at 50% 120%, #2a2621, transparent 70%)",
        }}
      />
    ) : null}
    {children}
  </AbsoluteFill>
);

export const fadeUp = (frame: number, start: number, dist = 18) => ({
  opacity: interpolate(frame, [start, start + 14], [0, 1], clamp),
  translate: interpolate(frame, [start, start + 18], [`0px ${dist}px`, "0px 0px"], { ...clamp, easing: out }),
});

export const Headline: React.FC<{ kicker?: string; title?: string; align?: "left" | "right" | "center" }> = ({ kicker, title, align = "right" }) => {
  const frame = useCurrentFrame();
  const { width } = useVideoConfig();
  if (!kicker && !title) return null;
  const pos: React.CSSProperties = align === "right" ? { right: 120, textAlign: "right" } : align === "left" ? { left: 120, textAlign: "left" } : { left: 0, right: 0, textAlign: "center" };
  return (
    <div style={{ position: "absolute", top: 96, ...pos, fontFamily: FONT, textTransform: "uppercase", textShadow, ...fadeUp(frame, 4, -16) }}>
      {kicker ? <div style={{ fontWeight: 500, fontSize: 34, letterSpacing: 6, color: AMBER }}>{kicker}</div> : null}
      {title ? <div style={{ fontWeight: 700, fontSize: 84, lineHeight: 1.0, color: TEXT, letterSpacing: 1, maxWidth: Math.min(1500, width - 240) }}>{title}</div> : null}
    </div>
  );
};

// Side-view figures for AI-written clips, drawn inside an <svg>. `size` is the measured size in pixels: shoulder
// height for land animals, body length for the whale, standing height for the bird. x is the left edge, ground the feet.
export const animalBox = (shape: ShapeKey, size: number) => {
  const s = SHAPES[shape];
  const k = size / s.size;
  return { width: s.width * k, height: ((s.measure === "length" ? 148 : 200) - s.top) * k };
};
export const Animal: React.FC<{ shape: ShapeKey; x: number; ground: number; size: number; subject?: boolean; style?: React.CSSProperties }> = ({ shape, x, ground, size, subject, style }) => {
  const s = SHAPES[shape];
  const k = size / s.size;
  return (
    <g style={style}>
      <g transform={`translate(${x} ${ground - (s.measure === "length" ? 148 : 200) * k}) scale(${k})`}>
        {s.far ? <path d={s.far} fill={subject ? "#A8691C" : "#6E675F"} /> : null}
        <path d={s.near} fill={subject ? AMBER : MUTED} />
        {s.extra ? <path d={s.extra} fill={TEXT} fillOpacity={0.85} /> : null}
        {s.eye ? <circle cx={s.eye[0]} cy={s.eye[1]} r={2.2} fill={subject ? "#5A3608" : "#4A4540"} /> : null}
      </g>
    </g>
  );
};
// A standing adult centred on x. `size` is the height in pixels, and the figure is 0.17 of that wide.
export const Person: React.FC<{ x: number; ground: number; size: number; style?: React.CSSProperties }> = ({ x, ground, size, style }) => (
  <g style={style}>
    <g transform={`translate(${x} ${ground}) scale(${size / 1000}) translate(-25 -1000)`}>
      <path d={manBody} fill={TEXT} fillOpacity={0.88} />
      <path d={manArm} fill="#CFC7BA" />
    </g>
  </g>
);

// One of the pictures the user added. `src` is an entry of the clip's `photos`; without one it draws nothing.
export const Photo: React.FC<{ src?: string; style?: React.CSSProperties }> = ({ src, style }) =>
  src ? <Img src={staticFile(src)} style={{ objectFit: "cover", ...style }} /> : null;

export const Label: React.FC<{
  x: number; y: number; title: string; lines?: string[]; color?: string; start: number;
  align?: "left" | "center" | "right"; width?: number; size?: number;
}> = ({ x, y, title, lines = [], color = TEXT, start, align = "left", width = 520, size = 46 }) => {
  const frame = useCurrentFrame();
  const left = align === "center" ? x - width / 2 : align === "right" ? x - width : x;
  return (
    <div style={{ position: "absolute", left, top: y, width, textAlign: align, fontFamily: FONT, textTransform: "uppercase", textShadow, ...fadeUp(frame, start) }}>
      <div style={{ fontWeight: 700, fontSize: size, color, letterSpacing: 1.5, lineHeight: 1.05 }}>{title}</div>
      {lines.filter(Boolean).map((l, i) => (
        <div key={i} style={{ fontWeight: 500, fontSize: Math.round(size * 0.74), color: TEXT, letterSpacing: 1, lineHeight: 1.25, marginTop: i === 0 ? 6 : 0, opacity: interpolate(frame, [start + 6 + i * 8, start + 20 + i * 8], [0, 1], clamp) }}>
          {l}
        </div>
      ))}
    </div>
  );
};

export const fmtNum = (n: number) => {
  const a = Math.abs(n);
  const d = a >= 100 || Number.isInteger(n) ? 0 : a >= 10 ? 1 : 2;
  return n.toLocaleString("en-US", { maximumFractionDigits: d, minimumFractionDigits: 0 });
};
