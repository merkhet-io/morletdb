import Morlet.ChunkV5

/-! # The chunk models against the golden chunks (issue #751, steps 2 to 4)

A test, not a proof. `testdata/rawcodec` holds chunks the shipped encoder wrote (`.chunk`) and the samples they
hold (`.f64`, little-endian float64 bit patterns); the Rust tests decode them to exactly those samples. This file
runs the model's `decode` (`Morlet/Chunk.lean`) on every version-2 and version-3 chunk there, `decode5`
(`Morlet/ChunkV5.lean`) on every version-5 chunk and `decode6` (`Morlet/ChunkV6.lean`) on every version-6 chunk, with the parameters the proofs leave open instantiated as the
shipped code computes them:
- `crc`: CRC-32C (reflected polynomial `0x82F63B78`, initial value and final XOR `0xFFFFFFFF`), a byte at a time from
  a table, compared with the bit-by-bit definition on every chunk;
- `gv`: `Grid::value`, in Lean's `Float`, which is IEEE binary64 arithmetic: the index converted with
  `Int64.toFloat` (C's `(double)`, round to nearest, as Rust's `as f64`), multiplied by or divided by the scale, then
  the offset added in versions 3 and 5 (with the offset flag);
- `gv6`: `grid_value` of `f32k.rs`, `(offset + k as f64 * scale) as f32`, with `Float.toFloat32` (round to nearest);
- `wid`: `y as f64`, with `Float32.toFloat` (exact).

Every chunk must decode to its recorded samples, bit for bit, and must be rejected after a single-byte change: one
change per tested position (the byte plus 1, modulo 256), at every byte of chunks up to 600 bytes and, in larger ones,
at the first and last 8 bytes and every 97th byte. CRC-32C
detects every single-byte change, so this exercises the modelled checksum comparison rather than the header and
stream checks behind it. Both the version-5 and the version-6 chunks include LPC streams (`Morlet/Lpc.lean`); the version-5
chunks cover every correction mode. -/
namespace Morlet.ChunkModelCheck
open Morlet.Chunk Morlet.Codec Morlet.ChunkV6 Morlet.ChunkV5

/-- CRC-32C bit by bit, the definition. -/
def crc32cBits (bs : List Nat) : Nat := Id.run do
  let mut c : UInt32 := 0xFFFFFFFF
  for b in bs do
    c := c ^^^ b.toUInt32
    for _ in [0:8] do
      c := if c &&& 1 == 1 then (c >>> 1) ^^^ 0x82F63B78 else c >>> 1
  return (c ^^^ 0xFFFFFFFF).toNat

/-- The byte table of the same CRC: entry `i` is eight bit steps from `i`. -/
def crcTable : Array UInt32 := (Array.range 256).map fun i => Id.run do
  let mut c : UInt32 := i.toUInt32
  for _ in [0:8] do
    c := if c &&& 1 == 1 then (c >>> 1) ^^^ 0x82F63B78 else c >>> 1
  return c

/-- CRC-32C a byte at a time (the same function as `crc32cBits`, checked below on every golden chunk). -/
def crc32c (bs : List Nat) : Nat := Id.run do
  let mut c : UInt32 := 0xFFFFFFFF
  for b in bs do
    c := (c >>> 8) ^^^ crcTable[((c ^^^ b.toUInt32) &&& 0xFF).toNat]!
  return (c ^^^ 0xFFFFFFFF).toNat

def toF (w : Word) : Float := Float.ofBits w.toNat.toUInt64
def ofF (f : Float) : Word := BitVec.ofNat 64 f.toBits.toNat

/-- `Grid::value(k)`: `k as f64 / scale` (mode 1) or `k as f64 * scale`, then `offset + ...` when there is one. -/
def gv (g : Grid) (k : Word) : Word :=
  let kf := (Int64.ofInt k.toInt).toFloat
  let u := if g.mode == 1 then kf / toF g.scale else kf * toF g.scale
  ofF (match g.offset with
    | some o => toF o + u
    | none => u)

/-- `grid_value(offset, scale, k)` of `f32k.rs`. -/
def gv6 (offset scale k : Word) : W32 :=
  BitVec.ofNat 32 (toF offset + (Int64.ofInt k.toInt).toFloat * toF scale).toFloat32.toBits.toNat

/-- `y as f64` for a float32 `y`. -/
def wid (y : W32) : Word := ofF (Float32.ofBits y.toNat.toUInt32).toFloat

def bytesOf (path : System.FilePath) : IO (List Nat) := do
  pure ((← IO.FS.readBinFile path).toList.map (·.toNat))

def wordsOf (bs : List Nat) : IO (List Word) := do
  if bs.length % 8 != 0 then throw (IO.userError s!"{bs.length} bytes is not a whole number of float64 values")
  pure ((List.range (bs.length / 8)).map fun i => leWord ((bs.drop (8 * i)).take 8))

/-- Decode every golden chunk of the given versions with `dec` and reject single-byte changes of it. Returns the
number of chunks. -/
def check (dir : System.FilePath) (prefixes : List String) (dec : List Nat → Option (List Word)) : IO Nat := do
  let entries ← dir.readDir
  let names := (entries.map (·.fileName)).toList.filter fun n =>
    prefixes.any (n.startsWith ·) && n.endsWith ".chunk"
  let mut count := 0
  for name in names.mergeSort (· ≤ ·) do
    let chunk ← bytesOf (dir / name)
    let stem := (name.dropEnd ".chunk".length).toString
    let want ← wordsOf (← bytesOf (dir / (stem ++ ".f64")))
    if crc32c chunk != crc32cBits chunk then throw (IO.userError s!"{name}: the CRC table disagrees with its definition")
    match dec chunk with
    | none => throw (IO.userError s!"{name}: the model rejects a golden chunk")
    | some got =>
      if got != want then throw (IO.userError s!"{name}: the model decodes other samples than recorded")
    -- Changing one byte (here: adding 1 modulo 256) must make the model reject the chunk: every byte of chunks up
    -- to 600 bytes; in larger ones the first and last 8 bytes and every 97th byte (the interpreted CRC makes every
    -- position of an 83 kB chunk too slow for CI).
    let positions := (List.range chunk.length).filter fun i =>
      chunk.length ≤ 600 || i < 8 || chunk.length ≤ i + 8 || i % 97 == 0
    for i in positions do
      let bad := chunk.set i ((chunk[i]! + 1) % 256)
      if (dec bad).isSome then
        throw (IO.userError s!"{name}: the model accepts the chunk with byte {i} changed")
    count := count + 1
  pure count

-- Not imported by `Morlet`: Lake does not track the fixture files, so CI runs this file directly from `formal/lean`
-- (`lake env lean Morlet/ChunkModelCheck.lean`), which always re-reads them. Any difference is an error.
#eval show IO Unit from do
  let c ← check "../../testdata/rawcodec" ["v2-", "v3-"] (decode crc32c gv)
  if c != 16 then throw (IO.userError s!"expected 16 version-2/3 golden chunks, checked {c}")
  let c5 ← check "../../testdata/rawcodec" ["v5-"] (decode5 crc32c gv)
  if c5 != 8 then throw (IO.userError s!"expected 8 version-5 golden chunks, checked {c5}")
  let c6 ← check "../../testdata/rawcodec" ["v6-"] (decode6 crc32c gv6 wid)
  if c6 != 10 then throw (IO.userError s!"expected 10 version-6 golden chunks, checked {c6}")

end Morlet.ChunkModelCheck
