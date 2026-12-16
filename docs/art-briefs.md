# Clawdy animation briefs (for Claude Design)

Paste the common rules plus one brief at a time into Claude Design and attach
`_local/preview/reference-poses.png` (10 reference poses from the app, shown ×6; local file,
not in the repo). The reference poses are, left to right: stand, squash, jump with the laptop,
laptop falling, laptop on the floor, turning to the back, typing ×3 (the loop), turning back. Bring the result back as described in
"Delivery"; it is converted, shown as a GIF and only then put into the app (see CLAUDE.md).

## Common rules (include these with every brief)

- Pixel art, hard edges, **no anti-aliasing, no gradients, no outlines**.
- Exactly these colours (measured from the Claude desktop app), nothing else:
  - body `#D87850`
  - body in shade (the side turned away) `#B06040`
  - eyes `#080808`
  - laptop `#8C8C8C`: one solid grey, a thin lid line leaning back plus a base line, no other shades
  - background: transparent
- Every pixel is exactly one of these colours: no in-between edge pixels, no grey on the body.
- Size and proportions exactly as in the reference (it is the real in-app size, 1 px = 1 cell):
  body about 23 × 17 px, arms about 6 px wide on both sides, eyes as small black holes in the
  upper part of the body, four thin legs about 2 px wide and 6 px tall with gaps between them.
- Canvas per frame: **52 × 38 px**, the pet stands on the bottom row, horizontally centred
  unless the brief says otherwise. Same scale as the reference: do not enlarge the pet.
- Style: the Claude mascot (Clawd) as it animates in the Claude desktop app: small, calm,
  slightly squashy motion, a squash before a jump, poses held for about 80–170 ms.

## Delivery (same for every brief)

1. A PNG sprite sheet: all frames in one row, each 52 × 38, transparent background, scaled ×1
   (no upscaling).
2. A list of frame durations in milliseconds, in order, plus which frames loop.
3. An animated preview of the result (GIF or the canvas preview) to check the motion.

---

## Brief 1: walking with turns

The pet walks along a 1-row "floor" from right to left and back.
- 3/4 side view facing the direction of travel (like the typing poses 7–9 in the reference, but
  no laptop, and mirrored when it walks to the right). The shaded side is the side turned away from the viewer.
- Walk cycle: 4 frames, legs move in alternating pairs, the body bobs 1 cell on the passing
  frames. About 100 ms per frame.
- Turn: when it reaches the edge it stops, turns to the front (front pose from the reference),
  then turns to face the other way (2–3 frames, ~90 ms each) and walks on.
- Deliver: walk-left cycle, walk-right cycle, turn left→right, turn right→left.

## Brief 2: waving (waiting for you)

Front view (reference pose 1, "stand"). The pet raises one arm (the right one, viewer's right) above its
head and waves it 2–3 times, with a tiny squash on the first raise; the other arm stays down.
Eyes stay open; optionally a quick blink at the end. About 6–10 frames, 80–120 ms each,
ends in the standing pose so it can loop with idle.

## Brief 3: sleeping

The pet lies down: a squash into a flatter body (legs tucked, 1 row visible), eyes closed as
2-cell horizontal lines, slow breathing (body grows/shrinks by 1 row every ~1 s), and small
"z" letters (2–3 cells, colour `#E6E6E6` allowed for the letters only) rising and fading above
it. Deliver: lie-down transition (3–5 frames), sleeping loop (4–6 frames), wake-up transition.

## Brief 4: idle

Front view standing pose with occasional life: a blink (eyes closed for ~120 ms), and every few
seconds a small look to the left or right (eyes shift 1 cell). 6–8 frames total, mostly long
holds (1–3 s), loops seamlessly.
