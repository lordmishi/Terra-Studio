import React from "react";
import { AbsoluteFill, OffthreadVideo, interpolate, staticFile, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, FONT, TEXT, clamp, fadeUp, inOut } from "./kit";

export type Word = { text: string; start: number; end: number };
export type ShortProps = {
  seconds: number;
  src: string;
  words?: Word[];
  title?: string;
  end?: string;
  style?: "classic" | "kinetic";
  variant?: number;
  shots?: Shot[];
};
// What to show of a shot: the middle of the strip as a part of the width, at one or more moments. Wide shots are shown in full.
type Shot = { from: number; to: number; wide?: boolean; at: [number, number][] };

const place = (shot: Shot | undefined, now: number) => {
  const at = shot?.at ?? [];
  if (!at.length) return "50% 50%";
  const x = at.length < 2 ? at[0][1] : interpolate(now, at.map((a) => a[0]), at.map((a) => a[1]), { ...clamp, easing: inOut });
  // The film is 16:9 and fills the height, so 1080 of its 3413 pixels are seen.
  const full = (1920 * 16) / 9;
  return `${Math.min(100, Math.max(0, ((x * full - 540) / (full - 1080)) * 100))}% 50%`;
};

const Film: React.FC<{ src: string; shots: Shot[]; now: number }> = ({ src, shots, now }) => {
  const shot = shots.find((s) => now >= s.from && now < s.to) ?? shots[shots.length - 1];
  const all = { width: "100%", height: "100%" } as const;
  if (!shot?.wide) return <OffthreadVideo src={src} style={{ ...all, objectFit: "cover", objectPosition: place(shot, now) }} />;
  return (
    <>
      <OffthreadVideo muted src={src} style={{ ...all, objectFit: "cover", filter: "blur(40px) brightness(0.45)", transform: "scale(1.1)" }} />
      <OffthreadVideo src={src} style={{ position: "absolute", top: 480, left: 0, width: "100%" }} />
    </>
  );
};

// Words grouped into tight editorial beats (2-3 words, or breaking at punctuation).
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

const SERIF = 'Georgia, "Times New Roman", serif';
const PALETTES = ["#f3a847", "#f7d070", "#e88b5a", "#ffe4a8"];

// 1080x1920: full-bleed 9:16 editorial documentary crop with subtle anti-spam variations.
export const Short: React.FC<ShortProps> = ({ src, words = [], title: top, end, style = "kinetic", variant = 0, shots = [] as Shot[] }) => {
  const frame = useCurrentFrame();
  const { fps, durationInFrames } = useVideoConfig();
  const now = frame / fps;
  const ps = pages(words);
  const page = ps.find((p, i) => now >= p[0].start && now < (ps[i + 1]?.[0].start ?? p[p.length - 1].end + 0.6));
  const video = staticFile(src);
  // The last 3 seconds lead to the full video.
  const endAt = end && durationInFrames > 12 * fps ? durationInFrames - 3 * fps : Infinity;
  const title = frame >= endAt ? end : top;
  // Captions go under a wide shot, not over it.
  const low = shots.some((s) => s.wide && now >= s.from && now < s.to) ? 170 : 0;
  const titleIn = fadeUp(frame, frame >= endAt ? endAt : 0);

  if (style === "classic") {
    return (
      <AbsoluteFill style={{ backgroundColor: "#090807", overflow: "hidden" }}>
        <AbsoluteFill>
          <Film src={video} shots={shots} now={now} />
        </AbsoluteFill>
        <div style={{ position: "absolute", top: 0, left: 0, right: 0, height: 500, background: "linear-gradient(to bottom, rgba(0,0,0,0.72) 0%, rgba(0,0,0,0) 100%)", pointerEvents: "none" }} />
        <div style={{ position: "absolute", left: 0, right: 0, bottom: 0, height: 1020, background: "linear-gradient(to top, rgba(0,0,0,0.68) 0%, rgba(0,0,0,0.32) 58%, rgba(0,0,0,0) 100%)", pointerEvents: "none" }} />
        {title ? (
          <div style={{ position: "absolute", top: 296, left: 120, width: 720, textAlign: "center", fontFamily: FONT, fontWeight: 700, fontSize: 60, lineHeight: 1.08, color: TEXT, textTransform: "uppercase", textShadow: "0 4px 18px rgba(0,0,0,.9)", ...titleIn }}>
            {title}
          </div>
        ) : null}
        {page ? (
          <div style={{ position: "absolute", top: 960 + low, left: 120, width: 640, textAlign: "center", fontFamily: FONT, fontWeight: 700, fontSize: 64, lineHeight: 1.08, textTransform: "uppercase", textShadow: "0 4px 18px rgba(0,0,0,.9)" }}>
            {page.map((w, i) => (
              <span key={i} style={{ color: now >= w.start && now < w.end + 0.05 ? AMBER : TEXT }}>
                {w.text}{" "}
              </span>
            ))}
          </div>
        ) : null}
      </AbsoluteFill>
    );
  }

  const v = Math.abs(Math.floor(variant)) % 4;
  const accent = PALETTES[v];
  const scale =
    v === 0
      ? interpolate(frame, [0, durationInFrames], [1.0, 1.06], clamp)
      : v === 1
        ? interpolate(frame, [0, durationInFrames], [1.06, 1.0], clamp)
        : 1.04;
  const tx =
    v === 2
      ? interpolate(frame, [0, durationInFrames], [-16, 16], clamp)
      : v === 3
        ? interpolate(frame, [0, durationInFrames], [16, -16], clamp)
        : 0;
  const leftAlign = v === 1;

  return (
    <AbsoluteFill style={{ backgroundColor: "#090807", overflow: "hidden" }}>
      <AbsoluteFill style={{ transform: low ? "none" : `translateX(${tx}px) scale(${scale})` }}>
        <Film src={video} shots={shots} now={now} />
      </AbsoluteFill>

      <div
        style={{
          position: "absolute",
          top: 0,
          left: 0,
          right: 0,
          height: 520,
          background: "linear-gradient(to bottom, rgba(0,0,0,0.72) 0%, rgba(0,0,0,0) 100%)",
          pointerEvents: "none",
        }}
      />
      <div
        style={{
          position: "absolute",
          left: 0,
          right: 0,
          bottom: 0,
          height: 1040,
          background: "linear-gradient(to top, rgba(0,0,0,0.68) 0%, rgba(0,0,0,0.32) 58%, rgba(0,0,0,0) 100%)",
          pointerEvents: "none",
        }}
      />

      {title ? (
        <div
          style={{
            position: "absolute",
            top: 296,
            left: 120,
            width: 720,
            textAlign: leftAlign ? "left" : "center",
            borderLeft: leftAlign ? `3px solid ${accent}` : "none",
            paddingLeft: leftAlign ? 22 : 0,
            fontFamily: v === 3 ? FONT : SERIF,
            fontStyle: v === 3 ? "normal" : "italic",
            fontWeight: 800,
            fontSize: v === 3 ? 60 : 64,
            lineHeight: 1.08,
            letterSpacing: v === 3 ? 0.5 : 0,
            color: "#f5f0d0",
            textShadow: "0 4px 18px rgba(0,0,0,0.88)",
            ...titleIn,
          }}
        >
          {title}
        </div>
      ) : null}

      {page ? (
        <div
          style={{
            position: "absolute",
            top: 930 + low,
            left: 120,
            width: 640,
            height: 310,
            display: "flex",
            flexDirection: "column",
            justifyContent: "flex-end",
            alignItems: "center",
            textAlign: "center",
            pointerEvents: "none",
          }}
        >
          <div
            style={{
              display: "flex",
              flexWrap: "wrap",
              justifyContent: "center",
              alignItems: "baseline",
              gap: "8px 24px",
              lineHeight: 1.06,
              textShadow: "0 4px 18px rgba(0,0,0,0.92), 0 8px 32px rgba(0,0,0,0.65)",
            }}
          >
            {page.map((w, i) => {
              const active = now >= w.start && now < w.end;
              const isHero = active || w.text.replace(/[^a-zA-Z0-9]/g, "").length >= 7;
              return (
                <span
                  key={i}
                  style={{
                    display: "inline-block",
                    fontFamily: isHero ? SERIF : FONT,
                    fontStyle: isHero ? "italic" : "normal",
                    fontWeight: isHero ? 800 : 500,
                    fontSize: isHero ? 86 : 44,
                    color: active ? accent : "#f5f0d0",
                    transform: active ? "scale(1.06)" : "scale(1)",
                  }}
                >
                  {w.text}
                </span>
              );
            })}
          </div>
        </div>
      ) : null}
    </AbsoluteFill>
  );
};
