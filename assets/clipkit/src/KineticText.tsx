import React from "react";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { Base, FONT, Stage, TEXT, clamp, out, textShadow } from "./kit";

export type KineticTextProps = Base & {
  lead?: string;
  emphasis: string;
  tail?: string;
  layout?: "center" | "callout" | "note";
};

const SERIF = 'Georgia, "Times New Roman", serif';
const CREAM = "#f5f0d0";
const GOLD = "#f3a847";
const cleanText = (s?: string) => {
  const t = (s || "").trim();
  return /^\[[^\]]+\]$/.test(t) ? "" : t;
};

export const KineticText: React.FC<KineticTextProps> = ({
  background,
  kicker,
  lead,
  emphasis,
  tail,
  layout = "center",
}) => {
  kicker = cleanText(kicker);
  lead = cleanText(lead);
  emphasis = cleanText(emphasis);
  tail = cleanText(tail);
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();

  const exit = interpolate(
    frame,
    [Math.max(0, durationInFrames - 12), Math.max(1, durationInFrames - 2)],
    [1, 0],
    clamp,
  );
  const driftY = interpolate(frame, [0, durationInFrames], [8, -8], clamp);

  const kickerOp = interpolate(frame, [2, 14], [0, 1], clamp);
  const leadY = interpolate(frame, [4, 22], [38, 0], { ...clamp, easing: out });
  const leadOp = interpolate(frame, [4, 16], [0, 1], clamp);

  const ruleScale = interpolate(frame, [10, 32], [0, 1], { ...clamp, easing: out });

  const empY = interpolate(frame, [12, 34], [52, 0], { ...clamp, easing: out });
  const empOp = interpolate(frame, [12, 26], [0, 1], clamp);

  const tailY = interpolate(frame, [24, 46], [32, 0], { ...clamp, easing: out });
  const tailOp = interpolate(frame, [24, 40], [0, 1], clamp);

  if (layout === "callout") {
    const empSize = Math.max(52, Math.min(82, 1100 / Math.max(10, (emphasis || "").length)));
    return (
      <Stage background={background}>
        <div
          style={{
            position: "absolute",
            left: 108,
            bottom: 120,
            maxWidth: 960,
            borderLeft: `4px solid ${GOLD}`,
            paddingLeft: 26,
            paddingTop: 4,
            paddingBottom: 4,
            fontFamily: FONT,
            textShadow,
            opacity: exit,
            transformOrigin: "left center",
            translate: `0px ${driftY * 0.5}px`,
          }}
        >
          {kicker ? (
            <div
              style={{
                fontWeight: 700,
                fontSize: 22,
                letterSpacing: 3.5,
                color: GOLD,
                textTransform: "uppercase",
                marginBottom: 8,
                opacity: kickerOp,
              }}
            >
              {kicker}
            </div>
          ) : null}

          <div style={{ overflow: "hidden", paddingBottom: 4 }}>
            <div
              style={{
                fontFamily: SERIF,
                fontStyle: "italic",
                fontWeight: 800,
                fontSize: empSize,
                lineHeight: 1.02,
                color: CREAM,
                opacity: empOp,
                translate: `0px ${empY * 0.6}px`,
              }}
            >
              {emphasis}
            </div>
          </div>

          {lead || tail ? (
            <div style={{ overflow: "hidden", marginTop: 8 }}>
              <div
                style={{
                  fontWeight: 500,
                  fontSize: 30,
                  lineHeight: 1.25,
                  color: TEXT,
                  opacity: tailOp,
                  translate: `0px ${tailY * 0.6}px`,
                }}
              >
                {[lead, tail].filter(Boolean).join(" · ")}
              </div>
            </div>
          ) : null}
        </div>
      </Stage>
    );
  }

  if (layout === "note") {
    const empSize = Math.max(48, Math.min(76, 1300 / Math.max(12, (emphasis || "").length)));
    return (
      <Stage background={background}>
        <div
          style={{
            position: "absolute",
            left: 160,
            right: 160,
            bottom: 108,
            textAlign: "center",
            fontFamily: FONT,
            textShadow,
            opacity: exit,
            translate: `0px ${driftY * 0.5}px`,
          }}
        >
          {kicker ? (
            <div
              style={{
                fontWeight: 700,
                fontSize: 22,
                letterSpacing: 3.5,
                color: GOLD,
                textTransform: "uppercase",
                marginBottom: 10,
                opacity: kickerOp,
              }}
            >
              {kicker}
            </div>
          ) : null}

          {lead ? (
            <div style={{ overflow: "hidden", marginBottom: 6 }}>
              <div
                style={{
                  fontWeight: 500,
                  fontSize: 34,
                  lineHeight: 1.22,
                  color: CREAM,
                  opacity: leadOp,
                  translate: `0px ${leadY * 0.6}px`,
                }}
              >
                {lead}
              </div>
            </div>
          ) : null}

          <div style={{ overflow: "hidden", paddingBottom: 6 }}>
            <div
              style={{
                fontFamily: SERIF,
                fontStyle: "italic",
                fontWeight: 800,
                fontSize: empSize,
                lineHeight: 1.06,
                color: GOLD,
                opacity: empOp,
                translate: `0px ${empY * 0.6}px`,
              }}
            >
              {emphasis}
            </div>
          </div>

          {tail ? (
            <div style={{ overflow: "hidden", marginTop: 6 }}>
              <div
                style={{
                  fontWeight: 400,
                  fontSize: 28,
                  lineHeight: 1.25,
                  color: TEXT,
                  opacity: tailOp,
                  translate: `0px ${tailY * 0.6}px`,
                }}
              >
                {tail}
              </div>
            </div>
          ) : null}
        </div>
      </Stage>
    );
  }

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
              fontWeight: 600,
              fontSize: 30,
              letterSpacing: 5,
              color: GOLD,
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
                fontSize: 52,
                lineHeight: 1.2,
                color: CREAM,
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
            width: 360,
            height: 3,
            background: GOLD,
            margin: "20px 0 22px",
            transformOrigin: "center center",
            scale: `${ruleScale} 1`,
          }}
        />

        <div style={{ overflow: "hidden", paddingBottom: 8 }}>
          <div
            style={{
              fontFamily: SERIF,
              fontStyle: "italic",
              fontWeight: 800,
              fontSize: empSize,
              lineHeight: 1.05,
              color: GOLD,
              opacity: empOp,
              translate: `0px ${empY}px`,
            }}
          >
            {emphasis}
          </div>
        </div>

        {tail ? (
          <div style={{ overflow: "hidden", marginTop: 16 }}>
            <div
              style={{
                fontWeight: 400,
                fontSize: 40,
                lineHeight: 1.25,
                color: TEXT,
                opacity: tailOp,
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
