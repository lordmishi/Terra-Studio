import React from "react";
import { AbsoluteFill, Easing, interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { FONT, TEXT, clamp, out } from "./kit";

export type HyperSceneProps = {
  seconds?: number;
  kicker?: string;
  lead?: string;
  emphasis: string;
  tail?: string;
  stamp?: string;
};

const SERIF = 'Georgia, "Times New Roman", serif';
const CREAM = "#f5f0d0";
const GOLD = "#f3a847";

export const HyperScene: React.FC<HyperSceneProps> = ({
  kicker,
  lead,
  emphasis,
  tail,
  stamp,
}) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();

  const easeOut = Easing.bezier(0.16, 1, 0.3, 1);
  const exitOp = interpolate(
    frame,
    [Math.max(0, durationInFrames - 10), Math.max(1, durationInFrames - 1)],
    [1, 0],
    clamp,
  );
  const pushScale = interpolate(frame, [0, durationInFrames], [0.99, 1.025], clamp);

  const kickerOp = interpolate(frame, [2, 14], [0, 1], clamp);
  const leadOp = interpolate(frame, [6, 22], [0, 1], clamp);
  const leadY = interpolate(frame, [6, 24], [30, 0], { ...clamp, easing: easeOut });

  const empOp = interpolate(frame, [14, 30], [0, 1], clamp);
  const empY = interpolate(frame, [14, 34], [46, 0], { ...clamp, easing: easeOut });

  const ruleScale = interpolate(frame, [22, 44], [0, 1], { ...clamp, easing: out });
  const tailOp = interpolate(frame, [30, 48], [0, 1], clamp);
  const tailY = interpolate(frame, [30, 50], [26, 0], { ...clamp, easing: easeOut });

  const noteOp = interpolate(frame, [38, 52], [0, 1], clamp);
  const empSize = Math.max(72, Math.min(126, 1550 / Math.max(8, (emphasis || "").length)));

  return (
    <AbsoluteFill
      style={{
        backgroundColor: "#0c0a09",
        color: TEXT,
        fontFamily: FONT,
        opacity: exitOp,
      }}
    >
      <div
        style={{
          position: "absolute",
          inset: "96px 150px",
          borderTop: "1px solid rgba(243, 168, 71, 0.28)",
          borderBottom: "1px solid rgba(243, 168, 71, 0.28)",
          display: "flex",
          flexDirection: "column",
          alignItems: "center",
          justifyContent: "center",
          padding: "48px 80px",
          textAlign: "center",
          gap: 20,
          scale: String(pushScale),
        }}
      >
        {kicker ? (
          <div
            style={{
              fontWeight: 600,
              fontSize: 24,
              letterSpacing: 5,
              color: GOLD,
              textTransform: "uppercase",
              opacity: kickerOp,
            }}
          >
            {kicker}
          </div>
        ) : null}

        {lead ? (
          <div style={{ overflow: "hidden", paddingBottom: 6 }}>
            <div
              style={{
                fontSize: 44,
                fontWeight: 500,
                lineHeight: 1.24,
                color: CREAM,
                maxWidth: 1260,
                opacity: leadOp,
                translate: `0px ${leadY}px`,
              }}
            >
              {lead}
            </div>
          </div>
        ) : null}

        <div style={{ overflow: "hidden", paddingBottom: 8 }}>
          <div
            style={{
              fontFamily: SERIF,
              fontStyle: "italic",
              fontWeight: 800,
              fontSize: empSize,
              lineHeight: 1.04,
              color: GOLD,
              maxWidth: 1460,
              opacity: empOp,
              translate: `0px ${empY}px`,
            }}
          >
            {emphasis}
          </div>
        </div>

        <div
          style={{
            width: 240,
            height: 2,
            backgroundColor: GOLD,
            opacity: 0.75,
            transformOrigin: "center center",
            scale: `${ruleScale} 1`,
          }}
        />

        {tail ? (
          <div style={{ overflow: "hidden", paddingBottom: 4 }}>
            <div
              style={{
                fontSize: 36,
                fontWeight: 400,
                lineHeight: 1.3,
                color: TEXT,
                maxWidth: 1180,
                opacity: tailOp,
                translate: `0px ${tailY}px`,
              }}
            >
              {tail}
            </div>
          </div>
        ) : null}

        {stamp ? (
          <div
            style={{
              marginTop: 8,
              fontWeight: 600,
              fontSize: 22,
              letterSpacing: 3,
              color: CREAM,
              opacity: noteOp * 0.72,
              textTransform: "uppercase",
            }}
          >
            {stamp}
          </div>
        ) : null}
      </div>
    </AbsoluteFill>
  );
};
