# DOA2 Hardcore (PS2, SLPS_250.26) motion format (`bin/*.mot`)

Reference decoder: `motion_ref.py` in this directory (pure Python, no dependencies).

```
python3 -I motion_ref.py work/files/bin/kasumi.mot            # list motions
python3 -I motion_ref.py work/files/bin/kasumi.mot 0 5        # dump slot 0, first 5 frames + last frame
python3 -I motion_ref.py work/files/bin/t_ay_km.mot 712 5     # t_ files: use the motion ID from the header
python3 -I motion_ref.py work/files/bin/kasumi.mot --check    # parse every motion
```

Status legend used below:
- **[code]**: read directly from the game executable (MIPS disassembly). Addresses are virtual addresses in SLPS_250.26 (`.text` vaddr 0x200000 = file 0x1000; `.data`/`.lit4` file = vaddr - 0x1ff000; `$gp` = 0x0067f570).
- **[data]**: confirmed by statistics over all 176 `.mot` files.
- **[inferred]**: plausible reading of the data, not proven from code.

---

## 1. Key point: a motion is not a per-bone FK animation

Every motion in every file has exactly **44 scalar tracks** **[code+data]**. They do not map one-to-one to skeleton bones. The motion stores:

- the root (pelvis) translation,
- three body rotations (Euler XYZ),
- for each of 4 limbs (2 arms, 2 legs): an IK **effector position**, an **effector orientation** (Euler XYZ), and 2 extra angles.

The game then poses elbows and knees (and presumably shoulders and hips) with an IK solver that is **not reversed yet** (see section 9). To bake glTF you need: the decoded channels below, the skeleton from `.dat` and `.bin`, and a two-bone IK step per limb.

The track count is the same for every character, so there are no per-character track counts: 44 for all 176 files, including comon, m_, c_, d_, e_ and t_.

---

## 2. File families **[data]** (purpose of each family is **[inferred]**)

| family | slots | distinct motions | notes |
|---|---|---|---|
| `<char>.mot` (ayane, kasumi, ...) | 1000 (kasumi 1004, ryu 1100, tengu 1012) | 230 to 300 | Full moveset. Unused slots point at slot 0's motion (an 80-frame fighting-stance loop). |
| `comon.mot` | 1004 | 407 | Motions shared by all characters (hit reactions, falls, and so on). |
| `m_<char>.mot` | 1000 (ryu 1100) | 5 to 29 | Only slots 900 to 973 are used. Long motions of 30 to 791 frames; the only family with raw-sampled rotation groups. Probably win poses, intros and other mocap/demo motions. Also exists for loran, mama, pdog, wakabs and ytina, which have no base `.mot`. |
| `c_<char>.mot` | 400 | 1 to 3 (slots 0, 14, 101) | Probably character-select or costume-screen motions. `c_ind.mot` is truncated: the pointer table of its slot-101 motion lies past the end of the file. |
| `d_*.mot` | 1000 or 1004 | 11 to 25 | Short motions in low slots (6, 9, 30, ...). Likely story-mode or demo fight variants (`d_xxx_11` and similar). |
| `e_*.mot` | 1000 (e_ryu 1024) | 1 to 15 | Slots 900 and up, long. Ending or cutscene motions. |
| `t_<a>_<b>.mot` | small header (section 3b) | 2 or 3 | Tag-team throw motions with explicit motion IDs (e.g. t_ay_km uses IDs 712 to 714). Keys are dense, one linear key per frame. |

---

## 3. Motion table

### 3a. Normal files (everything except `t_*`) **[code+data]**
```
u32 ptab_offset[N];   // absolute file offset of each slot's track-pointer table
u32 0;                // terminator; N = 1000/1004/400/... (see table above)
```
The game reads `motion = table[id & 0x3ff]` (0x0029ecbc and 0x0029ece4). Several slots can share one motion. A slot pointing at the first motion in the file usually means "unused" (it is the default stance).

### 3b. `t_*.mot` **[data]**
```
struct { u32 motion_id; u32 ptab_offset; } entries[];  // terminated by motion_id == 0xFFFFFFFF (offset 0)
```

### 3c. Motion block **[code+data]**
The track data of a motion comes **first**. Its pointer table follows directly after it:
```
[track 0 keys][track 1 keys]...[track 43 keys]   (each track 4-byte aligned)
u32 track_ptr[44];   // <- table entry points HERE; absolute file offsets
```
The next motion's track data begins right after the 176-byte pointer table. This holds for 5164 of 5166 motions; 2 gaps contain orphaned data. Every one of 227,088 keyframed tracks parses to exactly the next pointer (after 4-byte alignment).

---

## 4. Track layout (44 tracks) **[code: 0x0029ed38, 0x0029dd18]**

| tracks | group | evaluated by | output | game pose field |
|---|---|---|---|---|
| 0,1,2 | root translation X,Y,Z | 0x002999f8 | float = v | pose+0x00 (vec3 float) |
| 3,4,5 | rotation A X,Y,Z (pelvis) | 0x00299b30 | int angle | pose+0x30 |
| 6,7,8 | rotation B X,Y,Z (chest) | 0x00299b30 | int angle | pose+0x10 |
| 9,10,11 | rotation C X,Y,Z (head) | 0x00299b30 | int angle | pose+0x20 |
| 12+8i .. 14+8i | limb i effector position X,Y,Z | 0x002999f8 | float | pose+0x40+0x30i |
| 15+8i .. 17+8i | limb i effector rotation X,Y,Z | 0x00299b30 | int angle | pose+0x50+0x30i |
| 18+8i, 19+8i | limb i extra angles a,b | 0x00299cd8 | int angle | pose+0x60+0x30i |

i = 0..3. Limb track bases come from a byte table at vaddr 0x0054cc78 (normal) and 0x0054cc88 (mirrored) **[code]**:
```
normal  : (12,15,18) (20,23,26) (28,31,34) (36,39,42)
mirrored: (20,23,26) (12,15,18) (36,39,42) (28,31,34)   -> swaps limb 0<->1, 2<->3
```
When the mirror flag is set, the game also negates: root X, rot Y and Z of every rotation group, limb position X, and the limb's second extra angle (0x0029dd88 to 0x0029dea4). This is only needed if you want mirrored versions.

Limb identity **[inferred from data]**: in kasumi slot 0 (stance), limb 2 and limb 3 sit at y = 0.11 (ankles on the ground) and limb 0 and limb 1 at y = 0.88 and 1.08 (hands). So **limbs 0 and 1 are arms, 2 and 3 are legs**. Limbs 0 and 2 are the right side (-X, bones 14/10/11 and 12/13/9), limbs 1 and 3 the left side **[code, section 12]**.

Root and rotation groups (bone assignment now **[code]**, see section 12; the earlier version of this table had pose+0x10/0x20/0x30 in track order, which is wrong: the channel states are filled by 0x29ed38 as tracks 3-5 -> state 2 (pose+0x30), 6-8 -> state 0 (pose+0x10), 9-11 -> state 1 (pose+0x20)):
- Rotation A has large yaw (stance: Y = 299 deg, i.e. body turned -61 deg; run: about 0). Over all kasumi frames the median |angle| is 28/58/8 deg (X/Y/Z), A is the pelvis orientation in character space **[code]**.
- Rotation B (median 27/10/6 deg) and rotation C (median 19/27/11 deg) are moderate local rotations, B is the chest relative to the pelvis and C the head relative to the chest **[code]**. In stance A.y + B.y + C.y is about -4 deg: the head faces the opponent.
- The game combines R(A) * T(0x54bb60) * R(B) (pelvis, then chest) to derive a facing yaw (0x0029df80 to 0x0029dfd4).

Coordinate frame of limb effector positions **[inferred]**: X and Z are relative to the root X/Z (they stay within +/-1 while the root travels 5 to 8 units), and Y is absolute height above the floor (stance feet y = 0.11 while root y = 0.70; in a 5.3-unit-high jump the feet are at y of about 5.8). There is no root yaw track; rotation A holds the body yaw.

---

## 5. Curve (keyframe) encoding **[code: 0x00243060 init, 0x00243080 advance, 0x00243190 eval]**

A track is a list of variable-size keys. Each key starts with:
```
u16 w0:  bits 0-1   mode  (0..3)
         bits 2-11  dt    (frames until the next key, 10 bits)
         bits 12-15 value bits 16..19 (sign-extended high nibble)
u16 w1:  value bits 0..15
value20 = sign_extend_20( ((w0 & 0xF000) << 4) | w1 )
value   = value20 / 10000.0      (float 10000.0 at .lit4 0x00677cbc = gp-0x78b4)
```
**Terminator**: `(w0 & 0xFFF) == 0` (mode 0 and dt 0). It is still a key: its value is held from its time onward, and it is 4 bytes long.

Key size and interpolation by mode. The table is at vaddr 0x0049fe30, entries `{u32 size, u32 func}`:

| mode | size | func | segment curve on u in [0, dt] (p0 = this key, p1 = next key, D = dt, S = (p1-p0)/D) |
|---|---|---|---|
| 1 | 4 | 0x00243340 | linear: `p0 + S*u` |
| 2 | 6 | 0x00243370 | quadratic: `m = s16@+4 * 2^-15`; `p0 + (S + m*D)*u - m*u^2` |
| 3 | 8 | 0x002432a0 | cubic Hermite, `T0 = s16@+4 * 2^-17`, `T1 = s16@+6 * 2^-17` |
| 0 | 10 | 0x002431d0 | cubic Hermite, 24-bit slopes: `T0 = (s8@+6 <<16 \| u16@+4) / 1e6`, `T1 = (s8@+7 <<16 \| u16@+8) / 1e6` (float 1e6 at gp-0x78b0) |

Hermite coefficients, exactly as the game computes them:
```
c0 = p0;  c1 = T0;  c2 = (3S - 2T0 - T1)/D;  c3 = (T0 + T1 - 2S)/D^2
value(u) = ((c3*u + c2)*u + c1)*u + c0
```
T0 and T1 are the slopes (value units per frame) at the start and end of the segment. Both are stored in the starting key. Over kasumi.mot the median T0/S is 0.84 (mode 0) and 0.68 (mode 3), which confirms the scales.

Time **[code]**: the channel state starts with `end = 1, start = 0`. The game samples integer frames `f >= 1`, and key k sits at game frame `1 + sum(dt[0..k-1])`. The reference decoder uses 0-based local time `t = f - 1`, so key 0 is at t = 0. Fractional frames are handled by the game linearly blending the poses of `floor(f)` and `floor(f)+1` (0x0029daa0), not by evaluating the curve at a fractional time.

Motion length = the largest `sum(dt)` over all tracks, plus 1 frame. In 5164 of 5165 motions every keyframed track has the same `sum(dt)`; m_zack slot 0xd990 has arms at 179 and legs at 599. Shorter tracks hold their last value.

Key-mode usage over all files: mode 1 3.33M, mode 0 1.35M, mode 2 0.21M, mode 3 0.08M.

### Raw-sampled rotation groups **[code: 0x00299aa8, 0x00299b30]**
For a rotation group (A, B, C or a limb rotation), if `track_ptr[x] == track_ptr[y]` the group is **raw**: from that offset there are `frames` records of `u16 x, u16 y, u16 z`. These are already 16-bit angles (65536 = 2*pi) and the game uses them directly (`frame f -> record f-1`). This occurs only in m_ files, for the A/B/C groups. The data size is 6*frames, padded to 4 bytes: 69 of 69 groups match within padding. Translation and extra-angle groups never use raw mode (no check in 0x002999b0 or 0x00299c98).

---

## 6. Units **[code]** and scale **[inferred]**

- Rotation and extra-angle tracks are **radians**. The game converts them as `int(v * 65536 / 6.28318)` (consts at gp-0x74c4 and gp-0x74c0 = 6.28318). Angles are effectively mod 2*pi. The data contains about 700 plain 2*pi wraps between adjacent frames per 735 motions, so **unwrap per frame** (or go through quaternions) before writing Euler curves.
- Translation is `v/10000` as a float, in game units. **[inferred]** 1 unit is about 1 m: stance pelvis height 0.70, ankles 0.11, hands 0.9 to 1.1, an 8-unit dash in 66 frames.

## 7. Rotation order **[code]**
Each XYZ triple becomes a matrix through the calls rotZ(z), rotY(y), rotX(x) (0x003875c8, 0x003875a0, 0x00387578). Each call pre-multiplies the current VU0 matrix in row-vector convention (decoded VU0 macro ops at 0x00387958: `M = Rx_row * M`). The matrix functions use standard right-handed sin/cos layouts (sin = 0x00292a10, cos = 0x00292aa8).

In column-vector terms: **R = Rz(z) * Ry(y) * Rx(x)** (X applied first, extrinsic XYZ), so the glTF quaternion is `q = qz * qy * qx` (`euler_to_quat` in motion_ref.py, checked against the matrix product to 1e-15).

## 8. Frame rate **[inferred]**
One motion frame is one game tick. DOA2 Hardcore runs at 60 Hz, so use **60 fps**. Lengths fit this: stance loop 80 frames, intros 300 to 600 frames (5 to 10 s). This was not proven from the vsync code.

---

## 9. Not reversed / open questions

1. **IK / skeleton builder.** The per-frame pose (0x100 bytes, layout in section 4) is blended into per-player arrays: root position at 0x0054cdb0 + 0x10*p, rotations at 0x0054cfb0 + 0xf0*p (order limb0..3 rotation, C, A, B), limb positions at 0x0054d190 + 0x40*p, extra angles at 0x0054d210 + 0x20*p (blend routine 0x0029dee8). **Resolved**: the skeleton builder and IK are reversed in section 12 (extra angles = elevation/azimuth of the IK hinge axis, effector rotation = absolute in character space, B = chest, C = head).
2. How `bin/<name>.bin`, `anime_cm.bin` and `dat/char/*/*.apv` relate to motions. They are not needed to decode `.mot`.
3. Motion IDs `>= 0x2000` take a different base table (0x0029ec5c). This is probably comon or the opponent's file, not checked.

---

## 10. Validation evidence **[data]**

- All 176 files parse (`--check`). The only error is the truncated slot 101 of `c_ind.mot`.
- 227,088 keyframed tracks: the key stream (sizes 10/4/6/8 plus 4-byte terminator) ends exactly at the next track pointer, 4-byte aligned, every time.
- 5164 of 5166 motions are contiguous (data immediately follows the previous pointer table).
- Continuity (kasumi, comon, m_kasumi, t_ay_km, e_kasumi; 735 motions, 1.45M angle steps, wrapped to +/-180): 86.0% of per-frame steps are under 5 deg, 99.0% are under 30 deg, and 0.08% are 90 deg or more. The large steps are almost all limb effector rotations during fast strikes. They come from the game's own Hermite data (e.g. kasumi motion 0x65188 limb0 X goes 676 -> 852 -> 692 deg over frames 4-7, with key slopes of -1.4 and -7.2 rad/frame), not from a decoding error.
- Loops: kasumi slot 0 (stance, 80 frames) returns to its first frame. Root, rotations A/B/C, feet positions and foot rotations are within 0.03 deg and 0.003 units. Hand positions are within 0.002, leg extra angles within 0.11 deg, and hand rotations and arm extra angles within 1.7 deg (hands keep moving slightly).
- Plausibility: stance root (0, 0.70, 0); feet (-0.12, 0.11, -0.32) and (0.15, 0.11, 0.34); hands at heights 0.88 and 1.08. The m_kasumi slot 915 raw intro ends in the same stance pose as slot 0 (A.y about 302 vs 299 deg, C.y about 48 vs 56 deg), which confirms the raw u16 interpretation.

## 11. Suggested glTF baking pipeline
1. Decode the 16 channel groups per frame (0 .. frames-1) with section 5. Unwrap angles.
2. Pelvis: translation = root_pos, rotation = quat(rotA) (absolute).
3. Chest = pelvis * T(t0) * R(rotB); head = chest * T(t1) * R(rotC) (parent-relative).
4. For each limb: target = (root.x + pos.x, pos.y, root.z + pos.z); two-bone IK exactly as in section 12 (hinge axis from the two extra angles, clamp at L1+L2); hand/foot = T(target) * R(effector rot), absolute. Reference: `pose_ref.py`.
5. Write linear sampled channels at 60 fps.

---

## 12. Pose reconstruction (from code)

Reference implementation: `pose_ref.py` (`pose(skeleton_offsets, sample)` -> world frames of the 23 bones, `--check` for the statistics below). All routines below were disassembled; status per item is marked.

### 12.1 Call chain **[code]**
```
0x0029f300  skeleton builder, per player p (called once per frame)
  M = I; translate(player_pos); rotY(player_yaw)          player_pos at 0x4a2b80+0x68p+4, yaw (u16) at gp-0x33d8 (0x67c198)+4p
  0x0029f798  for limb i: target_i = M * pose.limb[i].pos  (0x388130, point)
                          hinge_i  = M * dir(aux0, aux1)   (0x388170, direction)
              (+ optional uneven-floor height correction of the leg targets, no-op on a flat floor)
  translate(0, root.y, 0); [optional scale (s,1,s), flag gp-0x32c8]; store "body" matrix 0x4a2c50+0x40p
  0x0029fb78  pelvis, chest, head, shoulder/hip joints, then tail-calls
  0x002a2c10  two-bone IK + hand/foot for the 4 limbs
0x0029b3b8   per-character IK setup (lengths), called when the character is loaded
```
Matrix helpers (VU0 vf24..vf27 = rows X, Y, Z, T, row vectors): rotX 0x387578, rotY 0x3875a0, rotZ 0x3875c8 (standard right-handed, rotY verified: X' = cX - sZ, Z' = sX + cZ), translate 0x387898 (T += xX + yY + zZ), translate-by-vector 0x3878c8, scale 0x3874c8, basis premultiply 0x387c90, identity 0x387768, store/load 0x387798/0x387808, transform point/direction 0x388130/0x388170, normalize 0x387fe8. Every call post-multiplies the current matrix by a local transform, so in column notation a sequence of calls c1, c2, ... gives `M = C1 * C2 * ...`. Bone matrices are stored at 0x4a2d50 + 0x5c0p + 0x40*bone.

`pose` below is the per-player motion pose (0x100 bytes, pointer at gp-0x31b0 = 0x67c3c0 + 4p). Field -> track mapping **[code 0x29ed38, 0x29dd18]**:
```
pose+0x00  root pos (tracks 0-2)              pose+0x40+0x30i  limb i pos (tracks 12+8i..)
pose+0x10  rotB (tracks 6-8)   chest          pose+0x50+0x30i  limb i rot (tracks 15+8i..)
pose+0x20  rotC (tracks 9-11)  head           pose+0x60+0x30i  limb i aux0, aux1 (tracks 18+8i, 19+8i)
pose+0x30  rotA (tracks 3-5)   pelvis
```
`R(e)` = rotZ(e.z), rotY(e.y), rotX(e.x) = Rz*Ry*Rx (section 7). `t[k]` = skeleton offsets (character.md section 3).

### 12.2 Body chain **[code 0x29fb78, 0x29be40]**
Character space (player_pos = 0, yaw = 0):
```
body   = T(root.x, root.y, root.z)            (root.x/z enter player_pos via the motion code: [inferred])
pelvis = body   * R(rotA)                     bone 2   (absolute in character space)
chest  = pelvis * T(t[0]) * R(rotB)           bone 0   (relative to pelvis)
head   = chest  * T(t[1]) * R(rotC)           bone 1   (relative to chest)
```
- A routine 0x297e88 between pelvis and chest only transforms two points (no matrix change).
- Head: 0x29b7a0 selects a head mode (0x29bab0). The motion-driven mode 0x29be40 is the formula above. Other modes (0x29c018, 0x29bd90) replace rotC by a procedural look-at toward the opponent at run time; for offline baking use rotC.
- Eyes (15, 16): look-at at run time (0x29cd20). pose_ref uses head * T(t[15/16]) **[inferred]**.
- A conditional "lean" correction (flag gp-0x3470 = 0x67c100, 0x29fce8..0x29ff3c) re-rotates bones 0, 1, 2, 15, 16 for special states; not modelled.

### 12.3 Limbs **[code 0x29b3b8, 0x29f798, 0x29fb78, 0x2a2c10]**
Motion limb i is IK limb i (no reordering; the mirror table of section 4 swaps 0<->1 and 2<->3 only for mirrored playback).

| i | limb | upper, lower, end | joint P0 | L1 (upper) | L2 (lower) | angle sign |
|---|------|-------------------|----------|------------|------------|-----------|
| 0 | right arm | 14, 10, 11 | chest * t[14] | \|t[10].x\| | \|t[11].x\| | negated |
| 1 | left arm  | 8, 4, 5    | chest * t[8]  | \|t[4].x\|  | \|t[5].x\|  | + |
| 2 | right leg | 12, 13, 9  | pelvis * t[12] | \|t[13].y\| | \|t[9].y\| | negated |
| 3 | left leg  | 6, 7, 3    | pelvis * t[6]  | \|t[7].y\|  | \|t[3].y\|  | + |

Work area per limb: 0x54dc60 + 0x200p + 0x80i (+0x04 dist, +0x08 dist^2, +0x0c L1, +0x10 L2, +0x14 reach = L1+L2, +0x18 reach^2, +0x1c L1^2, +0x20 L2^2, +0x30 P0, +0x50 target, +0x70 hinge). Reach has no safety margin.

Inputs (character space):
```
target = (root.x + pos.x, pos.y, root.z + pos.z)        pos = limb effector position (world-relative to the
                                                        player position, Y absolute height): [code] for
                                                        "player_pos + Ry(yaw)*pos", [inferred] for root.x/z
hinge  = ( cos(aux0)*sin(aux1), -sin(aux0), cos(aux0)*cos(aux1) )    (0x292720 = sincos)
         aux0 = elevation, aux1 = azimuth; absolute in character space (rotated only by player yaw)
```
So the two "extra angles" are a spherical direction for the IK hinge (the elbow/knee rotation axis), not a twist. Bind values: arms hinge (0,1,0) = aux0 -90 deg; left leg (-1,0,0) = (0, -90 deg); right leg (+1,0,0) = (0, +90 deg). Kasumi stance: left leg (16.8, -106.4) deg -> hinge (-0.92, -0.29, -0.27).

Solve (0x2a2c10), exactly:
```
d     = target - P0
dsq   = |d|^2 + 0.00097              (float at 0x678120; makes the chain ~1 mm too long)
dist  = sqrt(dsq)
if dist > L1+L2:     target = P0 + d*(L1+L2)/dist;  a = b = 0        (clamp: straight limb)
elif dist > 0.00097: a = acos((dsq + L1^2 - L2^2) / (2*dist*L1))       (shoulder/hip angle)
                     b = acos((dsq + L2^2 - L1^2) / (2*dist*L2))       (angle at the wrist/ankle)
                     acos(x) = atan2(sqrt(1-x^2), x)  (0x37ff78)
else:                a = b = 90 deg
if i in (0, 2): a = -a; b = -b                                         (right side)
Z = normalize(d);  Y = normalize(hinge - (hinge.Z) Z);  X = Y x Z
upper = T(P0) * [X Y Z] * Ry(a)
lower = upper * T(0, 0, L1) * Ry(180deg - a - b)
end   = T(target) * Ry(player_yaw) * R(limb rot)       (clamped target if clamped)
```
- The upper bone points along local +Z, the lower bone along local -Z (180 deg about Y when straight), as in the bind pose of character.md section 4. With the zero pose and straight targets, `pose_ref.pose` reproduces `character_ref.bind_skeleton` to 1e-3 (the eps clamp).
- The elbow/knee moves toward +X (= hinge x direction) for the left limbs and -X for the right limbs, i.e. the bend direction is `hinge x d` (left) / `d x hinge` (right).
- **Hand/foot orientation is absolute** in character space: `R(limb rot)` with only the player yaw applied, independent of the forearm/shin. The hand origin is the (clamped) target, not the end of the IK chain (they differ by the ~1 mm eps effect).
- Legs only: if the floor normal under the target is not vertical, the foot is tilted (rotY(az) rotX(el) rotY(-az), 0x2a302c, floor query 0x30dda8). No-op on a flat floor.
- Retarget correction (only when flag gp-0x3478 = 0x67c0f8 is set for the player, set by 0x293860 for certain move categories): `target.xz += (P0 - parent * ref[j]).xz`, with `ref` = the reference skeleton at 0x54bb60 (= skeleton table entries 21/22). `pose_ref.pose(..., retarget=ref)` reproduces it. It only corrects horizontal shoulder/hip offset differences.

### 12.4 Why limbs go out of reach **[data]**
The motions are authored for a larger reference skeleton. The table at 0x54bb60 (skeleton pointers 21 and 22, 15 valid entries: arm 0.2743+0.2743, leg 0.437+0.437, shoulder (+-0.154, 0.265, 0)) fits kasumi/ayane/tina/hitomi motions far better than their own skeletons, while bass/tengu motions fit their own (larger) skeletons. The game does not rescale: unreachable targets are clamped and the limb is drawn straight toward the target. A converter that wants to match the game should do the same (pose_ref does). The shoulder/hip joint position, chest chain and target frame are not the cause: in-reach frames place the chain end within 1.5 mm of the target (the eps effect).

### 12.5 Validation (`python3 -I pose_ref.py --check`, all motions of each file, own skeleton)
| file (char) | frames | out of reach R arm / L arm / R leg / L leg | of which > 2 cm | mean \|wrist-target\| in-reach |
|---|---|---|---|---|
| kasumi (5) | 20658 | 10.9 / 12.2 / 7.3 / 5.2 % | 6.7 / 7.4 / 2.7 / 1.6 % | 1.5 / 1.5 / 0.9 / 0.9 mm |
| ayane (13) | 17551 | 12.3 / 14.2 / 7.0 / 5.0 % | 8.1 / 9.6 / 2.7 / 1.8 % | 1.5 / 1.6 / 0.8 / 0.8 mm |
| hika (7) | 21302 | 5.9 / 6.2 / 3.8 / 1.9 % | 1.9 / 2.7 / 0.9 / 0.8 % | 1.4 / 1.3 / 0.9 / 0.8 mm |
| bass (9) | 23112 | 4.1 / 4.0 / 0.6 / 0.4 % | 0.8 / 0.7 / 0.0 / 0.0 % | 1.2 / 1.3 / 0.7 / 0.7 mm |
| tina (1) | 22982 | 6.4 / 10.8 / 9.1 / 4.6 % | 4.1 / 5.4 / 5.6 / 2.6 % | 1.4 / 1.4 / 0.8 / 0.8 mm |
| janlee (2) | 15602 | 3.6 / 6.8 / 0.0 / 0.1 % | 1.5 / 3.1 / 0.0 / 0.1 % | 1.2 / 1.2 / 0.7 / 0.7 mm |
| tengu (17) | 14915 | 8.1 / 8.8 / 3.6 / 3.7 % | 2.9 / 2.8 / 1.8 / 1.6 % | 1.3 / 1.3 / 0.8 / 0.8 mm |

With the reference skeleton 0x54bb60 instead: kasumi 1.5 / 2.1 / 0.1 / 0.05 % (> 2 cm: 0.07 / 0.07 / 0.08 / 0.01 %), ayane 2.2 / 2.5 / 0.15 / 0.2 %, tina 1.2 / 2.0 / 0.02 / 0.03 %, hika 1.5 / 1.7 / 0.0 / 0.05 %; the remaining strict misses are almost all < 5 mm (straight-limb poses). For comparison, the previous interpretation (rotB/rotC absolute, chest from rotB without the pelvis) gave 25-50 % arm misses on kasumi.

Other checks: bone lengths are preserved exactly (max error 2.4e-15: |elbow - P0| = L1, chain end - elbow = L2, P0 = parent * t[j], chest/head offsets). Stance loop (slot 0, first vs last frame, bones 0..14): max origin difference 0.0010-0.0101 units and max rotation difference 0.4-1.6 deg (kasumi 0.0025 / 0.74 deg).

### 12.6 Verified vs inferred
- **[code]**: track -> pose field mapping; pelvis/chest/head chain and parent-relative B and C; shoulder/hip joint = parent * t[j]; IK limb order, bone slots, lengths, reach; eps; acos via atan2; angle negation for limbs 0/2; hinge = spherical direction from the two extra angles; upper/lower/end matrix construction; end effector orientation absolute (with player yaw); clamping; target and hinge transformed by T(player_pos)*Ry(yaw); rotation helper conventions.
- **[inferred]**: root.x/z being carried by the player position (the builder zeroes root.x/z and uses only root.y; consistent with the limb data being root-relative); eyes and Tengu wing frames; ignoring the conditional head look-at, lean, scale, floor-tilt and retarget paths for offline baking.
