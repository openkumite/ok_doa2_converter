# DOA2 Hardcore (SLPS_250.26) character models: skeleton, bone binding, textures

Status: reverse engineered from the files and from the game executable
(`work/raw/SLPS_250.26`, MIPS R5900 code was disassembled to confirm every rule marked
**[code]**). Reference implementation: `docs/formats/character_ref.py` (pure Python).

Short version:

* The **bone offsets (skeleton) are not in `<id>.dat`**. They are a per-character table in the
  executable. The bind pose is "all motion angles zero": a T-pose built by fixed rules (below).
* The **rigid chunk -> bone assignment is not in the psp/dat either**. It is a per-costume byte
  list in the executable. Joint ("seam") chunks and physics chunks get their bone from `.dat`.
* `.dat` = (a) 2-bone seam data for joint chunks, (b) physics/cloth records.
* **Texture index t in a psp batch = the t-th tgs chunk whose u16 type == 0** (tgs file order).
  The 12-byte psp texture table is not used for this (Dreamcast leftover).

All offsets little-endian. "VA" = executable virtual address, "file" = offset in SLPS_250.26.
Executable data segment: `file = VA - 0x3C6000 + 0x1C7000` (text: `file = VA - 0x200000 + 0x1000`).

---------------------------------------------------------------------------------------------

## 1. Coordinate system, units, matrix convention

* Y up. The model faces **+Z** (toes, face, eyes are at +Z). Bones 3..8 ("_L" below) are on **+X**.
  In a right-handed, OpenGL-style viewer with the camera on +Z the model faces the camera and
  the "_L" bones appear on the character's left. Mirrored parts are stored once per side
  (right side data = left data with local x negated).
* Units are effectively metres: assembled standing heights are Kasumi 1.637-1.651,
  Ayane 1.676, Hitomi 1.66, Tina 1.67, Jann Lee 1.81, Ryu 1.78-1.80, Bass 1.84, Bayman 1.83-1.87,
  Tengu 2.01-2.20, `yti` (bin/ytina.bin) 1.16, dog (`pdg`) 0.27-0.33.
* The game builds matrices in VU0 registers vf24..vf27 = rows X, Y, Z, T (row-vector convention,
  `p_world = p_local * M`). Helpers **[code]**: `0x387578` rotX, `0x3875A0` rotY, `0x3875C8` rotZ
  (angle = signed 16-bit motion value times a gp constant times 2^-16), `0x387898` translate
  (`T += x*X + y*Y + z*Z`), `0x387C90` premultiply by a 4x4 basis. Child = Local * Parent.
  Per player the 23 bone matrices are stored at `VA 0x4A2D50 + player*0x5C0 + bone*0x40`.
* Below, frames are written column-style: a bone frame is `(X, Y, Z, O)` and
  `world = X*px + Y*py + Z*pz + O` (X/Y/Z are the bone's local axes in world space).

## 2. Bone list (matrix slots)

| slot | name        | slot | name        | slot | name        |
|------|-------------|------|-------------|------|-------------|
| 0    | chest       | 8    | upperarm_L  | 16   | eye_R       |
| 1    | head        | 9    | foot_R      | 17   | wing1_L (Tengu only) |
| 2    | pelvis/root | 10   | forearm_R   | 18   | wing2_L     |
| 3    | foot_L      | 11   | hand_R      | 19   | wing3_L     |
| 4    | forearm_L   | 12   | thigh_R     | 20   | wing1_R     |
| 5    | hand_L      | 13   | shin_R      | 21   | wing2_R     |
| 6    | thigh_L     | 14   | upperarm_R  | 22   | wing3_R     |
| 7    | shin_L      | 15   | eye_L       |      |             |

Evidence for names: limb definition records at VA `0x49FDF0` (5 bytes each:
end, root, mid, parent, side) = `{11,14,10,0,1}`, `{5,8,4,0,0}`, `{9,12,13,2,1}`, `{3,6,7,2,0}`
and the IK output slot table at VA `0x54EA50` (`{upper,end,?,lower}` = `{14,11,6,10}`,
`{8,5,4,4}`, `{12,9,5,13}`, `{6,3,3,7}`) **[code 0x243D28, 0x2A2C10]**; seam pairs in `.dat`
(hip 6-2, knee 7-6, ankle 3-7, shoulder 8-0, elbow 4-8, wrist 5-4, neck 1-0, waist 0-2).

## 3. Skeleton offset table (executable)

* `VA 0x54BC50` (file `0x34CC50`): `u32 ptr[25]`, indexed by **character index** (table in 6.3).
* `ptr[c]` -> `vec4 t[23]` (16 bytes each, w = 0). `t[i]` is the translation used for bone i:

| i | meaning (applied to)                                   | Kasumi (c=5)            |
|---|--------------------------------------------------------|-------------------------|
| 0 | chest origin, in pelvis frame                          | (0, 0.18, 0.0049)       |
| 1 | head origin (neck), in chest frame                     | (0, 0.2513, -0.03)      |
| 2 | pelvis (unused, 0)                                     | (0, 0, 0)               |
| 6 / 12 | hip joint, in pelvis frame                        | (+-0.0732, -0.0155, -0.0247) |
| 7 / 13 | thigh length vector (direction + length)          | (0, -0.415, 0)          |
| 3 / 9  | shin length vector                                | (0, -0.415, 0)          |
| 8 / 14 | shoulder joint, in chest frame                    | (+-0.1115, 0.24, -0.0228) |
| 4 / 10 | upper arm length vector                           | (+-0.2306, 0, 0)        |
| 5 / 11 | forearm length vector                             | (+-0.2306, 0, 0)        |
| 15 / 16 | eye position, in head frame                      | (+-0.03, 0.149, 0.0683) |
| 17..22 | Tengu wings: 17/20 from chest (guessed), 18/21 from 17/20, 19/22 from 18/21 | Tengu only |

Note the limb rule (verified by seams): the *upper* segment length is `|t[mid]|`
(thigh = t[7], upper arm = t[4]) and the *lower* is `|t[end]|` (shin = t[3], forearm = t[5]).
Several indices share a table (e.g. `ptr[5]==ptr[15]`, `ptr[7]==ptr[10]==ptr[16]`).
The table pointed to by `ptr[21]`/`ptr[22]` has only 15 valid entries (no eyes).

## 4. Bind pose (verified)

Motion angles all zero, limbs straight. Start with pelvis at the origin, identity rotation:

```
F2  = (I, O2 = 0)
F0  = (I, O0 = O2 + t0)                       chest
F1  = (I, O1 = O0 + t1)                       head
F15 = (I, O1 + t15), F16 = (I, O1 + t16)      eyes   (rotation guessed: runtime look-at)
for (upper, lower, end, parent, pole) in
      (6, 7, 3, 2, (-1,0,0)), (12, 13, 9, 2, (+1,0,0)),      legs
      (8, 4, 5, 0, ( 0,1,0)), (14, 10, 11, 0, ( 0,1,0)):     arms
    root = O_parent + t[upper]
    Z = t[lower] / |t[lower]|          limb direction (legs -Y, left arm +X, right arm -X)
    Y = pole                           IK hinge axis
    X = Y cross Z
    F_upper = (X, Y, Z, root)
    knee    = root + |t[lower]| * Z
    F_lower = (-X, Y, -Z, knee)        = upper frame rotated 180 deg about local Y
    F_end   = (I, knee + |t[end]| * Z) hand / foot are world aligned
Tengu: F17 = (I, O0 + t17), F18 = (I, O17 + t18), F19 = (I, O18 + t19); same for 20..22.
```

Resulting axes (local axis -> world):

| bone            | X     | Y    | Z    |
|-----------------|-------|------|------|
| 0,1,2,3,5,9,11,15,16 | +X | +Y | +Z |
| thigh_L 6       | +Z    | -X   | -Y   |
| shin_L 7        | -Z    | -X   | +Y   |
| thigh_R 12      | -Z    | +X   | -Y   |
| shin_R 13       | +Z    | +X   | +Y   |
| upperarm_L 8    | -Z    | +Y   | +X   |
| forearm_L 4     | +Z    | +Y   | -X   |
| upperarm_R 14   | +Z    | +Y   | -X   |
| forearm_R 10    | -Z    | +Y   | +X   |

So upper-segment meshes extend along local +Z, lower-segment meshes along local -Z, hands
along local +-X, feet forward along +Z. This matches the IK code **[code 0x2A2C10]**:
upper = Basis(rows pole x dir, pole, dir) then rotY(bend); lower = translate(0,0,L1) then
rotY(0x8000 - a - b) (180 deg when straight); end effector = identity + translate(target) then
motion rotZ/Y/X. Chest = rotZ/Y/X(motion) * translate(t0) * pelvis **[code 0x29FB78]**.

Root height: not stored; motions supply it. For a standing bind pose lift everything so the
lowest vertex of the two foot chunks (bones 3 and 9) is at y = 0 (pelvis then sits at
0.94 for Kasumi, 0.955 Ayane/Tina/Hitomi, 1.035-1.045 Bass/Bayman/Leon, 1.164 Tengu).

## 5. Which bone each chunk uses

### 5.1 Rigid / eye / shadow / effect lists (executable)

* `VA 0x47B210` (file `0x27C210`): `u32 charTab[26]` -> `u32 costumeSlot[n]` -> command list.
* **Slot -> folder:** sort that character's slot pointers by address; rank r is folder `<id>rr`
  in sorted folder order (e.g. `zac`: slot 1 = zac00, slot 0 = zac01; `lei`: slots 2,0,3,1 =
  lei00..03). Exception: `kas08` has no slot (Kasumi has 14 slots for 15 folders; slot ranks
  map to kas00..07, kas09..14).
* Command list: u32 words, 0-terminated. `0xFF000000, u32 VA` = chunk lists (below);
  `0xFF010000|n, ...`, `0xFF020000, VA` (costume extras / overrides, handler 0x239080),
  `0xFF040000|n`, `0xFF05xxxx` exist; only 0xFF00 is needed for geometry **[code 0x236650]**.
* **Costume -> files [code 0x2EF710, ee-checked]:** SLUS VA `0x4F8F08` + costume x 0xC8 + character x 8: four u16
  ROM_00.BIN file indexes (tgs, psp, apv, dat; path records `{0, char *path}` at 0x4F2580 + 8 x index), 13 costume
  rows; the costume index also picks the command list above. E.g. Zack 0 = zac01, 1 = zac00; Leon 0 = bay01, 1 =
  bay00, 2 = bay03. The pack writes the folders to common.json "costumes" (per character id; null for SLPS).
* **0xFF02 material records [code 0x2371F0, at load]:** 0x30 bytes each, ended by a 0xFF byte. +0 flags (&0xE3: 1 =
  this batch, 2 = the chunk's batches, 3 = all batches, whose qw3 rgb equals the batch's before the record; &4/&8/&0x10:
  take the values from 0x4665A0 / 0x4665D0 / 0x466600), +1 chunk, +2 s16 batch. Values (0x237628, 0x237750): +0x2C
  the batch mode (Q+0x24; -2 kept), +0x1C variant (qw3 w), +4 qw0 w, +8 qw2 w, +0xC..0x14 qw2 rgb, +0x18 qw0 z,
  +0x20..0x28 qw3 rgb (0..1, x 255), in order until one is out of range. The converter applies them (character.rs
  `materials`): Ryu's black and Helena's red come from them.
* The 0xFF00 data is a byte stream, `0xFF` terminated. A marker byte selects the list that the
  following bytes go to (list starts as 0xFE) **[code 0x2369C8, jump table VA 0x637FF0]**:

| marker | max | meaning (consumer)                                                    |
|--------|-----|-----------------------------------------------------------------------|
| 0xFE   | 15  | rigid chunk for bone i (i = position in list) - drawn with matrix slot i **[code 0x236CF0]** |
| 0xFD   | 2   | eye chunks, drawn with slots 15, 16 **[code 0x236DD8]**              |
| 0xFC   | 15  | shadow-volume chunk for bone i (untextured, extruded geometry) **[code 0x240270]** |
| 0xFB   | 4   | effect chunks (sweat/tears etc.), not bone attached **[code 0x23E644]** |

Example kas00: `FE 00 04 05 0E 0F 10 13 17 18 20 21 22 25 29 2A FD 0D 1F FC 2D..3B FB 01 02 03 FF`
-> chest=0, head=4, pelvis=5, foot_L=14, forearm_L=15, hand_L=16, thigh_L=19, shin_L=23,
upperarm_L=24, foot_R=32, forearm_R=33, hand_R=34, thigh_R=37, shin_R=41, upperarm_R=42,
eyes 13/31, shadows 45..59, effects 1..3.

Character index (verified: wrong index gives seam errors of ~0.09 instead of <1e-3):

| idx | id  | idx | id  | idx | id  | idx | id  |
|-----|-----|-----|-----|-----|-----|-----|-----|
| 0   | zac | 5   | kas | 10  | mam | 17  | tng |
| 1   | tin | 6   | gen | 12  | lei | 18  | yti |
| 2   | jan | 7   | hik | 13  | aya | 23  | pdg |
| 3   | kte | 8   | bay | 14  | wba | 24  | sam |
| 4   | ryu | 9   | bas | 16  | lor |     |     |

### 5.2 Joint (seam) chunks: `.dat` part 1, 2-bone weighting

`.dat` header: `u32 jointListOff (=0x10), u32 physicsBase (0 = none), u32 0, u32 0`.
At `jointListOff`: `u32 sectionOff[]`, read until a value is not increasing (kas00: 12).
Section at `s`:

```
s+0x00  u32  (belongs to the previous section's index lists; ignore)
s+0x10  u32  offIdx      index lists start at offIdx+0x10
s+0x14  u32  offMat      matrices start at offMat+0x10 (= s+0x20)
s+0x18  u8   chunk       psp chunk index of the joint chunk
s+0x19  u8   b1          bone whose matrix draws the chunk (psp vertices are in b1 space)
s+0x1A  u8   b2          bone that the ring vertices below are expressed in
s+0x1B  u8   0
M=offMat+0x10:
M+0x00  6 rows vec4: rows 0,2,4 = A (always identity), rows 1,3,5 = B (3x3, entries 0/+-1)
M+0x60  vec4 a, vec4 b, vec4 b, vec4 a   (helper points, not needed for bind)
M+0xA0  N x {vec4 pos (w=1), vec4 normal (w=0)}   ring vertices in bone b2 space,
        N = (offIdx+0x10 - (M+0xA0)) / 32
offIdx+0x10: groups until N vertices are consumed:
        u32 weight (out of 16), then per ring vertex a list of u32 byte offsets
        (relative to the chunk's raw mesh-table value offs[k]) of the psp vertex position(s)
        that this ring vertex overwrites, each list 0-terminated; an extra 0 ends the group.
```

Verified on all 106 costumes: for every weight-16 ring vertex r and its psp copy q,
`q = B * r + t` with constant t (residual <= 7e-7 typical), and t matches the skeleton
(`R_b1^T (O_b2 - O_b1)`). Weight < 16 vertices are blended between b1 and b2 at runtime
(exact blend formula not decoded). **For the bind pose just draw the joint chunk with bone b1
using its stored psp vertices; they are already the bind positions.**

### 5.3 Physics chunks: `.dat` part 2 (partially decoded)

At `physicsBase`: 8-byte entries `{u8 type, u8 pad[3], u32 off}` (record = physicsBase+off),
until type 0xFF **[code 0x22C6A0]**. Types: 0 -> handler 0x2312A8, 1 -> 0x22D258 (chains),
2 -> 0x22F070 (cloth grid, references psp vertex offsets directly), 0xFE -> extra chain tied to the
previous record, 0xFD/0xFC -> model parameters, others -> 0x232888.

Type 0 (prop: Bass's hat, Gen Fu's straw hat) **[code 0x22FAE0, 0x22FDB0]**: +0 prop type (3: never drawn by
0x22FDB0), +1 bone, +0x20 vec3 offset, +0x30/+0x32/+0x34 s16 turns about X/Y/Z (0x10000 a turn, Z applied first),
+0x36 u16 chunk. At the start (state 1) it is drawn at bone * offset * turns. Type 4 (held item: Tengu's fan handle)
**[code 0x231540, 0x2315A8]**: +0 bone, +2 u16 chunk, +0x10 offset, +0x20/+0x22/+0x24 turns, drawn the same way
(scale 1 at the start); its matrix is the "bone 0x0F" of other records (the fan's type 2 cloth).

Type 1 (chain) record (decoded fields only):
```
+0x00 u8  nodes            +0x01 u8 bone (matrix slot the chain hangs from)
+0x04 f32 segment length   +0x20 vec3 attach point in that bone's space
+0x58 u32 offset (rel. physicsBase) of u16 chunk[nodes]: chunk drawn at node i;
          0xFFFF = node draws nothing, 0 = end of list
```
The same chunk may be drawn at several nodes (e.g. Kasumi ponytail: chunk 26 at nodes 0..4,
chunk 27 at node 5). Bind approximation used by the reference script (guessed): node i frame
= identity rotation at `attach + (0, -i*segLen, 0)` (chain hanging straight down); chunk
meshes do extend along local -Y by about segLen, which supports this.

Coverage over all costumes: 5192 chunks; unresolved = 206 (4%), almost all owned by physics
types 0/2/4..10 (cloth panels, Tengu wings, some hair/sashes) plus kas08 (no costume slot).

## 6. `.psp` details that matter here (corrections to the earlier notes)

* Header `u32[6] = {0x18, meshTab, texTab, nMesh, nTex, 8}`; `offs[k] = u32 at meshTab+4k`.
* Chunk k: bounding sphere `f32 x,y,z,r` at `offs[k]+0x10` (bone space).
  `offs[k]+0x00..0x0F` is zero (runtime scratch).
* A chunk is a chain of **batches** (one per material). First batch header Q = `offs[k]+0x20`:

```
Q+0x00 u32  bit31 set (0x8000002C / 0x8000003C opaque, 0x8200002C blended, 0x8000002D untextured);
            the chain ends when this word is 0 / bit31 clear
Q+0x04 u32  0x83000000 (0x83400000 untextured)
Q+0x08 u64  GS-related, not needed
Q+0x10 f32[4] second sphere
Q+0x20 u32  texture index (0xFFFFFFFF = none)        <- patched by the loader, see 7
Q+0x24 u32  flags (0/4/6)    Q+0x28 u32 0x400 (|0x10000, |0x1000000 seen)
Q+0x2C u32  qwc: next batch = Q + 0x20 + 16*qwc
Q+0x30 u32  count (not needed)      Q+0x34 u32 draw mode 0..3 (renderer 0x2AE890)
Q+0x48..   VIF packets: UNPACK V4-32 blocks as already documented
```
  (The previously documented "w[14] = texture index" is Q+0x20 of the *first* batch only;
  every batch has its own texture.)
* Strips: each UNPACK block is one strip GIF tag + its vertices, but it is **not** a plain
  triangle strip: bit 0 of pos.y is a per-vertex "swap" flag. See section 11
  ("Triangle assembly (from VU1 code)"). The low mantissa bit of every V coordinate is set
  (0x3F800001 etc.); harmless.

## 7. Texture mapping (verified from code)

Loader **[code 0x2ACA3C..0x2ACD60]**: walks every tgs chunk i; if `u16 type at chunk+0 == 0`
it appends i to a list L (image chunks); then for every batch of every chunk of the costume:
`if tex != -1: tex = L[tex]` (the field at Q+0x20 is overwritten with a tgs chunk index).
At draw time **[code 0x2AE178]** the TEX0 is read from that tgs chunk (+8).

So: **psp texture index t -> the t-th tgs chunk with type 0 (file order)**. tgs chunk types:
0 = image (+ separate CLUT chunk), 2 = CLUT, 1 = rare extra image type (jan04, jan06, kas10).
Map to the existing PNG numbering (`<id>_NNN.png`, images = TEX0.TBP0 == BITBLTBUF.DBP):
`NNN = position of L[t] in that list` (identical to t except in jan04/jan06/kas10).

The 12-byte psp texture table `{u16 w, u16 h, u32 fmt, u32 addr}` is not involved: its
addresses `0x0D2xxxxx` step by w*h*2 (16-bit texels) and its formats (0x100/0x101/0x102/
0xD01/0xD02) look like Dreamcast PVR texture words; the size multiset equals the tgs image
size multiset in 99/107 costumes, but the order differs, which is why direct index matching
fails. Max texture index used < number of type-0 chunks in all 107 costumes.

UV: (u, v) with (0,0) = top-left texel; OBJ needs `vt = (u, 1 - v)`. About 60-100% of UVs
lie in [0,1]; the rest are tiled (e.g. v in [-1,0]), so wrap mode is repeat/mirror.

## 8. Assembly algorithm (bind pose)

```
c      = CHAR_INDEX[id[:3]]
t[23]  = vec3s at ptr = u32@VA(0x54BC50 + 4c)
F      = bind frames from t (section 4)
lists  = 0xFF00 byte lists of costume slot (section 5.1)
att[k] : rigid lists FE[i] -> bone i;  FD[j] -> 15+j;  .dat joint chunk -> b1;
         .dat type-1 chains -> (bone, node);  FC -> shadow (skip);  FB -> effect (skip)
lift   = -min_y over vertices of FE[3], FE[9] transformed by F3, F9
for every chunk k with att, every batch, every strip vertex (p, n, uv):
    P = F_bone(p) + (0, lift, 0);   N = R_bone * n;   texture = L[batch.tex]
```

## 9. Validation (character_ref.py --check over all 106 table-backed costumes)

* Seam consistency (strongest test: two independent bones must place the same vertex at the
  same world point): median 3.7e-6, max 2.1e-3 (dog), <= 9.6e-4 for all humans.
  With a wrong character index (lor/wba swapped) it jumps to 0.087.
* Both feet: lowest vertex at exactly y = 0 (+-0.001) in every costume.
* Heights per character (min-max over costumes) listed in section 1; consistent per character.
* Left/right: skeleton is exactly mirror symmetric; rigid L/R chunk AABBs (x mirrored) agree to
  median 0.034, worst 0.185 (asymmetric costume parts).
* No chunk centred within 5 cm of the origin except for the dog (small model).
* Transformed normals point away from the chunk centre for 83-88% of vertices
  (non-convex parts), i.e. rotations are not mirrored/garbled.
* OBJs written for kas00, tin00, bay03, hik05, lei01, zac01, ryu04, jan05 (5.9k-7.9k vertices).

## 10. Verified vs guessed

Verified (data + code): skeleton table location/indexing, limb length rule, bind frames for
bones 0-14 (every seam pair, 12-14 per costume, closes to < 1e-3), rigid/eye/shadow/effect
chunk lists and their bone order, costume slot ordering by pointer address, `.dat` seam layout
and the b1/b2 meaning, texture index -> tgs type-0 chunk.

Guessed / incomplete:
* Eyes 15/16: position from table verified only geometrically; rotation identity assumed
  (runtime uses a look-at). Tengu wings 17-22: offsets and identity rotation verified by seams,
  parent of 17/20 assumed chest; wing chunks belong to undecoded physics types.
* Physics chains: rest pose "hang straight down" is an approximation; types other than 1
  (cloth, wings, some accessories: 206 chunks) are not resolved.
* Partial-weight seam vertices: blend formula unknown (not needed for bind pose).
* kas08: no costume slot in the executable; rigid list unknown (heuristic needed).
* Motion angle unit constant (gp-relative) not read; irrelevant for bind pose.
* Anatomical handedness (+X = character's left) depends on the viewer convention.

---------------------------------------------------------------------------------------------

## 11. Triangle assembly (from VU1 code)

Reference implementation: `docs/formats/tri_ref.py` (`triangles(tag, vertices)`,
`python3 -I tri_ref.py --check`). Applies to every `.psp` (characters **and** stages).

### 11.1 Rule

For one strip (GIF tag + NLOOP vertices of 3 qw each: pos, normal, uv):

```
e = []                                   # vertex stream as the GS receives it
for i in 0..NLOOP-1:
    e.append(v[i], draw=True)
    if (u32 bits of v[i].pos.y) & 1:     # "swap" flag, low mantissa bit of pos.y
        e.append(v[i-1], draw=False)     # copy of the previous vertex, XYZF2 ADC bit = 1
for j in 2..len(e)-1:
    if e[j].draw: triangle(e[j-2], e[j-1], e[j])
```

Equivalently: a flag on v[i] makes the strip keep v[i-1] instead of dropping it, so the next
two triangles are (v[i-1], v[i], v[i+1]) and (v[i-1], v[i+1], v[i+2]) instead of
(v[i-1], v[i], v[i+1]) and (v[i], v[i+1], v[i+2]) (classic "swap" vertex, costs no
triangle). Each strip starts fresh (the strip GIF tag has PRE=1, PRIM = triangle strip).
No flag was found on v[0] in any file checked.

Winding: with the expanded stream, alternate as for any strip (even j: (e[j-2], e[j-1], e[j]);
odd j: (e[j-1], e[j-2], e[j])). Then the low half of the GIF tag's REGS upper word
(`tag bits 96..111`) is a per-strip winding bit: 1 = the result is counter-clockwise around
the vertex normals (right-hand rule), 0 = reversed (flip all triangles of that strip).
**[inferred, data]**; the GS does not cull, the VU1 code does not read it. The EE's VU0 path does (below).

One-sided batches **[code, SLUS_200.71]**: the chunk draw 0x2A8900 sends draw mode (Q+0x34) 0 to VU1, puts 1 and 2
on the lists drawn by 0x2AB020 / 0x2AB318 / 0x2AB5B0, and draws 3 at once by 0x2AB888. The lists send a batch to VU1
unless its texture record set the flag 0x533160: Q+0x28 byte 2 = 1 (or 3) does. Flagged batches, and every mode 3
batch, run on the EE: 0x2AAD70 calls per strip the function 0x633938[a3 / 2] with a3 = Q+0x24 + 8 (byte 2 = 1,
mode 3) or 0x10 (byte 2 = 3). Functions 4..7 (0x2ABF80, 0x2AC2C8, 0x2AC510, 0x2AC790) cull: the facing sign starts at
+1 when the winding bit above is 1, -1 when 0, and turns at every vertex sent (the swap copies too); a triangle whose
screen-space cross product (y down) times the sign is negative, or with a vertex outside the clip volume, gets ADC.
With the winding above that keeps the front faces (counter-clockwise on the screen).

The high half of that word (`tag bits 112..127`) = NLOOP + number of swap flags = length of
the expanded stream (the vertex count the GS really receives). **[inferred, data: holds in
every strip of all 107 costumes and the 3 stages checked]**. The VU code loads the word
(`ilwr.w vi12` at L028) but never uses vi12 in the vertex loop; since NREG = 3 the GS ignores
those REGS nibbles too. So this word is pure bookkeeping (example: 0x00290001 = 41
expanded vertices for NLOOP 32 with 9 flags, winding bit 1).

### 11.2 Where it is in the executable **[code]**

* The VU1 microprograms are in the ELF section `.vutext` (VA 0x3C26B0, file 0x1C36B0,
  size 0x3920; section headers are present in SLPS_250.26). It holds three DMA `end` packets
  with VIF MPG commands:
  * file 0x1C36B0: MPG 0x49 instructions at VU address 0 (small int->float helper, not geometry)
  * **file 0x1C3910**: DMA tag qwc 0x359, MPG 6 x 256 + 0xAB = 0x6AB instructions at VU
    address 0. This is the model renderer.
  * file 0x1C6EB0: MPG 0x22 instructions (small helper).
* Renderer entry table (instruction index L): L000 -> L00A (init), L002 -> L28E,
  L004 -> L328, L006 -> L324, L008 -> L326. Each entry ends in an `[E]` stop; the `.psp`
  stream's MSCNT resumes there. Five copies of the per-vertex loop exist (L011, L295, L32F,
  L3CE, L607; different lighting/matrix variants) and all five contain the same swap code
  (flag tests at L09C, L2D6, L378, L40E, L65B).

Main loop (L011..L0CC), with the buffer layout of the `.psp` UNPACK data:

```
L011 xtop vi1                    buffer base (double buffering)
L012 ilwr.x vi9,(vi1)            qw0.x = number of strips
L015 ilwr.y vi13,(vi1)           qw0.y = qw count of input; output written at base+qw0.y
L013/L017 lq vf31,1(vi1); sq 30  qw1 = GIF tag template (PRIM fan) kept for the clipper
L019/L01A lqi vf30, vf17         qw2 = colour scale (128s), qw3 = lighting params;
L043 mtir vi1,vf17w; jr          qw3.w selects the lighting variant (jump table L047..)
L01C ilwr.x vi10; iand 0x7fff    strip tag NLOOP
L023 sq vf19,0(vi2)              strip tag copied to the output packet
L028 ilwr.w vi12,(vi1)           tag REGS upper word, never used afterwards
per vertex (vi3 -> pos, vi7 -> output RGBAQ slot):
L034 mtir vi8,vf20y              low 16 bits of pos.y
L037 iaddiu vi1,vi0,1
L038 iand vi8,vi8,vi1            vi8 = pos.y bit 0
L087 sq ST,-1(vi7); L094 sq RGBAQ,0(vi7); L07D sq XYZF2,1(vi7)
L094..L09A clip test (fcand 0x3F); triangles crossing the guard band go to the clipper
            at L0CE, which draws them itself and sets ADC on this vertex (no geometry change)
L09C ibeq vi8,vi0,L0BC           no flag -> next vertex
     -- flag set:
L09E..L0A0 lq vf27/28/29,-2/-3/-4(vi7)   previous output vertex (XYZF2, RGBAQ, ST)
L0A2 mtir vi8,vf27w
L0A3..L0A5 sq to +4/+3/+2(vi7)  append it after the current vertex
L0B4..L0B6 vi11 = 0x8000 | vi8; isw.w vi11,4(vi7)   set the ADC bit (bit 15 of XYZF2.w)
L0A6/L0B9/L0BB  output tag NLOOP += 1
L0A7..L0B3 swap input vertex i and i-1 in VU memory (keeps the clipper's 3-vertex
           history consistent with the GS queue)
L0B8 vi7 += 3
L0BC vi3 += 3; vi7 += 3; L0BF loop while --NLOOP
L0C3 xgkick vi2                  one GIF packet per strip; L0C7 loop over strips
```

The disassembler used (pure Python, VU micro mode upper + lower) is not part of the docs;
it was a scratch tool.

### 11.3 Validation (`tri_ref.py --check`)

Metrics per chunk after welding positions to 1e-4 and dropping zero-area triangles:
manifold = fraction of edges used by exactly 2 triangles; loose spikes = triangles whose
longest edge is > 4x the chunk median and that have at least one unshared edge; winding =
fraction of triangles whose geometric normal agrees with the summed vertex normals.
Triangle counts are identical for both rules (a swap costs no triangle).

| file    | strips | swap flags | manifold plain -> VU1 | loose spikes | winding agrees |
|---------|--------|-----------:|-----------------------|--------------|----------------|
| kas00   | 727    | 1975       | 0.585 -> 0.815        | 99 -> 41     | 0.593 -> 0.989 |
| tin00   | 583    | 1996       | 0.581 -> 0.801        | 101 -> 66    | 0.590 -> 0.991 |
| bay03   | 457    | 1684       | 0.589 -> 0.811        | 73 -> 25     | 0.594 -> 0.993 |
| jan05   | 607    | 1964       | 0.605 -> 0.817        | 69 -> 15     | 0.582 -> 0.995 |
| hik05   | 602    | 2335       | 0.589 -> 0.821        | 78 -> 38     | 0.556 -> 0.991 |
| stage00 | 2139   | 3217       | 0.651 -> 0.800        | 118 -> 88    | (vertex colours, n/a) |
| stage03 | 1546   | 2496       | 0.655 -> 0.756        | 122 -> 97    | 0.601 -> 0.945 |
| stage07 | 26     | 32         | 0.691 -> 0.778        | 3 -> 2       | 0.514 -> 0.934 |

* No chunk gets worse in these 8 files (kas00: 53 better, 7 equal). Over all 107 costumes,
  6 chunks drop slightly (aya00 #28 0.33 -> 0.19, aya03 #16, gen01/03/06/07 #29/#31 by ~0.01):
  small open sheets (300 or fewer triangles, many boundary edges) where the edge count is not
  meaningful; their winding agreement goes to 0.92-1.00, so the rule is right there too.
* Closed shadow-volume chunks (kas00 #47, #51, #52, #57, #58) become exactly 1.000 manifold.
* The remaining non-2 edges are open chunk borders (joints, hems), overlapping layers (hair,
  eyelashes in the head chunk) and a few duplicated triangles in the data.
* Stages decode better with the same rule (stages also carry the flag; with few flags per
  strip the plain-strip errors were less visible).

Status: triangle membership **[code]** (L09C..L0BB, identical in all five loops);
REGS upper word meanings **[inferred, data, 100% of strips]**.

### 11.x Correction: back-to-back swap flags

The VU1 code re-sends the previous **output** vertex, not input vertex `v[i-1]`. The two differ when
consecutive vertices are both flagged: then the previous output is the ADC copy that was just
inserted. With this correction, triangles that disagree with their vertex normals drop from 101 to 9
(kas00), 82 to 6 (tin00), 54 to 2 (bay03), 53 to 5 (jan05) and 103 to 43 (hik05). The fraction of
edges shared by exactly two triangles rises from about 0.81 to about 0.90 on all five, with
identical triangle counts. `tri_ref.expand` and `doa2conv/src/psp.rs` implement the corrected rule.

## 12. Lighting (from VU1 code) **[code, ee-checked]**

The renderer's MPG packet (SLUS file 0x1B2B50, VA 0x3B18F0 .vutext) lights every vertex in its loop L011..L0CC.
Init L262 loads VU 4..7 with the 3 lights' directions in model space (0x533030), 16..19 with their colours and the
ambient (0x533070..0x5330A0), 25 with the eye way normalize(eye - target) (0x5330B0). Per batch the UNPACK buffer holds
qw0 = (nstrip, qwc, highlight scale z, light scale w), qw2 = colour scale rgba (128 = 1), qw3 = highlight colour rgb
(w: program variant 4 / 6 power 1, and from the material records 8 / 10 / 12 power 2 / 4 / 8, jump L043); constant
within a batch (11588 batches checked). Per light i, toward it L:

    d_i = max(0, n.L x w),  s_i = max(0, (2(n.L)n - L).E)^power x z
    colour = qw2.rgb (A + sum C_i d_i) + qw3.rgb sum C_i s_i   (128 = 1, at most 255), alpha = qw2.w

The GS then modulates the texel by it. The pack keeps one glTF primitive per (texture, blend, these 9 values) with
extras `doa2_light` = [z, w, qw2 r, g, b, a, qw3 r, g, b] (fighters: and the variant, after the material records),
and last the program (below). The lights themselves: common.json "light" (gameplay.rs:
the stage table 0x5CA3C0 + 0x90 stage, 3 x 0x30 records; per character 0x5B1E30), turned per frame by 0x2D3308
(OpenKumite's kumite_doa2::light).

The program is the batch's Q+0x24 (0x237628 sets it from a costume's record +0x2C): 0x2A8840 starts the VU1 at it by
MSCAL when it changes (0x2A88B0 MSCNT else), entries L000..L008 **[code, GS-checked M9]**:
- 0 (L00A, main loop L011) as above; 2 (L28E): pre-lit, the vertices' colour and alpha, no qw2;
- 4 (L328): `colour = qw2.rgb (A + sum C_i max(0, n.L))`, no highlight, the lights' scale 1 (M9's dump: Ayane's iris,
  record 0x4665A0 with mode 4, is grey 102 x (0.4 + light 1's colour d), not the record's magenta qw3);
- 6 (L3C8): unlit, qw2 rgba as every vertex's colour.
Fighters: 7368 batches 0, 2643 4, 99 textured 6 (zac03, kas03/12...); stages: 2915 0, 2635 2, 11150 4, 3891 6. There is no reflection pass in a fight: no mirrored matrix among the chunk draws (ee draws3d, stage 10), no
framebuffer copy among the 2D draws (tbp 2240 = the shadows' alpha, 4480 = the HUD); 0x2358C8 (mirrored fighters,
scale -1 / -0.5) runs only when [64EF60] is set. A shiny floor is a lit batch with qw2 w < 128 (stage 10's floor
chunks 11/13/14/16: 0.6..0.9) drawn over the stage's mirrored copy below y 0 (stage 10's chunks 3/4). Stages with
such batches: 02, 03, 04, 05, 06, 08, 10, 12, 13, 14, 16, 18, 19, 20, 21, 24, 25, 28, 29, 30, 31, 33, 34, 36, 37, 38,
39, 40, 41, 42, 44.
