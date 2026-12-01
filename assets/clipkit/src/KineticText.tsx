import React from "react";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { AMBER, Base, FONT, Stage, TEXT, clamp, out, textShadow } from "./kit";

export type KineticTextProps = Base & {
  lead?: string;
  emphasis: string;
  tail?: string;
};

export const KineticText: React.FC<KineticTextProps> = ({
  background,
  kicker,
  lead,
  emphasis,
  tail,
}) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();

  const exit = interpolate(
    frame,
    [Math.max(0, durationInFrames - 12), Math.max(1, durationInFrames - 2)],
    [1, 0],
    clamp,
  );
  const driftY = interpolate(frame, [0, durationInFrames], [10, -10], clamp);

  const kickerOp = interpolate(frame, [2, 14], [0, 1], clamp);
  const leadY = interpolate(frame, [4, 24], [52, 0], { ...clamp, easing: out });
  const leadOp = interpolate(frame, [4, 18], [0, 1], clamp);

  const ruleScale = interpolate(frame, [14, 40], [0, 1], { ...clamp, easing: out });

  const empY = interpolate(frame, [20, 42], [72, 0], { ...clamp, easing: out });
  const empOp = interpolate(frame, [20, 34], [0, 1], clamp);

  const tailY = interpolate(frame, [38, 60], [44, 0], { ...clamp, easing: out });
  const tailOp = interpolate(frame, [38, 54], [0, 1], clamp);

  const empSize = Math.max(76, Math.min(132, 1650 / Math.max(10, (emphasis || "").length)));

  return (
    <Stage background={background}>
      <div
        style={{
          position: "absolute",
          inset: 0,
          display: "flex",
          flexDirection: "column",
          justifyContent: "center",
          alignItems: "center",
          padding: "0 180px",
          textAlign: "center",
          fontFamily: FONT,
          textShadow,
          opacity: exit,
          translate: `0px ${driftY}px`,
        }}
      >
        {kicker ? (
          <div
            style={{
              fontWeight: 500,
              fontSize: 32,
              letterSpacing: 6,
              color: AMBER,
              textTransform: "uppercase",
              marginBottom: 18,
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
                fontWeight: 500,
                fontSize: 54,
                lineHeight: 1.2,
                color: TEXT,
                opacity: leadOp,
                translate: `0px ${leadY}px`,
              }}
            >
              {lead}
            </div>
          </div>
        ) : null}

        <div
          style={{
            width: 440,
            height: 4,
            background: AMBER,
            margin: "20px 0 22px",
            transformOrigin: "center center",
            scale: `${ruleScale} 1`,
          }}
        />

        <div style={{ overflow: "hidden", paddingBottom: 8 }}>
          <div
            style={{
              fontWeight: 700,
              fontSize: empSize,
              lineHeight: 1.05,
              letterSpacing: 3,
              color: AMBER,
              textTransform: "uppercase",
              opacity: empOp,
              translate: `0px ${empY}px`,
            }}
          >
            {emphasis}
          </div>
        </div>

        {tail ? (
          <div style={{ overflow: "hidden", paddingBottom: 6, marginTop: 18 }}>
            <div
              style={{
                fontWeight: 500,
                fontSize: 44,
                lineHeight: 1.28,
                color: TEXT,
                opacity: tailOp * 0.9,
                maxWidth: 1440,
                translate: `0px ${tailY}px`,
              }}
            >
              {tail}
            </div>
          </div>
        ) : null}
      </div>
    </Stage>
  );
};
