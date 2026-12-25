import React from "react";
import { CalculateMetadataFunction, Composition } from "remotion";
import { BarChart } from "./BarChart";
import { BigNumber } from "./BigNumber";
import { Custom } from "./custom/Custom";
import { Globe3D } from "./Globe3D";
import { HyperScene } from "./HyperScene";
import { KineticText } from "./KineticText";
import { MapRange } from "./MapRange";
import { Route3D } from "./Route3D";
import { Short } from "./Short";
import { SizeCompare } from "./SizeCompare";
import { Stat3D } from "./Stat3D";
import { Still } from "./Still";
import { Strata3D } from "./Strata3D";
import { Timeline } from "./Timeline";

const FPS = 30;
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const meta: CalculateMetadataFunction<any> = ({ props }) => ({
  durationInFrames: Math.round(Math.min(20, Math.max(3, Number(props.seconds) || 6)) * FPS),
  // Only the AI-written clip sends a size: tall, post and square infographics.
  width: Number(props.width) || 1920,
  height: Number(props.height) || 1080,
  // With a background it is an ordinary H.264 video; without one it is a see-through overlay.
  ...(props.background
    ? { defaultCodec: "h264" as const }
    : { defaultCodec: "prores" as const, defaultVideoImageFormat: "png" as const, defaultPixelFormat: "yuva444p10le" as const, defaultProResProfile: "4444" as const }),
});
// Full-frame video (moving stills, Shorts) is H.264 and may run up to a minute.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const film: CalculateMetadataFunction<any> = ({ props }) => ({
  durationInFrames: Math.round(Math.min(60, Math.max(3, Number(props.seconds) || 8)) * FPS),
  defaultCodec: "h264",
});
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const C = (id: string, component: React.FC<any>) => (
  <Composition id={id} component={component} durationInFrames={180} fps={FPS} width={1920} height={1080} defaultProps={{ seconds: 6 }} calculateMetadata={meta} />
);
export const Root: React.FC = () => (
  <>
    {C("BigNumber", BigNumber)}
    {C("SizeCompare", SizeCompare)}
    {C("MapRange", MapRange)}
    {C("Globe3D", Globe3D)}
    {C("Route3D", Route3D)}
    {C("Strata3D", Strata3D)}
    {C("Stat3D", Stat3D)}
    {C("Timeline", Timeline)}
    {C("BarChart", BarChart)}
    {C("KineticText", KineticText)}
    <Composition id="HyperScene" component={HyperScene} durationInFrames={180} fps={FPS} width={1920} height={1080} defaultProps={{ seconds: 6, emphasis: "DOCUMENTARY SCENE" }} calculateMetadata={film} />
    {C("Custom", Custom)}
    <Composition id="Still" component={Still} durationInFrames={240} fps={FPS} width={1920} height={1080} defaultProps={{ seconds: 8, src: "", move: "in" as const }} calculateMetadata={film} />
    <Composition id="Short" component={Short} durationInFrames={900} fps={FPS} width={1080} height={1920} defaultProps={{ seconds: 30, src: "", words: [] }} calculateMetadata={film} />
  </>
);
