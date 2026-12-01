import React from "react";
import { AbsoluteFill, OffthreadVideo, staticFile, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, FONT, TEXT, fadeUp } from "./kit";

export type Word = { text: string; start: number; end: number };
export type ShortProps = { seconds: number; src: string; words?: Word[]; title?: string; style?: "classic" | "kinetic" };

// Words grouped into short pages, so at most 3 words sit on screen at a time.
const pages = (words: Word[]) => {
  const out: Word[][] = [];
  let cur: Word[] = [];
  for (const w of words) {
    const t = w.text.trim();
    if (!t) continue;
    cur.push({ ...w, text: t });
    if (cur.length >= 3 || /[.!?,]$/.test(t)) {
      out.push(cur);
      cur = [];
    }
  }
  if (cur.length) out.push(cur);
  return out;
};

// 1080x1920: the film in the middle over a blurred copy of itself, big captions below.
export const Short: React.FC<ShortProps> = ({ src, words = [], title, style = "classic" }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const now = frame / fps;
  const ps = pages(words);
  const page = ps.find((p, i) => now >= p[0].start && now < (ps[i + 1]?.[0].start ?? p[p.length - 1].end + 0.6));
  const video = staticFile(src);
  const kinetic = style === "kinetic";
  return (
    <AbsoluteFill style={{ backgroundColor: "black" }}>
      <AbsoluteFill style={{ overflow: "hidden" }}>
        <OffthreadVideo src={video} muted style={{ width: "100%", height: "100%", objectFit: "cover", filter: kinetic ? "blur(42px) brightness(0.32)" : "blur(36px) brightness(0.45)", transform: "scale(1.15)" }} />
      </AbsoluteFill>
      {title ? (
        <div style={{ position: "absolute", top: 230, left: 70, right: 70, textAlign: "center", fontFamily: FONT, fontWeight: 700, fontSize: kinetic ? 58 : 64, lineHeight: 1.05, color: TEXT, textTransform: "uppercase", letterSpacing: kinetic ? 1.5 : 0, textShadow: "0 4px 18px rgba(0,0,0,.9)", ...fadeUp(frame, 0) }}>
          {title}
        </div>
      ) : null}
      <div style={{ position: "absolute", top: 656, left: 0, width: 1080, height: 608, boxShadow: "0 20px 60px rgba(0,0,0,.65)" }}>
        <OffthreadVideo src={video} style={{ width: "100%", height: "100%", objectFit: "cover" }} />
      </div>
      {page ? (
        <div style={{ position: "absolute", top: kinetic ? 1330 : 1360, left: 60, right: 60, textAlign: "center", fontFamily: FONT, fontWeight: 800, fontSize: kinetic ? 92 : 96, lineHeight: 1.08, textTransform: kinetic ? "none" : "uppercase", textShadow: "0 6px 24px rgba(0,0,0,.95)", display: "flex", flexWrap: "wrap", justifyContent: "center", alignItems: "baseline", gap: "10px 18px" }}>
          {page.map((w, i) => {
            const active = now >= w.start && now < w.end + 0.05;
            const hero = kinetic && (active || w.text.replace(/[^a-zA-Z0-9]/g, "").length >= 6);
            return (
              <span
                key={i}
                style={{
                  color: active ? AMBER : TEXT,
                  fontSize: kinetic ? (hero ? 108 : 64) : 96,
                  fontWeight: kinetic ? (hero ? 800 : 500) : 700,
                  transform: kinetic && active ? "scale(1.08)" : "scale(1)",
                  display: "inline-block",
                }}
              >
                {w.text}
              </span>
            );
          })}
        </div>
      ) : null}
    </AbsoluteFill>
  );
};
