import React from "react";
import { AbsoluteFill, Easing, interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, FONT, TEXT, clamp, out } from "./kit";

export type HyperSceneProps = {
  seconds?: number;
  kicker?: string;
  lead?: string;
  emphasis: string;
  tail?: string;
  stamp?: string;
};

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
  const pushScale = interpolate(frame, [0, durationInFrames], [0.985, 1.03], clamp);

  const kickerOp = interpolate(frame, [2, 16], [0, 1], clamp);
  const leadOp = interpolate(frame, [6, 24], [0, 1], clamp);
  const leadY = interpolate(frame, [6, 26], [36, 0], { ...clamp, easing: easeOut });

  const empOp = interpolate(frame, [16, 32], [0, 1], clamp);
  const empY = interpolate(frame, [16, 38], [56, 0], { ...clamp, easing: easeOut });

  const ruleScale = interpolate(frame, [24, 48], [0, 1], { ...clamp, easing: out });
  const tailOp = interpolate(frame, [34, 52], [0, 1], clamp);
  const tailY = interpolate(frame, [34, 54], [32, 0], { ...clamp, easing: easeOut });

  const stampOp = interpolate(frame, [42, 52], [0, 1], clamp);
  const stampScale = interpolate(frame, [42, 58], [1.35, 1], { ...clamp, easing: easeOut });

  const empSize = Math.max(72, Math.min(124, 1550 / Math.max(8, (emphasis || "").length)));

  return (
    <AbsoluteFill
      style={{
        background:
          "radial-gradient(circle at 50% 45%, rgba(217, 83, 56, 0.14) 0%, transparent 55%), linear-gradient(160deg, #13100e 0%, #090807 100%)",
        color: TEXT,
        fontFamily: FONT,
        opacity: exitOp,
      }}
    >
      <div
        style={{
          position: "absolute",
          inset: "92px 140px",
          borderTop: "1px solid rgba(201, 168, 106, 0.28)",
          borderBottom: "1px solid rgba(201, 168, 106, 0.28)",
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
              fontWeight: 500,
              fontSize: 24,
              letterSpacing: 6,
              color: "#c9a86a",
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
                fontFamily: 'Georgia, "Times New Roman", serif',
                fontSize: 48,
                lineHeight: 1.24,
                color: "#e6dac8",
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
              fontWeight: 700,
              fontSize: empSize,
              lineHeight: 1.04,
              letterSpacing: 3,
              color: TEXT,
              textTransform: "uppercase",
              opacity: empOp,
              translate: `0px ${empY}px`,
            }}
          >
            {emphasis}
          </div>
        </div>

        <div
          style={{
            width: 380,
            height: 3,
            background: `linear-gradient(90deg, ${AMBER} 0%, #d95338 100%)`,
            transformOrigin: "center center",
            scale: `${ruleScale} 1`,
          }}
        />

        {tail ? (
          <div style={{ overflow: "hidden", paddingBottom: 6 }}>
            <div
              style={{
                fontFamily: 'Georgia, "Times New Roman", serif',
                fontStyle: "italic",
                fontSize: 42,
                lineHeight: 1.3,
                color: "#dfd2c0",
                maxWidth: 1220,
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
              padding: "12px 38px",
              border: "4px solid #d95338",
              background: "rgba(217, 83, 56, 0.14)",
              opacity: stampOp,
              scale: String(stampScale),
              rotate: "-1.8deg",
            }}
          >
            <span
              style={{
                fontWeight: 700,
                fontSize: 46,
                letterSpacing: 5,
                color: "#f7c5b8",
                textTransform: "uppercase",
              }}
            >
              {stamp}
            </span>
          </div>
        ) : null}
      </div>
    </AbsoluteFill>
  );
};
