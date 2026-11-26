# HUD anchor: the race HUD in its own proportions, anchored to the edges

## The goal

The race HUD's elements keep their size on any screen shape and anchor to
the screen's edges (left elements to the left edge, centred to the centre,
right to the right edge, top and bottom the same). This is what OpenTricky
(SSX Tricky PC, GPL-3.0) ships as "Race HUD: Proportional, size N%" — the
user asked for exactly this for SSX 3 ("die einzelnen HUD elemente korrekt
positionieren").

## What does NOT work (tried 2026-11-25/26)

- Patching positions inside `HUD_AlignX` (0x21e750, the HUD's generic X
  alignment, `crates/ssx3-game/src/game/misc.rs`): works for the elements
  that align through it (place, speed, score — verified live), but the
  trick progress meter and the UBER pole position themselves elsewhere
  (the pole looks like a screen-space 3D object; the meters are drawn by
  the OV-state UI records). A global map over that one function can never
  move every element.
- A presenter-side crop: the HUD is baked into the wide frame; races must
  not crop (the crop is the menus' tool, `SSX3_ASPECT=cover`).

## The OpenTricky recipe (GPL-3.0, proven, shipped)

Reference source: `docs/reference/opentricky-hud_anchor.c` (their
`port/src/hud_anchor.c`, 0.1.x). Their architecture, mapped to concepts:

1. **The HUD does not draw — it appends records.** Each race HUD draw
   method appends records (object pointer + state block, 0x18 bytes) to a
   per-view record list of the graphics context. The lists are drawn later
   by `RenderFrame` from the frame's 2D vertex buffers. **The record's
   object is the stable key** (records move, the object stays).
2. **Mark around the HUD calls.** Hook the race HUD's methods (Tricky:
   `0xC9BB0`/`0xC9D70`, the HUD object's two methods) and the per-view
   draw functions (`0xC6730` HUD_DrawRaceOverlay, `0xC44E0`
   HUD_DrawWorldSpaceMarkers). Around each hooked call, read the per-view
   list's end pointer before and after: everything appended in between is
   race HUD, and takes that call's player view rectangle (the draw
   function's arguments). A per-frame generation number invalidates marks
   when a list's fill restarts (the arena reuses addresses).
3. **Elements at draw time.** The vertices are only final when RenderFrame
   draws the list, so the first record drawn of a list per frame works the
   whole list out: read each marked record's quads from the 2D vertex
   buffer (32-byte vertices, x/y in the 640x480 view space), take the
   bounding box, and **join nearby records into elements** — union-find
   with rules: text glyphs + their shadows on one line (a glyph's gap,
   ≤16 px); stacked pieces (a bar and its end caps, the gauge's pieces)
   16–24 px apart; the gauge is one element by construction (its records
   are marked as a range by hooking the gauge block's begin/end).
   Full-width records (fades, wipes, letterbox) are left stretched.
4. **Anchors.** Per element, by the third its centre falls in: left edge →
   anchor left, right third → anchor right, middle third → the centre,
   with a small plateau around the centre and linear ramps between the
   thirds (moving elements, e.g. a flying score, never jump between
   anchors). Quantized to 1/16 pixel.
5. **Tags into the draw stream.** Each marked record gets a tag (magic +
   the anchor x, and a second tag for the anchor y) written ahead of the
   image into the push buffer; the graphics translator reads it per record
   and applies the transform at vertex time.
6. **The transform.** `kx = (4/3) / shape · ky`, `ky = size/100`:
   the HUD is scaled by `ky` (its size setting) and `kx` undoes the
   widescreen stretch, so the HUD keeps its proportions; at the anchor the
   element stays put — left-anchored elements touch the left edge,
   right-anchored the right one, centred stay centred, on every shape up
   to 32:9.
7. **Related, separate pieces they also do** (all presenter-side):
   - "Race 2D" (finish banner, pause, end screens): 4:3 proportions,
     full size, centred — i.e. pillarboxed, NOT anchored (the game's own
     look, whole).
   - "Panels edge to edge": the pause/results/tutorial panels' dark
     backing and gold bars reach the screen's edges (their end pieces are
     world quads from x=-20..660 mapped to screen 10..632 — the vertices
     at the panel's screen edges are moved to the screen's edges, the
     texture clamps, the curve keeps its shape), their content at 4:3
     proportions centred. **This is the elegant version of our pause
     treatment.**
   - Menus: the whole image in a centred 4:3 (or 16:9) frame — our
     `SSX3_ASPECT=cover` fill already covers the SSX3 version of this.
   - "HD HUD" is an art replacement (HUD atlases + font), orthogonal.

## Mapping to our engine (to do)

Our engine has the same family architecture (EA's SSX engine: Tricky Xbox
2001 → SSX3 PS2 2003) and the same mechanics: recomp function overrides
(our `OVERRIDES`) = their `recomp_lookup` hooks; the native draw-layer
renderer = their translator. First finds (2026-11-26):

- **The record lists exist on PS2 too: the DeferMan.** The native
  renderer's frame stage (`crates/ssx3-render/src/frame.rs`) reads "the
  DeferMan buckets (decoded [`frame::RenderState`], textures,
  MatrixRecord) with their payloads" — that is the PS2 equivalent of
  Tricky's per-view record lists. `RenderState` = the state block, the
  payload = the quads. The renderer already sees every record with its
  state — the marking may only be needed to tell WHICH records are the
  race HUD (and which player's view), not to find them at all.
- **The 2D quads**: the HUD's screen-space primitives most likely flow as
  DIRECT GIF streams (`crates/ssx3-render/src/direct.rs`) and/or through
  the frame stage's payloads; the VU1 material programs (mat1–mat6) are
  the 3D side. Confirm where the race HUD's quads surface (a frame dump
  during a race, `tools/` has the frame tooling).

The remaining map to build:

1. **The graphics context and its view/record lists.** Tricky: GfxContext
   0x1BA7A0, views table +0x196018 (6 views, stride 0xC8C0, list at +0x8C0,
   list end at +0x808), the frame's 2D vertex buffer at +0x1580C/0x15820.
   Find the SSX3 equivalents: start at `crates/ssx3-game/src/game/render/
   ps2graphicsman.rs` / `graphicsman.rs` (the "PS2GraphicsMan_*" vtable
   slots; `PS2GraphicsMan_RenderFrame` is listed in capture.rs) and the UI
   record system the HUD feeds (`game/ui/uiscreen.rs`: "hands it the
   record" — records of panels, progress bars, texts, vectors).
2. **The race HUD's methods that append.** Tricky: two methods of the HUD
   object (vtable 0x19BE20). SSX3: start from `game/fe/ovstatehud.rs`
   (the OV-state HUD — the draw path behind `HUD_AlignX`) and find the
   object whose methods loop over the players' views calling the per-view
   draw functions (rank/pace/meters/gauge). The gauge equivalent: our
   trick progress meter and the UBER pole are drawn by blocks like
   Tricky's 0xC44E0 gauge block — their begin/end addresses mark their
   range exactly (see the reference's `hud_anchor_gauge`).
3. **Where the vertices are final.** Our renderer processes the frames in
   `ssx3-render` (direct/frame/gif) into vertices for the draw pipeline
   (`ssx3-gfx/src/draw.rs`, `draw.wgsl`). The transform applies per
   primitive at draw time — a per-primitive uniform (anchor + scale) or a
   tag carried through the vertex stream, exactly like their
   `pass_tags.c` + `pgraph_d3d11_set_hud_scale`.
4. **The frame/pause gate.** Their `race_state()` reads the game's race
   state machine (PreRace/StartRace/Countdown/Race/EndRace) — our
   equivalent is the same chain the menu fill already uses (race world at
   `gp - 0x848` → game module +0x84 → AI race manager +0xc → state);
   `GameState_ShouldSkipGameplayTick` (their pause gate, 0xAB170) — find
   the SSX3 equivalent for "the pause is up".
5. **Player view rectangles.** Their draw functions take (rider, x, y, w,
   h) — the player's view in 640x480. Find the SSX3 equivalents (the HUD's
   per-view draw functions' arguments).

## Implementation order

1. ~~Map the gfx context (views, lists, 2D vertex buffers)~~ The PS2
   equivalent is the **DeferMan**: study `crates/ssx3-render/src/frame.rs`
   (buckets, `RenderState`, payloads) and `direct.rs`; find how the race
   HUD's records surface in the frame stage during a race (frame dump).
2. Identify the race-HUD records among the DeferMan records: by the
   appending draw call (still hook the SSX3 race HUD methods via
   OVERRIDES and mark the DeferMan bucket ranges / record indices — the
   Tricky marking recipe, adapted), and by their player view. Log the
   counts per frame as pure diagnostics first.
3. Element joining + anchors offline in Rust (no transform yet) over the
   records' quads; log the boxes per frame; verify against the screen
   (rank/pace/meter/pole must come out as separate anchored elements).
4. Add the transform in the draw pipeline (kx/ky + anchor tags), with
   `SSX3_HUD_SCALE` (size %) and shape from the presenter; keep the
   existing `SSX3_HUD_EDGE` exponent as the cheap fallback (or fold it
   in).
5. Panels edge to edge as the follow-up (the pause menu's backing), the
   race 2D frame decisions after seeing step 4 live.

## The race progress map (open)

The player status map (the left progress bar with the riders' markers,
HUD=Full) is the one HUD piece the record-level slide does NOT reach:
`cOVStateHUD1P_DrawProgressMeter` (0x20eda0) / `...MP` (0x20fb40) build
their own DeferMan records directly — no HUD element getters (verified:
zero calls to 0x1e91f8/0x1e9220/0x1f1190/0x1f10f8/0x21e750 in the
generated body), no dedicated matrix (the DeferMan matrices are the
generic 3D views), and its layout floats at `gp - 0x54cc..0x54ec` are
progress-mapping parameters (0.01/2.75/5.5/0.67, 10000/5000, ±46.30), not
screen positions. The map's packets only exist once `RenderFrame` emits
them — the draw-time hook sees empty queues (verified: +0 bytes on both
queues).

**Fix (next session):** the renderer-side bucket tagging, the OpenTricky
mechanism applied to just this block:

1. In the hook (`ui.rs::hud_progress_meter_slide`, installed for both
   variants): identify the map's records. **Verified dead ends:** the
   sorted bucket list is EMPTY at hook time (it is built during
   `RenderFrame`; the hook runs in the HUD update) — both set-diff and
   address-threshold over it find nothing. The map appends to existing
   buckets via continuation chains. The remaining route: the DeferMan's
   record arena (the 0x18-byte records the game appends, before sorting)
   — find its base/cursor in the DeferMan struct and mark the records
   created during the call, then carry that through to the buckets at
   sort time (or transform the record's vertex objects directly).
2. Publish the bucket pointers per frame through a small static in
   `ssx3-core` (the game hook writes, `ssx3-render` reads).
3. In the frame stage (`ssx3-render/src/frame.rs`): carry each draw's
   bucket pointer in the `Draw`, match the set → mark its vertices.
4. Transform at draw preparation (`frame/native.rs`): shift the map
   quads' X by the slide. The map's quads are GS 12.4 screen coords in a
   512-wide frame buffer (scissor 0 0 512 512): X = (fb_x + 2048)·16.
   The slide D 640-space pixels ≈ D·0.8 fb px ≈ D·0.8·16 GS units —
   verify with a large test value first.
5. The same treatment then also reaches any other non-element HUD piece.

An interim marker: the hook is installed for both variants and calls the
generated body (no behaviour change yet).

All of this is engine work on branch `s2x3/hud-anchor` in this checkout,
with a note in the s2x3 repo's `docs/upstream/` once it works; no game
data involved.
