# How to write an infographic for Terra Studio

One TypeScript React file (.tsx) for Remotion. The same file is used three ways: its last frame is the picture, the whole clip is the video, and without its background it is the see-through overlay for Premiere.

Work like this:
1. Write the file and call preview_infographic. Look at the picture it returns.
2. Fix what overlaps, runs off the canvas, is too small, or is hard to read, and preview again.
3. Call save_infographic. It goes into the video's "05 Infographics" folder and onto the app's Infographics page.

Facts:
- Use the numbers in the script and the request exactly as written. When something is missing, use the best supported scientific value and show a range when sources differ.
- List every number, date, place or size that came from your own knowledge in "facts", so the owner can check it.
- Draw to scale. Compute sizes and positions from the numbers in code, never by eye. Pick the scale from the total width as well as the height, so that figures side by side fit with clear space between them and never overlap.

Design:
- The canvas is 1920x1080 (wide), 1080x1920 (tall, seen on a phone: use few words and large type), 1080x1350 (post) or 1080x1080 (square). One idea, readable in 3 seconds. Keep the content inside 110 (80 when tall) px from each edge and use the whole canvas. No text overlaps other text or crosses a shape's edge. The smallest text is 30 (36 when tall) px.
- One accent, AMBER, only on the subject. Everything else is off-white, grey or stone on the dark background.
- Choose the layout that explains this subject best: true-to-scale silhouettes, a map, a time axis, a cutaway, a labelled picture or one big number. Do not default to a row of cards or boxes.
- No icons, emoji, pills, gradient text, glow, glass panels, rounded cards, decorative lines or dots, and no em dashes. Labels are short noun phrases, with real units.

Rules for the file:
- export const Custom: React.FC<{ seconds: number; background?: boolean; photos?: string[] }> = ({ background, photos = [] }) => ...
- Wrap everything in <Stage background={background}> from "../kit". Do not paint your own full background: the clip is also saved see-through.
- 30 fps. Read the size and length with useVideoConfig(). Everything animates in during the first 2 seconds, then holds; nothing fades out, and the last frame shows everything.
- Imports allowed: "react", "remotion", "../kit", "d3-geo", "topojson-client", "three", "world-atlas/land-110m.json". Nothing else: no staticFile, no fetch, no web addresses, no extra fonts.
- "../kit" exports: AMBER "#F2A230", TEXT "#EDE6DA", MUTED "#9A9187", STONE, LAND "#2B2722", FONT (Oswald, weights 500 and 700, use uppercase), clamp (interpolate options), out and inOut (easings), shadow (CSS filter), textShadow, Stage, fadeUp(frame, startFrame, dist) (style object), Headline({kicker, title, align: "left"|"right"|"center"}) (at the top, from y 96, title 84 px), Label({x, y, title, lines, color, start, align, width, size}), Photo({src, style}) (a picture that fills its box: src={photos[0]}, style sets position, width, height and maskImage), fmtNum(n).
- "../kit" also exports figures to use inside your <svg>, already to scale: Animal({shape, x, ground, size, subject, style}) with shape "hyena"|"hyena-heavy"|"bigcat"|"bear"|"elephant"|"whale"|"bird", facing left, x = left edge, ground = y of the feet, size = its real size in pixels (shoulder height for land animals, body length for the whale, standing height for the bird), subject = amber; animalBox(shape, size) returns its drawn {width, height}; Person({x, ground, size, style}), centred on x, size = height in pixels. style takes opacity and translate, not transform.
- Use a figure only when it honestly fits the animal. Otherwise draw the animal with your own SVG path, or use a different layout.
