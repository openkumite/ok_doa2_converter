# DOA2 Hardcore stage format (`dat/stage/stageNN/`)

Applies to SLPS_250.26. Stages are numbered 00..45 (46 directories; there is no stage46). Each one holds:

| file | content |
|---|---|
| `stageNN.psp` | geometry: VU1/VIF packets (same container as the character `.psp`) |
| `stageNN.tgs` | textures: GS upload packets (see `doa2conv/src/tex.rs`) |
| `stageNNm.tgs` | an alternate texture set with the same layout and texture order (only part of the pixel data differs). 22 stages have a one-texture stub of 17728 bytes, among them stage 07, whose main set also has a single texture. Stages 40, 41, 42, 44 and 45 have a 4-byte stub. **Guess:** a low-memory or alternate-mode variant. |
| `sNN_dat.bin` | collision: a floor height/attribute grid plus the wall polygon (2D). It contains **no** placement matrices, lights, fog or camera data. |

Every byte-level statement below was checked with scripts over all 46 stages unless it is marked **guess**.
The reference decoder is `docs/formats/stage_ref.py` (pure Python):

```
python3 -I docs/formats/stage_ref.py NN <out_dir>
```

It writes `stageNN.obj` and `stageNN.mtl` (world-space chunks) and `stageNN_local.obj` (unplaced
object-space chunks), then prints statistics.

All values are little-endian. `qw` means a 16-byte quadword.

---

## 1. `.psp` container

### 1.1 File header (0x18 bytes)

| off | type | meaning |
|---|---|---|
| 0x00 | u32 | 0x18 (header size / magic) |
| 0x04 | u32 | `meshTableOff`: offset of `u32 chunkOff[nChunk]` |
| 0x08 | u32 | `texTableOff`: offset of `TexEntry[nTex]` (12 bytes each) |
| 0x0c | u32 | `nChunk` (1..249 on stages) |
| 0x10 | u32 | `nTex`. It always equals the number of image chunks in `stageNN.tgs` (verified on 46/46 stages). |
| 0x14 | u32 | **number of texture-table entries whose `flags & 0xff != 1`**, i.e. the size of the first group of the texture order in section 3 (equal on 44/46 stages; stage 06 has 0 vs 5 and stage 14 has 0 vs 1, and stage 06 is exactly the identity-order exception). The loader copies it to descriptor+0x14 (7.2). A search for absolute references to that field (0x55CB84 + 28*slot) found no reader. It is not a chunk count or a draw boundary. |

`chunkOff[k]` is the **file offset of chunk record k**. Chunk k ends at `chunkOff[k+1]`, and the last chunk ends at
`meshTableOff`. The character doc says "chunk data at offs+0x18, header at start-0xc". That describes the same bytes
with a different origin: chunk-relative offset R+x equals that doc's `w[(x-0xc)/4]`. Its "w[14] texture index" is
actually R+0x44, the *mode* field described below, not the texture.

### 1.2 Chunk record (at R = chunkOff[k])

| off | type | meaning |
|---|---|---|
| R+0x00 | u32[4] | always `{0, 1, 0, 0}` (6847/6847 chunks) |
| R+0x10 | f32[4] | bounding sphere of the whole chunk: cx, cy, cz, r |
| R+0x20 | Sub[] | one or more **sub-batches** (one per material), back to back |

The sub-batch list ends at the chunk end, or at a zero quadword (padding; 6835 chunks end with 16 zero bytes).
Seven chunks in the game have no sub-batch: their only content is `00000013 00000017` (FLUSHA, MSCNT).

### 1.3 Sub-batch (at S; the first one is at R+0x20)

| off | type | meaning |
|---|---|---|
| S+0x00 | u32 gs0 | top byte 0x80 or 0x82; other bits 0. Unknown render state. |
| S+0x04 | u32 gs1 | 0x83000000 or 0x83400000. Unknown. |
| S+0x08 | u32 gs2 | **bits 0-2 = log2(texH)-3, bits 3-5 = log2(texW)-3** (authoring size of the bound texture; verified 21119/21158 subs). The higher bits are unknown (other GS state). |
| S+0x0c | u32 gs3 | render flags. Top byte 0x10/0x90 means alpha blending (all such subs have PRIM.ABE=1). 0x04 means untextured. Other bits are unknown (**partly guess**). |
| S+0x10 | f32[4] | bounding sphere of this sub |
| S+0x20 | u32 tex | **texture index = index into the list of image chunks of `stageNN.tgs`** (see section 3). 0xffffffff means untextured; this holds for all 429 such subs, which also have PRIM.TME=0. |
| S+0x24 | u32 mode | vertex/lighting mode: 0, 2, 4 or 6. **2 means pre-lit vertex colours; 0, 4 and 6 mean normals** (verified per vertex, see 1.6). |
| S+0x28 | u32 | usually 0x400 (also 0x100..0xf00, 0x1000400). Unknown, possibly an LOD or alpha reference. |
| S+0x2c | u32 qwc | quadword count counted from S+0x20. **The next sub-batch starts at S + 0x20 + 16*qwc.** |
| S+0x30 | ... | VIF stream that runs to S+0x20+16*qwc (clamp it to the chunk end; two subs in the game overrun it) |

The VIF stream starts with a quadword `{n, x, 0, 0}`. It is executed as VIF NOPs, but n is the quadword count of the
packet that follows: these are DMA-tag-like words. Every packet looks like this:

```
00000000 00000000 00000000 6cNN80AA   NOP NOP NOP  UNPACK V4-32, num=NN, addr=AA, FLG=1 (TOPS-relative)
  ... NN quadwords ...
  (more UNPACKs to increasing addresses, each preceded by NOPs)
00000000 00000000 13000000 17000000   NOP NOP FLUSHA MSCNT     <- the VU1 program consumes the buffer
{n, x, 0, 0}                           tag word of the next packet (or the next sub / end of chunk)
```

**VIF command survey over all 46 stages (verified):**
- `0x00` NOP: 569734, of which 34748 carry a non-zero immediate (the tag words)
- `0x13` FLUSHA: 28902
- `0x17` MSCNT: 28916
- `0x6c` UNPACK V4-32 with FLG=1 and USN=0: 132068

No other VIF code occurs: no V3-32, V4-16, V2-16, STCYCL, STMOD, MSCAL or DIRECT.

### 1.4 VU1 buffer (assemble by UNPACK address; consume at MSCNT, MSCAL or MSCALF)

| qw | content |
|---|---|
| 0 | `{u32 nStrip, u32 nQw, f32 a, f32 b}`. nStrip is the number of GIF strip tags (verified). nQw is the total buffer size and equals the sum of all UNPACK sizes (verified). (a, b) is (0.5, 0.5) or (0, 1) or other values; unknown. |
| 1 | GIF tag template: NLOOP=11, EOP=1, PRE=1, PRIM = strip PRIM \| 1 (TRIFAN), NREG=3, REGS=0x412. **Guess:** the output tag of the VU clipper (an 11-vertex fan). |
| 2 | f32 RGBA material colour on a 0..128 scale (e.g. 128,128,128,128). **Guess:** diffuse/modulate. |
| 3 | f32 RGB (0..255) plus a u32 that is 4 for mode 2/4/6 and 6, 8, 10 or 12 for mode 0. **Guess:** ambient/emissive colour and a light count. |
| 4.. | strips: one GIF tag, then NLOOP vertices of 3 qw each. Repeat nStrip times. |

Each UNPACK carries exactly one strip (132068 UNPACKs = 132068 strips). The first UNPACK of a buffer also carries qw0..qw3.

Strip GIF tag (verified on all strips): NLOOP = vertex count, EOP=1, PRE=1, FLG=0 (PACKED), NREG=3,
REGS=0x412 (ST, RGBAQ, XYZ2). The high dword of REGS holds a small value (e.g. 0x00290001) that the GS ignores.
PRIM is always type 4 (triangle strip) with IIP=1. The flags seen are:
`0x00c, 0x01c (TME), 0x02c (FGE), 0x03c (TME+FGE, 108k strips), 0x05c, 0x06c, 0x07c (+ABE), 0x09c, 0x0bc, 0x0dc, 0x0fc (+AA1)`.
Fog is enabled on most geometry, but the fog colour and range are not in the file.

### 1.5 Vertex (3 qw)

| qw | mode 0/4/6 (lit) | mode 2 (pre-lit) |
|---|---|---|
| +0 | f32 x, y, z, 1.0 | f32 x, y, z, 1.0 |
| +1 | f32 normal x, y, z (unit length), 1.0 | f32 R, G, B (0..255, 128 = 1.0 modulate), A (0..128) |
| +2 | f32 u, v, 1.0, 0.0 | f32 u, v, 1.0, 0.0 |

In 843862 vertices, pos.w = 1.0 and uv.zw = (1, 0) every time. Bit 0 of pos.x and of v is usually set. It is just
mantissa noise, not an ADC/no-kick flag. Strips are continuous zig-zags that are joined with **degenerate
triangles** only: drop triangles with two identical positions and alternate the winding as usual.
In OBJ, use `v_obj = 1 - v` (t=0 is the top row of the PNG). UVs are often outside [0,1] (tiling).
Across stages, 94-100% of them fall in [-8, 8].

Only one vertex layout exists. The prompt's "variants" do not occur: there is only V4-32, only REGS 0x412, and the
only difference is normal vs colour in qw+1, selected by `mode`.

### 1.6 Texture table (at texTableOff, 12 bytes each)

`{u16 w, u16 h, u32 flags, u32 addr}`
- `w`, `h`: authoring size. The tgs copy may be the same size or a power-of-two down-scale (seen on stages 02, 09, 20, 25, 29, 31, 33, 36-39).
- `addr` = 0x0d600000 + the sum of `2*w*h` over the previous entries in *table order*. It is a running allocation, not a GS address.
- `flags`: low byte 0, 1 or 2; next byte 1, 2, 3, 4 or 0xd. 0xd0x appears only on non-square sizes. The meaning is otherwise unknown; see section 3 for its role in ordering.

---

## 2. World-space assembly

- **No per-chunk transforms exist in the files.** Chunk vertices are already in world space for everything that
  forms the arena: floors, walls, cliffs, lower tiers, sky dome, distant scenery. All these chunks have off-origin
  bounding spheres. Up axis: **+Y** (sky dome top at y=+180 on stage00, lower terrain at y=-29). The main fighting
  floor is at **y = 0** on most stages. The script measures the horizontal area within |x|,|z| < 15: y=0 (±0.25)
  is the dominant height on 00, 01, 02, 03, 04, 06, 13, 14, 15, 16, 18, 22, 25, 26, 28, 32, 34, 35, 37, 39, 40 and 43.
  Multi-tier stages show a second level: 05 at -3, 12 at -12.5, 24 at -6/+12, 41 at -2, 42 at -2.25, and 10, 11, 19, 30, 33 have high upper floors.
- **Object-space chunks** have a bounding-sphere centre with x = z = 0 exactly (y may be non-zero). They are
  billboards and sprites (1x1 or small quads in the XY plane, z=0), animated-texture frames (e.g. stage00 chunks
  0-29: 30 copies of a 1x1 plane, each with the next texture: a flip-book), effect quads, and small props such as
  the 52 rock/debris pieces in stage00 chunks 72-123 (r ≤ 7). Nothing in `.psp`, `.tgs` or `sNN_dat.bin` positions
  them, so **the game code places and animates them** (**guess**; there are no candidate matrices in any of the three
  files). `stage_ref.py` classifies a chunk as local when `|cx|,|cz| < 1e-3 and r < 10`. This is a heuristic:
  big origin-centred world pieces (stage12 chunk 46, r=13; the stage21 sky, r=18854) are correctly kept as world,
  but a small world piece that is exactly centred would be misfiled. `--all-chunks` disables the heuristic.
- Several stages contain overlapping duplicate floor pieces. In stage00, chunks 124-131 and 150-159 cover the same floor.
  **Guess:** LOD, reflection, or before/after-event variants. Stages that share a set (01/15/34 and 16/26/35 have
  identical `sNN_dat.bin`) are time-of-day or costume variants of one arena.
- Stages 07, 14, 22, 23, 28 and 45 are tiny or small scenes (stage14 spans ±3 units and stage45 ±5). They are not
  arenas: **guess** menu, ending or demo backdrops. Stages 14, 23 and 32 also use non-collision `dat` formats (section 4.4).

## 3. Texture mapping (cracked; verified)

1. The tgs chunk word at +0 (`misc`, u32) classifies the chunk: **`misc & 3 == 0` is an image upload, 1 is a
   continuation of a multi-part upload (its +8 is not a TEX0), and 2 is a CLUT upload** (+8 = 0). The number of
   `misc&3==0` chunks equals `nTex` on 46/46 stages.
2. **The sub-batch `tex` field (S+0x20) is the ordinal of the image chunk in tgs file order.**
   Evidence: on stage00 the floor (tex 132) samples the 256x256 snow image, the walls sample rock images, and
   chunks 0-29 sample the 30 frames of an animated water/fire flip-book. The size bits in `gs2` match the
   texture's psp-table size in 21119/21158 subs. All 39 mismatches are on stage 06 (see the next point).
3. The psp texture table describes the same textures in a **different order**. Tgs image j corresponds to psp entry
   `order[j]`, where `order = [i for i with flags&0xff != 1] + [i for i with flags&0xff == 1]` (table order inside each
   group). Sizes are compatible on all stages. Exception: stage 06 uses the identity order, and there 3 textures are
   bound with a 128x128 `gs2` size while the image is 256x256.
4. doa2conv PNG names: `out/images/stage/stageNN/stageNN/stageNN_KKK.png`, where KKK is the rank among chunks that
   `tex::Chunk::texture()` accepts. On these stages that heuristic also accepts some continuation chunks
   (e.g. stage01 has 123 PNGs for 109 textures), so **PNG index ≠ texture ordinal** in general.
   `stage_ref.py` replicates `texture()` to find the right PNG. 46/46 stages resolve with matching PNG sizes and no missing files.
   **Recommendation for Rust:** select texture chunks with `misc & 3 == 0` and name the PNGs by that ordinal.

The same probably holds for characters (kas00 chunk 0 has tex=0x10 at R+0x40 and mode=0 at R+0x44), so
`psp.rs` should take the texture from S+0x20 of each sub-batch. Also, `psp.rs` only decodes UNPACKs whose qw0.y
equals the UNPACK size. That holds only for single-strip buffers, so multi-strip buffers are skipped. Both issues
are **unverified on characters**.

## 4. `sNN_dat.bin`: collision map

### 4.1 Variants (verified by header inspection)

| stages | layout |
|---|---|
| most (35) | one *area block* (4.2) at offset 0 |
| 05, 19, 40 | container `{u32 0x8, u32 off1}`: area blocks at 0x8 and off1 (two areas) |
| 21 | container `{0x10, off1, off2, off3}`: four area blocks (multi-area stage) |
| 04, 06, 17, 22, 29, 43, 45 | 4-byte stub `c0 27 00 0d`: no collision map |
| 14, 23 | different formats: offset tables plus runs of `{u16 count, u16 idx...}` index lists. **Guess:** visibility or draw-order lists for non-arena scenes. |
| 32 | headerless f32 triplets (11000 of them): a smooth 3D path. **Guess:** a camera or demo fly-through track. |

A container is recognised when `u32[0] ∈ {8, 0x10}` and the data at `u32[0]` starts with 0x10. Block offsets are absolute, and the last block runs to EOF.

### 4.2 Area block (offsets relative to the block start)

| off | type | meaning |
|---|---|---|
| 0x00 | u32 | 0x10 |
| 0x04 | u32 | `ptsOff` |
| 0x08 | u32 | `edgesOff` |
| 0x0c | u32 | block size (end) |
| 0x10 | u16 grid[(ptsOff-0x10)/2] | floor height/attribute grid (4.3) |
| ptsOff | f32[2] pts[(edgesOff-ptsOff)/8] | wall polygon vertices (x, z) |
| edgesOff | Edge[(end-edgesOff)/8] | `{u16 a, u16 b, u16 angle, u8 type, u8 0}` |

- `angle`: u16, where 65536 = 360°. It equals `atan2(-dz, dx)` of the edge (pts[b]-pts[a]) **modulo 180°**: 100% of
  edges on stages 00, 01, 03, 08, 10 and 12. The half-plane choice probably encodes which side is inside (**guess**).
- `type`: 8..23 or 0xfe. The most common is 11 (wall). **Guess:** 0xfe marks an open edge (ring-out or a drop to another tier), and the other values are wall materials or heights.
- Edges reference points by index and form a closed outline, sometimes with an extra edge or two. The outline spans
  about ±13..±35 units (e.g. stage00 x -17..18.7, z -19.5..24.4), which matches the floor geometry.

### 4.3 Grid cell `u16 = (attr << 12) | h12`

- The grid is a row-major `cell[ix][iz]` with an unknown row width W (cells along z); rows step along x.
  **The dimensions and origin are not stored in the file.** They must come from the executable (I searched for
  obvious tables in SLPS_250.26 and found none). W can be recovered by autocorrelation (`guess_width()` in the
  script). Examples: stage00 165x180, stage01 260x279, stage03 266x266, stage08 82x82, stage12 106x106.
- `0x8000` means no data.
- **Cell size 0.25 units.** `y = h12/1024 + c`, where the slope is 1/1024 (fitted 0.000974 on stage00 and 0.0009767 on stage03, against the triangle heights of the floor geometry). Stage00: origin `x = -20.25 + 0.25*ix`, `z = -20.25 + 0.25*iz`, c ≈ -0.43, correlation 0.998, RMS 1 cm. Stage03: origin at the grid centre (cell 132,132 ± 1), c ≈ 0, r=0.9999 (coarse fit). **This is verified only for these two stages.** On stages with flat floors (08, 10, 12) the heights are constant, so the fit is undetermined.
- `attr` nibble values: 0, 4, 5, 6, 8, 0xc, 0xd, 0xe. In stage00, 5 and 6 are two floor zones, 8 is outside the ring
  or unreachable, and 0xd and 0xe lie along the wall edge. Bit 3 means outside or border, and bits 0-2 are the surface type (**guess**).

### 4.4 What is *not* in the stage files

Lights (the VU lights for modes 0/4/6), fog colour and range, camera bounds, object placements and animation, and
danger-zone scripts were not found in `.psp`, `.tgs` or `sNN_dat.bin`. The only lighting-like data is the
per-buffer material qw2/qw3 (1.4) and the pre-lit vertex colours (mode 2). They presumably live in the executable's per-stage code.

---

## 5. Validation (`stage_ref.py`, all 46 stages run without error)

| stage | world chunks / verts / tris | local chunks | dominant floor heights (|x|,|z|<15) | UVs in [-8,8] |
|---|---|---|---|---|
| 00 | 143 / 17348 / 14084 | 105 | y=0 45%, 0.25 15%, -29 14% | 1.000 |
| 01 | 233 / 24346 / 17000 | 9 | y=0 57%, ±0.25 33% | 0.980 |
| 03 | 91 / 11968 / 9680 | 69 | y=0.25 32%, 0.5 17% | 0.998 |
| 05 | 214 / 23661 / 14986 | 35 | y=-3 60%, 0 14% (2-area dat) | 0.950 |
| 08 | 200 / 24485 / 13575 | 16 | y=50.75/51.5 63%, 0 6% (upper deck) | 0.997 |
| 12 | 92 / 22091 / 14719 | 1 | y=-12.5 43%, 0 26% (two tiers) | 0.981 |
| 19 | 219 / 18489 / 10635 | 17 | y=0 39%, 28.75 17% (2-area dat) | 0.995 |
| 21 | 203 / 24513 / 14337 | 8 | y=-0.5..0 22% (4-area dat) | 0.941 |
| 40 | 186 / 28948 / 18555 | 0 | y=0 81%, -1 15% | 0.967 |

Texture check: `gs2` size equals the psp entry `order[tex]` in 21119/21158 subs (the misses are all stage 06),
and every referenced PNG exists with the TEX0 size.

## 6. Verified vs guessed (summary)

**Verified:** the header, chunk record and sub-batch layout and the sub chaining via qwc; the VIF command set; the
buffer layout (qw0 strip count and size, the strip tags); the vertex layouts and the mode-2 colour switch; the
untextured flag (tex=-1 ⇔ no TME); `misc&3` chunk classes in tgs; tex = tgs image ordinal; the psp-table group order
and the `gs2` size bits; world-space geometry with +Y up; the dat container variants and area block layout; the grid
encoding with 0.25 cell size and h12/1024 height on stages 00 and 03; the wall edge angle.

**Guessed or unknown:** header word5; the gs0/gs1 words and the high gs2/gs3 bits; S+0x28; qw0.zw; the meaning of
qw1, qw2 and qw3; the meaning of the psp texture flags; the purpose of `m.tgs`; the grid dimensions and origin for
stages other than 00 and 03; attribute and edge-type semantics; the dat formats of stages 14, 23 and 32; and the
placement of object-space chunks, which is in game code.

---

## 7. Stage object placement and visibility (from code)

Sections 2 and 4.4 said placement is "in game code". This section documents that code. Addresses are SLPS_250.26 virtual
addresses. **[code]** means read from the disassembly. **[emu]** means observed by executing the game's own code
with `docs/formats/ee_emu.py`, a small pure-Python R5900 interpreter (integer, COP1, VU0 macro mode and the MMI
ops used here). **[inferred]** means interpretation only.

The reference implementation is `docs/formats/stage_objects_ref.py`:

```
python3 -I docs/formats/stage_objects_ref.py NN [--out DIR] [--frames N] [--no-alt] [--quiet]
```

It prints one line per chunk (drawn in the normal state or not, why, and every instance transform). It also
writes `stageNN_normal.obj/.mtl`, the assembled normal-state stage (by default into the agentF scratch directory).
The geometry decoding and texture names come from `stage_ref.py`.

### 7.1 There is no data table: every stage has its own code

There is no per-stage placement data. Each stage has two hand-written functions, selected by stage number
from two function-pointer tables **[code]**:

| table | VA | entries | called from | role |
|---|---|---|---|---|
| `init[46]` | 0x5E9D40 | `void f(int slot)` | 0x311F3C (inside the generic stage init 0x311EA0) | once, when the stage becomes active |
| `draw[46]` | 0x5E9C88 | `void f(int slot)` | 0x31128C (main loop 0x311078) and 0x314478 | every frame |

The index is the stage number, `u8 stageOfSlot[slot]` at 0x67B160, with `slot = u8 [0x67B1CE]`. The
code keeps two stage slots (0/1). Index = stage directory number is verified: for all 46 stages every
chunk pointer the code draws resolves to a valid chunk of `stageNN.psp`.

| stage | init | draw | stage | init | draw | stage | init | draw |
|---|---|---|---|---|---|---|---|---|
| 00 | 318478 | 3184C0 | 16 | 33C4F8 | 33C500 | 32 | 35B570 | 35B6D8 |
| 01 | 31C150 | 31C198 | 17 | 33C528 | 33C5C0 | 33 | 35D550 | 35D620 |
| 02 | 31D0C0 | 31D4C0 | 18 | 33CEB8 | 33D3E0 | 34 | 361C38 | 361C40 |
| 03 | 322A50 | 322C40 | 19 | 33EC40 | 33EF38 | 35 | 362390 | 362398 |
| 04 | 324E40 | 3250A8 | 20 | 345408 | 3455B0 | 36 | 3629A0 | 362AA8 |
| 05 | 325F20 | 326848 | 21 | 3484D0 | 3486D0 | 37 | 369418 | 369628 |
| 06 | 32ABE8 | 32ABF0 | 22 | 34BD58 | 34BD70 | 38 | 36DC90 | 36DF58 |
| 07 | 32AC48 | 32AC50 | 23 | 34E668 | 34E750 | 39 | 36F980 | 36FB68 |
| 08 | 32ACA8 | 32AFB0 | 24 | 34EB50 | 34EE48 | 40 | 3709C8 | 370A58 |
| 09 | 32E068 | 32E5D0 | 25 | 351C38 | 351ED0 | 41 | 375018 | 3750E8 |
| 10 | 333FF8 | 334138 | 26 | 3536E0 | 3536E8 | 42 | 3776C0 | 377778 |
| 11 | 335CE0 | 335EB0 | 27 | 3536F0 | 3539C8 | 43 | 37A698 | 37A7D0 |
| 12 | 337C10 | 337E50 | 28 | 3548E8 | 354938 | 44 | 37ADA8 | 37B040 |
| 13 | 338210 | 338420 | 29 | 355570 | 355758 | 45 | 37C1E0 | 37C298 |
| 14 | 33A618 | 33A818 | 30 | 3573E8 | 357610 |  |  |  |
| 15 | 33C248 | 33C2A0 | 31 | 358B90 | 358F78 |  |  |  |

Everything a stage shows is decided inside these functions. They use hard-coded chunk indices,
u8/u32 index lists in `.data`, per-stage state in `.sbss`, timers, the camera position and game-phase flags.

### 7.2 Loading and the chunk pointer table **[code]**

- File numbers: the host file table at 0x50B6D0 (`{u32 0, char *path}` × 1722) lists every stage as
  `707 + 4*NN + {0 psp, 1 tgs, 2 m.tgs, 3 dat}`.
- Stage buffers: `u32 pspAddr` is at `0x5133B8 + 12*slot` (+8 is the tgs).
- Relocation `0x2AC6A0(slot, type=1)` fills a 28-byte descriptor at `0x55CB70 + 28*slot`:
  `+0 = base+hdr[0]`, `+4 = chunk table` (relocated), `+0xC = nChunk`, `+0x14 = hdr[0x14]`. It then writes
  `chunkPtr[k] = base + chunkOff[k]` to **`0x551080 + slot*0x400 + 4*k`**. It also overwrites the first chunk
  quadword with `{0, type(1), slot, 1.0f}`. That explains why the file always has `{0,1,0,0}` there.
  (Characters use 0x550080 + player*0x400 and type 0.)
- `0x2AD528` (run only when flag 0x67B1C4 is set) converts every mode-2 colour to grey. It is the
  `m.tgs`/monochrome variant **[inferred]**.

### 7.3 How a chunk is drawn **[code]**

The current model matrix lives in VU0 `vf24..vf27`: rows X, Y, Z, T, row-vector convention,
`p_world = p_local * M`. The helpers are documented in motion.md: load 0x387808, store 0x387798, identity
0x387768, translate 0x387898, rotX/Y/Z 0x387578/0x3875A0/0x3875C8, scale 0x3874C8, matrix stack
push 0x387640 / pop 0x3876C0 (16 entries, initialised by 0x387618). The chunk draw entry points take
`a0 = chunkPtr[k]`:

| function | extra argument | note |
|---|---|---|
| 0x2AE890 | none | normal draw (bounding-sphere cull 0x2AEF80, then VU1 packets) |
| 0x2AF298 / 0x2AF468 / 0x2AF5F8 | f12 = alpha/fade | skipped when f12 < 0 |
| 0x2AFB58 (0x2AFD10 = same with f12 = 1.0) | f12 | blended variant |
| 0x2AFD20 | none | variant called from inside 0x2AE890 |

`0x2AF980(chunk, a1, a2)` and `0x2AFAB8(chunk, f12..f14)` patch sub-batch words (render flags, colour).
They do not draw.

The arena frame: the main loop loads the base matrix 0x4A18D0 (identity, set at 0x21F5B4) before calling
`draw[stage]`. Almost every stage then does `translate(0, 1, 0)` and draws its world chunks, so the
**`.psp` world coordinates sit at game y = file y + 1**. (Stage00 adds `translate(0, f[0x6808E8], 0)` first. That
offset is 0 after init.) `stage_objects_ref.py` takes the most common translation-only matrix of the frame as
the stage frame W and reports `R = M * W^-1`. World chunks therefore come out as identity, and props come out in
`.psp`/collision coordinates.

### 7.4 What the stage code does (patterns seen) **[code]**

- **Static lists.** For example, stage00 `draw` (0x3184C0): the floor `u8[9]` at 0x602338 = 151..159, then
  `u8[53]` at 0x602300 (walls, lake, sky, distant terrain), then `u8[11]` at 0x602348 with 0x2AFD10 (blended
  ice/water layers 161-166, 179-183). Chunk 150 and 147-149 come from 0x319E18. The alternative floor
  124-131, the 52 ice-debris pieces 72-123 and the billboards 0-67 are not in these lists. Stage02 (0x31D4C0)
  uses `u32` lists: 0x603500[12], 0x603460[40], 0x603580[8], 0x6035A0[8], plus constant chunks 13 and 44-47.
- **Placed / instanced props.** The code builds the matrix explicitly (translate/rotate/scale), often from
  per-stage tables or `.sbss` state set in `init`. Examples: stage05 chunk 145 (wind-turbine rotor) is drawn 5×
  on the turbine towers at y=5.5 with per-turbine rotations. Stages 36 and 37 draw one octagon sector
  chunk 8× with rotY(k·45°). Stage30 repeats corridor segments and places the gargoyle statues.
- **Animated objects.** Matrices change every frame (rotors, birds, boats, water level bob, rotating sky). The
  per-frame time step is f32 [0x67B24C] (1.0 at 60 Hz, 1.2 at 50 Hz). Some stages run long timelines
  (stage09: frame counter [0x680A08], events at 31/540/1079/1300/1619/1919 frames).
- **Moving stage frame.** Stage09 draws its whole world through a matrix stored at 0x6ACC40:
  `push; translate(-p.x, 1-p.y, -p.z); rotY(a)` with p at 0x6AD2C0. Its arena is a moving platform.
- **Camera-dependent visibility.** Stages 08, 10, 11, 19, 24, 31, 33, 36 and 37 select pieces from the camera
  eye/target (f32 at 0x67B310 and 0x67B320, written by 0x21F0D0). Example: stage37 leaves out the octagon
  sectors next to the camera so they do not block the view.
- **Runtime particles/effects.** For example, stage00 `0x318A78` spawns snow puffs at the players' foot positions
  (player block 0x4A2B80 + 0x68*p, bone positions 0x4A2700). `0x31B8F8` then draws 14 particles (records of
  32 bytes at 0x69D040) as camera-facing billboards (rotY of the camera yaw [0x67B2FC], scale 0.25..1). The chunk
  comes from the `u8` frame table 0x6026E0 = 34..47. These chunks are only drawn while players act, so they have no
  fixed placement.
- **Phase / mode switches.** These are read from game globals: phase `u8 [0x67B375]` (0 = normal; when it changes
  to 0 or 3 several stages re-run their setup), `u8 [0x67B373]`, the attract/demo flag `u8 [0x67BF20]` with the demo id
  `u8 [0x67B1DB]`, and `u8 [0x67B2E2]`. Their exact meaning is **[inferred]** at best. The script reports
  which chunks appear only when one of them is set.

### 7.5 "Normal state" as computed by the script **[emu]**

1. Load the ELF image, load `stageNN.psp` and run 0x2AC6A0. Set the base matrices 0x4A18D0 and 0x61F750
   (identity, as the engine does every frame), the matrix stack (0x387618), slot 0, stage NN, time step 1.0 and
   60 Hz. Set camera eye (0, 2.3, -5) looking at (0, 2, 0). Leave all other globals 0 (not demo, not replay,
   phase 0).
2. Run the generic init 0x311EA0, which sets scale (1,1,1) at 0x5FF530 among other things, and then
   `init[NN]`. Run `draw[NN]` for N frames (default 8). Frame 1 is the normal state, and frames 1..N-1 give the
   animation.
3. Run 3 extra 2-frame passes with the camera at north, east and west. An instance that is missing from the
   south view is added when the same (chunk, matrix) appears in at least 2 views (sectors and walls hidden near
   the camera). Camera-facing billboards differ per view and are not added.
4. Run alternative passes (phase 3/4/5, scene 1/2, demo, event) only to label chunks that are not drawn.

The printers and draw hooks are the only stubs (0x3B68F0 printf, 0x2AEBB0 DMA kick). Everything else, including
sound and effect bookkeeping, runs as real code. Per stage this is 1e3..2e7 instructions; stage 14 is the slowest.

### 7.6 Validation

`validate.py` (agentF scratch) uses the normal-state instance list (south camera only, run before the camera union of 7.5 step 3 was added):

- **Props are not piled at the origin.** Placed (non-identity) instances whose transformed bounding-sphere centre is
  within 0.5 of the origin in x/z: 0 on stages 00-04, 06-21, 24-29, 31, 32, 34-36, 38-40, 43-45. A handful remain
  on 05, 22, 23, 30, 33, 37, 41 and 42 (1-3 each). The ones I checked belong at the centre: the stage05
  water plane (chunk 125, radius 44, drawn at y=-3.07) and the stage22 sky/sea domes. The others were not checked
  individually.
- **Alternative sets no longer overlap.** The test counts 0.5-unit floor cells (|x|,|z| < 25, up-facing, opaque
  triangles) that are covered by two different chunks at the same height:

| stage | all chunks at identity | normal state |
|---|---|---|
| 00 | 1616 | 1 (alternative floor 124-131 not drawn; 150-159 drawn) |
| 05 | 2686 | 290 |
| 10 | 3284 | 34 |
| 13 | 894 | 203 |
| 19 | 2195 | 88 |
| 24 | 447 | 0 |
| 25 | 564 | 0 |
| 29 | 591 | 0 |
| 08 / 18 / 21 | 29 / 154 / 648 | 8 / 136 / 611 |

  The remaining overlap was checked on stage40 (2382 cells), which has the most. It is the intended
  second pass: a full-floor overlay chunk drawn every frame (texture 14, mode 2, gs3 top byte 0x08) over the
  floor chunks (e.g. 162/166, 27/33, 132/135, 124/127). It is a light/shadow layer **[inferred]**, not an
  alternative set.
- **Visual checks** (top + side orthographic renders, scratch `rNN.png`): stage05 rotors sit on the
  three turbine nacelles, with gulls circling the tower; stage37 and stage36 form complete octagons from rotated
  sector copies; stage30 gargoyles sit on the corridor walls; stage21 is unchanged world geometry plus
  placed posts. Stage00 (frozen lake) shows only one floor set.

### 7.7 Coverage

Run with `coverage.py` (agentF scratch): 3 frames plus all alternative passes, for all 46 stages. **All 46 stages
execute without an emulator error.** For every stage the normal-state chunk set and every drawn instance's matrix
are therefore resolved from the code. Columns: *drawn* = chunks drawn in the normal state; *inst* = draw
calls (instances); *placed* = instances whose matrix is not the stage frame W; *anim* = instances whose matrix changes
over the sampled frames; *alt-only* = drawn only with a phase/scene/demo/event flag; *static ref* = not drawn, but a
constant `lw a0, 4k(chunkTable)` feeding a draw call exists in the stage's functions (a conditional or event path);
*empty* = chunk without sub-batches; *never* = no draw found (split into origin-centred = bsphere x=z=0, mostly
particles, billboards and flip-book frames drawn by effect code, and off-origin = alternative/event geometry reached
through index tables on paths not executed, or unused).

| stage | chunks | drawn | inst | placed | anim | alt-only | static ref | empty | never (origin / off) | W |
|---|---|---|---|---|---|---|---|---|---|---|
| 00 | 248 | 78 | 78 | 1 | 1 | 0 | 2 | 0 | 168 (102 / 66) | T(0.00, 1.00, 0.00) |
| 01 | 242 | 210 | 314 | 113 | 112 | 0 | 2 | 0 | 30 (6 / 24) | T(0.00, 1.00, 0.00) |
| 02 | 204 | 85 | 233 | 164 | 0 | 0 | 23 | 0 | 96 (51 / 45) | T(0.00, 1.00, 0.00) |
| 03 | 160 | 89 | 92 | 5 | 0 | 0 | 13 | 0 | 58 (56 / 2) | T(0.00, 1.00, 0.00) |
| 04 | 77 | 11 | 189 | 181 | 150 | 2 | 2 | 1 | 61 (49 / 12) | T(0.00, 1.00, 0.00) |
| 05 | 249 | 101 | 105 | 18 | 5 | 0 | 7 | 0 | 141 (31 / 110) | T(0.00, 1.00, 0.00) |
| 06 | 54 | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 53 (28 / 25) | T(0.00, 1.00, 0.00) |
| 07 | 1 | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 0 (0 / 0) | T(0.00, 1.00, 0.00) |
| 08 | 216 | 110 | 111 | 2 | 0 | 43 | 13 | 0 | 50 (12 / 38) | T(0.00, 1.00, 0.00) |
| 09 | 234 | 79 | 129 | 69 | 5 | 1 | 38 | 0 | 116 (37 / 79) | T(0.00, 1.00, 0.00) |
| 10 | 169 | 96 | 146 | 51 | 0 | 5 | 2 | 0 | 66 (2 / 64) | T(0.00, 1.00, 0.00) |
| 11 | 139 | 97 | 125 | 48 | 0 | 8 | 12 | 0 | 22 (1 / 21) | T(0.00, 1.00, 0.00) |
| 12 | 93 | 78 | 78 | 0 | 0 | 0 | 0 | 0 | 15 (0 / 15) | T(0.00, 1.00, 0.00) |
| 13 | 201 | 109 | 113 | 4 | 0 | 0 | 0 | 0 | 92 (40 / 52) | T(0.00, 1.00, 0.00) |
| 14 | 76 | 11 | 11 | 1 | 0 | 0 | 0 | 0 | 65 (1 / 64) | T(0.00, 1.00, 0.00) |
| 15 | 240 | 209 | 228 | 27 | 7 | 0 | 0 | 0 | 31 (8 / 23) | T(0.00, 1.00, 0.00) |
| 16 | 135 | 118 | 119 | 3 | 0 | 0 | 10 | 0 | 7 (2 / 5) | T(0.00, 1.00, 0.00) |
| 17 | 29 | 26 | 68 | 47 | 17 | 0 | 3 | 0 | 0 (0 / 0) | T(0.00, 1.00, 0.00) |
| 18 | 156 | 82 | 82 | 5 | 5 | 3 | 38 | 0 | 33 (6 / 27) | T(0.00, 1.00, 0.00) |
| 19 | 236 | 123 | 210 | 108 | 0 | 78 | 17 | 0 | 18 (5 / 13) | T(0.00, 1.00, 0.00) |
| 20 | 188 | 103 | 180 | 84 | 40 | 8 | 16 | 0 | 61 (27 / 34) | T(0.00, 1.00, 0.00) |
| 21 | 211 | 176 | 238 | 69 | 4 | 1 | 4 | 0 | 30 (4 / 26) | T(0.00, 1.00, 0.00) |
| 22 | 8 | 8 | 8 | 4 | 0 | 0 | 0 | 0 | 0 (0 / 0) | T(0.00, 1.00, 0.00) |
| 23 | 123 | 5 | 5 | 4 | 0 | 0 | 21 | 0 | 97 (0 / 97) | T(0.00, 1.00, 0.00) |
| 24 | 104 | 52 | 52 | 0 | 0 | 9 | 5 | 0 | 38 (16 / 22) | T(0.00, 1.00, 0.00) |
| 25 | 166 | 61 | 61 | 14 | 0 | 0 | 13 | 0 | 92 (70 / 22) | T(0.00, 1.00, 0.00) |
| 26 | 137 | 118 | 119 | 3 | 0 | 0 | 1 | 0 | 18 (5 / 13) | T(0.00, 1.00, 0.00) |
| 27 | 101 | 74 | 74 | 5 | 5 | 2 | 6 | 0 | 19 (13 / 6) | T(0.00, 1.00, 0.00) |
| 28 | 10 | 2 | 2 | 1 | 0 | 0 | 4 | 0 | 4 (3 / 1) | T(0.00, 1.00, 0.00) |
| 29 | 61 | 17 | 17 | 7 | 0 | 0 | 21 | 1 | 22 (6 / 16) | T(0.00, 1.00, 0.00) |
| 30 | 150 | 120 | 229 | 122 | 0 | 0 | 5 | 0 | 25 (14 / 11) | T(0.00, 1.00, 0.00) |
| 31 | 197 | 51 | 51 | 0 | 0 | 4 | 13 | 0 | 129 (68 / 61) | T(0.00, 1.00, 0.00) |
| 32 | 49 | 44 | 82 | 48 | 0 | 0 | 1 | 0 | 4 (3 / 1) | T(0.00, 0.82, 0.00) |
| 33 | 227 | 146 | 203 | 45 | 5 | 1 | 1 | 1 | 78 (8 / 70) | T(0.00, 1.00, 0.00) |
| 34 | 241 | 210 | 211 | 9 | 7 | 0 | 0 | 0 | 31 (12 / 19) | T(0.00, 1.00, 0.00) |
| 35 | 139 | 120 | 122 | 5 | 0 | 0 | 3 | 0 | 16 (5 / 11) | T(0.00, 1.00, 0.00) |
| 36 | 142 | 44 | 188 | 163 | 2 | 1 | 26 | 0 | 71 (29 / 42) | T(0.00, 1.00, 0.00) |
| 37 | 164 | 41 | 95 | 78 | 0 | 0 | 32 | 0 | 91 (14 / 77) | T(0.00, 1.00, 0.00) |
| 38 | 202 | 68 | 178 | 124 | 50 | 0 | 13 | 0 | 121 (52 / 69) | T(0.00, 1.00, 0.00) |
| 39 | 120 | 58 | 58 | 6 | 6 | 0 | 9 | 0 | 53 (9 / 44) | T(0.00, 1.00, 0.00) |
| 40 | 186 | 131 | 147 | 17 | 0 | 0 | 1 | 0 | 54 (2 / 52) | T(0.00, 1.00, 0.00) |
| 41 | 197 | 133 | 147 | 29 | 9 | 0 | 6 | 0 | 58 (40 / 18) | T(0.00, 1.00, 0.00) |
| 42 | 190 | 111 | 117 | 17 | 9 | 0 | 10 | 0 | 69 (39 / 30) | T(0.00, 1.00, 0.00) |
| 43 | 126 | 109 | 109 | 6 | 0 | 0 | 0 | 3 | 14 (1 / 13) | T(-1.00, 1.00, 0.00) |
| 44 | 201 | 67 | 177 | 124 | 50 | 0 | 38 | 0 | 96 (41 / 55) | T(0.00, 1.00, 0.00) |
| 45 | 48 | 33 | 33 | 11 | 0 | 0 | 13 | 0 | 2 (2 / 0) | T(0.00, 1.00, 0.00) |

Totals: 6847 chunks, 3816 drawn in the normal state (5336 instances, 1842 placed by a non-trivial matrix, 489 of
them animated), 166 drawn only in alternative states, 444 with a static reference only, 2415 with no draw found.
Every chunk is accounted for (drawn, alternative, or referenced) on stages 07, 17 and 22. On 32 and 45 only 2-4
origin-centred chunks remain. On all other stages the remaining chunks are effects or event geometry whose
trigger is not emulated (see 7.4). In stage00, for example, these are the flip-book billboards 0-67, the 52 ice
debris fragments 72-123 (ice-breaking event) and the alternative floor 124-131.


### 7.8 Verified vs inferred

**Verified from code:** the two 46-entry function tables and their dispatchers; the stage-slot globals; the
file numbering; the relocator, descriptor and chunk pointer table; the chunk-header rewrite; the draw entry
points and their arguments; the VU0 current-matrix convention; base matrix = identity; the world drawn at
translate(0,1,0); the stage00/02 index lists; the stage00 particle system; the stage09 moving frame matrix;
the matrix stack layout; header word 0x14 = first texture group size (by data, 44/46).

**Verified by execution:** the per-stage normal-state chunk sets, instance counts and matrices (they come from running
the game's own code, so they are exact for the emulated state). Animation flags come from 8 consecutive frames.

**Inferred / limits:** the "normal state" globals (phase 0, no demo, default camera) are a choice that
matches a running fight but not one I traced from the fight-start code. Game time is 8 frames, so
long timelines (stage09) are only sampled at their start. Chunks drawn by non-stage code (player-driven
effects, item/ring-out events) are only labelled as such. The meaning of the phase/scene/event flags is
unknown. The emulator ignores VU1/GS, so a draw is "submitted", not "visible after culling".
